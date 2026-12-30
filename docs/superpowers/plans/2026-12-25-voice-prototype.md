# 语音原型 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**状态（2026-12-30）：** 代码已全部实现，后面的阶段也已在它上面做完大半，应用已发布到 0.1.4。没有勾选的是真机和弱网验收，目前没有完成的记录。之后改动的地方以[设计文档第 13 节](../specs/2026-12-25-callio-design.md#13-实现记录)为准。

**Goal:** Windows 与 Android 通过最小服务器实时通话，验证 QUIC、Opus、硬件 AEC、锁屏后台和设备切换。

**Architecture:** 服务器按房间转发 QUIC datagram，不解码。客户端核心不依赖 NSH，可由命令行和集成测试驱动。音频设备层是 trait，测试用假设备。

**Tech Stack:** Rust 2024、quinn 0.11、opus 0.4、sonora 0.3、earshot 2、neteq 1、cpal 0.18、rtrb 0.3、NSH 0.11。

**Spec:** `docs/superpowers/specs/2026-12-25-callio-design.md`

## Global Constraints

- 平台：Windows、macOS、Linux、Android；不做 iOS。本阶段只验证 Windows 和 Android。
- 内部统一 48 kHz、20 ms 一帧（每声道 960 个采样）。
- 音频回调线程不分配内存、不加锁、不做 IO。
- 语音走 datagram；控制消息走一条长期双向流；不使用 0-RTT。
- keepalive 5 秒，空闲超时 15 秒。
- 语音包头的 `epoch` 字段恒为 0。
- 硬件和软件 AEC 不同时开。
- Android 最低 API 26。Android 构建需要 `ANDROID_NDK_HOME`、`CMAKE_GENERATOR_aarch64_linux_android=Ninja`，并把 SDK 自带的 Ninja 加入 `PATH`。

## Review Focus

- 畸形、截断或超长的 datagram：丢弃，不 panic，不断开其他人（Task 1、2）。
- 客户端伪造他人的发送者 ID：服务器丢弃（Task 2）。
- 乱序、重复、连续丢包：输出始终是完整的 20 ms 帧，没有越界值（Task 3）。
- 通话中拔掉设备：回到系统默认设备，连接不断（Task 5）。
- 拒绝麦克风权限：仍能进入房间收听（Task 6）。

---

### Task 1: 工作区与协议

**Files:** Create `Cargo.toml`、`.gitignore`、`crates/callio-proto/{Cargo.toml,src/lib.rs,src/voice.rs,src/control.rs}`；测试写在各模块内。

**Interfaces — Produces:**
- `VoiceHeader { room: u32, sender: u32, epoch: u32, seq: u32, timestamp: u32, flags: VoiceFlags }`
- `VoicePacket<'a> { header, payload: &'a [u8] }`，`encode(&self) -> Result<Vec<u8>, VoiceEncodeError>`，`decode(&'a [u8]) -> Result<Self, VoiceDecodeError>`
- `VoiceFlags::{SPEAKING, STEREO}`；`MAX_VOICE_PAYLOAD = 1000`；包头固定 22 字节，大端
- `ClientMessage::{Hello { version, name }, Join { room }, Leave}`
- `ServerMessage::{Welcome { version, sender }, Joined { room, members }, MemberJoined(Member), MemberLeft { sender }, Stats(Vec<LinkStats>), Error { code }}`
- `Member { sender, name }`；`LinkStats { sender, rtt_ms, loss_permille }`
- `encode_frame<T>(&T) -> Result<Vec<u8>, FrameError>`、`decode_frame<T>(&[u8]) -> Result<T, FrameError>`；`MAX_FRAME = 65_536`

- [x] 写测试：往返一致；逐字节截断均报错；未知版本报错；载荷 1001 字节报错；未知标志位报错
- [x] 实现，`cargo test -p callio-proto` 通过

### Task 2: 传输与转发服务器

**Files:** Create `crates/callio-transport/`、`crates/callio-server/`；Test `crates/callio-server/tests/relay.rs`

**Interfaces — Produces:**
- `callio_transport::{ServerIdentity, server_endpoint(addr, &ServerIdentity), client_endpoint(server), connect(&Endpoint, addr, Fingerprint)}`，客户端固定校验证书 SHA-256 指纹
- `ControlStream::{send, recv}`，4 字节大端长度前缀
- `callio_server::Server::{bind(addr, identity), local_addr(), run()}`

- [x] 写测试：同房间收到、自己不收到、不同房间收不到；伪造发送者被丢弃；垃圾 datagram 不影响他人；指纹错误时连接失败；离开时广播 `MemberLeft`；统计包含双方 RTT
- [x] 实现，`cargo test -p callio-server` 通过

### Task 3: 语音处理

**Files:** Create `crates/callio-voice/src/{lib,codec,vad,limiter,playout,capture,mixer}.rs`

**Interfaces — Produces:**
- `Quality::{Voice, HighFidelity}`；`VoiceEncoder::new(Quality, channels)`：32 kbps VoIP 单声道 FEC+DTX，或 128 kbps Audio 立体声 FEC 无 DTX
- `CapturePipeline::process(&mut self, frame: Vec<f32>) -> Result<Vec<EncodedFrame>, VoiceError>`（开始说话时一次返回多帧），顺序为 AEC、降噪、VAD、增益、限幅、编码；`push_render(&mut self, frame: &[f32])` 提供回声参考
- `VadGate`：前置 60 ms，后延 300 ms
- `Limiter`：输出绝对值不超过 0.98
- `Playout::{insert(seq, timestamp, payload), pull(&mut [f32])}`，内部使用 neteq
- `Mixer::{add, remove, set_volume, insert, mix}`，按发送者管理，输出固定为交错立体声 1920 个采样

- [x] 写测试：两种模式编解码；10 倍过载正弦不超 0.98；VAD 不吞起始 60 ms；5% 丢包、乱序、重复时持续输出整帧；合成回声衰减至少 20 dB
- [x] 实现，`cargo test -p callio-voice` 通过

### Task 4: 客户端核心与命令行工具

**Files:** Create `crates/callio-client/`、`crates/callio-cli/`；Test `crates/callio-client/tests/call.rs`

**Interfaces — Produces:**
- `Client::start(ClientConfig, Arc<dyn AudioBackend>) -> io::Result<Client>`；`Client::{command(Command), subscribe() -> watch::Receiver<Snapshot>}`
- `ConnectionState::{Connecting, Online, Reconnecting { attempt }, Failed(Failure)}`
- 重连间隔 250 ms 起指数增长，上限 10 秒，带抖动；重连后自动回到原房间

- [x] 写测试：两个客户端用假设备互通；服务器重启后 2 秒内恢复；`Snapshot` 有双方延迟
- [x] 实现并通过；用 `callio-cli` 在本机互通

### Task 5: Windows 音频设备

**Files:** Create `crates/callio-audio-device/src/{lib,fake,windows}.rs`

**Interfaces — Produces:** trait `AudioBackend::{devices(), open(&OpenRequest) -> AudioSession}`；`Capture::system_aec` 如实报告系统 AEC 是否生效；`AudioSession::is_lost()`；`AudioSelection::resolve(&DeviceList) -> Route`

- [x] WASAPI 通话类采集；仅当系统报告 AEC 生效时返回 `Hardware`
- [x] 假设备测试：设备丢失后回到默认，重新出现后恢复用户选择
- [ ] 真机：切换、插拔、外放回声
- 已用 VB-Cable 验证真实 WASAPI 播放和采集（`cargo test -p callio-audio-device -- --ignored`）；系统 AEC 尚无支持的麦克风可测

### Task 6: Android 音频与后台

**Files:** Create `crates/callio-audio-device/src/android.rs`、`apps/callio/android/java/src/dev/elysionlabs/callio/CallService.java`

- [x] 通话音源、系统回声消除、`setCommunicationDevice`（API 31+）及旧版路由。改用 Java 音频接口，因为 AAudio 不能报告回声消除是否生效
- [x] 麦克风类型前台服务，通知含静音和离开
- [ ] 真机：锁屏 60 分钟、蓝牙、来电、拒绝权限
- 2026-12-25 在一部 Android 17 手机上确认过通话、麦克风、扬声器和系统回声消除能工作，上面几项没有记录

### Task 7: NSH 原型界面

**Files:** Create `apps/callio/`

- [x] 先读 NSH Design Guides，建立主题、控件和动效清单
- [x] 一个页面：服务器地址与指纹、加入/离开、静音、设备选择、成员延迟、当前 AEC 类型
- [x] 无头测试覆盖以上流程；Windows 和 Android 截图检查

### Task 8: 原型验收

- [ ] 5% 丢包、100 ms 抖动、断网 10 秒和 60 秒
- 自动测试已覆盖：播放端遇到丢包、乱序和重复时不断音，服务器重启后 2 秒内恢复语音。真实网络下的测试没有记录
- [ ] 测量嘴到耳延迟，对照目标：桌面 ≤ 100 ms，Android ≤ 180 ms
- [ ] 把实测结果写入 `docs/voice-prototype-results.md`，未达标项先调整方案再进入第二阶段

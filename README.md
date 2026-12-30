<picture>
  <source srcset="./docs/assets/banner-dark.webp" media="(prefers-color-scheme: dark)" />
  <img width="100%" src="./docs/assets/banner-light.webp" alt="Callio：和朋友开口就聊" />
</picture>

<h1 align="center">Callio</h1>

<p align="center">自建服务器的轻量语音聊天。打开、进房间、开口就聊。</p>

<p align="center">
  [<a href="#快速开始">快速开始</a>] [<a href="./deploy/README.md">Docker 部署</a>] [<a href="#从源码构建">从源码构建</a>] [<a href="./docs/superpowers/specs/2026-12-25-callio-design.md">设计文档</a>]
</p>

<p align="center">
  <a href="./LICENSE"><img src="https://img.shields.io/github/license/elysion-labs/callio.svg?style=flat&colorA=080f12&colorB=1fa669" alt="许可证" /></a>
  <img src="https://img.shields.io/badge/Rust-2024-1fa669?style=flat&logo=rust&labelColor=080f12" alt="Rust 2024" />
  <img src="https://img.shields.io/badge/平台-Windows%20%7C%20Android-1fa669?style=flat&labelColor=080f12" alt="平台：Windows 和 Android" />
  <img src="https://img.shields.io/badge/QUIC%20%2B%20Opus-1fa669?style=flat&labelColor=080f12" alt="QUIC 和 Opus" />
</p>

<p align="center">
  <img width="49%" src="./docs/assets/screen-rooms.webp" alt="房间列表，能看到谁在里面、谁在说话" />
  <img width="49%" src="./docs/assets/screen-sound.webp" alt="声音设置：音质、回声消除、降噪" />
</p>

> [!NOTE]
> Callio 还在早期开发。Windows 和 Android 的安装包在 [Releases](https://github.com/elysion-labs/callio/releases) 下载。

## 能做什么

**听得清**

- [x] Opus 语音，可选省流量的语音模式或立体声高音质
- [x] 回声消除：优先用设备自带的，没有时由 Callio 处理
- [x] 三种降噪可选：标准（WebRTC）、智能（RNNoise）、强力（DeepFilterNet）
- [x] 自动调节音量、防爆音
- [x] 说话时发送、按键说话（桌面）、一直开启

**连得稳**

- [x] QUIC 传输，断线后自动重连并回到原来的房间
- [x] 每个人的延迟和丢包直接显示在卡片上
- [x] 手机锁屏或切到后台继续通话，并出现在系统的媒体控制中心
- [x] 电脑上关掉窗口后留在托盘，通话不断，桌面悬浮窗显示谁在说话
- [x] 来电时自动暂停，挂断后恢复

**一起玩**

- [x] 掌声、军鼓、喇叭等 16 种音效，房间里大家都能听到
- [x] 28 种表情，从自己的头像冒出来慢慢飘走
- [x] 21 种互动表情，把番茄、炸弹、小黄鸭扔到别人头像上，有动画和音效；互相鼓掌会击掌
- [x] 一起听：把 Windows 上某个程序或输出设备的声音，或 Android 手机（10 以上）的声音播放给房间里的人，每个人单独调音量
- [x] 单独调节每个人的音量，或只对自己静音
- [x] 头像、进出提示音、手机震动反馈

**自己管**

- [x] 所有者、管理员和成员，私有房间和邀请链接
- [x] 管理成员：移出房间、重置密码、移除账号、撤销邀请
- [x] 一个程序加一个数据目录，也可以用 Docker

## 快速开始

**1. 启动服务器**，推荐[用 Docker](./deploy/README.md)，也可以直接运行：

```sh
cargo run --release -p callio-server -- --host 其他设备能访问的地址
```

**2. 粘贴链接。** 第一次启动会显示一个 `callio://` 链接，粘贴到 Callio 里就能创建所有者账号。

**3. 邀请朋友。** 在首页右上角的“成员和邀请”里点“邀请朋友”，把链接发出去。

> [!TIP]
> `--name` 设置服务器的名字，`--open` 允许没有邀请的人注册。

> [!IMPORTANT]
> 服务器默认使用 **UDP 7340** 端口，防火墙和云服务器的安全组都要放行。
>
> 证书、密钥和账号都在 `callio-data` 目录，请备份并妥善保管。

> [!WARNING]
> 语音在传输中加密（TLS 1.3），服务器能够读取。请只使用你信任的服务器。

## 从源码构建

需要 [Rust](https://rustup.rs)。Windows 应用：

```sh
cd apps/callio
cargo run --release
```

Android 需要 [NSH](https://nsh.dev) 和 Android SDK、NDK，步骤见[应用说明](./apps/callio/README.md)。

<details>
<summary>用命令行客户端测试</summary>

`--fake` 不用声卡，改为发送测试音；`--new` 注册新账号：

```sh
CALLIO_PASSWORD=密码 cargo run --release -p callio-cli -- 链接 名字 房间号 --new --fake
```

</details>

## 开发

```text
apps/callio ── callio-client ─┬─ callio-voice
   (NSH)                      ├─ callio-audio-device
                              └─ callio-transport ⇄ callio-server
```

| 位置 | 内容 |
|---|---|
| [`apps/callio`](./apps/callio) | 桌面和 Android 共用的界面 |
| [`callio-client`](./crates/callio-client) | 连接、语音和自动重连，不含界面 |
| [`callio-voice`](./crates/callio-voice) | 语音处理：降噪、编码、抖动缓冲 |
| [`callio-audio-device`](./crates/callio-audio-device) | 声卡的选择、采集和播放 |
| [`callio-transport`](./crates/callio-transport) | QUIC 连接 |
| [`callio-proto`](./crates/callio-proto) | 客户端和服务器共用的消息 |
| [`third_party/deep_filter`](./third_party/deep_filter) | 精简过的 DeepFilterNet 和它的模型 |
| [`callio-server`](./crates/callio-server) | 账号、房间和语音转发，不解码语音 |

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/callio && cargo test    # 界面测试，带真实服务器
```

用户能感觉到的改动要附一个[更新说明](./.changeset/README.md)，发版见[发布新版本](./docs/releasing.md)。

## 致谢

- [Native Shell](https://nsh.dev)：界面
- [quinn](https://github.com/quinn-rs/quinn)、[Opus](https://opus-codec.org)：传输和编码
- [RNNoise](https://github.com/xiph/rnnoise)（[nnnoiseless](https://github.com/jneem/nnnoiseless)）、[DeepFilterNet](https://github.com/Rikorose/DeepFilterNet)、WebRTC：降噪和回声消除
- [Kubai Icons](./apps/callio/assets/icons/kubai/LICENSE)、[Lucide](./apps/callio/assets/icons/lucide/LICENSE)：图标
- README 的样式参考了 [Project AIRI](https://github.com/moeru-ai/airi)

## 许可证

[MIT](./LICENSE)

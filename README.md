# Callio

自建服务器的轻量语音聊天。使用 Rust、QUIC 和 Opus。

有账号、房间、私有房间、邀请、管理员和头像；每个人的音量可以单独调，延迟和丢包直接显示在卡片上。房间里可以放掌声、军鼓等 16 种音效，大家都能听到。有人进出、开关麦克风和断线时有提示音，手机还有震动反馈，可以在“设置 › 提示”里关闭。支持 Windows 和 Android。文字聊天还没有做。

## 试用

启动服务器：

```sh
cargo run --release -p callio-server -- --host 其他设备能访问的地址
```

服务器默认使用 UDP 7340 端口，需要放行。也可以[用 Docker 部署](deploy/README.md)。第一次启动会显示一个 `callio://` 链接，把它粘贴到 Callio 里就能创建所有者账号，之后在应用里邀请别人。`--name` 设置服务器的名字，`--open` 允许没有邀请的人注册。证书、密钥和账号都在 `callio-data` 目录，请备份并妥善保管。

运行应用（Windows）：

```sh
cd apps/callio && cargo run --release
```

Android 的构建方法见 [应用说明](apps/callio/README.md)。

命令行客户端可以用来测试，`--fake` 不用声卡，改为发送测试音：

```sh
CALLIO_PASSWORD=密码 cargo run --release -p callio-cli -- 链接 名字 房间号 --new --fake
```

语音目前只有传输加密（TLS 1.3），服务器能够读取。端到端加密在计划中。

## 开发

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

- [设计文档](docs/superpowers/specs/2026-12-25-callio-design.md)
- [语音原型计划](docs/superpowers/plans/2026-12-25-voice-prototype.md)

# Callio

自建服务器的轻量语音聊天。使用 Rust、QUIC 和 Opus。

目前处于语音原型阶段：Windows 可用命令行通话，图形界面和 Android 还在开发。

## 试用

启动服务器，它会显示证书指纹：

```sh
cargo run --release -p callio-server -- 0.0.0.0:7340
```

服务器需要放行 UDP 7340 端口。在每台电脑上加入同一个房间：

```sh
cargo run --release -p callio-cli -- 服务器地址:7340 指纹 昵称 1
```

输入 `m` 静音，`d` 列出设备，`i ID` 和 `o ID` 切换输入和输出，`q` 退出。
加上 `--fake` 可以不用声卡，改为发送测试音。

语音目前只有传输加密（TLS 1.3），服务器能够读取。端到端加密在计划中。

## 开发

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

- [设计文档](docs/superpowers/specs/2026-12-25-callio-design.md)
- [语音原型计划](docs/superpowers/plans/2026-12-25-voice-prototype.md)

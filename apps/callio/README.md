# Callio 应用

桌面和 Android 共用的界面，用 Rust 和 NSH 编写。设计规则和动效清单见 `DESIGN.md`。

```sh
cargo run                                            # 在本机运行（Windows）
cargo test                                           # 无头界面测试，带真实服务器
nsh run --target android                             # 开发模式装到手机，改代码后自动更新
nsh package --target android --abi arm64-v8a --run   # 打包并安装
```

Android 构建需要 `ANDROID_HOME`、`ANDROID_NDK_HOME`、`JAVA_HOME`，
`CMAKE_GENERATOR_aarch64_linux_android=Ninja`，并且 `PATH` 里有 SDK 自带的 Ninja。

修改 `android/java` 后运行 `sh android/build-java.sh`，并提交新的 `android/callio.jar`。
彩色图标来自 Kubai Icons（MIT，`assets/icons/kubai/LICENSE`），名称和颜色写在 `assets/icons/kubai/import.sh`，改完运行它重新下载。
表情和砸到头像上的图是为 Callio 生成的，自带透明底，存在 `assets/emoji`。换图时把 1024 以上的 PNG 放进一个文件夹，运行 `python assets/emoji/shrink.py 文件夹` 缩小。
控件里的单色符号来自 Lucide（`assets/icons/lucide/LICENSE`）。

应用图标在 `icon`，媒体控制中心的封面在 `android/res`。它们和 README 的头图都由 `docs/assets/source/art.py` 从角色原图生成，不要单独修改。

# 发布新版本

和前端项目用 Changesets 一样：改动带着说明进 main，机器人维护一个发布 PR，**合并它才发版**。

1. 改动里带一个说明文件，写法见 [`.changeset/README.md`](../.changeset/README.md)。
2. 推到 main 后，`release.yml` 跑测试，并创建或更新名为 `chore(release): v版本号` 的 PR。里面是新版本号和合并好的 `CHANGELOG.md`。
3. 合并这个 PR。GitHub 重新跑测试，打包并签名 Windows 和 Android，然后发布 Release。已安装的应用在启动时和每 6 小时检查一次，会提示有新版本。

中途失败时修好后重新运行，或者再推一次 main：只要这个版本还没有标签，就会接着发。

发布页的配图放在 `docs/assets/releases/版本号/`，文件名和更新日志里的分组标题相同，比如 `声音.webp`，会显示在那个标题下面。用 `docs/assets/source/features.py` 生成。应用里只显示文字。

更新日志要改就改 main 上的说明文件，发布 PR 会跟着更新。直接改 PR 的话，下次推 main 会被覆盖。

> [!NOTE]
> 0.1.0 准备好之前，推送 main 不会建发布 PR。要建时在 **Actions › Release** 里点 *Run workflow*。

## 第一次使用前

在仓库的 GitHub 设置里：

1. **Actions › General**：勾选 *Allow GitHub Actions to create and approve pull requests*，否则机器人建不了 PR。组织禁用时先在组织设置里打开。
2. **Environments**：新建 `release`，*Deployment branches* 只允许 `main`，添加三个 secret：

| Secret | 内容 |
|---|---|
| `ANDROID_KEYSTORE` | 签名密钥文件的 Base64 |
| `ANDROID_KEYSTORE_PASSWORD` | 它的密码，别名是 `callio` |
| `UPDATE_KEY` | 更新清单的密钥 `update.secret` 的内容 |

在保存密钥的电脑上用 PowerShell 逐个复制到剪贴板，不会显示出来：

```powershell
cd ~\.callio-signing
[Convert]::ToBase64String([IO.File]::ReadAllBytes("$pwd\callio-release.keystore")) | Set-Clipboard
(Get-Content -Raw password.txt).Trim() | Set-Clipboard
(Get-Content -Raw update.secret).Trim() | Set-Clipboard
```

> [!CAUTION]
> 两把密钥都要备份，不要提交到仓库。丢了安卓密钥，用户只能卸载重装；丢了更新密钥，已安装的应用不再接受更新。

## 版本号

`package.json` 的版本由 Changesets 提升，`scripts/release.mjs` 把它写进 `nsh.json`、两个 `Cargo.toml` 和锁文件，并给 Android 的构建号加一。不要手动改。

## 更新怎么工作

应用读取最新 Release 里的 `latest.json`，用 `nsh.json` 里的公钥核对签名，只接受更高的版本，下载后再核对大小和 SHA-256。Windows 自动替换并重启，Android 打开系统的安装界面。代码在 `apps/callio/src/updates.rs`。

## 缓存

- 测试：每个任务按锁文件缓存依赖，只重新编译 Callio 自己的代码。
- 打包：依赖同样缓存。`package.yml` 每三天运行一次，防止 GitHub 删除七天没用过的缓存；缓存还在时它什么都不编译。
- 打包时的整体链接优化每次都要重做，占发版的大部分时间。

# 发布新版本

让 AI 协助发版时，用项目里的技能 `release-manager`：[`.agents/skills/release-manager`](../.agents/skills/release-manager/SKILL.md)。

和前端项目用 Changesets 一样：改动带着说明进 main 攒着，想发版时手动生成发布 PR，**合并它才发版**。

1. 改动里带一个说明文件，写法见 [`.changeset/README.md`](../.changeset/README.md)。
2. 推到 main 后，`release.yml` 只跑测试，不建 PR。
3. 想发版时，在 GitHub 的 **Actions › Release** 点 **Run workflow**，分支选 `main`。它创建或更新名为 `release: v版本号` 的 PR，里面是新版本号和合并好的 `CHANGELOG.md`。
4. 合并这个 PR。GitHub 同时跑测试和打包签名 Windows、Android，全部通过才发布 Release。已安装的应用在启动时和每 6 小时检查一次，会提示有新版本。

中途失败时修好后重新运行，或者再推一次 main：只要这个版本还没有标签，就会接着发。

发布页的配图放在 `docs/assets/releases/版本号/`，文件名和更新日志里的分组标题相同，比如 `声音.webp`，会按顺序显示，文字收进“全部更新内容”。没有配图时直接显示文字。图片用 `docs/assets/source/features.py` 生成。应用里只显示文字。

发布页依次是角色图、概括、分组的更新内容、贡献者、完整变更和下载按钮。贡献者是上个版本以来提交代码的 GitHub 账号，不含机器人。更新内容来自 `CHANGELOG.md`，其余由 `scripts/release.mjs` 生成。

改了版式或旧版本的更新日志后，在 **Actions › Release pages** 点 **Run workflow**，会重写所有已发布页面的正文，不会重新发版，也不动附件。

发布 PR 的正文是同样的更新内容，每条后面加上提交链接和作者，再加上只写给 PR 的内部改动、升级方法和完整变更，最后提醒合并就会发版。提交和内部改动写在说明文件的注释里，见 [`.changeset/README.md`](../.changeset/README.md)。

发布 PR 不会跟着 main 自动更新。建好以后 main 又有新改动，或者要改更新日志（改 main 上的说明文件），就在合并前再运行一次第 3 步。直接改 PR 的话，下次运行会被覆盖。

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

- 测试：每个任务按依赖缓存，只重新编译 Callio 自己的代码。只有 `main` 会保存缓存，PR 只读取。
- 打包：缓存的键由 `scripts/cache-key.mjs` 从依赖和功能开关算出，只升 Callio 的版本号时不变。依赖变化推到 `main` 后，`package.yml` 会在后台更新缓存；最好等它跑完再发版，否则发版时要自己编译新依赖。它还每三天运行一次，防止 GitHub 删除七天没用过的缓存；缓存还在时什么都不编译。
- 打包时的整体链接优化每次都要重做，占发版的大部分时间。

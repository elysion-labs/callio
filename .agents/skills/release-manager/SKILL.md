---
name: release-manager
description: Use when asked to prepare, cut, check, continue or repair a Callio release, to write or review its release notes or changesets, or to change the pages of published releases (发版、发布新版本、更新日志、发布说明、Release 页面).
---

# Callio 发版

从核对改动到确认用户能更新。机制见 `docs/releasing.md`，说明文件的写法见 `.changeset/README.md`；这里只写顺序、判断和检查。

**用户决定版本和发布时间。** 推送到 `main`、运行工作流、合并发布 PR、推送版本提交、重写已发布页面，都会影响线上：每一步都要用户在这次发版里明确同意。同意其中一步不等于同意下一步，也不等于同意以后的发版。

## 1. 查当前状态

```bash
git fetch --tags origin
node .agents/skills/release-manager/status.mjs
```

它只读，列出版本、标签、未发布的提交、说明文件、发布 PR、最近的运行和线上更新清单。先告诉用户现在到哪一步，再从最早没完成的一步继续，不要重做：

| 状态 | 从哪里继续 |
|---|---|
| 有未发布的提交，没有发布 PR | 第 2 步 |
| 有发布 PR | 第 4 步。`main` 在它之后有新改动时先回第 2 步 |
| `package.json` 的版本没有标签 | 正在发布或失败了，看运行结果，见“失败时” |
| 标签和清单都是当前版本，没有新提交 | 已发完，做第 5 步 |

## 2. 对照提交补齐说明

以上个标签到 `origin/main` 的**净变化**为准，不要只看提交标题：

```bash
git log --reverse --stat <上个标签>..origin/main
git diff <上个标签>..origin/main -- <拿不准的文件>
```

给每个提交定一个去处，列成表给用户看：对应哪条说明，或者为什么不写。

- 用户感觉得到的改动都要有说明。重构、测试、CI、文档不写。
- 这个周期里引入又修好的问题不写；加了又撤掉的功能不写。几个提交做同一件事，合成一条。
- 按用户的感受分组，不按提交类型：`### 新功能`、`### 改进`、`### 修复`、`### 升级须知`。会让原来的用法失效的，放进 `### 重要变化`，写清楚要做什么。
- 写用户看到什么、能做什么，不写实现。可以关掉的写在哪里关。数字和平台限制要能在代码或提交里找到依据。
- 应用只认 `### ` 标题、`- ` 列表和普通段落，不要用链接、粗体、表格和代码。
- 整个版本只有一段概括，一两句话，先说最重要的变化。它写在某一个说明的第一个分组之前。

**发布 PR 的风格**：学 Vite+（voidzero-dev/vite-plus 的 `release: vX.Y.Z`）。正文由 `scripts/release.mjs pull` 生成，不要手写，顺序是：

1. 一两句概括，不加标题。
2. 按分组列出改动，最重要的在前。每条末尾是提交链接和作者：``([`1234567`](…)) by @作者``。
3. `### 文档` 和 `### 内部改动`：用户感觉不到但值得知道的改动，同类合成一条，也带提交。
4. `### 升级`、完整变更，最后一行提醒合并就会发版。

为此在说明文件里写注释，它们不会进更新日志、应用和发布页：

- 一条改动的行尾写 `<!-- 1234567, 89abcde -->`，列出它的全部提交。不写时用加入这个说明文件的提交。
- 只给 PR 看的两组写在 `<!-- PR` 和 `-->` 之间，每条末尾写 `(1234567)`。
- 说明文件多了就合成一个，重要的排前面，每条都写明提交。
- 上面表里的每个提交都要能在 PR 里找到，不公开的除外：那些只告诉用户，不写进注释，仓库是公开的。

**升级须知**：看 `crates/callio-proto`、`callio-server` 和 `callio-transport` 的差异。新功能或修复要新服务器才有效时，写明是哪一项。`PROTOCOL_VERSION` 变了，新旧两边就连不上，这是重要变化，先和用户确认。服务器镜像在推送到 `main` 时就更新了，不等应用发版。

**不公开的内容**：彩蛋、惊喜和还没公开的安全问题不能出现在说明、PR 和发布页里。先查记忆里有没有这类要求；看到像彩蛋、又没有说明文件的提交，问用户，不要自己写进去。

## 3. 预览并请用户确认

在临时工作树里试一次，不动当前文件：

```bash
root=$PWD
dir=$(mktemp -d)/callio
git worktree add --detach "$dir" HEAD
cp .changeset/*.md "$dir/.changeset/"
(cd "$dir" && node "$root/node_modules/@changesets/cli/bin.js" version &&
  node scripts/release.mjs sync && node scripts/release.mjs page && node scripts/release.mjs pull && git diff --stat)
git worktree remove --force "$dir"
```

主目录没有 `node_modules` 时先运行 `pnpm install --frozen-lockfile`。不要在临时工作树里安装依赖，Windows 上会删不掉它。

`pull` 从 `main` 的提交里读注释，所以说明文件还没提交时，PR 正文没有提交链接和内部改动。要看完整的，先在临时工作树里提交，再把 `GITHUB_SHA` 设成那个提交；它不在 GitHub 上，所以作者会缺，推送后才有。

检查：版本号对，分组没有重复，概括只有一段，贡献者没有漏。标签还不存在，所以图片和下载链接这时打不开是正常的。

把版本号、正文和第 2 步的表给用户看。0.1.x 期间都是 `patch`，要升 `minor` 由用户决定。

用户同意后，提交说明文件并推到 `main`，等 **Release** 的测试通过。

## 4. 生成并合并发布 PR

1. 在 `main` 上运行 **Actions › Release › Run workflow**。没有登录 `gh` 时请用户点，不要去找凭据。
2. 查看 PR：只有版本号、锁文件、`CHANGELOG.md` 和被删掉的说明文件变了，Android 的 `build` 加了一，正文和预览一致，每条都有提交链接和作者，链接都能打开。
3. 要改正文就改 `main` 上的说明文件，再运行一次。直接改 PR 会被覆盖。
4. 把 PR 链接和检查结果交给用户，由用户合并。只有用户明确要你合并这个 PR 时才代劳。

用户要求不走 PR 时：在最新的 `main` 上运行 `pnpm run version`，做同样的检查，提交为 `release: vX.Y.Z`。推送这个提交就是发布，推送前再确认一次。

## 5. 发布后检查

等 **Release** 运行结束，再运行一次 `status.mjs`。清单的版本、两个平台的下载地址和大小都对，才算用户能更新。

再打开发布页，确认角色图、分组、贡献者和下载按钮都正常。然后告诉用户结果和链接，没检查的也要说明，比如没有在真机上试过更新。

只改已发布页面的文字或版式时：改 `CHANGELOG.md` 或 `scripts/release.mjs`，推到 `main`，再运行 **Actions › Release pages**。它会重写所有版本的页面，不会改应用里已经收到的更新说明。

## 失败时

- **还没有公开**：看失败的任务。偶发的就重新运行；代码问题修在 `main`，推送后会接着发同一个版本。
- **已经公开**：不要删除或替换标签和附件，应用可能已经下载了。修好后发下一个版本。
- **签名失败**：请用户检查 `release` 环境里的密钥。不要读取、打印或复制密钥。

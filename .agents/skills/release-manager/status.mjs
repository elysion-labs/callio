// Prints how far the current release is. Reads only.
//   node .agents/skills/release-manager/status.mjs
import { execFileSync } from "node:child_process";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../../../", import.meta.url));
const REPOSITORY = "elysion-labs/callio";
const MAIN = "origin/main";
const git = (...args) => execFileSync("git", args, { cwd: root, encoding: "utf8" }).trimEnd();
const timeout = () => AbortSignal.timeout(20_000);

async function github(path) {
  const headers = { "User-Agent": "release-script" };
  if (process.env.GH_TOKEN) headers.Authorization = `Bearer ${process.env.GH_TOKEN}`;
  const url = `https://api.github.com/repos/${REPOSITORY}/${path}`;
  const response = await fetch(url, { headers, signal: timeout() });
  if (!response.ok) throw new Error(`GitHub 返回 ${response.status}`);
  return response.json();
}

/** The part of the report that needs the network. One that fails leaves the others. */
async function part(title, read) {
  try {
    return `${title}\n${await read()}`;
  } catch (error) {
    return `${title}\n  查不到：${error.message}`;
  }
}

const version = JSON.parse(git("show", `${MAIN}:package.json`)).version;
const local = JSON.parse(readFileSync(`${root}package.json`, "utf8")).version;
const tags = git("tag", "--list", "v*", "--sort=-version:refname", "--merged", MAIN).split("\n");
const last = tags[0];
const commits = git("log", "--reverse", "--format=  %h %s", `${last}..${MAIN}`);
const notes = (names) =>
  names
    .filter((name) => name.endsWith(".md") && !name.endsWith("README.md"))
    .map((name) => `  ${name}`)
    .join("\n") || "  没有";
const pushed = git("ls-tree", "--name-only", MAIN, ".changeset/").split("\n");

console.log(`版本
  ${MAIN} ${version}，本地 ${local}，最新标签 ${last}
  ${tags.includes(`v${version}`) ? "这个版本有标签" : "这个版本还没有标签：正在发布，或者失败了"}

${last} 以来的提交
${commits || "  没有"}

说明文件，${MAIN}
${notes(pushed)}

说明文件，本地
${notes(readdirSync(`${root}.changeset`))}

本地未提交的改动
${git("status", "--short").replace(/^(?=.)/gm, "  ") || "  没有"}
`);

const parts = await Promise.all([
  part("发布 PR", async () => {
    const head = `${REPOSITORY.split("/")[0]}:changeset-release/main`;
    const pulls = await github(`pulls?state=open&head=${head}`);
    return pulls.map((pull) => `  ${pull.title} ${pull.html_url}`).join("\n") || "  没有";
  }),
  part("最近的 Release 运行", async () => {
    const { workflow_runs: runs } = await github("actions/workflows/release.yml/runs?per_page=3");
    return runs
      .map((run) => `  ${run.head_sha.slice(0, 7)} ${run.conclusion ?? run.status} ${run.html_url}`)
      .join("\n");
  }),
  part("线上的更新清单", async () => {
    const url = `https://github.com/${REPOSITORY}/releases/latest/download/latest.json`;
    const response = await fetch(url, { signal: timeout() });
    if (!response.ok) throw new Error(`latest.json 返回 ${response.status}`);
    const manifest = await response.json();
    const files = await Promise.all(
      Object.entries(manifest.platforms).map(async ([platform, { url, size }]) => {
        const file = await fetch(url, { method: "HEAD", signal: timeout() });
        const length = Number(file.headers.get("content-length"));
        const right = file.ok && length === size && url.includes(`/v${manifest.version}/`);
        return `  ${platform} ${right ? "正常" : `不对：${file.status}，${length} 字节，应为 ${size}`}`;
      }),
    );
    const same = manifest.version === version ? "和 main 一致" : `main 是 ${version}`;
    return [`  ${manifest.version}，${same}`, ...files].join("\n");
  }),
]);
console.log(parts.join("\n\n"));

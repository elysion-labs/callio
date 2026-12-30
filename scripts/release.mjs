// Keeps every place that names Callio's version in step with package.json, which
// Changesets raises. See docs/releasing.md.
//
//   node scripts/release.mjs sync      after `changeset version`
//   node scripts/release.mjs check     fails when a place differs
//   node scripts/release.mjs notes     prints what the current version changed
//   node scripts/release.mjs page      prints the text of its page on GitHub, or
//                                      that of the version given after it
//   node scripts/release.mjs pull      prints the text of the release pull request
//   node scripts/release.mjs pending   tells GitHub Actions whether to release

import { execFileSync } from "node:child_process";
import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const path = (name) => fileURLToPath(new URL(`../${name}`, import.meta.url));
const read = (name) => readFileSync(path(name), "utf8").replaceAll("\r\n", "\n");
const write = (name, text) => writeFileSync(path(name), text);

const version = JSON.parse(read("package.json")).version;

const REPOSITORY = "https://github.com/elysion-labs/callio";
const NSH = "apps/callio/nsh.json";
const CHANGELOG = "CHANGELOG.md";
/** The first `version` of each manifest is the one of its package. */
const MANIFESTS = ["Cargo.toml", "apps/callio/Cargo.toml"];
const LOCKS = ["Cargo.lock", "apps/callio/Cargo.lock"];
/** Our own packages. Those from elsewhere have a `source` after the version. */
const LOCKED = /^(name = "(?:callio-[a-z-]+|nsh-app-callio)"\nversion = ")([^"]+)(")(?!\nsource)/gm;
const MANIFEST = /^(version = ")([^"]+)(")/m;
const NSH_VERSION = /^(  "version": ")([^"]+)(")/m;
const NSH_BUILD = /^(  "build": )(\d+)/m;

/** What Changesets writes, and what a changeset without headings is under. */
const HEADINGS = {
  "### Major Changes": "### 重要变化",
  "### Minor Changes": "### 新功能",
  "### Patch Changes": "### 修复和改进",
};

/** The order on the page. Other headings stand between these and the last. */
const ORDER = ["重要变化", "新功能", "改进", "修复", "修复和改进"];
const LAST = "升级须知";
/** changelog.mjs puts it over the text that a changeset has before its headings. */
const INTRO = "概述";

/** What each place says now. */
function found() {
  const places = [[NSH, read(NSH).match(NSH_VERSION)?.[2]]];
  for (const name of MANIFESTS) places.push([name, read(name).match(MANIFEST)?.[2]]);
  for (const name of LOCKS) {
    const locked = [...read(name).matchAll(LOCKED)];
    if (locked.length === 0) places.push([name, undefined]);
    for (const [, , at] of locked) places.push([name, at]);
  }
  return places;
}

function sync() {
  for (const name of MANIFESTS) write(name, read(name).replace(MANIFEST, `$1${version}$3`));
  for (const name of LOCKS) write(name, read(name).replace(LOCKED, `$1${version}$3`));
  // Android installs an update only over a lower build number.
  const app = read(NSH)
    .replace(NSH_VERSION, `$1${version}$3`)
    .replace(NSH_BUILD, (_, key, build) => `${key}${Number(build) + 1}`);
  write(NSH, app);
  const changes = read(CHANGELOG);
  // Only what Changesets has just written.
  const now = entries(changes).find((entry) => entry.version === version);
  if (now) write(CHANGELOG, changes.replace(now.text, () => grouped(now.text)));
  check();
}

function check() {
  // Before the first release only package.json is behind.
  if (version === "0.0.0") return;
  const wrong = found().filter(([, at]) => at !== version);
  for (const [name, at] of wrong) console.error(`${name} says ${at}, package.json ${version}`);
  if (wrong.length > 0) process.exit(1);
}

/** The versions of the changelog, the newest first. */
function entries(changelog) {
  const parts = changelog.split(/^## /m).slice(1);
  return parts.map((part) => {
    const end = part.indexOf("\n");
    return { version: part.slice(0, end).trim(), text: part.slice(end).trim() };
  });
}

/** Puts what several changesets have under the same heading together. */
function grouped(text) {
  const groups = new Map();
  for (const part of text.split(/^### /m).slice(1)) {
    const end = part.indexOf("\n");
    const heading = part.slice(0, end).trim();
    const name = HEADINGS[`### ${heading}`]?.slice(4) ?? heading;
    const body = part.slice(end).trim();
    if (body) groups.set(name, [...(groups.get(name) ?? []), body]);
  }
  const place = (name) => {
    if (name === LAST) return ORDER.length + 1;
    return ORDER.includes(name) ? ORDER.indexOf(name) : ORDER.length;
  };
  const intro = groups.get(INTRO) ?? [];
  groups.delete(INTRO);
  const sorted = [...groups].sort(([a], [b]) => place(a) - place(b));
  return [...intro, ...sorted.map(([name, bodies]) => `### ${name}\n\n${bodies.join("\n")}`)].join(
    "\n\n",
  );
}

function notes(of = version) {
  const entry = entries(read(CHANGELOG)).find((entry) => entry.version === of);
  if (!entry) throw new Error(`${CHANGELOG} has nothing about ${of}`);
  return entry.text;
}

const assets = (ref) =>
  `https://raw.githubusercontent.com/elysion-labs/callio/${ref}/docs/assets`;

/**
 * The notes for GitHub. With pictures, they tell it and the text waits behind them. A picture
 * has the name of the heading that it is about.
 */
function illustrated(ref, of = version) {
  const text = notes(of);
  const pictures = [...text.matchAll(/^### (.+)$/gm)]
    .map(([, name]) => name)
    .filter((name) => existsSync(path(`docs/assets/releases/${of}/${name}.webp`)))
    .map((name) => {
      const file = `${assets(ref)}/releases/${of}/${encodeURIComponent(name)}.webp`;
      return `<img width="100%" src="${file}" alt="${name}" />`;
    });
  if (pictures.length === 0) return text;
  const start = text.search(/^### /m);
  return `${text.slice(0, start)}${pictures.join("\n\n")}

<details>
<summary><b>全部更新内容</b></summary>

${text.slice(start)}

</details>`;
}

async function github(path) {
  const headers = { "User-Agent": "release-script" };
  if (process.env.GH_TOKEN) headers.Authorization = `Bearer ${process.env.GH_TOKEN}`;
  const response = await fetch(`https://api.github.com/repos/elysion-labs/callio/${path}`, {
    headers,
  });
  if (!response.ok) throw new Error(`GitHub answered ${response.status} to ${path}`);
  return response.json();
}

/** The accounts whose commits came after `before`, or all up to `ref` without it. */
async function contributors(before, ref) {
  const logins = new Set();
  for (let page = 1; ; page++) {
    const query = `per_page=100&page=${page}`;
    const commits = before
      ? (await github(`compare/${before}...${ref}?${query}`)).commits
      : await github(`commits?sha=${ref}&${query}`);
    for (const { author } of commits) if (author?.type === "User") logins.add(author.login);
    if (commits.length < 100) return [...logins];
  }
}

/** Who made a version, and the link to all of its commits. `ref` is its last one. */
async function credits(of, ref, link = ref) {
  const all = entries(read(CHANGELOG));
  const older = all[all.findIndex((entry) => entry.version === of) + 1];
  const before = older && `v${older.version}`;
  let people = [];
  try {
    people = await contributors(before, ref);
  } catch (error) {
    // No reason to stop a release after its long builds.
    console.error(`The text names no contributors: ${error.message}`);
  }
  // GitHub shows the faces of those who are mentioned under the page of a release.
  const thanks =
    people.length > 0
      ? `### 贡献者\n\n感谢 ${people.map((login) => `@${login}`).join("、")} 参与这个版本。\n\n`
      : "";
  const full = before
    ? `[${before}...v${of}](${REPOSITORY}/compare/${before}...${link})`
    : `[v${of} 的全部提交](${REPOSITORY}/commits/${link})`;
  return `${thanks}**完整变更**：${full}`;
}

const tagged = (tag) =>
  execFileSync("git", ["ls-remote", "--tags", "origin", `refs/tags/${tag}`]).toString().trim() !== "";

/** The commit that is being released has no tag yet. */
const head = () => process.env.GITHUB_SHA ?? "main";

/** The text of the release pull request. */
async function pull() {
  return `${illustrated("main")}

${await credits(version, head())}

---

合并此 PR 会自动发布 v${version}。`;
}

async function page(of = version) {
  const tag = `v${of}`;
  const file = (name) => `${REPOSITORY}/releases/download/${tag}/Callio-${of}-${name}`;
  const button = (name, target) =>
    `<a href="${file(target)}"><img width="260" src="${assets(tag)}/download-${name}.webp" alt="下载 ${name} 版" /></a>`;
  return `<p align="center"><img width="200" src="${assets(tag)}/mascot.webp" alt="Callio 的角色" /></p>

<p align="center">
  ${button("windows", "windows-setup.exe")}
  &nbsp;
  ${button("android", "android-aarch64.apk")}
</p>

${illustrated(tag, of)}

### 下载

| 平台 | 文件 | 要求 |
|---|---|---|
| Windows | [安装版](${file("windows-setup.exe")}) · [免安装版](${file("windows-x86_64.zip")}) | Windows 10 或更新，64 位 |
| Android | [APK](${file("android-aarch64.apk")}) | Android 8 或更新 |
| 服务器 | [搭建说明](${REPOSITORY}/blob/${tag}/deploy/README.md) | Docker |

Windows 提示“已保护你的电脑”时，点“更多信息”，再点“仍要运行”：安装包没有购买代码签名证书。

${await credits(of, tagged(tag) ? tag : head(), tag)}`;
}

/** A version without its tag still has to be released, also after a failed attempt. */
function pending() {
  const tag = `v${version}`;
  const release = version !== "0.0.0" && !tagged(tag);
  const outputs = `version=${version}\ntag=${tag}\nrelease=${release}\n`;
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, outputs);
  process.stdout.write(outputs);
}

const print = (text) => async () => console.log(await text(process.argv[3]));
const commands = {
  sync,
  check,
  pending,
  notes: print(notes),
  page: print(page),
  pull: print(() => pull()),
};
const command = commands[process.argv[2]];
if (!command) throw new Error(`one of: ${Object.keys(commands).join(", ")}`);
await command();

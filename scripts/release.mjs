// Keeps every place that names Callio's version in step with package.json, which
// Changesets raises. See docs/releasing.md.
//
//   node scripts/release.mjs sync      after `changeset version`
//   node scripts/release.mjs check     fails when a place differs
//   node scripts/release.mjs notes     prints what the current version changed
//   node scripts/release.mjs page      prints the text of its page on GitHub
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

const HEADINGS = {
  "### Major Changes": "### 重要变化",
  "### Minor Changes": "### 新功能",
  "### Patch Changes": "### 修复和改进",
};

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
  let changes = read(CHANGELOG);
  for (const [english, ours] of Object.entries(HEADINGS)) {
    // Not over a changeset that brings its own headings.
    changes = changes.replaceAll(new RegExp(`^${english}\\n\\n(?!- )`, "gm"), "");
    changes = changes.replaceAll(english, ours);
  }
  write(CHANGELOG, changes);
  check();
}

function check() {
  // Before the first release only package.json is behind.
  if (version === "0.0.0") return;
  const wrong = found().filter(([, at]) => at !== version);
  for (const [name, at] of wrong) console.error(`${name} says ${at}, package.json ${version}`);
  if (wrong.length > 0) process.exit(1);
}

function notes() {
  const parts = read(CHANGELOG).split(/^## /m);
  const part = parts.find((part) => part.split("\n", 1)[0].trim() === version);
  if (!part) throw new Error(`${CHANGELOG} has nothing about ${version}`);
  return part.slice(part.indexOf("\n")).trim();
}

const assets = (ref) =>
  `https://raw.githubusercontent.com/elysion-labs/callio/${ref}/docs/assets`;

/**
 * The notes for GitHub. With pictures, they tell it and the text waits behind them. A picture
 * has the name of the heading that it is about.
 */
function illustrated(ref) {
  const text = notes();
  const pictures = [...text.matchAll(/^### (.+)$/gm)]
    .map(([, name]) => name)
    .filter((name) => existsSync(path(`docs/assets/releases/${version}/${name}.webp`)))
    .map((name) => {
      const file = `${assets(ref)}/releases/${version}/${encodeURIComponent(name)}.webp`;
      return `<img width="100%" src="${file}" alt="${name}" />`;
    });
  if (pictures.length === 0) return text;
  return `${pictures.join("\n\n")}

<details>
<summary><b>全部更新内容</b></summary>

${text}

</details>`;
}

function page() {
  const tag = `v${version}`;
  const file = (name) => `${REPOSITORY}/releases/download/${tag}/Callio-${version}-${name}`;
  const button = (name, target) =>
    `<a href="${file(target)}"><img width="260" src="${assets(tag)}/download-${name}.webp" alt="下载 ${name} 版" /></a>`;
  return `<picture>
  <source srcset="${assets(tag)}/banner-dark.webp" media="(prefers-color-scheme: dark)" />
  <img width="100%" src="${assets(tag)}/banner-light.webp" alt="Callio：和朋友开口就聊" />
</picture>

<p align="center">
  ${button("windows", "windows-setup.exe")}
  &nbsp;
  ${button("android", "android-aarch64.apk")}
</p>

<p align="center">
  <a href="${file("windows-x86_64.zip")}">Windows 免安装版</a>
  ·
  <a href="${REPOSITORY}/blob/${tag}/deploy/README.md">搭建服务器</a>
</p>

${illustrated(tag)}

<sub>Windows 提示“已保护你的电脑”时，点“更多信息”，再点“仍要运行”：安装包没有购买代码签名证书。</sub>`;
}

function pull() {
  return `合并后会自动测试、打包、签名并发布 **v${version}**，已安装的应用会收到更新提示。不合并就不会发布。

这里不会自动更新。main 有新的更新说明时，请在合并前重新运行 Actions › Release。要改内容，请改 main 上的 \`.changeset/*.md\`。

${illustrated("main")}`;
}

/** A version without its tag still has to be released, also after a failed attempt. */
function pending() {
  const tag = `v${version}`;
  const tags = execFileSync("git", ["ls-remote", "--tags", "origin", `refs/tags/${tag}`]);
  const release = version !== "0.0.0" && tags.toString().trim() === "";
  const outputs = `version=${version}\ntag=${tag}\nrelease=${release}\n`;
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, outputs);
  process.stdout.write(outputs);
}

const print = (text) => () => console.log(text());
const commands = {
  sync,
  check,
  pending,
  notes: print(notes),
  page: print(page),
  pull: print(pull),
};
const command = commands[process.argv[2]];
if (!command) throw new Error(`one of: ${Object.keys(commands).join(", ")}`);
command();

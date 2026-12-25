// Keeps every place that names Callio's version in step with package.json, which
// Changesets raises. See docs/releasing.md.
//
//   node scripts/release.mjs sync      after `changeset version`
//   node scripts/release.mjs check     fails when a place differs
//   node scripts/release.mjs notes     prints what the current version changed
//   node scripts/release.mjs pending   tells GitHub Actions whether to release

import { execFileSync } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const path = (name) => fileURLToPath(new URL(`../${name}`, import.meta.url));
const read = (name) => readFileSync(path(name), "utf8").replaceAll("\r\n", "\n");
const write = (name, text) => writeFileSync(path(name), text);

const version = JSON.parse(read("package.json")).version;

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

/** A version without its tag still has to be released, also after a failed attempt. */
function pending() {
  const tag = `v${version}`;
  const tags = execFileSync("git", ["ls-remote", "--tags", "origin", `refs/tags/${tag}`]);
  const release = version !== "0.0.0" && tags.toString().trim() === "";
  const outputs = `version=${version}\ntag=${tag}\nrelease=${release}\n`;
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, outputs);
  process.stdout.write(outputs);
}

const commands = { sync, check, pending, notes: () => console.log(notes()) };
const command = commands[process.argv[2]];
if (!command) throw new Error(`one of: ${Object.keys(commands).join(", ")}`);
command();

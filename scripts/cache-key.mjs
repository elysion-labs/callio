// Prints a hash of what the app's dependencies compile from, for the cache in package.yml.
// Raising Callio's own version leaves it as it is. Switching on a feature of a dependency
// changes it, although the lock file stays the same.

import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const path = (name) => fileURLToPath(new URL(`../${name}`, import.meta.url));
const read = (name) => readFileSync(path(name), "utf8").replaceAll("\r\n", "\n");

const members = ["crates", "third_party"].flatMap((parent) =>
  readdirSync(path(parent))
    .sort()
    .map((name) => `${parent}/${name}/Cargo.toml`)
    .filter((name) => existsSync(path(name))),
);
const manifests = ["Cargo.toml", "apps/callio/Cargo.toml", ...members].map((name) => {
  const lines = read(name)
    .replace(/^version = ".*"$/m, "")
    .split("\n")
    .filter((line) => line.trim() !== "" && !line.trimStart().startsWith("#"));
  return [name, ...lines].join("\n");
});
// Our own packages have no source.
const locked = read("apps/callio/Cargo.lock")
  .split("[[package]]\n")
  .slice(1)
  .filter((entry) => /^source = /m.test(entry))
  .map((entry) => entry.trim());
if (locked.length === 0) throw new Error("apps/callio/Cargo.lock names no dependencies");

const text = [...manifests, ...locked].join("\n\n");
console.log(createHash("sha256").update(text).digest("hex").slice(0, 16));

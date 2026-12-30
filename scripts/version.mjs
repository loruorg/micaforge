#!/usr/bin/env node
// Every place that states the Micaforge version, and a check that they agree.
//
//   node scripts/version.mjs              check that all agree with package.json
//   node scripts/version.mjs 1.2.0        check that all are 1.2.0 (the release job)
//   node scripts/version.mjs --set 1.2.0  write 1.2.0 everywhere
//
// The release workflow refuses a tag that disagrees with any of these, and CI
// runs the check on every change so a drift is found before the tag is.

import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// Each pattern captures the version in group 1. A file listed here must match
// at least once, so a moved constant fails the check instead of escaping it.
const manifest = /^ {2}"version": "([^"]+)"/m;
const places = [
  ["package.json", manifest],
  ["apps/web/package.json", manifest],
  ...readdirSync(join(root, "packages"))
    .filter((dir) => existsSync(join(root, "packages", dir, "package.json")))
    .map((dir) => [`packages/${dir}/package.json`, manifest]),
  ["apps/backend/Cargo.toml", /^\[workspace\.package\]\nversion = "([^"]+)"/m],
  ["apps/backend/Cargo.lock", /^name = "micaforge-[^"]+"\nversion = "([^"]+)"/gm],
  // Fallbacks and constants that cannot read package.json at run time.
  ["packages/sdk/src/core.ts", /__MF_VERSION__ : "([^"]+)";/],
  ["packages/sdk-server/src/index.ts", /^export const VERSION = "([^"]+)";/m],
  ["packages/sdk-server/bin/micaforge-shipper.mjs", /^const VERSION = "([^"]+)";/m],
  ["packages/mcp/src/bridge.mjs", /^export const VERSION = "([^"]+)";/m],
  ["packages/cli/src/cli.mjs", /^export const VERSION = "([^"]+)";/m],
  ["packages/scan/src/cli.ts", /^export const VERSION = "([^"]+)";/m],
  ["packages/sdk-swift/Sources/Micaforge/Engine.swift", /static let version = "([^"]+)"/],
];

const semver = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;
const args = process.argv.slice(2);
const set = args[0] === "--set";
const wanted = set ? args[1] : (args[0] ?? JSON.parse(readFileSync(join(root, "package.json"), "utf8")).version);

if (!wanted || !semver.test(wanted)) {
  console.error(`version.mjs: "${wanted ?? ""}" is not a version like 1.2.0 or 1.2.0-rc.1`);
  process.exit(2);
}

let bad = 0;
for (const [file, pattern] of places) {
  const path = join(root, file);
  const text = readFileSync(path, "utf8");
  const global = new RegExp(pattern.source, pattern.flags.includes("g") ? pattern.flags : `${pattern.flags}g`);
  const found = [...text.matchAll(global)].map((m) => m[1]);
  if (found.length === 0) {
    console.error(`::error file=${file}::no version found; update scripts/version.mjs`);
    bad++;
    continue;
  }
  if (set) {
    writeFileSync(path, text.replace(global, (match, v) => match.replace(`"${v}"`, `"${wanted}"`)));
    continue;
  }
  for (const v of found.filter((v) => v !== wanted)) {
    console.error(`::error file=${file}::version is ${v}, expected ${wanted}`);
    bad++;
  }
}

if (bad) process.exit(1);
console.log(set ? `set ${wanted} in ${places.length} files` : `${places.length} files agree on ${wanted}`);

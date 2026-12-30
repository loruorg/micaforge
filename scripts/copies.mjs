#!/usr/bin/env node
// Text that has to be in two places, written from its one source.
//
//   node scripts/copies.mjs           write the copies
//   node scripts/copies.mjs --check   fail when a copy differs (CI)
//
// The key facts of the site are repeated in README.md, because people and agents read
// the README on GitHub. The guide for coding agents is a page of the manual, and the CLI
// prints it (`micaforge instructions`), so an agent reads the guide of the version it runs.
//
// Needs Node 22.18 or later: it imports TypeScript.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { KEY_FACTS } from "../apps/web/src/lib/key-facts.ts";
import { copyPath } from "../apps/web/src/lib/public-pages.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const read = (file) => readFileSync(join(root, file), "utf8");

/** Text cut into lines of at most 90 characters. */
function wrap(text) {
  const lines = [""];
  for (const word of text.split(" ")) {
    const line = lines.at(-1);
    if (line && line.length + 1 + word.length > 90) lines.push(`  ${word}`);
    else lines[lines.length - 1] = line ? `${line} ${word}` : word;
  }
  return lines.join("\n");
}

function readme() {
  const text = read("README.md");
  const heading = "## Key facts\n";
  const start = text.indexOf(heading);
  if (start < 0) throw new Error('README.md has no "## Key facts" section.');
  const end = text.indexOf("\n## ", start + heading.length);
  const facts = KEY_FACTS.map(({ label, text: fact }) => wrap(`- ${label}: ${fact}`)).join("\n");
  return `${text.slice(0, start)}${heading}\n${facts}\n${text.slice(end)}`;
}

function guide() {
  const page = read("apps/web/src/content/docs/getting-started/coding-agents.mdx");
  const [, title, body] = /^---\n[^]*?title: "([^"]+)"[^]*?\n---\n([^]*)$/.exec(page);
  // The manual links to its own pages. In a terminal a link needs the whole address.
  const links = body.replace(/\]\((\/[^)#]*)(#[^)]*)?\)/g, (_, path, hash = "") => `](https://micaforge.com${copyPath(path)}${hash})`);
  return `# Micaforge: ${title.toLowerCase()}\n${links}`;
}

const copies = { "README.md": readme(), "packages/cli/src/instructions.md": guide() };
const check = process.argv.includes("--check");
for (const [file, text] of Object.entries(copies)) {
  let now;
  try {
    now = read(file);
  } catch {
    now = undefined;
  }
  if (now === text) continue;
  if (check) {
    console.error(`::error file=${file}::it differs from its source. Run: node scripts/copies.mjs`);
    process.exitCode = 1;
  } else {
    writeFileSync(join(root, file), text);
    console.log(`wrote ${file}`);
  }
}

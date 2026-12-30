// @ts-check
/**
 * Reads the built site the way a crawler does and fails on what costs search traffic:
 * a dead or redirected internal link, a page nothing links to, a missing or repeated
 * title or description, no canonical, no single h1, an image without alt text.
 *
 *   node scripts/check-seo.mjs        after `astro build`
 */
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { isPublicPage } from "../src/lib/public-pages.ts";

const DIST = "dist";
const TITLE_MAX = 60;
const DESCRIPTION = { min: 70, max: 160 };

/** @param {string} dir @returns {string[]} */
const walk = (dir) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? walk(join(dir, e.name)) : e.name === "index.html" ? [join(dir, e.name)] : [],
  );

/** @param {string} s */
const text = (s) =>
  s.replace(/<[^>]+>/g, " ").replace(/&amp;/g, "&").replace(/&#39;/g, "'").replace(/&quot;/g, '"').replace(/&nbsp;/g, " ").replace(/\s+/g, " ").trim();

/** Every redirect source in `_redirects`, without the wildcard ones. */
const redirects = new Set(
  readFileSync(`${DIST}/_redirects`, "utf8")
    .split("\n")
    .map((l) => l.trim().split(/\s+/)[0] ?? "")
    .filter((p) => p.startsWith("/") && !p.includes("*")),
);

/** @type {string[]} */
const problems = [];
/** @type {Map<string, string>} */
const titles = new Map();
/** @type {Map<string, string>} */
const descriptions = new Map();
/** @type {Set<string>} */
const linked = new Set(["/"]);

const pages = walk(DIST).map((file) => ({ file, path: `/${file.slice(DIST.length + 1, -"index.html".length)}` }));

for (const { file, path } of pages) {
  if (!isPublicPage(path)) continue;
  const html = readFileSync(file, "utf8");
  const bad = (/** @type {string} */ what) => problems.push(`${path}: ${what}`);

  const title = text(html.match(/<title>(.*?)<\/title>/s)?.[1] ?? "");
  const description = text(html.match(/<meta name="description" content="([^"]*)"/)?.[1] ?? "");
  if (!title) bad("no <title>");
  if (title.length > TITLE_MAX) bad(`the <title> has ${title.length} characters, more than ${TITLE_MAX}: "${title}"`);
  if (description.length < DESCRIPTION.min || description.length > DESCRIPTION.max)
    bad(`the description has ${description.length} characters, not ${DESCRIPTION.min} to ${DESCRIPTION.max}`);
  for (const [seen, value, name] of /** @type {const} */ ([
    [titles, title, "title"],
    [descriptions, description, "description"],
  ])) {
    const other = seen.get(value);
    if (other) bad(`the same ${name} as ${other}`);
    seen.set(value, path);
  }

  const canonical = html.match(/<link rel="canonical" href="([^"]*)"/)?.[1];
  if (!canonical || new URL(canonical).pathname !== path) bad(`the canonical is ${canonical ?? "missing"}`);
  const h1 = html.match(/<h1[\s>]/g)?.length ?? 0;
  if (h1 !== 1) bad(`${h1} h1 elements, not 1`);
  if (/<meta name="robots" content="[^"]*noindex/.test(html)) bad("noindex on a public page");
  for (const [img] of html.matchAll(/<img\b[^>]*>/g)) if (!/\salt=/.test(img)) bad(`an image without alt text: ${img.slice(0, 80)}`);
  for (const [, json = ""] of html.matchAll(/<script type="application\/ld\+json">(.*?)<\/script>/gs)) JSON.parse(json);

  // A line break before a link disappears in the build, and the two words run together.
  const main = (html.match(/<main\b.*?<\/main>/s)?.[0] ?? "").replace(/<(script|style|pre)\b.*?<\/\1>/gs, "");
  for (const [joined] of main.matchAll(/[A-Za-z]{2,}<a\s[^>]*>[^<]{0,30}|<\/a>[A-Za-z][^<]{0,20}/g)) bad(`no space next to a link: "${text(joined)}"`);

  for (const [, href = ""] of html.matchAll(/<a\b[^>]*\shref="([^"]+)"/g)) {
    const url = new URL(href.replace(/&amp;/g, "&"), `https://micaforge.com${path}`);
    if (url.host !== "micaforge.com") continue;
    const to = url.pathname;
    if (to !== path) linked.add(to);
    if (!isPublicPage(to)) continue;
    const target = join(DIST, to);
    if (redirects.has(to)) bad(`links to ${to}, which redirects`);
    else if (to.endsWith("/")) {
      if (!existsSync(join(target, "index.html"))) bad(`links to ${to}, which does not exist`);
    } else if (!existsSync(target)) bad(`links to ${to}, which does not exist`);
    else if (statSync(target).isDirectory()) bad(`links to ${to} without the slash at the end, which redirects`);
  }
}
for (const { path } of pages) if (isPublicPage(path) && !linked.has(path)) problems.push(`${path}: no page links to it`);

if (problems.length > 0) {
  console.error(`${problems.length} problems:\n${problems.join("\n")}`);
  process.exit(1);
}
console.log(`${titles.size} pages: titles, descriptions, canonicals, headings and links are good.`);

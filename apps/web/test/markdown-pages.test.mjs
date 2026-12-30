import assert from "node:assert/strict";
import test from "node:test";
import { LIMIT, markdownOf } from "../markdown-pages.mjs";
import { copyPath, isPublicPage, pagePath } from "../src/lib/public-pages.ts";

const context = { site: "https://micaforge.com", page: "/pricing/", copies: new Set(["/", "/pricing/", "/docs/api/stats-api/"]) };
/** @param {string} main @param {string} [head] */
const copy = (main, head = "") => markdownOf(`<html><head>${head}</head><body><nav>Menu</nav><main id="main"><h1>Pricing</h1>${main}</main></body></html>`, context).copy;

test("a copy starts with the title and the address of the page", () => {
  assert.equal(copy("<p>Free   for\n small sites.</p>"), "# Pricing\n\nhttps://micaforge.com/pricing/\n\nFree for small sites.\n");
});

test("controls, scripts, drawings and demo figures are not in it", () => {
  const html = `<button>Copy</button><script>x()</script><svg><path/></svg><div data-nosnippet>1,234 visitors</div><ol data-no-copy><li>Card</li></ol><p aria-hidden="true">1</p><p>Kept</p>`;
  assert.match(copy(html), /pricing\/\n\nKept\n$/);
});

test("links are absolute and go to the copy when the page has one", () => {
  const text = copy(
    `<p><a href="/docs/api/stats-api#filters">Stats</a> <a href="/app/">App</a> <a href="https://example.com/a">Other</a> <a href="#faq">Below</a></p>`,
  );
  assert.match(text, /\[Stats\]\(https:\/\/micaforge\.com\/docs\/api\/stats-api\.md#filters\)/);
  assert.match(text, /\[App\]\(https:\/\/micaforge\.com\/app\/\)/);
  assert.match(text, /\[Other\]\(https:\/\/example\.com\/a\) Below/);
});

test("code keeps its lines, its characters and its language", () => {
  const html = `<figure><div><span>html</span><button>Copy</button></div><pre data-language="html"><code class="language-html">&lt;script\n  defer&gt;&lt;/script&gt;\n</code></pre></figure>`;
  assert.match(copy(html), /pricing\/\n\n```html\n<script\n {2}defer><\/script>\n```\n$/);
});

test("tables, questions, terms and cards become Markdown", () => {
  assert.match(copy("<table><thead><tr><th>Plan</th><th>Price</th></tr></thead><tbody><tr><th>Free</th><td>$0 | month</td></tr></tbody></table>"), /\| Plan \| Price \|\n\| --- \| --- \|\n\| Free \| \$0 \\\| month \|/);
  assert.match(copy("<details><summary>Is it free?</summary><p>Yes.</p></details>"), /### Is it free\?\n\nYes\./);
  assert.match(copy("<dl><div><dt>Price</dt><dd>From $19</dd></div></dl>"), /- Price: From \$19/);
  assert.match(copy(`<ul><li><a href="/">Home<span>The start</span></a></li></ul>`), /- \[Home\]\(https:\/\/micaforge\.com\/index\.md\): The start/);
});

test("a name and what describes it stay apart", () => {
  assert.match(copy(`<ul><li><a href="/"><div><h2>Home</h2><p>The start</p></div></a></li></ul>`), /- \[Home\]\(https:\/\/micaforge\.com\/index\.md\): The start/);
  assert.match(copy("<ul><li><span><svg></svg></span><span>Realtime</span><span>Who is on now</span></li></ul>"), /- Realtime: Who is on now/);
  assert.match(copy("<ol><li><span aria-hidden='true'>1</span><div><h3>Add</h3><p>Sign in.</p></div></li></ol>"), /1\. \*\*Add\*\*\n {3}Sign in\./);
});

test("a page without a title or above the limit fails the build", () => {
  assert.throws(() => markdownOf("<main><p>Text</p></main>", context), /no <h1>/);
  assert.throws(() => markdownOf("<body></body>", context), /no <main>/);
  assert.throws(() => copy(`<p>${"word ".repeat(LIMIT / 4)}</p>`), /above 50000/);
});

test("each public page and its copy name each other", () => {
  for (const page of ["/", "/pricing/", "/docs/api/stats-api/"]) assert.equal(pagePath(copyPath(page)), page);
  assert.ok(isPublicPage("/docs/dashboard/sharing/"));
  for (const page of ["/app/", "/share/abc", "/status/acme", "/404"]) assert.ok(!isPublicPage(page), page);
});

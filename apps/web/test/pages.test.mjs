import assert from "node:assert/strict";
import test from "node:test";
import { SLOT, answer, wantsMarkdown } from "../worker/pages.ts";
import { namedPage, similarPages } from "../worker/similar.ts";

const PAGES = [
  ["/", "Web analytics that shows your AI traffic", "Open-source analytics"],
  ["/pricing/", "Pricing", "Free for 10,000 events a month"],
  ["/docs/api/stats-api/", "Stats API", "Every report over HTTP"],
  ["/docs/api/events-api/", "Events API", "Send events from a server"],
  ["/docs/api/rate-limits/", "Rate limits", "How many requests a key may make"],
  ["/docs/agents/the-citation-gap/", "The Citation Gap", "Crawls against readers"],
  ["/docs/migrating/from-umami/", "From Umami", "Bring the history over"],
  ["/vs/umami/", "Micaforge vs Umami", "Which one to choose"],
  ["/alternatives/umami/", "Umami alternatives", "Tools to consider"],
].map(([path, title, description]) => ({ path, title, description }));

/** The static files of a small build. */
const assets = {
  /** @param {Request} request */
  async fetch(request) {
    const { pathname } = new URL(request.url);
    if (pathname === "/pages.json") return Response.json(PAGES);
    if (pathname === "/pricing/") return new Response("<h1>Pricing</h1>", { headers: { "content-type": "text/html" } });
    if (pathname === "/pricing.md") return new Response("# Pricing", { headers: { "content-type": "text/markdown" } });
    if (pathname === "/llms.txt") return new Response("# Micaforge", { headers: { "content-type": "text/plain" } });
    if (pathname === "/404/") return new Response(`<main>${SLOT}</main>`, { headers: { "content-type": "text/html", etag: '"x"' } });
    if (pathname === "/pricing") return new Response(null, { status: 307, headers: { location: "/pricing/" } });
    return new Response(null, { status: 404 });
  },
};
/** @param {string} path @param {string} [accept] */
const get = (path, accept = "text/html,*/*;q=0.8") => answer(new Request(`https://micaforge.com${path}`, { headers: { accept } }), assets);

test("only a client that puts Markdown first gets it", () => {
  assert.ok(wantsMarkdown("text/markdown"));
  assert.ok(wantsMarkdown("text/markdown, text/html;q=0.9, */*;q=0.1"));
  assert.ok(!wantsMarkdown("text/html,application/xhtml+xml,*/*;q=0.8"));
  assert.ok(!wantsMarkdown("text/html, text/markdown;q=0.5"));
  assert.ok(!wantsMarkdown("*/*"));
  assert.ok(!wantsMarkdown(null));
});

test("a page and its copy name each other in the Link header", async () => {
  const page = await get("/pricing/");
  assert.equal(page.headers.get("link"), '<https://micaforge.com/pricing.md>; rel="alternate"; type="text/markdown"');
  assert.equal(page.headers.get("vary"), "accept");
  const copy = await get("/pricing.md");
  assert.equal(copy.headers.get("link"), '<https://micaforge.com/pricing/>; rel="canonical"');
  assert.equal(copy.headers.get("content-type"), "text/markdown; charset=utf-8");
  const asked = await get("/pricing/", "text/markdown");
  assert.equal(await asked.text(), "# Pricing");
  assert.equal(asked.headers.get("content-type"), "text/markdown; charset=utf-8");
  assert.equal((await get("/llms.txt")).headers.get("content-type"), "text/plain; charset=utf-8");
  assert.equal(asked.headers.get("link"), '<https://micaforge.com/pricing/>; rel="canonical"');
});

test("the address without the slash moves for good", async () => {
  const response = await get("/pricing");
  assert.equal(response.status, 308);
  assert.equal(response.headers.get("location"), "/pricing/");
});

test("an address that names one page goes there", async () => {
  for (const [wrong, right] of [
    ["/docs/rate-limit", "/docs/api/rate-limits/"],
    ["/citation-gap.html", "/docs/agents/the-citation-gap/"],
    ["/umami-vs-micaforge?ref=a", "/vs/umami/?ref=a"],
    ["/umami-alternative", "/alternatives/umami/"],
    ["/docs/import-from-umami", "/docs/migrating/from-umami/"],
    ["/docs/stats-api.md", "/docs/api/stats-api.md"],
    ["/pricing/.md", "/pricing.md"],
    ["/.md", "/index.md"],
  ]) {
    const response = await get(wrong);
    assert.equal(response.status, 301, wrong);
    assert.equal(response.headers.get("location"), `https://micaforge.com${right}`);
  }
});

test("another wrong address lists the closest pages, in the form that the client reads", async () => {
  const html = await get("/docs/api/umami");
  assert.equal(html.status, 404);
  assert.equal(html.headers.get("etag"), null);
  const body = await html.text();
  assert.match(body, /<h2>The closest pages<\/h2><ul><li><a href="\/vs\/umami\/">Micaforge vs Umami<\/a>/);
  assert.ok(!body.includes(SLOT));

  const markdown = await get("/docs/api/umami", "*/*");
  assert.equal(markdown.status, 404);
  assert.match(markdown.headers.get("content-type") ?? "", /^text\/markdown/);
  assert.match(await markdown.text(), /There is no page at \/docs\/api\/umami\.[^]*- \[Micaforge vs Umami\]\(https:\/\/micaforge\.com\/vs\/umami\.md\): Which one to choose[^]*llms\.txt/);
});

test("a client that looks for an API description gets the API pages", async () => {
  const response = await get("/openapi.yaml", "*/*");
  assert.equal(response.status, 404);
  assert.match(await response.text(), /\/docs\/api\/stats-api\.md/);
});

test("scanners and missing files get a plain 404", async () => {
  for (const path of ["/.env", "/.git/config", "/_astro/pricing.a1b2.js", "/api/.env.bak", "/pricing.json", "/rate-limits.php.bak"]) {
    const response = await get(path);
    assert.equal(response.status, 404, path);
    assert.equal(response.headers.get("cache-control"), "no-store");
  }
  assert.ok(!(await (await get("/.env.pricing")).text()).includes("closest"));
});

test("a page name in the address is not run as HTML", async () => {
  const body = await (await get("/%3Cscript%3Eumami%3C/script%3E/stats")).text();
  assert.ok(!body.includes("<script>"));
});

test("a misspelled word still finds its page, and two pages with the same words name none", () => {
  assert.equal(similarPages("/docs/pricng", PAGES)[0]?.path, "/pricing/");
  assert.equal(namedPage("/docs/umami", PAGES), undefined);
  assert.deepEqual(similarPages("/zzz", PAGES), []);
});

import assert from "node:assert/strict";
import test from "node:test";
import { ROBOTS_FILE_PATH, publicHost, robotsFile } from "../worker/robots-file.ts";

const assets = { fetch: async () => new Response("User-agent: *\nAllow: /") };
/** @param {string} host @param {Record<string, string>} [headers] */
const ask = (host, headers = {}) =>
  robotsFile(new Request(`https://micaforge.com${ROBOTS_FILE_PATH}?host=${encodeURIComponent(host)}`, { headers }), assets, undefined);

test("only public names are read", () => {
  assert.equal(publicHost("example.org"), "example.org");
  assert.equal(publicHost("https://www.Example.org/path?x=1".toLowerCase()), "www.example.org");
  for (const host of ["localhost", "127.0.0.1", "[::1]", "10.0.0.8", "2130706433", "printer.local", "api.internal", "a b", ""]) assert.equal(publicHost(host), null, host);
});

test("another path is not answered", async () => {
  assert.equal(await robotsFile(new Request("https://micaforge.com/tools/"), assets, undefined), null);
});

test("a wrong name, another site and too many checks get an error with the reason", async () => {
  assert.equal((await ask("localhost"))?.status, 400);
  assert.equal((await ask("example.org", { "sec-fetch-site": "cross-site" }))?.status, 403);
  const busy = await robotsFile(new Request(`https://micaforge.com${ROBOTS_FILE_PATH}?host=example.org`), assets, { limit: async () => ({ success: false }) });
  assert.equal(busy?.status, 429);
});

test("our own file comes from the build", async () => {
  const body = await (await ask("micaforge.com"))?.json();
  assert.equal(body.status, 200);
  assert.match(body.text, /User-agent/);
});

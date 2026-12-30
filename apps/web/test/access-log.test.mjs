import assert from "node:assert/strict";
import test from "node:test";
import { crawlerFinder, parseLogLine } from "../src/lib/access-log.ts";

test("a line in the combined format", () => {
  const line = '192.0.2.7 - - [30/Dec/2026:10:00:01 +0000] "GET /docs/install?x=1 HTTP/1.1" 200 5120 "-" "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; GPTBot/1.4; +https://openai.com/gptbot"';
  assert.deepEqual(parseLogLine(line), { path: "/docs/install", status: 200, agent: "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; GPTBot/1.4; +https://openai.com/gptbot" });
});

test("extra fields after the user agent and escaped quotes do not matter", () => {
  const line = '192.0.2.7 - bob [30/Dec/2026:10:00:01 +0000] "GET / HTTP/2.0" 404 0 "https://example.org/\\"a" "CCBot/2.0" 0.004 "x"';
  assert.deepEqual(parseLogLine(line), { path: "/", status: 404, agent: "CCBot/2.0" });
});

test("a line of Caddy's JSON", () => {
  const line = JSON.stringify({ status: 200, request: { uri: "/pricing/?a=b", headers: { "User-Agent": ["ClaudeBot/1.0"] } } });
  assert.deepEqual(parseLogLine(line), { path: "/pricing/", status: 200, agent: "ClaudeBot/1.0" });
});

test("another line is skipped", () => {
  for (const line of ["", "{", "{}", "server started", '192.0.2.7 - - [x] "-" 400 0']) assert.equal(parseLogLine(line), null, line);
});

test("the longest name wins", () => {
  const find = crawlerFinder([{ token: "omgili" }, { token: "omgilibot" }, { token: "GPTBot" }]);
  assert.equal(find("Mozilla/5.0 (compatible; omgilibot/0.6)")?.token, "omgilibot");
  assert.equal(find("gptbot/9")?.token, "GPTBot");
  assert.equal(find("Mozilla/5.0 (Macintosh)"), undefined);
});

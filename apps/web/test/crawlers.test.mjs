import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { TARGET, format, readCatalog } from "../scripts/crawler-catalog.mjs";

test("the crawler pages and the server name the same crawlers", () => {
  assert.equal(readFileSync(TARGET, "utf8"), format(readCatalog()), "run node scripts/crawler-catalog.mjs");
});

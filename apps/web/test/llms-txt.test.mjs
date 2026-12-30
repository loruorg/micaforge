import assert from "node:assert/strict";
import test from "node:test";
import { checkLlms, writeLlms } from "../src/lib/llms-txt.ts";

test("a draft becomes a file that passes the check", () => {
  const file = writeLlms({
    name: "Acme",
    summary: "Acme makes anvils.\nFor coyotes.",
    pages: "Start | https://acme.dev/start | First steps\n# Reference\nAPI | https://acme.dev/api",
  });
  assert.equal(file, "# Acme\n\n> Acme makes anvils. For coyotes.\n\n## Pages\n\n- [Start](https://acme.dev/start): First steps\n\n## Reference\n\n- [API](https://acme.dev/api)\n");
  assert.deepEqual(checkLlms(file), []);
});

test("each problem names the line or the fix", () => {
  assert.equal(checkLlms("<!doctype html>").length, 1);
  const problems = checkLlms("Acme\n\n- [Start](/start)\n");
  assert.equal(problems.length, 3);
  assert.match(problems[2] ?? "", /Line 3/);
});

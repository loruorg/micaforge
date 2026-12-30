import assert from "node:assert/strict";
import test from "node:test";
import { checkCrawler, parseRobots } from "../src/lib/robots-txt.ts";

const verdict = (/** @type {string} */ text, /** @type {string} */ name) => checkCrawler(parseRobots(text), name).verdict;

test("a crawler obeys the group with its name and not the group for all", () => {
  const file = "User-agent: *\nDisallow: /\n\nUser-agent: GPTBot\nDisallow: /private/\n";
  assert.equal(verdict(file, "GPTBot"), "partly");
  assert.equal(verdict(file, "ClaudeBot"), "blocked");
});

test("several names share the rules below them", () => {
  const file = "User-agent: GPTBot\nUser-agent: ClaudeBot\nDisallow: /";
  assert.equal(verdict(file, "claudebot"), "blocked");
  assert.equal(verdict(file, "CCBot"), "allowed");
});

test("two groups with one name count as one", () => {
  const file = "User-agent: CCBot\nAllow: /\n\nUser-agent: CCBot\nDisallow: /docs/";
  assert.deepEqual(checkCrawler(parseRobots(file), "CCBot").blockedPaths, ["/docs/"]);
});

test("the longest path wins, and Allow wins a tie", () => {
  assert.equal(verdict("User-agent: *\nDisallow: /\nAllow: /$", "GPTBot"), "partly");
  assert.equal(verdict("User-agent: *\nDisallow: /\nAllow: /", "GPTBot"), "partly");
  assert.equal(verdict("User-agent: *\nDisallow: /*", "GPTBot"), "blocked");
});

test("an empty Disallow, comments and other lines block nothing", () => {
  assert.equal(verdict("# all welcome\nUser-agent: * # everyone\nDisallow:\nSitemap: https://example.com/sitemap.xml", "GPTBot"), "allowed");
  assert.equal(verdict("", "GPTBot"), "allowed");
});

test("a version in the name is ignored, a longer name is another crawler", () => {
  assert.equal(verdict("User-agent: GPTBot/1.4\nDisallow: /", "GPTBot"), "blocked");
  assert.equal(verdict("User-agent: Applebot-Extended\nDisallow: /", "Applebot"), "allowed");
});

test("the answer names the line that decides", () => {
  assert.equal(checkCrawler(parseRobots("User-agent: GPTBot\n\nDisallow: /"), "GPTBot").rule?.line, 3);
});

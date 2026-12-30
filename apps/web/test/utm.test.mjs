import assert from "node:assert/strict";
import test from "node:test";
import { channelOf, tag } from "../src/lib/utm.ts";

test("parameters go before the fragment and replace old ones", () => {
  assert.equal(
    tag("example.com/pricing?plan=pro&utm_source=old#faq", { utm_source: "newsletter", utm_medium: "email" }),
    "https://example.com/pricing?plan=pro&utm_source=newsletter&utm_medium=email#faq",
  );
});

test("values are encoded, and something that is no web address gives nothing", () => {
  assert.equal(tag("https://example.com", { utm_campaign: "spring & sale" }), "https://example.com/?utm_campaign=spring+%26+sale");
  for (const bad of ["", "mailto:a@example.com", "localhost", "javascript:alert(1)"]) assert.equal(tag(bad, {}), null, bad);
});

test("the medium names the channel", () => {
  assert.equal(channelOf("Email"), "Email");
  assert.equal(channelOf("cpc"), "Paid");
  assert.equal(channelOf("banner"), null);
});

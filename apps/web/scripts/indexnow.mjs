// @ts-check
/**
 * Tell IndexNow which pages a deploy added or changed.
 *
 *   node scripts/indexnow.mjs save FILE     before the deploy: keep the live sitemap
 *   node scripts/indexnow.mjs submit FILE   after it: compare with dist and submit
 *
 * A page counts as changed when its `lastmod` differs. The key is public by design:
 * IndexNow reads it back from the site.
 */
import { readFileSync, writeFileSync } from "node:fs";

const HOST = "micaforge.com";
const KEY = "f6a2a5a4b5b643aa88f4b55d7036fe02";
const [mode, file] = process.argv.slice(2);
if ((mode !== "save" && mode !== "submit") || !file) throw new Error("usage: indexnow.mjs save|submit FILE");

/** @param {string} xml */
const entries = (xml) =>
  new Map(
    [...xml.matchAll(/<url>(.*?)<\/url>/gs)].map(([, body = ""]) => [
      body.match(/<loc>(.*?)<\/loc>/)?.[1] ?? "",
      body.match(/<lastmod>(.*?)<\/lastmod>/)?.[1] ?? "",
    ]),
  );

if (mode === "save") {
  const res = await fetch(`https://${HOST}/sitemap-0.xml`);
  if (!res.ok) throw new Error(`the live sitemap answered ${res.status}`);
  writeFileSync(file, await res.text());
} else {
  const before = entries(readFileSync(file, "utf8"));
  const urlList = [...entries(readFileSync("dist/sitemap-0.xml", "utf8"))]
    .filter(([url, mod]) => before.get(url) !== mod)
    .map(([url]) => url);
  if (urlList.length === 0) {
    console.log("No page changed.");
  } else {
    const res = await fetch("https://api.indexnow.org/indexnow", {
      method: "POST",
      headers: { "content-type": "application/json; charset=utf-8" },
      body: JSON.stringify({ host: HOST, key: KEY, keyLocation: `https://${HOST}/${KEY}.txt`, urlList }),
    });
    console.log(`IndexNow answered ${res.status} for ${urlList.length} pages:\n${urlList.join("\n")}`);
    if (!res.ok) throw new Error(await res.text());
  }
}

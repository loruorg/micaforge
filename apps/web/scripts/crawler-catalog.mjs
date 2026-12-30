// @ts-check
/**
 * Copies the crawlers that the server names (`apps/backend/crates/agents/src/catalog.rs`) to
 * `src/data/crawler-catalog.json`, which the crawler pages and tools read.
 *
 *   node scripts/crawler-catalog.mjs          write the file
 *
 * `test/crawlers.test.mjs` fails when the two differ.
 */
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const SOURCE = new URL("../../backend/crates/agents/src/catalog.rs", import.meta.url);
export const TARGET = new URL("../src/data/crawler-catalog.json", import.meta.url);

/**
 * @typedef {{ slug: string, name: string, operator: string, purpose: string, token: string, inRequests: boolean, ranges: string | null, docs: string | null, followsRobots: boolean }} CatalogEntry
 */

/** @returns {CatalogEntry[]} */
export function readCatalog() {
  const source = readFileSync(SOURCE, "utf8");
  const display = new Map(
    [...source.slice(source.indexOf("pub fn operator_display"), source.indexOf("pub fn purpose_display")).matchAll(/"([^"]+)" => "([^"]+)"/g)].map(
      ([, slug = "", name = ""]) => [slug, name],
    ),
  );
  const table = source.slice(source.indexOf("pub static CATALOG"), source.indexOf("// Lookup"));
  const entries = table.split("AgentDef::new(").slice(1).map((chunk) => {
    const head = chunk.match(/^\s*"([^"]+)",\s*"([^"]+)",\s*"([^"]+)",\s*Purpose::(\w+),\s*&\[([^\]]*)\]/);
    if (!head) throw new Error(`catalog.rs: an entry has a new shape near ${chunk.slice(0, 60)}`);
    const [, slug = "", name = "", operator = "", purpose = "", patterns = ""] = head;
    const token = patterns.match(/"([^"]+)"/)?.[1];
    return {
      slug,
      name,
      operator: display.get(operator) ?? operator,
      purpose: purpose.toLowerCase(),
      token: token ?? name,
      inRequests: token !== undefined,
      ranges: chunk.match(/\.ranges\("([^"]+)"\)/)?.[1] ?? null,
      docs: chunk.match(/\.docs\("([^"]+)"\)/)?.[1] ?? null,
      followsRobots: !chunk.includes(".ignores_robots()"),
    };
  });
  if (entries.length === 0) throw new Error("catalog.rs: no entries found");
  return entries;
}

export const format = (/** @type {CatalogEntry[]} */ entries) => `${JSON.stringify(entries, null, 2)}\n`;

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const entries = readCatalog();
  writeFileSync(TARGET, format(entries));
  console.log(`${entries.length} crawlers written to src/data/crawler-catalog.json`);
}

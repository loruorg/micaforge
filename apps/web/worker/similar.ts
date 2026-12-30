/**
 * Finds the page that a wrong address means. People and AI agents make up addresses from the
 * name of a subject: `/docs/install`, `/citation-gap.html`, `/docs/webhooks`.
 */

/** One row of `pages.json`, which the build writes (`markdown-pages.mjs`). */
export interface Page {
  path: string;
  title: string;
  description: string;
}

/** Words that say nothing about the subject of a page. */
const FILLER = new Set("a an and docs documentation for guide guides how in index is it latest of on or page the to what with your en micaforge".split(" "));

/** Words that agents use for ours. */
const SAME: Record<string, string> = {
  setup: "install", installation: "install", installing: "install",
  robot: "crawler", bot: "crawler", scraper: "crawler", spider: "crawler",
  openapi: "api", swagger: "api", auth: "authentication", config: "configuration", setting: "configuration", env: "configuration",
  cost: "pricing", price: "pricing", plan: "pricing",
  selfhost: "self hosting", selfhosted: "self hosting", hosted: "hosting", host: "hosting", docker: "self hosting install",
  versu: "vs", compare: "vs", comparison: "vs", competitor: "alternative",
  migrate: "migrating", migration: "migrating", import: "migrating", importing: "migrating",
  ga: "google analytics", ga4: "google analytics",
  sdk: "npm", nextjs: "npm", next: "npm", react: "npm", vue: "npm", svelte: "npm", javascript: "npm", typescript: "npm",
};

/** One form for a word and its plural: "funnels" and "funnel", "copies" and "copy". */
const single = (word: string): string =>
  word.length < 4 || /(?:ss|us|is)$/.test(word) ? word : word.replace(/ies$/, "y").replace(/s$/, "");

/** The words of an address or a title, in their order. */
export function wordsOf(text: string): string[] {
  const words = text
    .toLowerCase()
    .replace(/(?:\.html?)?(?:\.mdx?|\.txt|\.php)?$/, "")
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  const useful = words.filter((word) => !FILLER.has(word));
  return (useful.length ? useful : words).flatMap((word) => (SAME[word] ?? SAME[single(word)] ?? single(word)).split(" "));
}

const lastPart = (path: string): string => path.replace(/\/+$/, "").replace(/^.*\//, "");
/** The same for each order of the words. */
const keyOf = (text: string): string => [...new Set(wordsOf(text))].sort().join(" ");

/** True when one word becomes the other with one changed, added or missing letter. */
function close(a: string, b: string): boolean {
  if (a === b) return true;
  if (a.length < 4 || b.length < 4 || a[0] !== b[0] || Math.abs(a.length - b.length) > 1) return false;
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  return a.slice(i + 1) === b.slice(i + 1) || a.slice(i) === b.slice(i + 1) || a.slice(i + 1) === b.slice(i);
}

/** The one page that the address names in other words, or undefined. */
export function namedPage(pathname: string, pages: Page[]): Page | undefined {
  for (const [asked, nameOf] of [
    [keyOf(pathname), (page: Page) => keyOf(page.path)],
    [keyOf(lastPart(pathname)), (page: Page) => keyOf(lastPart(page.path))],
    [keyOf(lastPart(pathname)), (page: Page) => keyOf(page.title)],
  ] as const) {
    if (!asked) continue;
    const found = pages.filter((page) => nameOf(page) === asked);
    if (found.length === 1) return found[0];
  }
  return undefined;
}

/** At most `limit` pages that share words with the address, the closest first. */
export function similarPages(pathname: string, pages: Page[], limit = 10): Page[] {
  const asked = [...new Set(wordsOf(pathname.slice(0, 200)))].slice(0, 12);
  const sets = pages.map((page) => ({ page, slug: wordsOf(page.path), title: wordsOf(page.title), text: wordsOf(page.description) }));
  const has = (words: string[], word: string) => words.some((known) => close(known, word));
  const scores = sets.map(() => 0);
  for (const word of asked) {
    const hits = sets.map(({ slug, title, text }) => (has(slug, word) ? 1 : has(title, word) ? 0.8 : has(text, word) ? 0.4 : 0));
    const count = hits.filter(Boolean).length;
    // A word that few pages have says more than one that most pages have.
    const weight = count ? Math.log(1 + pages.length / count) : 0;
    hits.forEach((hit, i) => (scores[i] += hit * weight));
  }
  const best = Math.max(0, ...scores);
  return sets
    .map(({ page }, i) => ({ page, score: scores[i] }))
    .filter(({ score }) => score > 0 && score >= best * 0.3)
    .sort((a, b) => b.score - a.score || a.page.path.length - b.page.path.length)
    .slice(0, limit)
    .map(({ page }) => page);
}

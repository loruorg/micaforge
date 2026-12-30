/** The AI crawler pages: what the server's catalog names, and what the robots.txt survey counted. */
import type { CollectionEntry } from "astro:content";
import catalog from "../data/crawler-catalog.json";
import survey from "../data/robots-survey.json";

export type CrawlerEntry = CollectionEntry<"crawlers">;
export type CrawlerKind = CrawlerEntry["data"]["kind"];
export type CatalogCrawler = (typeof catalog)[number];

export const SURVEY = survey;
export const SURVEY_HREF = "/research/ai-crawlers-robots-txt/";
export const CRAWLERS_HREF = "/ai-crawlers/";
export const crawlerHref = (id: string): string => `${CRAWLERS_HREF}${id}/`;

export const KINDS: Record<CrawlerKind, { label: string; gloss: string }> = {
  training: { label: "Training", gloss: "Collects pages that can become training data for AI models." },
  search: { label: "AI search", gloss: "Builds the index that an AI product searches." },
  user: { label: "A person asked", gloss: "Opens a page because somebody asked an assistant about it." },
  control: { label: "robots.txt setting", gloss: "Never sends a request. It limits what may be done with pages that another crawler fetched." },
};

const nf = new Intl.NumberFormat("en-US");
export const count = (n: number): string => nf.format(n);
/** The share of the surveyed robots.txt files, "15.6%". */
export const share = (sites: number, of: number = SURVEY.files): string => `${((sites / of) * 100).toFixed(1)}%`;

export const surveyOf = (token: string) => SURVEY.crawlers.find((c) => c.token === token);
export const inCatalog = (id: string): CatalogCrawler | undefined => catalog.find((c) => c.slug === id);

/** Crawlers that the server names, feed an AI product and have no page of their own. */
export const withoutPage = (entries: CrawlerEntry[]): CatalogCrawler[] => {
  const own = new Set(entries.map((e) => e.id));
  return catalog.filter((c) => !own.has(c.slug) && SURVEY.crawlers.some((s) => s.token === c.token));
};

/** Pages in the order of the survey: the most blocked crawler first. */
export const byBlocks = (entries: CrawlerEntry[]): CrawlerEntry[] => {
  const blocks = (e: CrawlerEntry) => surveyOf(e.data.name)?.blockedByName ?? 0;
  return [...entries].sort((a, b) => blocks(b) - blocks(a));
};

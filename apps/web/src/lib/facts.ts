/**
 * The facts the public pages share: what Micaforge is and what each competitor
 * offers. Prose, tables, llms.txt and the schema read them from here, so a
 * price is changed in one place (`src/data/facts.json`; our own plans live in
 * `lib/plans.ts`).
 */
import facts from "../data/facts.json";

export type CompetitorId = keyof typeof facts.competitors;
export type RowKey = keyof typeof facts.product.rows;

export interface Tool {
  name: string;
  url: string;
  bestFor?: string;
  checked: string;
  rows: Record<RowKey, string>;
  sources: string[];
}

export const PRODUCT = facts.product;
export const ROWS = facts.rows as { key: RowKey; label: string }[];
export const COMPETITORS: Record<CompetitorId, Tool> = facts.competitors;
export const COMPETITOR_IDS = Object.keys(facts.competitors) as [CompetitorId, ...CompetitorId[]];

export const MICAFORGE: Tool = {
  name: PRODUCT.name,
  url: "/",
  checked: PRODUCT.updated,
  rows: PRODUCT.rows,
  sources: [],
};

/** "December 2026", from an ISO day. */
export const monthOf = (day: string): string =>
  new Intl.DateTimeFormat("en-US", { month: "long", year: "numeric", timeZone: "UTC" }).format(new Date(day));

/**
 * Replace `{umami.price}` with that fact, so prose never holds a second copy.
 * An unknown token fails the build.
 */
export function fill(text: string): string {
  return text.replace(/\{([a-z-]+)\.([a-zA-Z]+)\}/g, (token, id: string, key: string) => {
    const tool = id === "micaforge" ? MICAFORGE : COMPETITORS[id as CompetitorId];
    const value = tool?.rows[key as RowKey];
    if (!value) throw new Error(`unknown fact ${token}`);
    return value;
  });
}

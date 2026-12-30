/**
 * Content collections.
 *
 * The manual (`docs`), the task guides (`guides`), the comparisons (`compare`), the AI
 * crawlers (`crawlers`), the use cases (`useCases`) and the legal pages (`legal`). All are file-backed and static. There is no CMS, no API call at build time, and nothing here
 * reaches the network.
 *
 * The schemas are deliberately strict. A page that forgets its `group` would silently
 * fall out of the index rather than fail the build, and a docs site that quietly loses a
 * page is worse than one that will not compile.
 */
import { defineCollection } from "astro:content";
import { glob } from "astro/loaders";
// zod directly rather than the re-export from `astro:content`, which is deprecated.
import { z } from "zod";
import { COMPETITOR_IDS } from "./lib/facts";

/** The sections of the manual, in reading order. Also the directory names. */
export const DOC_GROUP_KEYS = [
  "getting-started",
  "tracking",
  "agents",
  "dashboard",
  "api",
  "self-hosting",
  "migrating",
  "privacy",
  "integrations",
] as const;

/** What follows the page title in every `<title>`. */
export const TITLE_SUFFIX = " · Micaforge";

/** A search result cuts a longer `<title>`. */
const fits = (title: string) => title.length + TITLE_SUFFIX.length < 60;

const docs = defineCollection({
  loader: glob({ base: "./src/content/docs", pattern: "**/*.mdx" }),
  schema: z.object({
    /** Sentence case, and short enough to sit in the left index without wrapping twice. */
    title: z.string().max(60),
    /** The `<title>` before the suffix: what a person types into a search engine. */
    seoTitle: z.string().refine(fits, "the <title> must be under 60 characters"),
    /** One line. Rendered under the title, and used as the page description. */
    description: z.string().min(80).max(154),
    /** Position inside the group. Ties fall back to the title. */
    order: z.number().int().default(100),
    /** Which section of the manual this belongs to. Must match the directory. */
    group: z.enum(DOC_GROUP_KEYS),
    /** When the page was last checked against the code it documents. */
    updated: z.coerce.date().optional(),
    /** Written, not published. Excluded from every build. */
    draft: z.boolean().default(false),
  }),
});

/**
 * Task guides: one job per page, start to finish, at `/docs/guides/<id>/`.
 *
 * A guide links to the manual for the reference and never repeats it. The limits below are
 * search limits rather than style: a `<title>` of 60 characters or more and a description
 * of 155 or more are cut short in a results page.
 */
const guides = defineCollection({
  loader: glob({ base: "./src/content/guides", pattern: "*.mdx" }),
  schema: z
    .object({
      /** The H1: the task, as the reader would type it. */
      title: z.string().max(80),
      /** The `<title>` before the suffix, when the H1 is too long for one. */
      seoTitle: z.string().optional(),
      /** The left index's label. Short enough for one line. */
      nav: z.string().max(34),
      /** The meta description, and the line under the title in the guide list. */
      description: z.string().max(154),
      /** Position in the list, and in previous and next. */
      order: z.number().int(),
      /** When the guide was last checked against the code and the live product. */
      updated: z.coerce.date(),
      /** Ids of two to four other guides. A wrong id fails the build. */
      related: z.array(z.string()).min(2).max(4),
      /** The closing line: a sentence, then one link. */
      cta: z.object({ text: z.string(), label: z.string(), href: z.string() }),
      draft: z.boolean().default(false),
    })
    .refine((g) => fits(g.seoTitle ?? g.title), {
      message: "the <title> must be under 60 characters: set or shorten seoTitle",
      path: ["seoTitle"],
    }),
});

/**
 * Comparison pages. The entry id is the page's path: `vs/umami`, `alternatives/plausible`.
 * Prices and limits are never typed here: `{umami.price}` reads `src/data/facts.json`.
 */
const compare = defineCollection({
  loader: glob({ base: "./src/content/compare", pattern: "**/*.mdx" }),
  schema: z.object({
    title: z.string().max(60 - TITLE_SUFFIX.length),
    h1: z.string().max(80),
    description: z.string().max(154),
    /** The short answer, under the H1. */
    answer: z.string(),
    published: z.coerce.date(),
    updated: z.coerce.date(),
    /** The table's columns after Micaforge. */
    tools: z.array(z.enum(COMPETITOR_IDS)).min(1),
    picks: z
      .array(z.object({ tool: z.enum([...COMPETITOR_IDS, "micaforge"]), when: z.string(), text: z.string() }))
      .default([]),
    faq: z.array(z.object({ q: z.string(), a: z.string() })).min(5).max(8),
  }),
});

/** AI crawlers, one page for each name that a site owner looks up: `/ai-crawlers/<id>/`. */
const crawlers = defineCollection({
  loader: glob({ base: "./src/content/crawlers", pattern: "*.mdx" }),
  schema: z.object({
    /** The name as its operator writes it, which is also the name in robots.txt. */
    name: z.string(),
    operator: z.string(),
    /** `user`: fetches a page for a waiting person. `control`: a robots.txt name that never appears in a request. */
    kind: z.enum(["training", "search", "user", "control"]),
    title: z.string().refine(fits, "the <title> must be under 60 characters"),
    description: z.string().min(80).max(154),
    answer: z.string(),
    userAgents: z.array(z.string()),
    /** The operator's own list of IP ranges. */
    ranges: z.url().optional(),
    /** The host name that a real address resolves to. */
    rdns: z.string().optional(),
    docs: z.url().optional(),
    /** What the operator says about robots.txt. */
    robots: z.string(),
    /** What a block does, in the operator's words. */
    effect: z.string(),
    related: z.array(z.string()).min(2).max(4),
    faq: z.array(z.object({ q: z.string(), a: z.string() })).min(3),
    published: z.coerce.date(),
    updated: z.coerce.date(),
  }),
});

/** Who Micaforge is for, one page for each kind of site: `/use-cases/<id>/`. */
const useCases = defineCollection({
  loader: glob({ base: "./src/content/use-cases", pattern: "*.mdx" }),
  schema: z.object({
    /** The name in lists and breadcrumbs. */
    name: z.string().max(34),
    title: z.string().refine(fits, "the <title> must be under 60 characters"),
    h1: z.string().max(80),
    description: z.string().min(80).max(154),
    answer: z.string(),
    order: z.number().int(),
    shot: z.object({ file: z.string(), alt: z.string(), caption: z.string() }).optional(),
    faq: z.array(z.object({ q: z.string(), a: z.string() })).min(3),
    published: z.coerce.date(),
    updated: z.coerce.date(),
  }),
});

/** One page for each integration that has its own package, at `/integrations/<id>/`. */
const integrations = defineCollection({
  loader: glob({ base: "./src/content/integrations", pattern: "*.mdx" }),
  schema: z.object({
    /** The other product's name. */
    name: z.string(),
    title: z.string().max(60 - TITLE_SUFFIX.length),
    description: z.string().max(154),
    /** One line for the list. */
    summary: z.string().max(100),
    group: z.enum(["site", "server", "tool", "data"]),
    order: z.number().int(),
    repo: z.url(),
    updated: z.coerce.date(),
    draft: z.boolean().default(false),
  }),
});

/** The legal pages. The entry id is the page's path: `privacy`, `terms`, `dpa`. */
const legal = defineCollection({
  loader: glob({ base: "./src/content/legal", pattern: "*.md" }),
  schema: z.object({
    title: z.string().max(60 - TITLE_SUFFIX.length),
    description: z.string().max(154),
    /** The last edit, shown under the title. */
    updated: z.coerce.date(),
  }),
});

export const collections = { docs, guides, compare, crawlers, useCases, integrations, legal };

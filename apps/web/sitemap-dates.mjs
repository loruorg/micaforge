// @ts-check
/**
 * `lastmod` for the sitemap: the day the page's content last changed in git, never the
 * build time. A build without git history (the Docker image) gets no dates.
 */
import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";

/** Files outside a page that hold its facts. */
const ALSO = [
  [/^(pricing|about|index)$/, ["src/lib/plans.ts"]],
  [/^glossary$/, ["src/data/glossary.json"]],
  [/^(ai-crawlers|research)$|^research\//, ["src/data/robots-survey.json"]],
  [/^(about|compare|best-web-analytics-tools|vs\/(?!plausible|google)|alternatives\/)/, ["src/data/facts.json"]],
];

/** @param {string} path the page's path without slashes at the ends */
function sources(path) {
  const id = path || "index";
  const files = [
    `src/pages/${id}.astro`,
    `src/pages/${id}/index.astro`,
    `src/content/docs/${id.replace(/^docs\//, "")}.mdx`,
    `src/content/guides/${id.replace(/^docs\/guides\//, "")}.mdx`,
    `src/content/legal/${id}.md`,
    `src/content/integrations/${id.replace(/^integrations\//, "")}.mdx`,
    `src/content/compare/${id}.mdx`,
    `src/content/use-cases/${id.replace(/^use-cases\//, "")}.mdx`,
    `src/content/crawlers/${id.replace(/^ai-crawlers\//, "")}.mdx`,
  ].filter((f) => existsSync(f));
  for (const [re, extra] of ALSO) if (/** @type {RegExp} */ (re).test(id)) files.push(.../** @type {string[]} */ (extra));
  return files;
}

/** @param {string} url */
export function lastmod(url) {
  const files = sources(new URL(url).pathname.replace(/^\/|\/$/g, ""));
  if (files.length === 0) return undefined;
  try {
    const iso = execFileSync("git", ["log", "-1", "--format=%cI", "--", ...files], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    return iso ? new Date(iso).toISOString() : undefined;
  } catch {
    return undefined;
  }
}

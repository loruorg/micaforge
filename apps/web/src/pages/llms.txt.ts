/**
 * /llms.txt: what Micaforge is, then the pages an assistant needs first, as Markdown copies.
 * Short on purpose: the docs index has every page of the manual with its description.
 */
import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import { PRODUCT } from "../lib/facts";
import { docHref, published } from "../lib/docs";
import { GUIDES_HREF } from "../lib/guides";
import { KEY_FACTS } from "../lib/key-facts";
import { copyPath } from "../lib/public-pages";
import { abs } from "../lib/schema";

/** The manual pages for each task, in the order of the task. An id that names no page fails the build. */
const DOCS: Record<string, string[]> = {
  Install: [
    "getting-started/coding-agents",
    "getting-started/quickstart",
    "getting-started/script-tag",
    "getting-started/npm",
    "getting-started/verify-it-works",
    "agents/shipping-server-logs",
    "tracking/custom-events",
    "self-hosting/install",
  ],
  "API and MCP": ["api/authentication", "api/stats-api", "api/events-api", "api/mcp-server", "api/rate-limits"],
  "AI traffic": ["agents/what-micaforge-counts-as-an-agent", "agents/verifying-agents", "agents/the-citation-gap", "agents/robots-and-llms-txt"],
};

const PAGES: [string, string, string][] = [
  ["Pricing", "/pricing/", "Each plan with its price, events, sites and members, and an example month"],
  ["All documentation", "/docs/", "Every page of the manual with one line about it"],
  ["Guides", GUIDES_HREF, "One task per page: AI crawlers, ChatGPT visits, forms, campaigns, 404 pages"],
  ["Integrations", "/integrations/", "Setup for WordPress, Cloudflare, Astro, Docusaurus, Traefik, n8n and GitHub Actions"],
  ["AI crawlers", "/ai-crawlers/", "Each AI crawler with its operator, purpose, IP list and robots.txt name"],
  ["Free tools", "/tools/", "robots.txt checker and generator, crawler log analyzer, llms.txt generator, UTM builder. They run in a browser: /tools/robots-txt-checker/?host=example.com starts a check, and <html data-tool=\"ready\"> means that a tool takes input"],
  ["Use cases", "/use-cases/", "Docs sites, SaaS, open source, publishers and agencies"],
  ["Comparisons", "/compare/", "Micaforge next to Google Analytics, Plausible, Umami, Fathom, PostHog, Matomo and Simple Analytics"],
  ["Self-hosting", "/self-host/", "What runs on your server, what it needs and its limits"],
  ["Data stored", docHref("privacy/what-we-store"), "Each column that a visit or a crawl writes"],
  ["About", "/about/", "The company, the licence and how to get in touch"],
];

const link = (name: string, href: string, note: string) => `- [${name}](${abs(copyPath(href))}): ${note.replace(/\.$/, "")}`;

export const GET: APIRoute = async () => {
  const docs = published(await getCollection("docs"));
  const row = (id: string) => {
    const doc = docs.find((d) => d.id === id);
    if (!doc) throw new Error(`llms.txt names "${id}", and the manual has no such page. Change the list in llms.txt.ts.`);
    return link(doc.data.title, docHref(id), doc.data.description);
  };
  const lines = [
    `# ${PRODUCT.name}`,
    "",
    `> ${PRODUCT.oneLine}`,
    "",
    ...KEY_FACTS.slice(1).map(({ label, text }) => `- ${label}: ${text}`),
    `- API: https://api.micaforge.com, MCP server: https://api.micaforge.com/api/mcp`,
    `- Source code: ${PRODUCT.repository}`,
    `- Contact: ${PRODUCT.email}`,
    "",
    "Each page has a Markdown copy: /pricing/ is /pricing.md.",
    ...Object.entries(DOCS).flatMap(([heading, ids]) => ["", `## ${heading}`, "", ...ids.map(row)]),
    "",
    "## Pages",
    "",
    ...PAGES.map(([name, href, note]) => link(name, href, note)),
    "",
  ];
  return new Response(lines.join("\n"), { headers: { "content-type": "text/plain; charset=utf-8" } });
};

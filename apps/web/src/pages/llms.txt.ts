/** /llms.txt: the facts first, then the pages worth reading. Built from the facts file. */
import type { APIRoute } from "astro";
import { getCollection } from "astro:content";
import { COMPETITORS, PRODUCT, ROWS } from "../lib/facts";
import { compareHref } from "../lib/compare";
import { DOC_GROUPS, docHref, published } from "../lib/docs";
import { guideHref, ordered } from "../lib/guides";
import { PLANS } from "../lib/plans";
import { abs } from "../lib/schema";

const nf = new Intl.NumberFormat("en-US");
const link = (name: string, href: string, note?: string) =>
  `- [${name}](${abs(href.replace(/\/?$/, "/"))})${note ? `: ${note}` : ""}`;

export const GET: APIRoute = async () => {
  const docs = published(await getCollection("docs"));
  const guides = ordered(await getCollection("guides"));
  const compare = (await getCollection("compare")).sort((a, b) => a.id.localeCompare(b.id));

  const lines = [
    `# ${PRODUCT.name}`,
    "",
    `> ${PRODUCT.oneLine}`,
    "",
    "Micaforge holds two counts for each URL: how often AI agents fetched it, and how many people arrived from an AI answer. The ratio is the Citation Gap.",
    "",
    "## Facts",
    "",
    `- Company: ${PRODUCT.company}`,
    `- Contact: ${PRODUCT.email}`,
    `- Source code: ${PRODUCT.repository}`,
    `- First release: ${PRODUCT.release.version} on ${PRODUCT.release.date}`,
    `- Licence: ${PRODUCT.licence}`,
    `- Imports: ${PRODUCT.imports.join(", ")}`,
    `- Integrations: ${PRODUCT.integrations.join(", ")}`,
    ...ROWS.filter((r) => r.key !== "licence").map((r) => `- ${r.label}: ${PRODUCT.rows[r.key]}`),
    `- Facts checked: ${PRODUCT.updated}`,
    "",
    "## Hosted plans",
    "",
    ...PLANS.map(
      (p) =>
        `- ${p.name}: $${p.monthly} a month${p.yearly ? ` or $${nf.format(p.yearly)} a year` : ""}, ${nf.format(p.events)} events a month, ${p.sites ?? "unlimited"} sites, ${p.members} members`,
    ),
    "- Every plan has every feature. AI crawler, agent and bot hits are free. Overage is not charged.",
    "",
    "## Pages",
    "",
    link("About", "/about"),
    link("Pricing", "/pricing"),
    link("AI traffic analytics", "/why-agent-analytics"),
    link("Self-host", "/self-host"),
    link("Privacy policy", "/privacy"),
    "- [Blog](https://blog.micaforge.com/)",
    "",
    "## Comparisons",
    "",
    `- Compared tools: ${Object.values(COMPETITORS).map((c) => c.name).join(", ")}`,
    link("All comparisons in one table", "/compare"),
    link("Micaforge vs Google Analytics", "/vs/google-analytics"),
    link("Micaforge vs Plausible", "/vs/plausible"),
    ...compare.map((c) => link(c.data.h1, compareHref(c.id), c.data.description)),
    "",
    "## Guides",
    "",
    ...guides.map((g) => link(g.data.title, guideHref(g.id), g.data.description)),
    "",
    "## Documentation",
    "",
    ...DOC_GROUPS.flatMap((g) =>
      docs.filter((d) => d.data.group === g.key).map((d) => link(`${g.label}: ${d.data.title}`, docHref(d.id), d.data.description)),
    ),
    "",
  ];
  return new Response(lines.join("\n"), { headers: { "content-type": "text/plain; charset=utf-8" } });
};

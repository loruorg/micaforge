/** The integrations at `/integrations/`: pages of their own, and the ones the manual explains. */
import type { CollectionEntry } from "astro:content";
import type { Crumb } from "./schema";

export type Integration = CollectionEntry<"integrations">;
type Group = Integration["data"]["group"];

export interface Listed {
  name: string;
  summary: string;
  href: string;
}

export const INTEGRATIONS_HREF = "/integrations/";
export const integrationHref = (id: string): string => `${INTEGRATIONS_HREF}${id}/`;

export const integrationTrail = (...tail: Crumb[]): Crumb[] => [{ name: "Integrations", href: INTEGRATIONS_HREF }, ...tail];

/** Published pages. A draft has a package that nobody can install yet. */
export const published = (entries: Integration[]): Integration[] =>
  entries.filter((e) => !e.data.draft).sort((a, b) => a.data.order - b.data.order);

const HEADINGS: Record<Group, string> = {
  site: "Sites and apps",
  server: "Servers and edge",
  tool: "Workflows and chat",
  data: "Search and payments",
};

/** What the manual already explains. */
const IN_THE_MANUAL: Record<Group, Listed[]> = {
  site: [
    { name: "Nuxt", summary: "A module with route tracking, composables and a server client.", href: "/docs/getting-started/nuxt/" },
    { name: "React, Next.js, Vue and Svelte", summary: "The npm package with a wrapper for each framework.", href: "/docs/getting-started/npm/" },
    { name: "Swift", summary: "An SDK for iOS, macOS and other Apple platforms.", href: "/docs/getting-started/swift/" },
    { name: "Any other site", summary: "One script tag under 3 KB.", href: "/docs/getting-started/script-tag/" },
  ],
  server: [
    { name: "nginx, Caddy and Apache", summary: "Reads the access log and reports the crawlers in it.", href: "/docs/agents/shipping-server-logs/" },
    { name: "Vercel", summary: "A log drain, with no change to the site's code.", href: "/docs/agents/vercel-log-drains/" },
    { name: "Express, Fastify and Hono", summary: "Middleware for a Node, Deno, Bun or Workers app.", href: "/docs/agents/shipping-server-logs/#the-middlewares" },
    { name: "MCP servers", summary: "Records which tools AI clients call on your own MCP server.", href: "/docs/tracking/mcp-server-analytics/" },
  ],
  tool: [
    { name: "Claude, Cursor and other AI clients", summary: "Ask about your numbers through the MCP server.", href: "/docs/api/mcp-server/" },
    { name: "Slack", summary: "Questions, daily numbers and alerts in a channel, on your own server.", href: "/docs/integrations/slack/" },
    { name: "Discord", summary: "The same in a Discord server, on your own Micaforge server.", href: "/docs/integrations/discord/" },
    { name: "Telegram", summary: "The same in a Telegram chat, on your own server.", href: "/docs/integrations/telegram/" },
    { name: "GitHub App", summary: "Deploys, releases and pushes on the chart, on your own server.", href: "/docs/integrations/github/" },
  ],
  data: [
    { name: "Google Search Console", summary: "Search terms and positions next to your visitors, on your own server.", href: "/docs/integrations/google-search-console/" },
    { name: "Stripe", summary: "Revenue for each channel, campaign and page.", href: "/docs/tracking/revenue-stripe/" },
    { name: "Paddle", summary: "The same for Paddle.", href: "/docs/tracking/revenue-paddle/" },
  ],
};

/** The list, one group after the other. */
export function groups(entries: Integration[]): { heading: string; items: Listed[] }[] {
  const pages = published(entries);
  return (Object.keys(HEADINGS) as Group[]).map((group) => ({
    heading: HEADINGS[group],
    items: [
      ...pages.filter((e) => e.data.group === group).map((e) => ({ name: e.data.name, summary: e.data.summary, href: integrationHref(e.id) })),
      ...IN_THE_MANUAL[group],
    ],
  }));
}

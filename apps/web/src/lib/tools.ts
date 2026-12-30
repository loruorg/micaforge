/** The free tools: one list for the hub, the related links and the schema. */
export interface Tool {
  id: string;
  name: string;
  /** The `<title>` before the suffix. */
  title: string;
  description: string;
}

export const TOOLS_HREF = "/tools/";
export const toolHref = (id: string): string => `${TOOLS_HREF}${id}/`;

export const TOOLS = [
  {
    id: "robots-txt-checker",
    name: "AI crawler checker",
    title: "AI crawler checker: test your robots.txt",
    description: "Enter a domain or paste a robots.txt and see which AI crawlers may read the site: GPTBot, ClaudeBot, PerplexityBot and more.",
  },
  {
    id: "robots-txt-generator",
    name: "robots.txt generator for AI crawlers",
    title: "robots.txt generator for AI crawlers",
    description: "Choose which AI crawlers may train on your pages, search them or open them for a person, and copy a robots.txt that says so.",
  },
  {
    id: "ai-crawler-log-analyzer",
    name: "AI crawler log analyzer",
    title: "AI crawler log analyzer, free and local",
    description: "Drop an nginx, Apache or Caddy access log and see which AI crawlers read which pages. The file stays in your browser.",
  },
  {
    id: "llms-txt-generator",
    name: "llms.txt generator",
    title: "llms.txt generator with a format check",
    description: "Write an llms.txt from your site's name, a summary and a list of pages, and check that it has the format that llmstxt.org describes.",
  },
  {
    id: "utm-builder",
    name: "UTM builder",
    title: "UTM builder with a channel preview",
    description: "Add UTM parameters to a link and see the channel that the visit will be counted in, before you send the campaign.",
  },
] as const satisfies readonly Tool[];

export type ToolId = (typeof TOOLS)[number]["id"];
export const toolOf = (id: ToolId): Tool => TOOLS.find((t) => t.id === id)!;

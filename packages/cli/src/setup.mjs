/** `sites`, `tag`, `check`, `mcp` and `init`: the setup, and what it still needs. */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { packaged } from "./account.mjs";
import { CommandError } from "./client.mjs";
import { RUN, columns, tagFor } from "./text.mjs";

const PAGE_TIMEOUT_MS = 15_000;

/**
 * The site that `--site` names by id or domain, or the only one there is.
 *
 * @param {import("./client.mjs").Api} api @param {string | undefined} wanted
 */
export async function siteOf(api, wanted) {
  const sites = await api.call("GET", "/api/sites");
  const list = sites.map((/** @type {any} */ row) => `${row.site_id} (${row.domain})`).join(", ") || "none";
  const found = wanted ? sites.find((/** @type {any} */ row) => [String(row.site_id), row.domain].includes(wanted)) : sites.length === 1 && sites[0];
  if (found) return found;
  throw new CommandError(
    wanted ? `This key reads no site "${wanted}". Its sites: ${list}` : `Say which site with --site <id or domain>. The sites: ${list}`,
    "no_site",
  );
}

/** @type {import("./cli.mjs").Command} */
export const sites = {
  use: "sites",
  about: "List the sites with their numeric ids",
  options: ["url"],
  needsKey: true,
  async run({ api }) {
    const rows = (await api.call("GET", "/api/sites")).map((/** @type {any} */ row) => ({ site: row.site_id, domain: row.domain, timezone: row.timezone }));
    return {
      data: rows,
      text: rows.length
        ? columns(["SITE", "DOMAIN", "TIMEZONE"], rows.map(Object.values))
        : `There are no sites yet. Add one: ${RUN} signup --email <address> --site <domain>`,
    };
  },
};

/** @type {import("./cli.mjs").Command} */
export const tag = {
  use: "tag [--site <id or domain>]",
  about: "Print the script tag of a site",
  options: ["site", "url"],
  needsKey: true,
  async run({ values, api }) {
    const site = await siteOf(api, values.site);
    const text = tagFor(api.url, site.site_id);
    return { data: { site: site.site_id, tag: text }, text };
  },
};

/** @type {import("./cli.mjs").Command} */
export const check = {
  use: "check [--site <id or domain>] [--page <address>]",
  about: "Say what works and what the setup still needs. Exit code 1 while something is missing",
  options: ["site", "page", "url"],
  needsKey: true,
  async run({ values, api, fetch }) {
    const site = await siteOf(api, values.site);
    const page = values.page ?? `https://${site.domain}/`;
    const [arrived, html] = await Promise.all([api.call("GET", `/api/sites/${site.id}/has-data`), read(fetch, page)]);
    const ours = tagFor(api.url, site.site_id);
    const inPage = html.text?.includes("mf.js") && new RegExp(`data-site=["']?${site.site_id}\\b`).test(html.text);

    const checks = [
      inPage
        ? { name: "script", ok: true, detail: `${page} has the tag of site ${site.site_id}` }
        : arrived.has_human_data
          ? { name: "script", ok: true, detail: `${page} has no tag in its HTML, and visits arrive, so the package or a tag manager sends them` }
          : { name: "script", ok: false, detail: html.error ?? `${page} has no tag of site ${site.site_id}`, fix: `Put this before </head>, then deploy: ${ours}` },
      arrived.has_human_data
        ? { name: "visits", ok: true, detail: "visits have arrived" }
        : { name: "visits", ok: false, detail: "no visit has arrived", fix: `Open ${page} in a browser with a window. A headless browser is counted as a bot, not as a visit` },
      arrived.has_agent_data
        ? { name: "crawlers", ok: true, detail: "AI crawler requests have arrived" }
        : {
            name: "crawlers",
            ok: false,
            detail: "no AI crawler request has arrived. Crawlers run no script, so they come from the server",
            fix: "Send the access log or add the middleware: https://micaforge.com/docs/agents/shipping-server-logs.md",
          },
    ];
    const ok = checks.every((one) => one.ok);
    return {
      data: { site: site.site_id, domain: site.domain, ok, checks },
      text: checks.map((one) => `${one.ok ? "ok     " : "missing"}  ${one.name}: ${one.detail}${one.fix ? `\n         ${one.fix}` : ""}`).join("\n"),
      code: ok ? 0 : 1,
    };
  },
};

/** The HTML of a page, or why there is none. @param {typeof globalThis.fetch} fetch @param {string} page @returns {Promise<{ text?: string, error?: string }>} */
async function read(fetch, page) {
  try {
    const response = await fetch(page, { signal: AbortSignal.timeout(PAGE_TIMEOUT_MS), headers: { accept: "text/html" } });
    return response.ok ? { text: await response.text() } : { error: `${page} answers ${response.status}` };
  } catch (error) {
    const cause = /** @type {any} */ (error);
    return { error: `${page} did not answer: ${cause?.cause?.code ?? cause?.message ?? cause}` };
  }
}

/** @type {import("./cli.mjs").Command} */
export const mcp = {
  use: "mcp",
  about: "Print how an AI client connects to the MCP server",
  options: ["url"],
  async run({ api }) {
    const address = `${api.url}/api/mcp`;
    const config = { mcpServers: { micaforge: { url: address } } };
    return {
      data: { url: address, config },
      text: [
        "Claude Code:",
        `  claude mcp add --transport http micaforge ${address}`,
        "",
        "Other clients:",
        JSON.stringify(config, null, 2).replace(/^/gm, "  "),
        "",
        "The client opens a browser for the sign-in. Without a browser, send the stored key:",
        `  claude mcp add --transport http micaforge ${address} --header "Authorization: Bearer $(${RUN} token)"`,
      ].join("\n"),
    };
  },
};

/** @type {import("./cli.mjs").Command} */
export const init = {
  use: "init [--dir <folder>] [--force]",
  about: "Install the skill that points coding agents to this command",
  options: ["dir"],
  switches: ["force"],
  async run({ values, on, cwd }) {
    const file = resolve(cwd, values.dir ?? ".claude/skills", "micaforge", "SKILL.md");
    const skill = await packaged("skill.md");
    const there = await readFile(file, "utf8").catch(() => undefined);
    if (there !== undefined && there !== skill && !on.has("force"))
      throw new CommandError(`${file} exists with other text. Run the command with --force to replace it.`, "exists");
    await mkdir(dirname(file), { recursive: true });
    await writeFile(file, skill);
    return { data: { status: "installed", file }, text: `The skill is in ${file}.` };
  },
};

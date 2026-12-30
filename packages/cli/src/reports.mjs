/** `report` and `get`: the numbers. */
import { UsageError } from "./args.mjs";
import { siteOf } from "./setup.mjs";
import { columns } from "./text.mjs";

/** The options that go to the Stats API as they are, with the API's names. */
const QUERY = {
  range: "range",
  start: "start",
  end: "end",
  compare: "compare",
  tz: "tz",
  audience: "audience",
  metrics: "metrics",
  dimensions: "dimensions",
  filters: "filters",
  having: "having",
  "order-by": "order_by",
  limit: "limit",
  goal: "goal",
};

/** @type {import("./cli.mjs").Command} */
export const report = {
  use: "report [--site <id or domain>] [--range 7d] [--metrics visitors,pageviews] [--dimensions pathname]",
  about: "One report: up to four dimensions and ten metrics",
  options: ["site", ...Object.keys(QUERY), "url"],
  needsKey: true,
  async run({ values, api }) {
    const site = await siteOf(api, values.site);
    const query = Object.fromEntries(Object.entries(QUERY).map(([option, name]) => [name, values[option]]));
    const data = await api.call("GET", "/api/stats/report", { query: { range: values.start ? undefined : "7d", ...clean(query), site: String(site.site_id) } });
    const rows = data.rows.map((/** @type {any} */ row) => [...row.dimensions, ...row.metrics]);
    // Without a dimension the totals are the report.
    const shown = rows.length || data.dimensions.length || !data.totals ? rows : [data.totals];
    return { data, text: shown.length ? columns([...data.dimensions, ...data.metrics], shown) : "No rows in this window." };
  },
};

/** @param {Record<string, string | undefined>} query */
const clean = (query) => Object.fromEntries(Object.entries(query).filter(([, value]) => value !== undefined));

/** @type {import("./cli.mjs").Command} */
export const get = {
  use: "get <path>",
  about: 'Read any GET endpoint of the API as JSON: get "/api/stats/pages?site=1&range=7d"',
  options: ["url"],
  words: 1,
  needsKey: true,
  async run({ words: [path], api }) {
    if (!path?.startsWith("/")) throw new UsageError("get needs a path that starts with /api/");
    const data = await api.call("GET", path);
    return { data, text: typeof data === "string" ? data : JSON.stringify(data, null, 2) };
  },
};

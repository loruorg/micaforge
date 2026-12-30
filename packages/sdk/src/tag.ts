/**
 * The tracker's script tag as an attribute map, for integrations that write the tag at build
 * time or on a server. One copy of the `data-*` rules for all of them.
 */
import { trimSlashes } from "./host.js";

export { trimSlashes };

/** The tracker plugins a site can turn on, by the names the core loads them under. */
export type PluginName = "vitals" | "errors" | "frustration" | "forms" | "track404" | "tags" | "copy";

export const PLUGIN_NAMES: readonly PluginName[] = [
  "vitals",
  "errors",
  "frustration",
  "forms",
  "track404",
  "tags",
  "copy",
];

/** The tracker's own settings, the `data-*` attributes of the script tag. */
export interface TrackerOptions {
  /** path globs never reported (`data-exclude`) */
  exclude?: string[];
  /** path globs reported as the glob itself (`data-mask`) */
  mask?: string[];
  /** `true` drops the whole query string; a list drops those parameters (`data-strip-query`) */
  stripQuery?: boolean | string[];
  /** percent of visitors to keep, 0-100 (`data-sample`) */
  sample?: number;
  /** send nothing when the browser sets Do Not Track (`data-respect-dnt`) */
  respectDnt?: boolean;
  /** treat the hash as part of the page (`data-hash`) */
  hash?: boolean;
  /** log every payload and report from localhost (`data-debug`) */
  debug?: boolean;
  /** report outbound link clicks (`data-outbound`), default on */
  outbound?: boolean;
  /** report file downloads (`data-downloads`), default on */
  downloads?: boolean;
  /** track scroll depth (`data-scroll`), default on */
  scroll?: boolean;
  /** track engagement time (`data-engagement`), default on */
  engagement?: boolean;
  /** your release name, sent with captured errors (`data-release`) */
  release?: string;
}

/** What a tag needs. */
export interface TagConfig {
  /** The numeric site id (`data-site`). Public. */
  siteKey?: number | string;
  /** Your Micaforge server, such as `https://analytics.example.com`. */
  host?: string;
  /** Where the tracker is loaded from. Default `<host>/mf.js`; set it when you proxy the script. */
  scriptSrc?: string;
  /** `false` when a router reports the pageviews: the tracker then leaves `history` alone. */
  spa?: boolean;
  plugins?: Partial<Record<PluginName, boolean>>;
  tracker?: TrackerOptions;
}

/**
 * The attributes of the tracker's `<script>`, or `null` without a site or a host.
 *
 * `data-spa="false"` is set when a router reports pageviews: the tracker otherwise patches
 * `history.pushState` itself, and both reporting one navigation would count it twice.
 */
export function tagAttributes(config: TagConfig): Record<string, string | boolean> | null {
  const site = String(config.siteKey ?? "").trim();
  const host = trimSlashes(String(config.host || ""));
  if (!/^\d+$/.test(site) || +site < 1 || !host) return null;
  const t = config.tracker || {};
  const attrs: Record<string, string | boolean | undefined> = {
    src: config.scriptSrc || host + "/mf.js",
    defer: true,
    "data-site": site,
    "data-host": host,
    "data-spa": config.spa === false ? "false" : undefined,
    "data-exclude": t.exclude && t.exclude.length ? t.exclude.join(",") : undefined,
    "data-mask": t.mask && t.mask.length ? t.mask.join(",") : undefined,
    "data-strip-query": t.stripQuery === true ? "true" : Array.isArray(t.stripQuery) && t.stripQuery.length ? t.stripQuery.join(",") : undefined,
    "data-sample": typeof t.sample == "number" && t.sample < 100 ? String(t.sample) : undefined,
    "data-respect-dnt": t.respectDnt ? "true" : undefined,
    "data-hash": t.hash ? "true" : undefined,
    "data-debug": t.debug ? "true" : undefined,
    "data-outbound": t.outbound === false ? "false" : undefined,
    "data-downloads": t.downloads === false ? "false" : undefined,
    "data-scroll": t.scroll === false ? "false" : undefined,
    "data-engagement": t.engagement === false ? "false" : undefined,
    "data-release": t.release || undefined,
  };
  for (const name of PLUGIN_NAMES) {
    const on = config.plugins ? config.plugins[name] : undefined;
    // vitals is on unless switched off; every other plugin is off unless switched on.
    const value = name == "vitals" ? (on === false ? "false" : undefined) : on ? "true" : undefined;
    attrs[name == "track404" ? "data-404" : "data-" + name] = value;
  }
  const out: Record<string, string | boolean> = {};
  for (const k of Object.keys(attrs)) if (attrs[k] !== undefined) out[k] = attrs[k] as string | boolean;
  return out;
}

/** `["errors"]`, `{ errors: true, vitals: false }` or nothing, as one map. Unknown names are dropped. */
export function normalisePlugins(plugins: PluginName[] | Partial<Record<PluginName, boolean>> | undefined): Partial<Record<PluginName, boolean>> {
  const out: Partial<Record<PluginName, boolean>> = {};
  if (Array.isArray(plugins)) {
    for (const p of plugins) if (PLUGIN_NAMES.includes(p)) out[p] = true;
  } else if (plugins && typeof plugins == "object") {
    for (const p of PLUGIN_NAMES) if (typeof plugins[p] == "boolean") out[p] = plugins[p];
  }
  return out;
}

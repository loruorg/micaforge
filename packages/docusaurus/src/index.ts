/**
 * `@micaforge/docusaurus`: Micaforge on every page of a Docusaurus site.
 *
 * ```js
 * export default {
 *   plugins: [["@micaforge/docusaurus", { siteKey: 1 }]],
 * };
 * ```
 */
import { fileURLToPath } from "node:url";
import { normalisePlugins, tagAttributes, type PluginName, type TrackerOptions } from "@micaforge/sdk/tag";

export type { PluginName, TrackerOptions } from "@micaforge/sdk/tag";

export interface PluginOptions {
  /** The numeric site id, from Settings > Tracking setup in Micaforge. */
  siteKey: number | string;
  /** Your Micaforge server. Default: the hosted service. */
  host?: string;
  /** Where the tracker is loaded from. Default `<host>/mf.js`; set it when you proxy the script. */
  scriptSrc?: string;
  /** Tracker plugins to turn on: `["track404", "copy"]`, or `{ vitals: false, copy: true }`. */
  plugins?: PluginName[] | Partial<Record<PluginName, boolean>>;
  /** The tracker's other `data-*` settings. */
  tracker?: TrackerOptions;
}

/** The part of Docusaurus's plugin contract that this plugin uses. */
export interface MicaforgePlugin {
  name: string;
  getClientModules(): string[];
  injectHtmlTags(): { headTags: { tagName: string; attributes: Record<string, string | boolean> }[] };
}

/** The tag's attributes. Throws when the options make no tag, so a typing error stops the build. */
export function attributes(options: PluginOptions): Record<string, string | boolean> {
  const tag = tagAttributes({
    ...options,
    host: options.host || "https://api.micaforge.com",
    plugins: normalisePlugins(options.plugins),
    // The client module reports page changes, after Docusaurus has set the new title.
    spa: false,
  });
  if (!tag) throw new Error('@micaforge/docusaurus: "siteKey" must be the numeric site id from Settings > Tracking setup in Micaforge.');
  return tag;
}

export default function micaforge(_context: unknown, options: PluginOptions): MicaforgePlugin {
  const tag = attributes(options);
  return {
    name: "@micaforge/docusaurus",
    getClientModules: () => [fileURLToPath(new URL("./client.js", import.meta.url))],
    injectHtmlTags: () => ({ headTags: [{ tagName: "script", attributes: tag }] }),
  };
}

export function validateOptions({ options }: { options: PluginOptions }): PluginOptions {
  attributes(options);
  return options;
}

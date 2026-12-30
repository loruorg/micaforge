/**
 * `@micaforge/astro`: Micaforge on every page of an Astro site.
 *
 * ```ts
 * export default defineConfig({
 *   integrations: [micaforge({ siteKey: 1 })],
 * });
 * ```
 */
import { normalisePlugins, tagAttributes, type PluginName, type TrackerOptions } from "@micaforge/sdk/tag";
import type { AstroIntegration } from "astro";
import { loader } from "./loader.js";

export type { PluginName, TrackerOptions } from "@micaforge/sdk/tag";

export interface MicaforgeOptions {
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
  /**
   * Report the crawler fetches of pages that a server renders. It needs an adapter, and the
   * site's ingest key in `MICAFORGE_INGEST_KEY`. Default false.
   */
  crawlers?: boolean;
}

export default function micaforge(options: MicaforgeOptions): AstroIntegration {
  const host = options.host || "https://api.micaforge.com";
  const tag = tagAttributes({ ...options, host, plugins: normalisePlugins(options.plugins), spa: false });
  if (!tag) throw new Error('@micaforge/astro: "siteKey" must be the numeric site id from Settings > Tracking setup in Micaforge.');

  return {
    name: "@micaforge/astro",
    hooks: {
      "astro:config:setup": ({ injectScript, addMiddleware, updateConfig }) => {
        injectScript("head-inline", loader(tag));
        if (!options.crawlers) return;
        updateConfig({
          vite: {
            define: { __MICAFORGE__: JSON.stringify({ host, siteId: Number(options.siteKey) }) },
            // Vite only replaces the constant in packages it bundles.
            ssr: { noExternal: ["@micaforge/astro"] },
          },
        });
        addMiddleware({ entrypoint: "@micaforge/astro/middleware", order: "pre" });
      },
    },
  };
}

# @micaforge/astro

[Micaforge](https://micaforge.com) for Astro and Starlight: cookieless web analytics on every page, and reports of the
AI crawlers, such as GPTBot and ClaudeBot, that fetch the pages your server renders.

Micaforge is open source web analytics. You need a site in the [hosted service](https://micaforge.com/app/), which has
a free plan, or in [your own Micaforge](https://github.com/loruorg/micaforge).

## Install

```sh
npm install @micaforge/astro
```

```js
// astro.config.mjs
import { defineConfig } from "astro/config";
import micaforge from "@micaforge/astro";

export default defineConfig({
  integrations: [micaforge({ siteKey: 1 })],
});
```

`siteKey` is the number in **Settings > Tracking setup** in Micaforge. It needs Astro 5 or later. The tracker sends
nothing from `localhost`, unless you set `tracker: { debug: true }`.

With `<ClientRouter />`, each page a reader opens counts, without a setting for it.

## AI crawlers

Crawlers do not run scripts. For pages that a server renders, set `crawlers: true` and put the site's ingest key in the
environment variable `MICAFORGE_INGEST_KEY` of the server. A static page runs no code on a server: use
[a Cloudflare Worker](https://micaforge.com/integrations/cloudflare/) or
[the access log](https://micaforge.com/docs/agents/shipping-server-logs/) there.

On Cloudflare, set the compatibility flag `nodejs_compat`.

## Options

| Option | Default | What it does |
| --- | --- | --- |
| `siteKey` | required | The site ID |
| `host` | `https://api.micaforge.com` | Your Micaforge server |
| `plugins` | Web Vitals only | `["track404", "forms", "tags", "copy", "errors", "frustration"]`, or `{ vitals: false, copy: true }` |
| `tracker` | | `exclude`, `mask`, `stripQuery`, `sample`, `respectDnt`, `hash`, `debug`, `outbound`, `downloads`, `scroll`, `engagement`, `release` |
| `scriptSrc` | `<host>/mf.js` | Where the tracker loads from. Set it when you proxy the script |
| `crawlers` | `false` | Report crawler fetches from the server |

[The guide](https://micaforge.com/integrations/astro/) has more. MIT licensed.

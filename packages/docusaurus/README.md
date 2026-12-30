# @micaforge/docusaurus

[Micaforge](https://micaforge.com) for Docusaurus 3: cookieless web analytics for your docs, with the visitors that
ChatGPT, Perplexity, Claude and Gemini send you in their own channel.

Micaforge is open source web analytics. You need a site in the [hosted service](https://micaforge.com/app/), which has
a free plan, or in [your own Micaforge](https://github.com/loruorg/micaforge).

## Install

```sh
npm install @micaforge/docusaurus
```

```js
// docusaurus.config.js
export default {
  plugins: [["@micaforge/docusaurus", { siteKey: 1, plugins: ["track404", "copy"] }]],
};
```

`siteKey` is the number in **Settings > Tracking setup** in Micaforge. The tracker sends nothing from `localhost`,
unless you set `tracker: { debug: true }`.

Docusaurus changes pages in the browser. The plugin counts each new page after its title is in place, and does not
count a jump to a heading.

## Options

| Option | Default | What it does |
| --- | --- | --- |
| `siteKey` | required | The site ID |
| `host` | `https://api.micaforge.com` | Your Micaforge server |
| `plugins` | Web Vitals only | `["track404", "forms", "tags", "copy", "errors", "frustration"]`, or `{ vitals: false, copy: true }` |
| `tracker` | | `exclude`, `mask`, `stripQuery`, `sample`, `respectDnt`, `hash`, `debug`, `outbound`, `downloads`, `scroll`, `engagement`, `release` |
| `scriptSrc` | `<host>/mf.js` | Where the tracker loads from. Set it when you proxy the script |

Crawlers do not run scripts. To see which docs GPTBot and ClaudeBot read, use
[a Cloudflare Worker](https://micaforge.com/integrations/cloudflare/) or
[the access log](https://micaforge.com/docs/agents/shipping-server-logs/).

[The guide](https://micaforge.com/integrations/docusaurus/) has more. MIT licensed.

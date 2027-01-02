# Micaforge

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-loruorg-micaforge-c0b62dda/badge.svg)](https://www.tensorblock.co/mcp/servers/github-loruorg-micaforge-c0b62dda)

Open-source, cookieless web and product analytics that counts AI crawlers and AI answers
next to your human visitors.

A growing share of the traffic to a documentation site, a changelog or a developer blog is
AI. Some of it is crawlers that collect training or retrieval data. Some is people who
arrive already knowing what the page said, because an AI answer summarised it for them.
Most analytics tools throw the crawlers away as "bots". Micaforge
names the agent, records what it fetched, and puts that next to the human numbers.

## Key facts

- What it is: Micaforge is open-source, cookieless web analytics that counts people, AI
  crawlers and visits from AI answers for small software teams.
- Main difference: For each page you see how often AI crawlers fetched it and how many
  people came to it from an AI answer.
- Price: The free hosted plan has 10,000 events a month and 2 sites, with no credit card.
  Paid plans start at $19 a month. Every plan has every feature, and AI crawler hits are
  free.
- Self-hosting: Free under AGPL-3.0, with every feature. It runs on one server with
  Docker.
- How to start: Sign in with your email at https://micaforge.com/app/, add your site and
  paste one script tag. A coding agent runs npx -y @micaforge/cli instructions.

## The Citation Gap

For every URL, Micaforge holds two numbers side by side: how often AI agents fetched it, and
how many people arrived at it from an answer engine such as ChatGPT, Perplexity or Gemini.
The ratio between those two is the Citation Gap. A page with a wide gap is crawled
constantly and never gets a reader back.

## Status

The data model, the HTTP surface and the
tracker payload are in [`docs/CONTRACT.md`](docs/CONTRACT.md). Each tag publishes
signed multi-architecture images and the npm packages (see
[`.github/workflows/release.yml`](.github/workflows/release.yml)). What changed
is in the [release notes](https://github.com/loruorg/micaforge/releases).

## Hosted

The hosted service is at [micaforge.com](https://micaforge.com): a free plan of
10,000 events a month, and paid plans from $19 a month
([pricing](https://micaforge.com/pricing)). Every plan has every feature, and
AI crawler, agent and bot hits are free. Self-hosting stays free and complete.

## What it is for

### Standard analytics

Sessions, unique visitors, pageviews, bounce rate, session duration, real time. Pages with
entries, exits, scroll depth, engagement time and the code blocks people copy. Referrers and
channel attribution, UTM campaigns, geography down to city, device, browser and OS. Custom
events with JSON properties, goals, funnels, user journeys, retention cohorts, session
replay, error tracking, Core Web Vitals. Per-visitor profiles, `identify()`, saved segments,
custom dashboards, feature flags and A/B experiments. Organisations, teams, roles, public
and private shared dashboards and README badges, an API with keys, CSV and PDF export, imports
from Google Analytics, Plausible, Umami, PostHog and Simple Analytics, scheduled reports and alerts.

### AI traffic

Agent traffic classified by operator and by purpose (training, retrieval, search indexing or
evaluation) and verified against the address ranges those operators publish. Crawl coverage,
crawl frequency and freshness gap per URL, and what agents read: HTML, Markdown or
`llms.txt`. Answer-engine referrals as a top-level acquisition channel next to Search and
Social, with the same conversion reporting. The Citation Gap report. A policy audit that
reads your own `robots.txt` and `llms.txt` and tells you which agents obeyed them and which
did not. Content decay detection: pages whose human traffic fell while agent traffic held.
An MCP server lets an agent query your analytics: multi-dimension reports, funnels,
realtime, the site's own data schema and ready-made analysis prompts, over HTTP with OAuth
or a key, or over stdio through `@micaforge/mcp`. It can record its own calls in its MCP
server analytics.

### Privacy

No cookies, and no persistent identifier. A visitor is a daily-rotating salted hash, the
salt is discarded after 48 hours, and no raw IP address is ever stored on a human event row.
By default, a self-hosted install sends no visitor data outside the machine, and locations come
from a database on disk. [Every outbound
call](https://micaforge.com/docs/privacy/gdpr#processors-and-transfers) is listed in the docs.

## Coding agents

`npx -y @micaforge/cli instructions` prints the whole setup as commands: account, script tag,
crawler feed, check, reports and MCP. The same guide is
[on the site](https://micaforge.com/docs/getting-started/coding-agents/), and each page there has
a Markdown copy (`/pricing/` is `/pricing.md`).

## Self-hosting

One machine, five containers, about ten minutes. The stack is tuned for a 4 GB VPS with two
vCPUs.

You need Docker with the Compose v2 plugin, `openssl`, and a domain whose DNS already points
at the machine if you want HTTPS. The server and the web app are built inside Docker.

```sh
git clone https://github.com/loruorg/micaforge
cd micaforge
./install.sh --domain analytics.example.com --email you@example.com
```

The installer checks the machine, generates the three secrets with `openssl`, writes `.env`,
pulls the store images, builds the server and web images, starts everything, waits until it
reports healthy, and prints your dashboard address and tracking snippet. With no arguments
it asks for the values. `--no-tls` serves plain HTTP on port 80 for a laptop (add
`--public-url https://...` behind your own TLS proxy). `--version <tag>` pulls a published
release instead of compiling.

You do not run migrations. The server carries its Postgres migrations inside the binary and
converges the ClickHouse schema on boot.

There are no passwords. You sign in with a six-digit code sent to your address,
and the first account to sign in owns the install. Until a mail transport is
configured (`MICAFORGE_CLOUDFLARE_EMAIL_TOKEN` and `MICAFORGE_CLOUDFLARE_ACCOUNT_ID`,
or `MICAFORGE_SMTP_URL`), print the code on the host instead:

```sh
docker compose exec micaforge micaforge-server sign-in-code you@example.com
```

Then:

```sh
./backup.sh --keep 14      # pg_dump plus a ClickHouse partition freeze
./update.sh                # dump, pull, rebuild, restart, with a rollback note
docker compose logs -f micaforge
```

Every setting is in [`.env.example`](.env.example): each variable, what reads it, whether it
is required, and what happens when it is not set.

### Tracking

```html
<script
  defer
  data-site="1"
  data-host="https://analytics.example.com"
  src="https://analytics.example.com/mf.js"
></script>
```

The script is under 3 KB gzipped, has no dependencies, sets no cookies and cannot throw an
exception into your page. It sends a pageview immediately, follows client-side navigation,
and reports outbound clicks and file downloads. See [`packages/sdk`](packages/sdk) for the
npm package, the framework wrappers, and the queue snippet that lets you call `micaforge()`
before the script has loaded.

### Counting AI crawlers

Crawlers do not run JavaScript, so with the snippet alone the agent screen stays empty.

Agent traffic comes from the access log of the server that serves your site. Micaforge takes
those hits at `POST /api/log/edge`, signed with the site's ingest key. `micaforge-shipper`,
in [`packages/sdk-server`](packages/sdk-server), follows an nginx, Apache or Caddy log and
does the signing. The setup screen in the dashboard prints the command with your site id and
key filled in. The Caddy in this stack fronts the analytics host, not your site, so it keeps
no access log.

## Architecture

```
   browser  ─┐                                    ┌─ Postgres 17
             │                                    │  identity, sites, goals,
   mf.js ────┤                                    │  dashboards, keys, jobs
             │                                    │
             ├──▶  Caddy  ──▶  micaforge  ────────┼─ ClickHouse
             │     TLS         one Rust binary    │  events, agent_events,
   shipper ──┘     proxy       axum + workers     │  replays, errors, page_index
   (your site's    web app                        │
    access log)                                   └─ Valkey
                                                     salts, rate limits,
                                                     the live counter
```

`apps/backend` is a Cargo workspace that builds a single executable: the HTTP API, the
ingest path, the tracker file and the background workers, all in one process. It is written
in Rust because ingest is write-heavy and has to stay cheap on a small machine.

ClickHouse holds the events, because an append-only event stream suits a column store.
Postgres holds identity and configuration. It is off the ingest path, so a Postgres stall
degrades the dashboard without stopping collection. Valkey holds only what is allowed to
disappear: the daily visitor salt, rate-limit counters and the live gauge. Redis also works,
but Valkey is its BSD-licensed fork and Redis is no longer under an OSI-approved licence.

`apps/web` is Astro. The marketing pages and docs are static, and the dashboard is one React
island under `/app`. The web image is Caddy with the built files inside it. It serves them
and proxies `/api` and `/mf.js` to the server, on one origin, so the same image works on
every domain.

`packages/sdk` is the tracker, written in TypeScript and bundled to a dependency-free IIFE,
with a typed npm package and wrappers for React, Next, Vue and Svelte. The build fails if it
is over 3 KB gzipped. Beside it: [`packages/nuxt`](packages/nuxt),
[`packages/astro`](packages/astro) and [`packages/docusaurus`](packages/docusaurus), which add
the tag to those frameworks;
[`packages/sdk-swift`](packages/sdk-swift), the Swift SDK for Apple platforms, which Swift
Package Manager adds from this repository's URL through the root `Package.swift`; and
[`packages/devtools`](packages/devtools), a development overlay that shows what the tracker
sends and why it did not send the rest.

Full schemas, the API surface and the route map are in
[`docs/CONTRACT.md`](docs/CONTRACT.md). What the product is for and who it is for are in
[`PRODUCT.md`](PRODUCT.md). Both are authoritative and kept current with the code.

## Star History

<a href="https://gitdebt.com/loruorg/micaforge?ref=readme">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.gitdebt.com/api/repos/loruorg/micaforge/chart.svg?theme=dark&animate=1" />
    <img alt="Cumulative GitHub stars for loruorg/micaforge over time" src="https://api.gitdebt.com/api/repos/loruorg/micaforge/chart.svg?theme=light&animate=1" />
  </picture>
</a>

## Contributors

<a href="https://gitdebt.com/loruorg/micaforge?ref=readme">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.gitdebt.com/api/repos/loruorg/micaforge/stats/contributors.svg?theme=dark&animate=1" />
    <img alt="Everyone who has landed commits in loruorg/micaforge, ranked by commit count" src="https://api.gitdebt.com/api/repos/loruorg/micaforge/stats/contributors.svg?theme=light&animate=1" />
  </picture>
</a>

## Licence

- The server, the dashboard and everything you run are AGPL-3.0-only. If you run a modified
  Micaforge as a service, the modifications are owed back. See [`LICENSE`](LICENSE).
- The SDKs and the tracker are MIT. These are the parts you embed in your own site or app
  (`packages/sdk`, `sdk-server`, `nuxt`, `astro`, `docusaurus`, `sdk-swift`, `devtools`), so the AGPL does not
  reach your code. See [`packages/sdk/LICENSE`](packages/sdk/LICENSE).

The self-hosted build has every feature. There is no reduced community edition.

## Contributing

Contributions are welcome. Read [`CONTRACT.md`](docs/CONTRACT.md) first. Every crate, page
and package is built against it, and a change that deviates from it must update it in the
same commit.

Getting a development environment up:

```sh
pnpm install
docker compose -f docker-compose.dev.yml up -d     # the three stores, on localhost
cargo run --manifest-path apps/backend/Cargo.toml -p micaforge-server
pnpm dev
```

The dev compose file publishes Postgres, ClickHouse and Valkey on 127.0.0.1 with
a development password, and section 10 of `.env.example` is the matching
configuration block.

`apps/web/scripts/subset-fonts.py` cuts the web fonts. Run it by hand after a font
update, or when CSS asks for a weight below 400 or a new OpenType feature.

[`CONTRIBUTING.md`](CONTRIBUTING.md) covers the rest. Do not open a public issue for a
security problem: follow [`SECURITY.md`](SECURITY.md).

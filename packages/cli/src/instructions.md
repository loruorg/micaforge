# Micaforge: for coding agents

`npx -y @micaforge/cli` sets up Micaforge and reads the numbers. No command asks a question: a
missing value is an error that names the option. Add `--json` to any command for one JSON object
on stdout. Exit codes are 0 for done, 1 for failed or incomplete, and 2 for a wrong command line.

## What only a person does

- Read the six-digit sign-in code from the mailbox, unless you can read that mailbox.
- Pay for a plan. The free plan has every feature and needs no credit card.
- Agree to a deploy, when the project asks for that.

## 1. Account, site and key

Ask the person which email address to use. Then:

```sh
npx -y @micaforge/cli signup --email you@example.com --site example.com
```

The server mails a code that works for 10 minutes. Run the same command with it:

```sh
npx -y @micaforge/cli signup --email you@example.com --site example.com --code 123456
```

This makes the account when there is none, adds the site, stores an API key in
`~/.config/micaforge/credentials.json` and prints the script tag with the site id. An account with
two-factor sign-in also needs `--totp`. When a person already made an API key
under **Your account**, **API keys**, store that one:

```sh
printf %s "$KEY" | npx -y @micaforge/cli login --key -
```

In CI, set `MICAFORGE_API_KEY` in place of the stored key. For a self-hosted install, add
`--url https://analytics.example.com` to the first command. The later ones remember it.

## 2. Count people

Put the printed tag before `</head>` in the template that every page uses:

```html
<script defer data-site="1" src="https://api.micaforge.com/mf.js"></script>
```

In a project with a bundler you can use the package, and not the tag as well:

```sh
npm install @micaforge/sdk
```

```ts
import { init, track } from "@micaforge/sdk";

init({ site: 1, host: "https://api.micaforge.com" });
track("signup", { plan: "pro" });
```

A site id is public. The tracker sends nothing from `localhost`, and a headless browser counts as
a bot, so your own test visit does not show as a person.

## 3. Count AI crawlers

GPTBot, ClaudeBot and the others run no script. Their requests come from the server, signed with
the site's ingest key. Add this option to the second `signup` command to write the key to a file:

```sh
--ingest-key-file ./ingest.key
```

The file is a secret. Keep it on the server and out of git. Then send the access log:

```sh
npx --yes --package=@micaforge/sdk-server micaforge-shipper \
  --host https://api.micaforge.com --site 1 --key-file ./ingest.key \
  /var/log/nginx/access.log
```

For Express, Fastify, Hono, Next.js and Workers there is a middleware, and Vercel has a log drain:
[shipping server logs](https://micaforge.com/docs/agents/shipping-server-logs.md).

## 4. Check the setup

```sh
npx -y @micaforge/cli check --site example.com
```

It looks for the tag in the page, for visits and for crawler requests. Each missing part has its
fix in the next line, and the exit code stays 1 until all three are there.

## 5. Read the numbers

```sh
npx -y @micaforge/cli report --site example.com --range 7d --metrics visitors,pageviews --dimensions channel
npx -y @micaforge/cli get "/api/citation-gap?site=1&range=30d"
```

`report` takes up to four dimensions and ten metrics. `get` reads any endpoint of the
[Stats API](https://micaforge.com/docs/api/stats-api.md). Both use the stored key.

## 6. MCP

The MCP server at `https://api.micaforge.com/api/mcp` has the same reports as tools, and can make
goals, annotations, feature flags and short links. This command prints the setup for your client:

```sh
npx -y @micaforge/cli mcp
```

The client opens a browser for the sign-in, or sends the stored key as a bearer token. The tools
are in [MCP server](https://micaforge.com/docs/api/mcp-server.md).

## 7. For the next agent

```sh
npx -y @micaforge/cli init
```

It writes a short skill to `.claude/skills/micaforge/SKILL.md` that points to this guide.

Every page of the site has a Markdown copy (`/pricing/` is `/pricing.md`), and
[llms.txt](https://micaforge.com/llms.txt) lists the main ones.

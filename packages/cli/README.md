# @micaforge/cli

Set up [Micaforge](https://micaforge.com) from a terminal or a coding agent. Micaforge is
open-source web analytics without cookies. It counts people with a script tag and AI crawlers from
your server, and compares both for each page.

```sh
npx -y @micaforge/cli signup --email you@example.com --site example.com
npx -y @micaforge/cli signup --email you@example.com --site example.com --code 123456
npx -y @micaforge/cli check --site example.com
```

The first command mails a six-digit code. The second makes a free account, adds the site, stores an
API key and prints the script tag. The third says what works and what is still missing.

- `report` and `get` read the numbers, `mcp` prints how an AI client connects, and `init` installs a
  skill that points coding agents here.
- No command asks a question. Each takes `--json`.
- For a self-hosted install, add `--url https://analytics.example.com`.
- No dependencies. Node 20 or later.

Coding agents: run `npx -y @micaforge/cli instructions`. The same guide is at
[micaforge.com/docs/getting-started/coding-agents](https://micaforge.com/docs/getting-started/coding-agents/).

The API key is in `~/.config/micaforge/credentials.json`, which only you can read. In CI, set
`MICAFORGE_API_KEY` and, for another install, `MICAFORGE_URL`.

MIT.

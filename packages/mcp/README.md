# @micaforge/mcp

The Micaforge MCP server for a client that can only start a local process.

Micaforge serves MCP over HTTP at `/api/mcp`. Most clients connect to that address directly,
with OAuth or an API key (see the [MCP server docs](https://micaforge.com/docs/api/mcp-server)).
A client that speaks only stdio runs `micaforge-mcp` instead. It reads JSON-RPC messages on
stdin, sends each one to `/api/mcp`, and writes each answer on stdout.

- No dependencies. Node 20 or later.
- MIT.

## Use it

You need your Micaforge address and an API key with the `stats:read` scope (add
`manage:write` for the write tools). Make the key in **Settings, API keys**.

```json
{
  "mcpServers": {
    "micaforge": {
      "command": "npx",
      "args": ["-y", "@micaforge/mcp"],
      "env": {
        "MICAFORGE_URL": "https://analytics.example.com",
        "MICAFORGE_API_KEY": "mfg_..."
      }
    }
  }
}
```

| Variable | Value |
| --- | --- |
| `MICAFORGE_URL` | Your Micaforge address. The endpoint itself (`…/api/mcp`) also works. |
| `MICAFORGE_API_KEY` | An API key, `mfg_…`. |

Without both, it writes one line to stderr and exits with code 1.

## What it does

- Sends each message (a request, a notification or a batch) to `/api/mcp` as it was read,
  with `Authorization: Bearer <key>`.
- Keeps the `Mcp-Session-Id` that `initialize` returns and the protocol revision it
  negotiated, and sends both on every later request.
- Writes JSON answers and streamed (`text/event-stream`) answers to stdout, one message per
  line. A notification gets no answer.
- Passes errors through. A JSON-RPC error from the server arrives unchanged. A failure with no
  JSON-RPC body becomes a JSON-RPC error for each request in the message: `-32001` when the
  key is refused (HTTP 401 or 403), `-32603` for any other HTTP status, a network fault or a
  request that takes longer than 60 seconds. `error.data.status` is the HTTP status when
  there is one.
- Writes its own messages to stderr only.
- Exits when stdin closes, after every request already sent has its answer.

## What it does not do

- It does not do OAuth. Use an API key, or connect the client to `/api/mcp` directly.
- It does not retry, cache or store anything on disk.
- It does not change a message. The tools, their arguments and their answers are the
  server's.

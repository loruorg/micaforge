import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { describe, it } from "node:test";

import { endpointOf, errorReply, isReply, modernHeaders, requestIds, sseMessages } from "../src/bridge.mjs";

const BIN = fileURLToPath(new URL("../bin/micaforge-mcp.mjs", import.meta.url));
const KEY = "mfg_test_key";

/**
 * A fake Micaforge: records every request and answers with `handler`.
 *
 * @param {(request: { headers: Record<string, any>, body: any, url: string }, res: import("node:http").ServerResponse) => void} handler
 */
async function fake(handler) {
  /** @type {Array<{ method: string, url: string, headers: Record<string, any>, body: any }>} */
  const requests = [];
  const server = createServer(async (req, res) => {
    let text = "";
    for await (const chunk of req) text += chunk;
    const request = { method: req.method ?? "", url: req.url ?? "", headers: req.headers, body: text ? JSON.parse(text) : undefined };
    requests.push(request);
    handler(request, res);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(undefined)));
  const address = server.address();
  const port = typeof address == "object" && address ? address.port : 0;
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    close: () =>
      new Promise((resolve) => {
        server.closeAllConnections();
        server.close(() => resolve(undefined));
      }),
  };
}

/** A small MCP server: a session on `initialize`, 202 for notifications, an echo otherwise. */
function mcp(/** @type {any} */ request, /** @type {import("node:http").ServerResponse} */ res) {
  const answer = (/** @type {any} */ item) => {
    if (item.id === undefined) return undefined;
    if (item.method === "initialize") {
      return {
        jsonrpc: "2.0",
        id: item.id,
        result: { protocolVersion: "2025-11-25", capabilities: { tools: {} }, serverInfo: { name: "micaforge" } },
      };
    }
    return {
      jsonrpc: "2.0",
      id: item.id,
      result: {
        method: item.method,
        session: request.headers["mcp-session-id"] ?? null,
        protocol: request.headers["mcp-protocol-version"] ?? null,
      },
    };
  };
  const body = Array.isArray(request.body)
    ? request.body.map(answer).filter(Boolean)
    : answer(request.body);
  if (!body || (Array.isArray(body) && !body.length)) {
    res.writeHead(202).end();
    return;
  }
  const headers = { "content-type": "application/json" };
  const opens = (Array.isArray(request.body) ? request.body : [request.body]).some((m) => m.method === "initialize");
  if (opens) headers["mcp-session-id"] = "sess-1";
  res.writeHead(200, headers).end(JSON.stringify(body));
}

/**
 * Run the launcher with these stdin lines and these settings, until it exits.
 *
 * @param {unknown[]} lines objects are sent as JSON, strings as they are
 * @param {Record<string, string>} env
 */
async function launch(lines, env) {
  const child = spawn(process.execPath, [BIN], {
    env: { PATH: process.env.PATH ?? "", ...env },
    stdio: ["pipe", "pipe", "pipe"],
  });
  let stdout = "";
  let stderr = "";
  child.stdout.on("data", (chunk) => (stdout += chunk));
  child.stderr.on("data", (chunk) => (stderr += chunk));
  for (const line of lines) child.stdin.write(`${typeof line == "string" ? line : JSON.stringify(line)}\n`);
  child.stdin.end();
  const code = await new Promise((resolve) => child.on("close", resolve));
  const messages = stdout
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  return { code, messages, stderr };
}

const initialize = {
  jsonrpc: "2.0",
  id: 1,
  method: "initialize",
  params: { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "test", version: "1" } },
};
const initialized = { jsonrpc: "2.0", method: "notifications/initialized" };
const call = (id, name = "list_sites") => ({ jsonrpc: "2.0", id, method: "tools/call", params: { name, arguments: {} } });

describe("the launcher against a server", () => {
  it("opens a session on initialize and sends it, with the revision, on every later request", async () => {
    const server = await fake(mcp);
    try {
      const { code, messages, stderr } = await launch([initialize, initialized, call(2)], {
        MICAFORGE_URL: `${server.url}/`,
        MICAFORGE_API_KEY: KEY,
      });
      assert.equal(code, 0, stderr);
      assert.deepEqual(
        messages.map((m) => m.id),
        [1, 2],
      );
      assert.equal(messages[0].result.protocolVersion, "2025-11-25");
      assert.deepEqual(messages[1].result, { method: "tools/call", session: "sess-1", protocol: "2025-11-25" });

      assert.equal(server.requests.length, 3);
      for (const request of server.requests) {
        assert.equal(request.method, "POST");
        assert.equal(request.url, "/api/mcp");
        assert.equal(request.headers.authorization, `Bearer ${KEY}`);
        assert.equal(request.headers["content-type"], "application/json");
        assert.match(request.headers.accept, /application\/json/);
        assert.match(request.headers.accept, /text\/event-stream/);
      }
      const opening = server.requests.find((r) => r.body.method === "initialize");
      assert.equal(opening?.headers["mcp-session-id"], undefined);
      assert.equal(opening?.headers["mcp-protocol-version"], undefined);
      for (const later of server.requests.filter((r) => r.body.method !== "initialize")) {
        assert.equal(later.headers["mcp-session-id"], "sess-1");
        assert.equal(later.headers["mcp-protocol-version"], "2025-11-25");
      }
    } finally {
      await server.close();
    }
  });

  it("sends a batch as one request and writes the answer as one line", async () => {
    const server = await fake(mcp);
    try {
      const batch = [call(3), call(4, "get_overview"), initialized];
      const { code, messages } = await launch([batch], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.equal(code, 0);
      assert.equal(messages.length, 1);
      assert.deepEqual(
        messages[0].map((m) => m.id),
        [3, 4],
      );
      assert.equal(server.requests.length, 1);
      assert.deepEqual(server.requests[0].body, batch);
    } finally {
      await server.close();
    }
  });

  it("writes nothing for a notification", async () => {
    const server = await fake(mcp);
    try {
      const { code, messages } = await launch([initialized], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.equal(code, 0);
      assert.deepEqual(messages, []);
      assert.equal(server.requests.length, 1);
    } finally {
      await server.close();
    }
  });

  it("writes each message of a streamed answer", async () => {
    const server = await fake((request, res) => {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write(": opened\n\n");
      res.write(
        `event: message\r\ndata: ${JSON.stringify({ jsonrpc: "2.0", method: "notifications/progress", params: { progress: 1 } })}\r\n\r\n`,
      );
      const result = JSON.stringify({ jsonrpc: "2.0", id: request.body.id, result: { ok: true } });
      res.write(`data: ${result.slice(0, 10)}`);
      res.end(`${result.slice(10)}\n\n`);
    });
    try {
      const { code, messages } = await launch([call(5)], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.equal(code, 0);
      assert.deepEqual(messages, [
        { jsonrpc: "2.0", method: "notifications/progress", params: { progress: 1 } },
        { jsonrpc: "2.0", id: 5, result: { ok: true } },
      ]);
    } finally {
      await server.close();
    }
  });

  it("answers each request with -32001 when the key is refused", async () => {
    const server = await fake((_request, res) => {
      res
        .writeHead(401, { "content-type": "application/json", "www-authenticate": "Bearer" })
        .end(JSON.stringify({ error: { code: "unauthorized", message: "the MCP endpoint takes an API key" } }));
    });
    try {
      const { code, messages, stderr } = await launch([call(7), [call(8), call(9), initialized], initialized], {
        MICAFORGE_URL: server.url,
        MICAFORGE_API_KEY: KEY,
      });
      assert.equal(code, 0);
      assert.equal(messages.length, 2, "the notification alone gets no answer");
      const single = messages.find((m) => !Array.isArray(m));
      const batch = messages.find((m) => Array.isArray(m));
      assert.equal(single.id, 7);
      assert.equal(single.error.code, -32001);
      assert.deepEqual(single.error.data, { status: 401 });
      assert.match(single.error.message, /MICAFORGE_API_KEY/);
      assert.match(single.error.message, /takes an API key/);
      assert.deepEqual(
        batch.map((m) => [m.id, m.error.code]),
        [
          [8, -32001],
          [9, -32001],
        ],
      );
      assert.match(stderr, /HTTP 401/);
    } finally {
      await server.close();
    }
  });

  it("passes a JSON-RPC error body through unchanged", async () => {
    const reply = { jsonrpc: "2.0", id: 3, error: { code: -32600, message: "unsupported protocol version" } };
    const server = await fake((_request, res) => {
      res.writeHead(400, { "content-type": "application/json" }).end(JSON.stringify(reply));
    });
    try {
      const { messages } = await launch([call(3)], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.deepEqual(messages, [reply]);
    } finally {
      await server.close();
    }
  });

  it("answers a server failure with -32603 and the status", async () => {
    const server = await fake((_request, res) => {
      res.writeHead(502, { "content-type": "text/plain" }).end("bad gateway");
    });
    try {
      const { messages } = await launch([call(11)], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.equal(messages.length, 1);
      assert.equal(messages[0].id, 11);
      assert.equal(messages[0].error.code, -32603);
      assert.deepEqual(messages[0].error.data, { status: 502 });
      assert.match(messages[0].error.message, /HTTP 502/);
    } finally {
      await server.close();
    }
  });

  it("answers each request with -32603 when the server cannot be reached", async () => {
    const server = await fake(mcp);
    const url = server.url;
    await server.close();
    const { code, messages } = await launch([call(12), initialized], { MICAFORGE_URL: url, MICAFORGE_API_KEY: KEY });
    assert.equal(code, 0);
    assert.equal(messages.length, 1);
    assert.equal(messages[0].id, 12);
    assert.equal(messages[0].error.code, -32603);
    assert.match(messages[0].error.message, /could not reach Micaforge/);
    assert.equal(messages[0].error.data, undefined);
  });

  it("answers a line that is not JSON with a parse error and goes on", async () => {
    const server = await fake(mcp);
    try {
      const { messages } = await launch(["{not json", call(13)], { MICAFORGE_URL: server.url, MICAFORGE_API_KEY: KEY });
      assert.equal(messages.length, 2);
      const parse = messages.find((m) => m.id === null);
      assert.equal(parse.error.code, -32700);
      assert.equal(messages.find((m) => m.id === 13).result.method, "tools/call");
      assert.equal(server.requests.length, 1);
    } finally {
      await server.close();
    }
  });

  it("stops at once without its two settings", async () => {
    const noKey = await launch([call(1)], { MICAFORGE_URL: "https://analytics.example.com" });
    assert.equal(noKey.code, 1);
    assert.deepEqual(noKey.messages, []);
    assert.match(noKey.stderr, /MICAFORGE_API_KEY/);
    assert.doesNotMatch(noKey.stderr, /MICAFORGE_URL/);

    const noUrl = await launch([call(1)], { MICAFORGE_API_KEY: KEY });
    assert.equal(noUrl.code, 1);
    assert.match(noUrl.stderr, /MICAFORGE_URL/);

    const badUrl = await launch([call(1)], { MICAFORGE_URL: "ftp://analytics.example.com", MICAFORGE_API_KEY: KEY });
    assert.equal(badUrl.code, 1);
    assert.match(badUrl.stderr, /MICAFORGE_URL/);
  });
});

describe("the parts", () => {
  it("finds the endpoint from the address or the endpoint itself", () => {
    assert.equal(endpointOf("https://a.example.com"), "https://a.example.com/api/mcp");
    assert.equal(endpointOf(" https://a.example.com/ "), "https://a.example.com/api/mcp");
    assert.equal(endpointOf("https://a.example.com/api/mcp/"), "https://a.example.com/api/mcp");
    assert.equal(endpointOf("http://127.0.0.1:8080/micaforge"), "http://127.0.0.1:8080/micaforge/api/mcp");
    assert.equal(endpointOf("https://a.example.com/?x=1#y"), "https://a.example.com/api/mcp");
    assert.equal(endpointOf("ftp://a.example.com"), null);
    assert.equal(endpointOf("not a url"), null);
    assert.equal(endpointOf(""), null);
    assert.equal(endpointOf(undefined), null);
  });

  it("answers requests and never notifications", () => {
    assert.deepEqual(requestIds([call(1), initialized, { jsonrpc: "2.0", id: 2, result: {} }]), [1]);
    assert.equal(errorReply(initialized, -32603, "x"), null);
    assert.deepEqual(errorReply(call("a"), -32603, "x", 500), {
      jsonrpc: "2.0",
      id: "a",
      error: { code: -32603, message: "x", data: { status: 500 } },
    });
    assert.deepEqual(errorReply([call(1)], -32001, "y"), [{ jsonrpc: "2.0", id: 1, error: { code: -32001, message: "y" } }]);
  });

  it("knows a JSON-RPC answer from an error envelope", () => {
    assert.equal(isReply({ jsonrpc: "2.0", id: 1, result: {} }), true);
    assert.equal(isReply([{ jsonrpc: "2.0", id: 1, error: { code: 1, message: "" } }]), true);
    assert.equal(isReply({ error: { code: "unauthorized", message: "no" } }), false);
    assert.equal(isReply([]), false);
    assert.equal(isReply(undefined), false);
  });

  it("reads events split across chunks and lines", async () => {
    const encoder = new TextEncoder();
    async function* chunks() {
      yield encoder.encode("data: {\"a\":");
      yield encoder.encode("1}\r\n\r\n: comment\n");
      yield encoder.encode("data: line one\ndata: line two\n\ndata: tail");
    }
    const seen = [];
    for await (const data of sseMessages(chunks())) seen.push(data);
    assert.deepEqual(seen, ['{"a":1}', "line one\nline two", "tail"]);
  });
});

describe("the 2026-07-28 revision", () => {
  const speak = (/** @type {string} */ method, /** @type {any} */ params) => ({
    jsonrpc: "2.0",
    id: 1,
    method,
    params: { ...params, _meta: { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } },
  });

  it("repeats the fields of the message as headers", () => {
    assert.deepEqual(modernHeaders(speak("tools/call", { name: "list_sites" })), {
      "mcp-protocol-version": "2026-07-28",
      "mcp-method": "tools/call",
      "mcp-name": "list_sites",
    });
    assert.deepEqual(modernHeaders(speak("server/discover", {})), { "mcp-protocol-version": "2026-07-28", "mcp-method": "server/discover" });
    const uri = "micaforge://é";
    assert.equal(modernHeaders(speak("resources/read", { uri }))?.["mcp-name"], `=?base64?${Buffer.from(uri).toString("base64")}?=`);
  });

  it("leaves the older revisions alone", () => {
    assert.equal(modernHeaders({ jsonrpc: "2.0", id: 1, method: "tools/list" }), null);
    assert.equal(modernHeaders([speak("tools/list", {})]), null);
  });
});

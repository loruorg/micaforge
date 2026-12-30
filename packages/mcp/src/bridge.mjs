/**
 * The Micaforge MCP server, for a client that speaks only stdio.
 *
 * Micaforge serves MCP at `POST /api/mcp` (Streamable HTTP). A client that can only start
 * a local process and talk to it over stdin and stdout runs this instead: every JSON-RPC
 * message it reads on stdin goes to `/api/mcp` unchanged, and every answer comes back on
 * stdout, one message per line.
 *
 * # What it keeps
 *
 * The `Mcp-Session-Id` that `initialize` answers with, and the negotiated protocol revision,
 * both sent on every later request. Nothing else: no cache, no retries, no state on disk.
 * A client of the 2026-07-28 revision has no session: each message says which revision it
 * speaks, and this repeats that in the headers that revision asks for.
 *
 * # Errors pass through
 *
 * A JSON-RPC error from the server reaches the client as the server wrote it. A failure
 * that has no JSON-RPC body (a refused key, a proxy's 502, a network fault, a timeout)
 * becomes a JSON-RPC error for each request in the message, so the client sees which call
 * failed instead of waiting forever. A notification gets no answer, even then.
 *
 * No dependencies: `node:` builtins and the global `fetch` of Node 20.
 */
import process from "node:process";
import { createInterface } from "node:readline";

/** This package's version, sent in the `User-Agent`. */
export const VERSION = "1.1.0";

/** How long one request may take before it is answered with an error. */
export const TIMEOUT_MS = 60_000;

/** The MCP endpoint's path on a Micaforge install. */
const MCP_PATH = "/api/mcp";

/** JSON-RPC codes this bridge writes itself. */
const PARSE_ERROR = -32700;
const INVALID_REQUEST = -32600;
const INTERNAL_ERROR = -32603;
/** The server's own code for a missing or refused credential. */
const UNAUTHORIZED = -32001;

const USAGE = `micaforge-mcp ${VERSION}: the Micaforge MCP server over stdio.

Set two environment variables, then start it from your MCP client:

  MICAFORGE_URL       your Micaforge address, for example https://analytics.example.com
  MICAFORGE_API_KEY   an API key (mfg_...) with the stats:read scope

JSON-RPC messages are read from stdin and answered on stdout, one per line.
`;

/**
 * The MCP endpoint for a configured address, or `null` when it is not an http(s) URL.
 *
 * Takes the install's address (`https://analytics.example.com`, with or without a
 * trailing slash) or the endpoint itself (`…/api/mcp`).
 *
 * @param {unknown} raw
 * @returns {string | null}
 */
export function endpointOf(raw) {
  const text = typeof raw == "string" ? raw.trim() : "";
  if (!text) return null;
  let url;
  try {
    url = new URL(text);
  } catch {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;
  let end = url.pathname.length;
  while (end && url.pathname[end - 1] == "/") end--;
  let path = url.pathname.slice(0, end);
  if (!path.endsWith(MCP_PATH)) path += MCP_PATH;
  url.pathname = path;
  url.search = "";
  url.hash = "";
  return url.toString();
}

/**
 * True for a request: a member with a method and an id. A notification has no id and is
 * never answered; a response (to a server's own request) has no method.
 *
 * @param {unknown} item
 */
function isRequest(item) {
  return (
    !!item &&
    typeof item == "object" &&
    typeof (/** @type {any} */ (item).method) == "string" &&
    /** @type {any} */ (item).id !== undefined &&
    /** @type {any} */ (item).id !== null
  );
}

/**
 * The ids of the requests in a message, a single object or a batch.
 *
 * @param {unknown} message
 * @returns {Array<string | number>}
 */
export function requestIds(message) {
  const items = Array.isArray(message) ? message : [message];
  return items.filter(isRequest).map((item) => item.id);
}

/**
 * A JSON-RPC error response for each request in a message, or nothing for a message of
 * notifications only. A batch is answered with a batch, as JSON-RPC requires.
 *
 * @param {unknown} message
 * @param {number} code
 * @param {string} text
 * @param {number} [status] the HTTP status, when there was one
 * @returns {object | object[] | null}
 */
export function errorReply(message, code, text, status) {
  const error = status === undefined ? { code, message: text } : { code, message: text, data: { status } };
  const replies = requestIds(message).map((id) => ({ jsonrpc: "2.0", id, error }));
  if (!replies.length) return null;
  return Array.isArray(message) ? replies : replies[0];
}

/**
 * True for a JSON-RPC response or a batch of them, which is written to stdout as it is.
 *
 * @param {unknown} body
 */
export function isReply(body) {
  const one = (/** @type {any} */ item) =>
    !!item && typeof item == "object" && item.jsonrpc === "2.0" && ("result" in item || "error" in item);
  return Array.isArray(body) ? body.length > 0 && body.every(one) : one(body);
}

/**
 * The `data` of each event in a `text/event-stream` body, as each event ends.
 *
 * @param {AsyncIterable<Uint8Array>} body
 * @returns {AsyncGenerator<string>}
 */
export async function* sseMessages(body) {
  const decoder = new TextDecoder();
  let buffer = "";
  /** @type {string[]} */
  let data = [];
  /** @param {string} line */
  function* take(line) {
    if (line === "") {
      if (data.length) yield data.join("\n");
      data = [];
    } else if (line.startsWith("data:")) {
      const value = line.slice(5);
      data.push(value.startsWith(" ") ? value.slice(1) : value);
    }
    // Comments (`:`) and the other fields (`event:`, `id:`, `retry:`) carry no message.
  }
  for await (const chunk of body) {
    buffer += decoder.decode(chunk, { stream: true });
    let end;
    while ((end = buffer.indexOf("\n")) >= 0) {
      const line = buffer.slice(0, end).replace(/\r$/, "");
      buffer = buffer.slice(end + 1);
      yield* take(line);
    }
  }
  buffer += decoder.decode();
  if (buffer) yield* take(buffer.replace(/\r$/, ""));
  yield* take("");
}

/** The headers of the 2026-07-28 revision for a message that speaks it, or `null` for an older one. */
export function modernHeaders(/** @type {any} */ message) {
  const version = message?.params?._meta?.["io.modelcontextprotocol/protocolVersion"];
  if (typeof version != "string" || typeof message.method != "string") return null;
  /** @type {Record<string, string>} */
  const headers = { "mcp-protocol-version": version, "mcp-method": message.method };
  const name = message.method === "resources/read" ? message.params.uri : message.params.name;
  if (typeof name == "string" && ["tools/call", "prompts/get", "resources/read"].includes(message.method)) {
    // A header holds visible ASCII. Other text travels as Base64.
    headers["mcp-name"] = /^[!-~]([ -~]*[!-~])?$/.test(name) ? name : `=?base64?${Buffer.from(name).toString("base64")}?=`;
  }
  return headers;
}

/** True when a message holds an `initialize` request. */
function opensSession(/** @type {unknown} */ message) {
  const items = Array.isArray(message) ? message : [message];
  return items.some((item) => isRequest(item) && item.method === "initialize");
}

/** A short reason for a thrown error, without a stack. */
function reason(/** @type {unknown} */ error) {
  const cause = /** @type {any} */ (error)?.cause;
  const text = cause?.code ?? cause?.message ?? /** @type {any} */ (error)?.message;
  return typeof text == "string" && text ? text : String(error);
}

/** The sentence a non-JSON-RPC error body carries, when it has one. */
function serverSentence(/** @type {any} */ body) {
  const said = body?.error?.message ?? body?.message;
  return typeof said == "string" && said.trim() ? said.trim() : "";
}

/**
 * One stdio session against one Micaforge endpoint.
 */
export class Bridge {
  /**
   * @param {{ endpoint: string, key: string, write: (message: unknown) => void,
   *   log: (line: string) => void, timeoutMs?: number }} options
   */
  constructor({ endpoint, key, write, log, timeoutMs = TIMEOUT_MS }) {
    this.endpoint = endpoint;
    this.key = key;
    this.write = write;
    this.log = log;
    this.timeoutMs = timeoutMs;
    /** @type {string | undefined} */
    this.session = undefined;
    /** @type {string | undefined} */
    this.protocol = undefined;
    /** Settles when the last `initialize` has been answered; later messages wait for it. */
    this.gate = Promise.resolve();
    /** @type {Set<Promise<void>>} */
    this.inflight = new Set();
  }

  /**
   * Take one line from stdin. Sending starts at once, in the order lines arrive; a
   * message after an `initialize` waits for its answer, so it carries the session.
   *
   * @param {string} line
   */
  accept(line) {
    const text = line.trim();
    if (!text) return;
    let message;
    try {
      message = JSON.parse(text);
    } catch {
      this.write({ jsonrpc: "2.0", id: null, error: { code: PARSE_ERROR, message: "a line on stdin is not JSON" } });
      return;
    }
    if (!message || typeof message != "object") {
      this.write({
        jsonrpc: "2.0",
        id: null,
        error: { code: INVALID_REQUEST, message: "a JSON-RPC message is an object, or an array of objects" },
      });
      return;
    }
    const sending = this.gate.then(() => this.send(text, message));
    if (opensSession(message)) this.gate = sending.catch(() => {});
    const tracked = sending
      .catch((error) => this.log(`micaforge-mcp: ${reason(error)}`))
      .finally(() => this.inflight.delete(tracked));
    this.inflight.add(tracked);
  }

  /** Wait for every message already accepted to be answered. */
  async drain() {
    while (this.inflight.size) await Promise.allSettled([...this.inflight]);
  }

  /**
   * POST one message, exactly as it was read, and write what comes back.
   *
   * @param {string} body
   * @param {unknown} message
   */
  async send(body, message) {
    /** @type {Record<string, string>} */
    const headers = {
      authorization: `Bearer ${this.key}`,
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      "user-agent": `micaforge-mcp/${VERSION}`,
    };
    const modern = modernHeaders(message);
    if (modern) Object.assign(headers, modern);
    else {
      if (this.session) headers["mcp-session-id"] = this.session;
      if (this.protocol) headers["mcp-protocol-version"] = this.protocol;
    }

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    const late = () => `Micaforge did not answer within ${Math.round(this.timeoutMs / 1000)} s`;
    try {
      let res;
      try {
        res = await fetch(this.endpoint, { method: "POST", headers, body, signal: controller.signal });
      } catch (error) {
        this.fail(
          message,
          INTERNAL_ERROR,
          controller.signal.aborted ? late() : `could not reach Micaforge at ${this.endpoint}: ${reason(error)}`,
        );
        return;
      }

      const session = res.headers.get("mcp-session-id");
      if (session) this.session = session;

      if (res.status === 202 || res.status === 204) {
        await res.body?.cancel();
        return;
      }

      const type = (res.headers.get("content-type") ?? "").toLowerCase();
      if (res.ok && type.includes("text/event-stream") && res.body) {
        // A stream may stay open as long as the server works; the timeout covered the wait
        // for it to start.
        clearTimeout(timer);
        for await (const data of sseMessages(res.body)) {
          let parsed;
          try {
            parsed = JSON.parse(data);
          } catch {
            this.log("micaforge-mcp: skipped a stream event that is not JSON");
            continue;
          }
          this.observe(message, parsed);
          this.write(parsed);
        }
        return;
      }

      const text = await res.text();
      let parsed;
      try {
        parsed = text ? JSON.parse(text) : undefined;
      } catch {
        parsed = undefined;
      }

      if (isReply(parsed)) {
        if (res.ok) this.observe(message, parsed);
        this.write(parsed);
        return;
      }
      const said = serverSentence(parsed);
      if (res.ok) {
        this.fail(message, INTERNAL_ERROR, `Micaforge sent an answer that is not JSON-RPC (HTTP ${res.status})`, res.status);
      } else if (res.status === 401 || res.status === 403) {
        this.fail(
          message,
          UNAUTHORIZED,
          `Micaforge refused the credential (HTTP ${res.status})${said ? `: ${said}` : ""}. Check MICAFORGE_API_KEY.`,
          res.status,
        );
      } else {
        this.fail(message, INTERNAL_ERROR, `Micaforge answered HTTP ${res.status}${said ? `: ${said}` : ""}`, res.status);
      }
    } catch (error) {
      this.fail(
        message,
        INTERNAL_ERROR,
        controller.signal.aborted ? late() : `reading Micaforge's answer failed: ${reason(error)}`,
      );
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Answer each request in a failed message with an error, and say so on stderr.
   *
   * @param {unknown} message
   * @param {number} code
   * @param {string} text
   * @param {number} [status]
   */
  fail(message, code, text, status) {
    this.log(`micaforge-mcp: ${text}`);
    const reply = errorReply(message, code, text, status);
    if (reply) this.write(reply);
  }

  /**
   * Keep the protocol revision `initialize` negotiated, to send on later requests.
   *
   * @param {unknown} message
   * @param {unknown} reply
   */
  observe(message, reply) {
    const requests = (Array.isArray(message) ? message : [message]).filter(
      (item) => isRequest(item) && item.method === "initialize",
    );
    if (!requests.length) return;
    const replies = Array.isArray(reply) ? reply : [reply];
    for (const request of requests) {
      const answer = replies.find((item) => item && typeof item == "object" && item.id === request.id);
      const version = answer?.result?.protocolVersion;
      if (typeof version == "string" && version) this.protocol = version;
    }
  }
}

/**
 * Run the bridge until stdin ends and every request has been answered.
 *
 * @param {{ env?: Record<string, string | undefined>, argv?: string[],
 *   input?: NodeJS.ReadableStream, output?: NodeJS.WritableStream,
 *   errors?: NodeJS.WritableStream }} [io]
 * @returns {Promise<number>} the exit code
 */
export async function run({
  env = process.env,
  argv = process.argv.slice(2),
  input = process.stdin,
  output = process.stdout,
  errors = process.stderr,
} = {}) {
  if (argv.includes("--version")) {
    output.write(`${VERSION}\n`);
    return 0;
  }
  if (argv.includes("--help") || argv.includes("-h")) {
    output.write(USAGE);
    return 0;
  }

  const log = (/** @type {string} */ line) => {
    errors.write(`${line}\n`);
  };
  const endpoint = endpointOf(env.MICAFORGE_URL);
  const key = (env.MICAFORGE_API_KEY ?? "").trim();
  if (!endpoint || !key) {
    const missing = [!endpoint && "MICAFORGE_URL (an http or https address)", !key && "MICAFORGE_API_KEY"]
      .filter(Boolean)
      .join(" and ");
    log(`micaforge-mcp: set ${missing}. Run micaforge-mcp --help for more.`);
    return 1;
  }

  // One `write` call per message, so two answers can never interleave on stdout.
  const write = (/** @type {unknown} */ message) => {
    output.write(`${JSON.stringify(message)}\n`);
  };
  const bridge = new Bridge({ endpoint, key, write, log });
  const lines = createInterface({ input, crlfDelay: Infinity });
  for await (const line of lines) bridge.accept(line);
  await bridge.drain();
  return 0;
}

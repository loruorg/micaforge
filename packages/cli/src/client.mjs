/** The hosted service. `MICAFORGE_URL` or `--url` names another install. */
export const HOSTED = "https://api.micaforge.com";

const TIMEOUT_MS = 30_000;

/** A failure with a next step, printed as it is, exit code 1. */
export class CommandError extends Error {
  /** @param {string} message @param {string} [code] a stable name for a program */
  constructor(message, code = "failed") {
    super(message);
    this.code = code;
  }
}

/** The origin of an install. @param {string} raw */
export function originOf(raw) {
  try {
    const url = new URL(raw);
    if (url.protocol === "https:" || url.protocol === "http:") return url.origin;
  } catch {
    // Named below, together with an address of another kind.
  }
  throw new CommandError(`"${raw}" is not an http or https address. Example: ${HOSTED}`, "bad_url");
}

/** One Micaforge API, with an API key or, during sign-in, a session cookie. */
export class Api {
  /** @param {{ url: string, key?: string, fetch: typeof globalThis.fetch, version: string }} options */
  constructor({ url, key, fetch, version }) {
    this.url = url;
    this.key = key;
    this.fetch = fetch;
    this.version = version;
    /** @type {string | undefined} */
    this.cookie = undefined;
  }

  /**
   * The `data` of an answer. An error answer is thrown with the server's own sentence.
   *
   * @param {"GET" | "POST"} method
   * @param {string} path
   * @param {{ query?: Record<string, string | undefined>, body?: unknown }} [request]
   * @returns {Promise<any>}
   */
  async call(method, path, { query = {}, body } = {}) {
    const url = new URL(path, this.url);
    if (url.origin !== this.url) throw new CommandError(`${path} is not a path on ${this.url}`, "bad_path");
    for (const [name, value] of Object.entries(query)) if (value !== undefined) url.searchParams.set(name, value);
    /** @type {Record<string, string>} */
    const headers = { accept: "application/json", "user-agent": `micaforge-cli/${this.version}` };
    if (this.cookie) headers.cookie = this.cookie;
    else if (this.key) headers.authorization = `Bearer ${this.key}`;
    if (body !== undefined) headers["content-type"] = "application/json";

    let response;
    try {
      response = await this.fetch(url, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        signal: AbortSignal.timeout(TIMEOUT_MS),
      });
    } catch (error) {
      const cause = /** @type {any} */ (error);
      throw new CommandError(`${this.url} did not answer: ${cause?.cause?.code ?? cause?.message ?? cause}`, "unreachable");
    }
    const session = response.headers.getSetCookie().find((cookie) => cookie.startsWith("mf_session="));
    if (session) this.cookie = session.split(";")[0];

    const text = await response.text();
    let answer;
    try {
      answer = text ? JSON.parse(text) : {};
    } catch {
      if (response.ok) return text;
      throw new CommandError(`${this.url} answered ${response.status} and no JSON. Is it a Micaforge API?`, "not_micaforge");
    }
    if (!response.ok) {
      const { code = "failed", message = `HTTP ${response.status}` } = answer.error ?? {};
      const wait = response.headers.get("retry-after");
      throw new CommandError(`${message}${wait ? ` Try again in ${wait} seconds.` : ""}`, code);
    }
    return answer.data ?? answer;
  }
}

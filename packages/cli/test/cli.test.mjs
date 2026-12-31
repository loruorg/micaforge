import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { readArgs } from "../src/args.mjs";
import { COMMANDS, VERSION, main } from "../src/cli.mjs";
import { domainOf } from "../src/account.mjs";

const SITE = { id: "01a2", site_id: 7, domain: "example.com", timezone: "UTC", role: "owner" };
const KEY = "mfg_secret_key";

/** A Micaforge API and one web page, as a `fetch`. @param {{ sites?: any[], page?: string, data?: any, totp?: boolean, taken?: boolean }} [state] */
function api({ sites = [SITE], page = "<html></html>", data = {}, totp = false, taken = false } = {}) {
  /** @type {{ method: string, path: string, query: Record<string, string>, body: any, auth?: string, cookie?: string }[]} */
  const calls = [];
  const error = (/** @type {number} */ status, /** @type {string} */ code, /** @type {string} */ message, headers = {}) =>
    Response.json({ error: { code, message } }, { status, headers });
  /** @type {any} */
  const fetch = async (/** @type {any} */ target, /** @type {any} */ init = {}) => {
    const url = new URL(target);
    if (url.hostname === "example.com") return new Response(page);
    const headers = new Headers(init.headers);
    const call = {
      method: init.method,
      path: url.pathname,
      query: Object.fromEntries(url.searchParams),
      body: init.body && JSON.parse(init.body),
      auth: headers.get("authorization") ?? undefined,
      cookie: headers.get("cookie") ?? undefined,
    };
    calls.push(call);
    const signedIn = call.cookie === "mf_session=abc" || call.auth === `Bearer ${KEY}`;
    switch (`${call.method} ${call.path}`) {
      case "POST /api/auth/code":
        return Response.json({ data: { status: "ok", mail_delivered: true } });
      case "POST /api/auth/code/verify":
        if (call.body.code !== "123456") return error(401, "unauthorized", "that code is not right");
        if (totp && !call.body.totp) return Response.json({ data: { status: "totp_required" } });
        return Response.json({ data: { status: "ok", created: true } }, { headers: { "set-cookie": "mf_session=abc; HttpOnly; Path=/" } });
      case "POST /api/auth/logout":
        return Response.json({ data: { status: "signed_out" } });
    }
    if (!signedIn) return error(401, "unauthorized", "send an API key");
    switch (`${call.method} ${call.path}`) {
      case "GET /api/orgs":
        return Response.json({ data: [{ id: "o1", slug: "acme", name: "Acme", role: "owner" }] });
      case "GET /api/sites":
        return Response.json({ data: sites });
      case "POST /api/sites":
        return taken ? error(409, "conflict", "new.dev is already being tracked") : Response.json({ data: { ...SITE, site_id: 8, id: "01a3", domain: call.body.domain } });
      case "POST /api/keys":
        return Response.json({ data: { token: KEY } });
      case "GET /api/sites/01a2/tracking":
      case "GET /api/sites/01a3/tracking":
        return Response.json({ data: { ingest_key: "ingest-secret" } });
      case "GET /api/sites/01a2/has-data":
        return Response.json({ data });
      case "GET /api/stats/report":
        return Response.json({ data: { dimensions: ["channel"], metrics: ["visitors"], rows: [{ dimensions: ["ai"], metrics: [12] }], totals: [12] } });
      case "GET /api/stats/pages":
        return error(429, "rate_limited", "too many requests.", { "retry-after": "30" });
    }
    return error(404, "not_found", "There is no such address.");
  };
  return { fetch, calls };
}

/** Run the command in a home of its own. @param {string[]} argv @param {any} [options] */
async function run(argv, { fetch, env = {}, stdin = "", home } = /** @type {any} */ ({})) {
  const folder = home ?? (await mkdtemp(join(tmpdir(), "micaforge-cli-")));
  let out = "";
  let err = "";
  const code = await main({
    argv,
    env: { HOME: folder, ...env },
    cwd: folder,
    out: (text) => void (out += text),
    err: (text) => void (err += text),
    stdin: async () => stdin,
    fetch: fetch ?? api().fetch,
  });
  return { code, out, err, home: folder };
}
const file = (/** @type {string} */ home) => join(home, ".config/micaforge/credentials.json");

test("signup is two calls: the code goes out, then the key is stored and the site added", async () => {
  const { fetch, calls } = api({ sites: [] });
  const first = await run(["signup", "--email", "ada@example.com", "--site", "https://www.new.dev/a"], { fetch });
  assert.equal(first.code, 0);
  assert.match(first.out, /Next: npx -y @micaforge\/cli signup --email ada@example\.com --site https:\/\/www\.new\.dev\/a --code <code>/);
  assert.deepEqual(calls.map((call) => call.path), ["/api/auth/code"]);

  const second = await run(["signup", "--email", "ada@example.com", "--site", "new.dev", "--code", "123456", "--ingest-key-file", "ingest.key"], { fetch, home: first.home });
  assert.equal(second.code, 0, second.err);
  assert.match(second.out, /<script defer data-site="8" src="https:\/\/api\.micaforge\.com\/mf\.js"><\/script>/);
  assert.match(second.out, /check --site 8/);
  assert.ok(!second.out.includes(KEY) && !second.out.includes("ingest-secret"), "a secret is not printed");

  const stored = JSON.parse(await readFile(file(first.home), "utf8"));
  assert.deepEqual(stored, { url: "https://api.micaforge.com", keys: { "https://api.micaforge.com": KEY } });
  assert.equal((await stat(file(first.home))).mode & 0o777, 0o600);
  assert.equal(await readFile(join(first.home, "ingest.key"), "utf8"), "ingest-secret\n");
  assert.equal((await stat(join(first.home, "ingest.key"))).mode & 0o777, 0o600);

  assert.deepEqual(calls.find((call) => call.path === "/api/keys")?.body.scopes, ["stats:read", "manage:read", "manage:write"]);
  assert.equal(calls.at(-1)?.path, "/api/auth/logout", "the session ends with the command");
});

test("signup says what went wrong and what is done already", async () => {
  const wrong = await run(["signup", "--email", "a@b.co", "--code", "000000"]);
  assert.deepEqual([wrong.code, wrong.err], [1, "micaforge: that code is not right\n"]);

  const second = await run(["signup", "--email", "a@b.co", "--code", "123456", "--json"], { fetch: api({ totp: true }).fetch });
  assert.equal(JSON.parse(second.out).error.code, "totp_required");

  const taken = await run(["signup", "--email", "a@b.co", "--code", "123456", "--site", "new.dev"], { fetch: api({ sites: [], taken: true }).fetch });
  assert.equal(taken.code, 1);
  assert.match(taken.err, /API key is stored, but the site was not added: new\.dev is already being tracked/);
  assert.match(await readFile(file(taken.home), "utf8"), /mfg_secret_key/);
});

test("a site that is there already is used again", async () => {
  const { fetch, calls } = api();
  const again = await run(["signup", "--email", "a@b.co", "--code", "123456", "--site", "example.com", "--json"], { fetch });
  assert.equal(JSON.parse(again.out).site, 7);
  assert.ok(!calls.some((call) => call.method === "POST" && call.path === "/api/sites"));
});

test("login stores a key from stdin after a try", async () => {
  const good = await run(["login", "--key", "-", "--url", "https://api.micaforge.com/x"], { stdin: `${KEY}\n` });
  assert.equal(good.code, 0, good.err);
  const { home } = good;
  assert.equal((await run(["token"], { home })).out, `${KEY}\n`);
  assert.match((await run(["sites"], { home })).out, /^SITE {2}DOMAIN {7}TIMEZONE\n7 {5}example\.com {2}UTC\n$/);

  const bad = await run(["login", "--key", "mfg_other"]);
  assert.deepEqual([bad.code, bad.err], [1, "micaforge: send an API key\n"]);
  await assert.rejects(stat(file(bad.home)));
});

test("a command without a key names the command that gets one", async () => {
  const { code, err } = await run(["sites"]);
  assert.equal(code, 1);
  assert.match(err, /There is no API key for https:\/\/api\.micaforge\.com\. Make an account: npx -y @micaforge\/cli signup/);
});

test("check gives each missing part its fix, and passes when nothing is missing", async () => {
  const env = { MICAFORGE_API_KEY: KEY };
  const empty = await run(["check", "--json"], { env, fetch: api().fetch });
  assert.equal(empty.code, 1);
  const { ok, checks } = JSON.parse(empty.out);
  assert.equal(ok, false);
  assert.deepEqual(checks.map((/** @type {any} */ one) => [one.name, one.ok, Boolean(one.fix)]), [["script", false, true], ["visits", false, true], ["crawlers", false, true]]);

  const page = `<script defer data-site="7" src="https://api.micaforge.com/mf.js"></script>`;
  const done = await run(["check", "--site", "example.com"], { env, fetch: api({ page, data: { has_human_data: true, has_agent_data: true } }).fetch });
  assert.equal(done.code, 0);
  assert.ok(!done.out.includes("missing"));
  // Site 70 has another tag.
  const other = await run(["check", "--json"], { env, fetch: api({ page: page.replace('"7"', '"70"') }).fetch });
  assert.equal(JSON.parse(other.out).checks[0].ok, false);
});

test("report and get read the API with its own names and errors", async () => {
  const env = { MICAFORGE_API_KEY: KEY };
  const { fetch, calls } = api();
  const table = await run(["report", "--dimensions=channel", "--order-by", "-visitors"], { env, fetch });
  assert.equal(table.out, "channel  visitors\nai       12\n");
  assert.deepEqual(calls.at(-1)?.query, { range: "7d", dimensions: "channel", order_by: "-visitors", site: "7" });

  const limited = await run(["get", "/api/stats/pages?site=1"], { env, fetch });
  assert.deepEqual([limited.code, limited.err], [1, "micaforge: too many requests. Try again in 30 seconds.\n"]);
  assert.equal((await run(["get", "//evil.example/api"], { env, fetch })).code, 1, "the key stays on its own server");
});

test("two sites need --site, and the message lists them", async () => {
  const sites = [SITE, { ...SITE, site_id: 9, domain: "docs.dev" }];
  const { err } = await run(["tag"], { env: { MICAFORGE_API_KEY: KEY }, fetch: api({ sites }).fetch });
  assert.match(err, /--site <id or domain>\. The sites: 7 \(example\.com\), 9 \(docs\.dev\)/);
});

test("init installs the skill and keeps a file that a person changed", async () => {
  const { home } = await run(["init"]);
  const skill = join(home, ".claude/skills/micaforge/SKILL.md");
  assert.match(await readFile(skill, "utf8"), /^---\nname: micaforge\n[^]*@micaforge\/cli instructions/);
  assert.equal((await run(["init"], { home })).code, 0, "the same text again is no conflict");
  await writeFile(skill, "mine");
  assert.match((await run(["init"], { home })).err, /--force/);
  assert.equal(await readFile(skill, "utf8"), "mine");
  assert.equal((await run(["init", "--force"], { home })).code, 0);
});

test("a wrong command line exits with 2 and says what is right", async () => {
  const option = await run(["sites", "--limit", "5"]);
  assert.equal(option.code, 2);
  assert.match(option.err, /--limit is not an option here\. The options are --url\./);
  assert.match((await run(["stats"])).err, /there is no command "stats"\. The commands are instructions, signup/);
  assert.equal(JSON.parse((await run(["signup", "--json"])).out).error.code, "usage");
  assert.match((await run(["report", "--site"])).err, /--site needs a value/);
  assert.match((await run(["check", "--url", "ftp://x"])).err, /not an http or https address/);
  assert.throws(() => readArgs(["a", "b"], { words: 1 }), /one word too many/);
});

test("the help points agents to the guide, and the guide names only real commands and options", async () => {
  const help = await run([]);
  assert.match(help.out, /For agents\n {2}Run "npx -y @micaforge\/cli instructions" first/);
  assert.equal((await run(["--version"])).out, `${VERSION}\n`);
  assert.equal(JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8")).version, VERSION);

  const { out } = await run(["instructions"]);
  const named = [...out.matchAll(/@micaforge\/cli ([a-z]+)([^\n`]*)/g)].filter(([, name]) => name !== "sets");
  assert.ok(named.length >= 8);
  for (const [line, name, rest] of named) {
    const command = COMMANDS[name];
    assert.ok(command, line);
    for (const [, option] of rest.matchAll(/ --([a-z-]+)/g)) assert.ok([...(command.options ?? []), ...(command.switches ?? [])].includes(option), `${line}: --${option}`);
  }
  assert.ok(COMMANDS.signup.options?.includes("ingest-key-file"));
});

test("a domain is taken out of an address", () => {
  assert.equal(domainOf("https://www.Example.com/path"), "example.com");
  assert.equal(domainOf("docs.example.com"), "docs.example.com");
  assert.throws(() => domainOf("localhost"), /is not a domain/);
});

test("a reader that stops early, such as head, gets no crash", async () => {
  const child = spawn(process.execPath, [fileURLToPath(new URL("../bin/micaforge.mjs", import.meta.url)), "instructions"], { stdio: ["ignore", "pipe", "pipe"] });
  child.stdout.destroy();
  let err = "";
  child.stderr.on("data", (chunk) => (err += String(chunk)));
  const code = await new Promise((resolve) => child.on("close", resolve));
  assert.deepEqual([code, err], [0, ""]);
});

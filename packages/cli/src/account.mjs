/** `signup`, `login` and `token`: from an email address to a stored API key. */
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { UsageError } from "./args.mjs";
import { Api, CommandError, originOf } from "./client.mjs";
import { credentialsFile, saveKey, writeSecret } from "./credentials.mjs";
import { RUN, tagFor } from "./text.mjs";

/** What the stored key may do: read the numbers and the setup, and change goals, flags and links. */
const SCOPES = ["stats:read", "manage:read", "manage:write"];

/** The part of an address that a site is registered under. @param {string} raw */
export function domainOf(raw) {
  try {
    const { hostname } = new URL(raw.includes("://") ? raw : `https://${raw}`);
    if (hostname.includes(".")) return hostname.toLowerCase().replace(/^www\./, "");
  } catch {
    // Named below, together with a name without a dot.
  }
  throw new CommandError(`"${raw}" is not a domain. Example: --site example.com`, "bad_domain");
}

/** @param {string} word @param {string} value */
const quoted = (word, value) => `--${word} ${/^[\w@.+:/-]+$/.test(value) ? value : `'${value.replaceAll("'", "'\\''")}'`}`;

/**
 * Two calls of one command. Without `--code` the server mails a code; with it, the account
 * exists, the site is added and a key is stored.
 *
 * @type {import("./cli.mjs").Command}
 */
export const signup = {
  use: "signup --email <address> [--code <code>] [--site <domain>]",
  about: "Make a free account or sign in, add a site, store an API key",
  options: ["email", "code", "totp", "site", "org", "timezone", "ingest-key-file", "url"],
  async run({ values, api, env, cwd }) {
    const { email, code, site, org } = values;
    if (!email) throw new UsageError("signup needs --email");
    const domain = site && domainOf(site);
    const again = ["email", "site", "org", "timezone", "ingest-key-file", "url"]
      .flatMap((name) => (values[name] ? [quoted(name, values[name])] : []))
      .join(" ");

    if (!code) {
      const { mail_delivered: mailed } = await api.call("POST", "/api/auth/code", { body: { email } });
      const next = `${RUN} signup ${again} --code <code>`;
      return {
        data: { status: "code_sent", email, next },
        text: `${
          mailed
            ? `A six-digit code is on its way to ${email}. It works for 10 minutes.`
            : "This install sends no mail. Its operator prints the code with: micaforge-server sign-in-code <email>"
        }\nNext: ${next}`,
      };
    }

    const signed = await api.call("POST", "/api/auth/code/verify", { body: { email, code, totp: values.totp } });
    if (signed.status === "totp_required")
      throw new CommandError(`This account has two-factor sign-in. Run the same command with --totp <code of the authenticator app>.`, "totp_required");
    try {
      const orgs = (await api.call("GET", "/api/orgs")).filter((/** @type {any} */ row) => ["owner", "admin"].includes(row.role));
      const chosen = org ? orgs.find((/** @type {any} */ row) => [row.id, row.slug, row.name].includes(org)) : orgs[0];
      if (!chosen)
        throw new CommandError(
          org ? `There is no organisation "${org}" that you administer. Yours: ${orgs.map((/** @type {any} */ row) => row.slug).join(", ") || "none"}` : "You administer no organisation, so no key can be made. Ask an admin for an API key.",
          "no_organisation",
        );
      const key = await api.call("POST", "/api/keys", { body: { org_id: chosen.id, name: "Micaforge CLI", scopes: SCOPES } });
      const file = credentialsFile(env);
      await saveKey(file, api.url, key.token);

      const data = { status: "signed_in", created: signed.created, organisation: chosen.slug, url: api.url, credentials: file };
      const lines = [`${signed.created ? "The account exists now" : "Signed in"}. The API key is in ${file}.`];
      if (!domain) return { data, text: [...lines, `Next: ${RUN} sites`].join("\n") };

      const added = await addSite(api, chosen.id, domain, values.timezone);
      const tag = tagFor(api.url, added.site_id);
      Object.assign(data, { site: added.site_id, domain, tag });
      lines.push(`${domain} is site ${added.site_id}. Put this tag before </head> on every page:`, "", tag, "");
      if (values["ingest-key-file"]) {
        const secret = resolve(cwd, values["ingest-key-file"]);
        const { ingest_key: ingestKey } = await api.call("GET", `/api/sites/${added.id}/tracking`);
        await writeSecret(secret, `${ingestKey}\n`);
        Object.assign(data, { ingest_key_file: secret });
        lines.push(`The ingest key is in ${secret}. Keep it on the server and out of git.`);
      }
      return { data, text: [...lines, `Next: ${RUN} check --site ${added.site_id}`].join("\n") };
    } finally {
      // The session was only the way to a key.
      await api.call("POST", "/api/auth/logout", { body: {} }).catch(() => undefined);
    }
  },
};

/** @param {Api} api @param {string} org @param {string} domain @param {string} [timezone] */
async function addSite(api, org, domain, timezone = Intl.DateTimeFormat().resolvedOptions().timeZone) {
  const sites = await api.call("GET", "/api/sites");
  const known = sites.find((/** @type {any} */ row) => row.domain === domain);
  if (known) return known;
  try {
    return await api.call("POST", "/api/sites", { body: { org_id: org, domain, timezone } });
  } catch (error) {
    if (!(error instanceof CommandError)) throw error;
    throw new CommandError(`You are signed in and the API key is stored, but the site was not added: ${error.message}`, error.code);
  }
}

/** @type {import("./cli.mjs").Command} */
export const login = {
  use: "login --key <key or - for stdin>",
  about: "Store an API key that a person made under Your account, API keys",
  options: ["key", "url"],
  async run({ values, api, env, stdin }) {
    if (!values.key) throw new UsageError("login needs --key. Use --key - to read it from stdin, so that it is not in the shell history");
    const key = (values.key === "-" ? await stdin() : values.key).trim();
    if (!key.startsWith("mfg_")) throw new CommandError("A Micaforge API key starts with mfg_.", "bad_key");
    const probe = new Api({ url: api.url, key, fetch: api.fetch, version: api.version });
    await probe.call("GET", "/api/sites").catch((error) => {
      // A key without `manage:read` is a good key that may not list the sites.
      if (error.code !== "forbidden") throw error;
    });
    const file = credentialsFile(env);
    await saveKey(file, api.url, key);
    return { data: { status: "stored", url: api.url, credentials: file }, text: `The key works and is in ${file}.` };
  },
};

/** @type {import("./cli.mjs").Command} */
export const token = {
  use: "token",
  about: "Print the stored API key, for another program: MICAFORGE_API_KEY=$(... token)",
  options: ["url"],
  needsKey: true,
  async run({ api }) {
    return { data: { key: api.key, url: api.url }, text: String(api.key) };
  },
};

/** Which install and which key a command uses. @param {Record<string, string | undefined>} env @param {string | undefined} url @param {{ url?: string, keys: Record<string, string> }} stored @param {string} hosted */
export function connection(env, url, stored, hosted) {
  const chosen = originOf(url ?? env.MICAFORGE_URL ?? stored.url ?? hosted);
  return { url: chosen, key: env.MICAFORGE_API_KEY?.trim() || stored.keys[chosen] };
}

/** @param {string} name */
export const packaged = (name) => readFile(new URL(name, import.meta.url), "utf8");

/**
 * Watches the hosted service from outside its own server and mails the operator when a
 * part goes down and when it is back. The state in KV holds only what is down now, so a
 * healthy run writes nothing.
 */
const MAILBOX = "contact@micaforge.com";
const TIMEOUT_MS = 10_000;
const RETRY_PAUSE_MS = 20_000;
/** The backups run once a day, between 03:20 and 04:00 UTC. */
const BACKUP_MAX_AGE_MS = 26 * 60 * 60 * 1000;

/**
 * @typedef {{ name: string, where: string, hourly?: boolean, problem: (env: any) => Promise<string | null> }} Check
 * `problem` answers what is wrong, or null. An hourly check runs on the first run of each hour.
 */

/** @type {Check[]} */
const CHECKS = [
  page("Website", "https://micaforge.com/", (body) => body.includes("Micaforge")),
  page("API", "https://api.micaforge.com/api/health", (body) => JSON.parse(body).data.status === "ok"),
  page("Tracking script", "https://api.micaforge.com/mf.js", (body) => body.length > 500),
  backup("Postgres backup", "micaforge-postgres/", ".sql.gz"),
  // The job writes this file last, so it exists only when every table is in the backup.
  backup("ClickHouse backup", "micaforge-clickhouse/", "/complete.tsv"),
];

/** @returns {Check} */
function page(name, url, accept) {
  return {
    name,
    where: url,
    async problem() {
      const res = await get(url, { "user-agent": "micaforge-uptime/1 (+https://micaforge.com)" });
      const body = await res.text();
      if (!res.ok) return `HTTP ${res.status}`;
      return accept(body) ? null : "unexpected answer";
    },
  };
}

/** @returns {Check} */
function backup(name, prefix, ending) {
  return {
    name,
    where: `Backblaze, ${prefix}`,
    hourly: true,
    async problem(env) {
      const files = await backupFiles(env.BACKUP_LIST_KEY, prefix);
      const times = files
        .filter((file) => file.fileName.endsWith(ending) && file.contentLength > 0)
        .map((file) => file.uploadTimestamp);
      if (times.length === 0) return "no complete backup";
      const newest = Math.max(...times);
      return Date.now() - newest > BACKUP_MAX_AGE_MS
        ? `the newest is from ${new Date(newest).toISOString()}`
        : null;
    },
  };
}

/** @param {string} key `<key id>:<key>` of a Backblaze key that can only list the backups */
async function backupFiles(key, prefix) {
  const auth = await json("https://api.backblazeb2.com/b2api/v3/b2_authorize_account", `Basic ${btoa(key)}`);
  const { apiUrl, bucketId } = auth.apiInfo.storageApi;
  const query = new URLSearchParams({ bucketId, prefix, maxFileCount: "1000" });
  const list = await json(`${apiUrl}/b2api/v3/b2_list_file_names?${query}`, auth.authorizationToken);
  return list.files;
}

async function json(url, authorization) {
  const res = await get(url, { authorization });
  if (!res.ok) throw new Error(`Backblaze answered HTTP ${res.status}`);
  return res.json();
}

function get(url, headers) {
  return fetch(url, { headers, signal: AbortSignal.timeout(TIMEOUT_MS) });
}

/** @returns {Promise<string | null>} */
async function run(check, env) {
  try {
    return await check.problem(env);
  } catch (err) {
    return err instanceof Error ? err.message : "connection failed";
  }
}

export default {
  async scheduled(controller, env) {
    /** @type {Record<string, string>} check name to the time it went down */
    const before = (await env.STATE.get("down", "json")) ?? {};
    const now = new Date().toISOString();
    const firstOfHour = new Date(controller.scheduledTime).getUTCMinutes() < 5;
    const down = {};
    const news = [];

    await Promise.all(
      CHECKS.map(async (check) => {
        const since = before[check.name];
        if (check.hourly && !firstOfHour) {
          if (since) down[check.name] = since;
          return;
        }
        let error = await run(check, env);
        if (error !== null) {
          // One dropped connection is not an outage.
          await new Promise((resolve) => setTimeout(resolve, RETRY_PAUSE_MS));
          error = await run(check, env);
        }
        if (error !== null) down[check.name] = since ?? now;
        if (error !== null && !since) news.push(`${check.name} is down: ${error}\n${check.where}`);
        if (error === null && since) news.push(`${check.name} is back. It was down since ${since}.\n${check.where}`);
      }),
    );

    if (news.length === 0) return;
    await env.MAIL.send({
      from: { email: "alerts@micaforge.com", name: "Micaforge uptime" },
      to: MAILBOX,
      subject: Object.keys(down).length > 0 ? `Down: ${Object.keys(down).join(", ")}` : "Micaforge is back",
      text: `${news.join("\n\n")}\n\n${now}`,
    });
    // After the mail: a failed send is tried again on the next run.
    await env.STATE.put("down", JSON.stringify(down));
  },
};

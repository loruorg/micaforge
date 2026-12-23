/**
 * Watches the hosted service from outside its own server and mails the operator when a
 * part goes down and when it is back. The state in KV holds only what is down now, so a
 * healthy run writes nothing.
 */
const MAILBOX = "contact@micaforge.com";
const TIMEOUT_MS = 10_000;
const RETRY_PAUSE_MS = 20_000;

/** @type {{ name: string, url: string, accept: (body: string) => boolean }[]} */
const CHECKS = [
  { name: "Website", url: "https://micaforge.com/", accept: (body) => body.includes("Micaforge") },
  { name: "API", url: "https://api.micaforge.com/api/health", accept: (body) => JSON.parse(body).data.status === "ok" },
  { name: "Tracking script", url: "https://api.micaforge.com/mf.js", accept: (body) => body.length > 500 },
];

/** @returns {Promise<string | null>} what is wrong, or null */
async function problem({ url, accept }) {
  try {
    const res = await fetch(url, {
      headers: { "user-agent": "micaforge-uptime/1 (+https://micaforge.com)" },
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    const body = await res.text();
    if (!res.ok) return `HTTP ${res.status}`;
    return accept(body) ? null : "unexpected answer";
  } catch (err) {
    return err instanceof Error ? err.message : "connection failed";
  }
}

export default {
  async scheduled(_controller, env) {
    /** @type {Record<string, string>} check name to the time it went down */
    const before = (await env.STATE.get("down", "json")) ?? {};
    const now = new Date().toISOString();
    const down = {};
    const news = [];

    await Promise.all(
      CHECKS.map(async (check) => {
        let error = await problem(check);
        if (error !== null) {
          // One dropped connection is not an outage.
          await new Promise((resolve) => setTimeout(resolve, RETRY_PAUSE_MS));
          error = await problem(check);
        }
        const since = before[check.name];
        if (error !== null) down[check.name] = since ?? now;
        if (error !== null && !since) news.push(`${check.name} is down: ${error}\n${check.url}`);
        if (error === null && since) news.push(`${check.name} is back. It was down since ${since}.\n${check.url}`);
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

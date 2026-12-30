/**
 * Reads another site's robots.txt for the checker at /tools/robots-txt-checker/, because a
 * browser may not read it from a different host.
 *
 * It fetches one fixed path, over HTTPS, for pages of this site only, with a limit per visitor.
 */
import type { Assets } from "./pages.ts";

export const ROBOTS_FILE_PATH = "/tools/robots-txt-checker/file";
/** RFC 9309 asks a crawler to read at least 500 KiB. */
const MAX_BYTES = 500 * 1024;
const TIMEOUT_MS = 8000;
const OWN = /^(www\.)?micaforge\.com$/;

export interface RateLimit {
  limit(options: { key: string }): Promise<{ success: boolean }>;
}

const reply = (status: number, body: { error: string } | { url: string; status: number; text: string }) =>
  Response.json(body, { status, headers: { "cache-control": "no-store", "x-robots-tag": "noindex" } });

/** The host name in what a person typed, or `null` when it is not a public name. */
export function publicHost(input: string): string | null {
  let host: string;
  try {
    host = new URL(/^https?:\/\//i.test(input) ? input : `https://${input}`).hostname.replace(/\.$/, "");
  } catch {
    return null;
  }
  const isName = /^([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)+[a-z][a-z0-9-]*[a-z0-9]$/.test(host);
  return isName && !/\.(local|internal|localhost|home|lan|test|invalid|example|onion|arpa)$/.test(host) ? host : null;
}

async function readUpTo(response: Response, max: number): Promise<string> {
  const reader = response.body?.getReader();
  if (!reader) return "";
  const decoder = new TextDecoder();
  let text = "";
  for (let bytes = 0; bytes < max; ) {
    const { done, value } = await reader.read();
    if (done) break;
    bytes += value.byteLength;
    text += decoder.decode(value, { stream: true });
  }
  await reader.cancel();
  return text;
}

export async function robotsFile(request: Request, assets: Assets, limiter: RateLimit | undefined): Promise<Response | null> {
  const url = new URL(request.url);
  if (url.pathname !== ROBOTS_FILE_PATH) return null;
  if (request.method !== "GET") return reply(405, { error: "Use GET." });
  if ((request.headers.get("sec-fetch-site") ?? "same-origin") !== "same-origin")
    return reply(403, { error: "This address works only from the checker on micaforge.com." });

  const host = publicHost((url.searchParams.get("host") ?? "").trim().toLowerCase());
  if (!host) return reply(400, { error: "Enter a public domain, for example example.com." });
  const allowed = await limiter?.limit({ key: request.headers.get("cf-connecting-ip") ?? "unknown" });
  if (allowed && !allowed.success) return reply(429, { error: "Too many checks in one minute. Wait a minute, or paste the file." });

  const file = `https://${host}/robots.txt`;
  try {
    const response = OWN.test(host)
      ? await assets.fetch(new Request(file))
      : await fetch(file, {
          headers: { "user-agent": "Micaforge robots.txt checker (+https://micaforge.com/tools/robots-txt-checker/)", accept: "text/plain,*/*;q=0.5" },
          signal: AbortSignal.timeout(TIMEOUT_MS),
        });
    const text = response.ok ? await readUpTo(response, MAX_BYTES) : "";
    if (!response.ok) await response.body?.cancel();
    return reply(200, { url: response.url || file, status: response.status, text });
  } catch {
    return reply(502, { error: `${host} did not answer. Check the name, or paste the file.` });
  }
}

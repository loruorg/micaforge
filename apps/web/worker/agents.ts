/**
 * Page reads by AI agents and crawlers, reported to Micaforge.
 *
 * Only a user agent that names a known agent is sent. People are counted by the
 * browser tracker, so sending them here too would count each visit twice.
 */
import { isAgent, Micaforge } from "@micaforge/sdk-server";

/** Micaforge's own site for micaforge.com. Public: `Base.astro` carries it too. */
const SITE_ID = 4;

const HOST = "https://api.micaforge.com";

/** The report of one read, or `null` when no known agent made it. Never rejects. */
export function reportAgentRead(
  ingestKey: string,
  request: Request,
  response: Response,
  startedAt: number,
): Promise<void> | null {
  const userAgent = request.headers.get("user-agent") ?? "";
  if (!isAgent(userAgent)) return null;

  const durationMs = Date.now() - startedAt;
  // The copy has to exist before the response goes out, while the body is unread.
  const copy = request.method === "HEAD" || !response.body ? null : response.clone();

  return (async () => {
    const micaforge = new Micaforge({ host: HOST, siteId: SITE_ID, ingestKey, flushOnExit: false });
    micaforge.agentHit({
      userAgent,
      url: request.url,
      method: request.method,
      status: response.status,
      // HTML is streamed without a content-length, so the size is counted.
      bytes: copy ? (await copy.arrayBuffer()).byteLength : 0,
      durationMs,
      contentType: response.headers.get("content-type") ?? undefined,
      conditional:
        request.headers.has("if-none-match") || request.headers.has("if-modified-since"),
      ip: request.headers.get("cf-connecting-ip") ?? undefined,
    });
    await micaforge.flush();
  })().catch(() => undefined);
}

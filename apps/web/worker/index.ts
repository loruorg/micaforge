/**
 * The Worker in front of micaforge.com.
 *
 * It answers every request with the built file. The asset layer applies
 * `_redirects` and `_headers`. After the response, a page read by an AI
 * agent or a crawler is reported to Micaforge (`agents.ts`): those readers do
 * not run the page's tracker, so the Worker is the only witness.
 *
 * `wrangler.jsonc` keeps the Worker off the dashboard and the files that pages
 * load. The self-hosted stack serves the same build with Caddy and has no Worker.
 */
import { reportAgentRead } from "./agents.ts";

interface Assets {
  fetch(request: Request): Promise<Response>;
}

interface Env {
  ASSETS: Assets;
  /** The ingest key of the site in `agents.ts`. Without it nothing is reported. */
  MICAFORGE_INGEST_KEY?: string;
}

interface Context {
  waitUntil(promise: Promise<unknown>): void;
}

/**
 * The asset layer moves `/pricing` to `/pricing/` with a 307. The address with
 * the slash is the canonical one for good, so search engines get a 308.
 * `_redirects` holds no 307, so every 307 here comes from the asset layer.
 */
function permanentMove(response: Response): Response {
  if (response.status !== 307) return response;
  return new Response(null, { status: 308, headers: response.headers });
}

/**
 * The 404 page. The asset layer could answer it, but it puts the `_headers` rule
 * of the address on it. A browser that asked for a new `/_astro/` file in the
 * middle of a deploy would then keep it as missing for a year. So
 * `wrangler.jsonc` leaves the miss to the Worker, `/_astro/` included.
 */
async function notFound(request: Request, assets: Assets): Promise<Response> {
  const page = await assets.fetch(new Request(new URL("/404/", request.url)));
  const headers = new Headers(page.headers);
  headers.set("cache-control", "no-store");
  return new Response(request.method === "HEAD" ? null : page.body, { status: 404, headers });
}

async function answer(request: Request, assets: Assets): Promise<Response> {
  const file = await assets.fetch(request);
  return file.status === 404 ? notFound(request, assets) : permanentMove(file);
}

export default {
  async fetch(request: Request, env: Env, context: Context): Promise<Response> {
    const startedAt = Date.now();
    const response = await answer(request, env.ASSETS);
    // A build file is a part of a page, not a page that an agent read.
    const isBuildFile = new URL(request.url).pathname.startsWith("/_astro/");
    if (env.MICAFORGE_INGEST_KEY && !isBuildFile) {
      const report = reportAgentRead(env.MICAFORGE_INGEST_KEY, request, response, startedAt);
      if (report) context.waitUntil(report);
    }
    return response;
  },
};

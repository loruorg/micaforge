/**
 * The Worker in front of micaforge.com.
 *
 * It answers every request with the built file, a page's Markdown copy or the closest
 * pages (`pages.ts`). The asset layer applies `_redirects` and `_headers`. After the
 * response, a page read by an AI agent or a crawler is reported to Micaforge
 * (`agents.ts`): those readers do not run the page's tracker, so the Worker is the only
 * witness.
 *
 * `wrangler.jsonc` keeps the Worker off the dashboard and the files that pages
 * load. The self-hosted stack serves the same build with Caddy and has no Worker.
 */
import { reportAgentRead } from "./agents.ts";
import { answer, type Assets } from "./pages.ts";
import { type RateLimit, robotsFile } from "./robots-file.ts";

interface Env {
  ASSETS: Assets;
  /** The ingest key of the site in `agents.ts`. Without it nothing is reported. */
  MICAFORGE_INGEST_KEY?: string;
  /** Checks of other sites' robots.txt, for each visitor. */
  ROBOTS_LIMIT?: RateLimit;
}

interface Context {
  waitUntil(promise: Promise<unknown>): void;
}

export default {
  async fetch(request: Request, env: Env, context: Context): Promise<Response> {
    const startedAt = Date.now();
    const file = await robotsFile(request, env.ASSETS, env.ROBOTS_LIMIT);
    if (file) return file;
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

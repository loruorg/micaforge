/** Reports the fetches of AI and search crawlers, which do not run the tracker. */
import { isAgent, Micaforge } from "@micaforge/sdk-server";
import type { MiddlewareHandler } from "astro";

/** Set by the integration at build time. */
declare const __MICAFORGE__: { host: string; siteId: number };

/** `waitUntil` where the runtime has one: Cloudflare's adapter puts it in `locals`. */
interface Waiting {
  cfContext?: { waitUntil(promise: Promise<unknown>): void };
}

/** The key at run time. A server has it in its environment, and never in the build. */
const ingestKey = (): string | undefined => globalThis.process?.env?.["MICAFORGE_INGEST_KEY"];

export const onRequest: MiddlewareHandler = async (context, next) => {
  const startedAt = Date.now();
  const response = await next();
  const key = ingestKey();
  if (context.isPrerendered || !key || !isAgent(context.request.headers.get("user-agent"))) return response;

  // One client for each fetch: on an edge runtime a queue can outlive the request that filled it.
  const client = new Micaforge({ ...__MICAFORGE__, ingestKey: key, timeout: 2000, retries: 0, flushOnExit: false });
  const { method, headers } = context.request;
  // Not `request` itself: without `security.allowedDomains`, Astro puts "localhost" in its URL. The
  // SDK then takes the host from the header, and Micaforge refuses a host that is not the site's.
  const url = context.url.pathname + context.url.search;
  client.pageview({ method, headers, url, ip: context.clientAddress }, {
    status: response.status,
    contentType: response.headers.get("content-type") ?? undefined,
    durationMs: Date.now() - startedAt,
  });
  const sent = client.flush();
  const { cfContext } = context.locals as Waiting;
  if (cfContext) cfContext.waitUntil(sent);
  return response;
};

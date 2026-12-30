/**
 * What the site answers beyond its files:
 * - a client that asks for Markdown gets the Markdown copy of a page;
 * - an address with no page goes to the page it names, or lists the closest pages.
 */
import { copyPath, isPublicPage, pagePath } from "../src/lib/public-pages.ts";
import { namedPage, similarPages, type Page } from "./similar.ts";

/** The static files of the build. */
export interface Assets {
  fetch(request: Request): Promise<Response>;
}

/** 404.html has this comment in the place of the list. */
export const SLOT = "<!--closest-->";
/** A made-up address can become a real page, so browsers keep the redirect for a day only. */
const REDIRECT_AGE = "public, max-age=86400";
/** Files that a client asks for by name. The page that a missing one "names" would be a wrong answer. */
const FILE = /\.(?!html?$|mdx?$|txt$|php$)[a-z0-9]{1,8}$/i;
/** The names under which an agent looks for a description of the API. There is none, so it gets the pages. */
const DESCRIPTION = /(?:openapi|swagger)[^/]*$/i;
/** Addresses that only scanners ask for: `/.env`, `/.git/HEAD`. `/.well-known/` is not one. */
const HIDDEN = /\/\.(?!well-known\/)/;

let pages: Promise<Page[]> | undefined;
const moved = (location: string): Response =>
  new Response(null, { status: 301, headers: { location, "cache-control": REDIRECT_AGE } });

/** `pages.json` of the build. A failed read is not kept. */
function allPages(request: Request, assets: Assets): Promise<Page[]> {
  pages ??= assets
    .fetch(new Request(new URL("/pages.json", request.url)))
    .then((response) => response.json() as Promise<Page[]>)
    .catch(() => {
      pages = undefined;
      return [];
    });
  return pages;
}

/** The quality of each type in an `Accept` header. */
function accepted(accept: string | null): Map<string, number> {
  const types = (accept ?? "").split(",").map((part) => {
    const [type = "", ...params] = part.trim().toLowerCase().split(";");
    const q = params.map((param) => param.trim()).find((param) => param.startsWith("q="));
    return [type.trim(), q ? Number(q.slice(2)) || 0 : 1] as const;
  });
  return new Map(types);
}

/** True when the client names Markdown and does not put HTML first, as coding agents do. */
export function wantsMarkdown(accept: string | null): boolean {
  const types = accepted(accept);
  const markdown = types.get("text/markdown") ?? 0;
  return markdown > 0 && markdown >= (types.get("text/html") ?? 0);
}

const escape = (text: string) =>
  text.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

function withHeaders(response: Response, headers: Record<string, string>): Response {
  const out = new Response(response.body, response);
  for (const [name, value] of Object.entries(headers)) out.headers.set(name, value);
  return out;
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
 * The answer to an address with no file. The asset layer could give the 404 page, but it puts
 * the `_headers` rule of the address on it. A browser that asked for a new `/_astro/` file in
 * the middle of a deploy would then keep it as missing for a year. So `wrangler.jsonc` leaves
 * the miss to the Worker, `/_astro/` included.
 */
async function missing(request: Request, assets: Assets): Promise<Response> {
  const { pathname, origin, search } = new URL(request.url);
  // `/pricing/.md`: the address of a page with ".md" behind its slash.
  if (pathname.endsWith("/.md")) return moved(origin + copyPath(pathname.slice(0, -".md".length)));
  const known = HIDDEN.test(pathname) || (FILE.test(pathname) && !DESCRIPTION.test(pathname)) ? [] : await allPages(request, assets);
  const asksForCopy = /\.mdx?$/.test(pathname);

  const named = FILE.test(pathname) ? undefined : namedPage(pathname, known);
  if (named) return moved(origin + (asksForCopy ? copyPath(named.path) : named.path + search));

  const near = similarPages(pathname, known);
  const markdown = asksForCopy || /\.txt$/.test(pathname) || !accepted(request.headers.get("accept")).has("text/html");
  if (markdown) {
    const list = near.map((page) => `- [${page.title}](${origin}${copyPath(page.path)}): ${page.description}`);
    const body = [
      "# Page not found",
      `There is no page at ${pathname.slice(0, 200)}.`,
      ...(list.length ? ["The closest pages:", list.join("\n")] : []),
      `All pages: ${origin}/llms.txt`,
    ];
    const headers = { "content-type": "text/markdown; charset=utf-8", "cache-control": "no-store", vary: "accept" };
    return new Response(request.method === "HEAD" ? null : `${body.join("\n\n")}\n`, { status: 404, headers });
  }

  const page = await assets.fetch(new Request(new URL("/404/", request.url)));
  const headers = new Headers(page.headers);
  for (const name of ["etag", "content-length", "last-modified"]) headers.delete(name);
  headers.set("cache-control", "no-store");
  headers.set("vary", "accept");
  const rows = near.map((row) => `<li><a href="${escape(row.path)}">${escape(row.title)}</a><span>${escape(row.description)}</span></li>`);
  const html = (await page.text()).replace(SLOT, () => (rows.length ? `<h2>The closest pages</h2><ul>${rows.join("")}</ul>` : ""));
  return new Response(request.method === "HEAD" ? null : html, { status: 404, headers });
}

/** The asset layer names no charset, and a browser then reads "·" and "é" in the old Western one. */
const textType = (pathname: string): Record<string, string> => ({
  "content-type": `text/${pathname.endsWith(".md") ? "markdown" : "plain"}; charset=utf-8`,
});

/** The answer to a request for the public site. */
export async function answer(request: Request, assets: Assets): Promise<Response> {
  const { pathname, origin } = new URL(request.url);
  const isPage = pathname.endsWith("/") && isPublicPage(pathname);

  if (isPage && wantsMarkdown(request.headers.get("accept"))) {
    const copy = await assets.fetch(new Request(new URL(copyPath(pathname), request.url), request));
    if (copy.ok || copy.status === 304) return withHeaders(copy, { ...textType(".md"), vary: "accept", link: `<${origin}${pathname}>; rel="canonical"` });
  }
  const file = await assets.fetch(request);
  if (file.status === 404) return missing(request, assets);
  if (!file.ok) return permanentMove(file);
  if (isPage)
    return withHeaders(file, { vary: "accept", link: `<${origin}${copyPath(pathname)}>; rel="alternate"; type="text/markdown"` });
  if (pathname.endsWith(".md")) return withHeaders(file, { ...textType(pathname), link: `<${origin}${pagePath(pathname)}>; rel="canonical"` });
  if (pathname.endsWith(".txt")) return withHeaders(file, textType(pathname));
  return file;
}

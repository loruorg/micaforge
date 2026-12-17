/**
 * `data-404`: a page that is a 404 reports one `error` event named `404`. That
 * is a broken inbound link, not an exception.
 *
 * A page is a 404 when it carries the `data-mf-404` marker, or when the
 * browser says the server answered the document with status 404 (Navigation
 * Timing's `responseStatus`). The second needs no change to the site's 404
 * page, and costs no request: the browser already holds the status. A browser
 * that does not report it, or a single-page app that draws its own "not found"
 * after a 200, still needs the marker.
 *
 * A plugin rather than core code because it is opt-in and the page is read
 * once, so it does not matter that this runs a moment after the page.
 */
import { plugin } from "./plugin.js";

/** True when the browser reports this document was answered 404. */
export const answered404 = (w: any): boolean => {
  const p = w.performance,
    nav = p && p.getEntriesByType && p.getEntriesByType("navigation")[0];
  return !!nav && nav.responseStatus == 404;
};

plugin("track404", (t, w) => {
  if (w.document.querySelector("[data-mf-404]") || answered404(w)) t.x("error", { name: "404" });
});

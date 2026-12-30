/** A pageview for each page a reader opens after the first. */
import type { TrackerApi } from "@micaforge/sdk";

interface RouteUpdate {
  location: { pathname: string; search: string };
  previousLocation: { pathname: string; search: string } | null;
}

export function onRouteDidUpdate({ location, previousLocation }: RouteUpdate): void {
  // The tracker counts the first page itself. A jump to a heading is not a new page.
  if (!previousLocation || (location.pathname === previousLocation.pathname && location.search === previousLocation.search)) return;
  // Docusaurus sets the new title in the same commit, but after this call.
  setTimeout(() => {
    (globalThis as { micaforge?: Partial<TrackerApi> }).micaforge?.pageview?.();
  });
}

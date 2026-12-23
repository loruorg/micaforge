/** What the dashboard screens share when they ask the API for figures. */
import { ApiError } from "../../lib/api";
import type { Audience, Envelope, Filter } from "../../lib/api";

/** Which site, days, audience and filters are on screen. */
export interface Reading {
  siteId: number | undefined;
  range: string;
  audience: Audience;
  filters: Filter[];
  filtersJson: string;
  timezone: string | undefined;
}

export function envelope(q: Reading, extra?: Partial<Envelope>): Envelope {
  return {
    ...extra,
    site: q.siteId as number,
    range: q.range,
    audience: extra?.audience ?? q.audience,
    ...(q.filters.length ? { filters: q.filters } : {}),
  };
}

/** The shared query key shape: ["stats", endpoint, site, range, audience, filters]. */
export function statsKey(
  endpoint: string,
  q: Pick<Reading, "siteId" | "range" | "audience" | "filtersJson">,
  ...extra: (string | number | boolean | null)[]
): (string | number | boolean | null)[] {
  return ["stats", endpoint, q.siteId ?? null, q.range, q.audience, q.filtersJson, ...extra];
}

/**
 * A rate the API sends as a percentage (0 to 100: `bounce_rate`,
 * `verified_pct`, `delta_pct`, `conversion_rate`), as the fraction `pct`
 * formats.
 */
export const fromPercent = (v: number | null | undefined): number | null =>
  v == null || !Number.isFinite(v) ? null : v / 100;

/** Epoch values arrive in seconds from some stores and milliseconds from others. */
export const toMs = (t: number): number => (t < 1e12 ? t * 1000 : t);

export const errorDetail = (e: unknown): string =>
  e instanceof ApiError
    ? e.code === "network"
      ? "The Micaforge server did not answer. Check that it is running, then try again."
      : e.message
    : "Something went wrong between the dashboard and the server.";

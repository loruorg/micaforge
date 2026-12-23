/**
 * Date ranges as calendar days, in the site's time zone: which days a named
 * range covers, and the range one step before or after it.
 *
 * A range is one string everywhere in the dashboard: a name the API knows
 * (`30d`) or two ends (`2026-12-01..2026-12-07`, the last day included).
 */
import { dayKey, spanText } from "./time";

export const RANGE_NAMES: Record<string, string> = {
  today: "Today",
  yesterday: "Yesterday",
  "24h": "Last 24 hours",
  "7d": "Last 7 days",
  "30d": "Last 30 days",
  "90d": "Last 90 days",
  mtd: "Month to date",
  ytd: "Year to date",
  "12mo": "Last 12 months",
  all: "All time",
};

const DAY = 86_400_000;
const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** A day as noon UTC, where adding whole days never crosses into another. */
const at = (day: string): number => Date.parse(`${day}T12:00:00Z`);
const key = (t: number): string => dayKey(t, "UTC");
export const addDays = (day: string, n: number): string => key(at(day) + n * DAY);

function addMonths(day: string, n: number): string {
  const [y, m, d] = day.split("-").map(Number);
  const last = new Date(Date.UTC(y, m - 1 + n + 1, 0)).getUTCDate();
  return key(Date.UTC(y, m - 1 + n, Math.min(d, last), 12));
}

/** The two ends of a written range, or null for a named one. */
export function ends(range: string): { start: string; end: string } | null {
  const cut = range.indexOf("..");
  if (cut <= 0) return null;
  const start = range.slice(0, cut);
  const end = range.slice(cut + 2);
  return start && end ? { start, end } : null;
}

/** The first and last day a range covers, or null where it has no such days. */
export function days(range: string, zone?: string, now = Date.now()): { from: string; to: string } | null {
  const today = dayKey(now, zone);
  const written = ends(range);
  if (written) {
    const day = (v: string) => (DATE.test(v) ? v : Number.isFinite(Date.parse(v)) ? dayKey(Date.parse(v), zone) : null);
    const from = day(written.start);
    // A moment ends a range before itself: midnight belongs to the day before.
    const to = DATE.test(written.end) ? written.end : day(new Date(Date.parse(written.end) - 1).toISOString());
    return from && to ? { from, to } : null;
  }
  switch (range) {
    case "today":
      return { from: today, to: today };
    case "yesterday":
      return { from: addDays(today, -1), to: addDays(today, -1) };
    case "mtd":
      return { from: `${today.slice(0, 8)}01`, to: today };
    case "ytd":
      return { from: `${today.slice(0, 4)}-01-01`, to: today };
    case "12mo":
      return { from: addMonths(`${today.slice(0, 8)}01`, -11), to: today };
    default: {
      const n = /^(\d+)d$/.exec(range);
      return n ? { from: addDays(today, 1 - Number(n[1])), to: today } : null;
    }
  }
}

const count = (r: { from: string; to: string }): number => Math.round((at(r.to) - at(r.from)) / DAY) + 1;

/**
 * The range one step earlier (-1) or later (+1), or null when there is none:
 * nothing comes after today, and `24h` and `all` have no neighbours.
 */
export function shift(range: string, by: -1 | 1, zone?: string, now = Date.now()): string | null {
  const span = days(range, zone, now);
  if (!span) return null;
  const today = dayKey(now, zone);
  const n = count(span);
  let from = addDays(span.from, by * n);
  let to = addDays(span.to, by * n);
  const byMonth = range === "mtd" || wholeMonth(span);
  if (byMonth) {
    from = addMonths(span.from, by);
    to = addDays(addMonths(from, 1), -1);
  }
  if (from > today) return null;
  if (to >= today) {
    if (byMonth) return "mtd";
    if (n === 1) return "today";
    if ([7, 30, 90].includes(n)) return `${n}d`;
    to = today;
  }
  if (from === to && from === addDays(today, -1)) return "yesterday";
  return `${from}..${to}`;
}

/** One whole calendar month. */
function wholeMonth(r: { from: string; to: string }): boolean {
  return r.from.endsWith("-01") && r.to === addDays(addMonths(r.from, 1), -1);
}

/** The dates a range covers: "Nov 24 to Dec 23". */
export function daysText(range: string, zone?: string): string | null {
  const span = days(range, zone);
  return span ? spanText(at(span.from), at(span.to), "UTC") : null;
}

/** A range by its name, or by its dates when it has none. */
export const rangeName = (range: string, zone?: string): string =>
  RANGE_NAMES[range] ?? daysText(range, zone) ?? range;

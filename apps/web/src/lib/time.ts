/**
 * Dates and times as the dashboard writes them.
 *
 * Every figure is counted in the site's own time zone, so every date beside a
 * figure is written in that zone too. A browser in New York would otherwise
 * label a UTC day with the date before it.
 *
 * The interface is in English, so its dates are as well. A browser set to a
 * language it holds no month names for writes "M12 7".
 */
export const LOCALE = "en-US";

export type Step = "minute" | "hour" | "day" | "week" | "month";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const cache = new Map<string, Intl.DateTimeFormat>();

function formatter(opts: Intl.DateTimeFormatOptions, zone?: string): Intl.DateTimeFormat {
  const key = `${zone ?? ""}|${JSON.stringify(opts)}`;
  let f = cache.get(key);
  if (!f) {
    try {
      f = new Intl.DateTimeFormat(LOCALE, { hourCycle: "h23", ...opts, ...(zone ? { timeZone: zone } : {}) });
    } catch {
      // A zone name this browser does not know.
      f = new Intl.DateTimeFormat(LOCALE, { hourCycle: "h23", ...opts });
    }
    cache.set(key, f);
  }
  return f;
}

export const write = (t: number, opts: Intl.DateTimeFormatOptions, zone?: string): string =>
  Number.isFinite(t) ? formatter(opts, zone).format(t) : "–";

/** "Dec 23, 2026" */
export const dateText = (t: number, zone?: string): string =>
  write(t, { month: "short", day: "numeric", year: "numeric" }, zone);

/** "Dec 23, 14:05" */
export const dateTimeText = (t: number, zone?: string): string =>
  write(t, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }, zone);

/** "14:05" */
export const clockText = (t: number, zone?: string): string =>
  write(t, { hour: "2-digit", minute: "2-digit" }, zone);

/** The calendar day a moment falls on, as `2026-12-23`. */
export function dayKey(t: number, zone?: string): string {
  const parts = formatter({ year: "numeric", month: "2-digit", day: "2-digit" }, zone).formatToParts(t);
  const of = (type: string) => parts.find((p) => p.type === type)?.value ?? "";
  return `${of("year")}-${of("month")}-${of("day")}`;
}

/** The width of the buckets a series is cut in, read off their starts. */
export function stepOf(times: number[]): Step {
  if (times.length < 2) return "day";
  const gaps: number[] = [];
  for (let i = 1; i < times.length; i++) gaps.push(times[i] - times[i - 1]);
  gaps.sort((a, b) => a - b);
  const gap = gaps[gaps.length >> 1];
  if (gap < 30 * MINUTE) return "minute";
  if (gap < 20 * HOUR) return "hour";
  if (gap < 6 * DAY) return "day";
  if (gap < 25 * DAY) return "week";
  return "month";
}

/** A bucket on the time axis, short. */
export function axisText(t: number, step: Step, zone?: string): string {
  if (step === "minute") return clockText(t, zone);
  if (step === "hour") {
    const clock = clockText(t, zone);
    // Midnight is where one day ends, so it says which one starts.
    return clock === "00:00" ? write(t, { month: "short", day: "numeric" }, zone) : clock;
  }
  if (step === "month") {
    const january = write(t, { month: "numeric" }, zone) === "1";
    return write(t, january ? { month: "short", year: "numeric" } : { month: "short" }, zone);
  }
  return write(t, { month: "short", day: "numeric" }, zone);
}

/** A bucket named in full, for the reading under the cursor. */
export function bucketText(t: number, step: Step, zone?: string): string {
  const year = dayKey(t, zone).slice(0, 4) === dayKey(Date.now(), zone).slice(0, 4) ? undefined : "numeric";
  switch (step) {
    case "minute":
    case "hour":
      return write(t, { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }, zone);
    case "week":
      return `Week of ${write(t, { month: "short", day: "numeric", year }, zone)}`;
    case "month":
      return write(t, { month: "long", year: "numeric" }, zone);
    default:
      return write(t, { weekday: "short", month: "short", day: "numeric", year }, zone);
  }
}

/** Two days as one stretch: "Dec 17 to Dec 23", with the year where it is not this one. */
export function spanText(from: number, to: number, zone?: string): string {
  const a = dayKey(from, zone);
  const b = dayKey(to, zone);
  const thisYear = dayKey(Date.now(), zone).slice(0, 4);
  const year = a.slice(0, 4) !== b.slice(0, 4) || b.slice(0, 4) !== thisYear;
  const say = (t: number) => write(t, { month: "short", day: "numeric", ...(year ? { year: "numeric" } : {}) }, zone);
  return a === b ? say(from) : `${say(from)} to ${say(to)}`;
}

/* ── a moment in a form field, in the site's zone ────────────────────────── */

/** How far `zone` is ahead of UTC at `t`, in milliseconds. */
function ahead(t: number, zone?: string): number {
  const parts = formatter(
    { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" },
    zone,
  ).formatToParts(t);
  const of = (type: string) => Number(parts.find((p) => p.type === type)?.value);
  return Date.UTC(of("year"), of("month") - 1, of("day"), of("hour"), of("minute")) - Math.floor(t / MINUTE) * MINUTE;
}

/** A moment as the value of a `datetime-local` field. */
export const toField = (t: number, zone?: string): string =>
  new Date(t + ahead(t, zone)).toISOString().slice(0, 16);

/** The value of a `datetime-local` field as a moment, or null when it is not one. */
export function fromField(value: string, zone?: string): number | null {
  const wall = Date.parse(`${value}Z`);
  if (!value || !Number.isFinite(wall)) return null;
  // The offset is read at the moment itself, so ask twice around a clock change.
  const near = wall - ahead(wall, zone);
  return wall - ahead(near, zone);
}

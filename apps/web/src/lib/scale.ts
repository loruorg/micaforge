/** Round axis steps: a scale is read in clean numbers and starts at zero. */
import { compact, duration, num } from "./format";

export type Unit = "count" | "percent" | "seconds" | "ratio";

const CLOCK = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 14_400, 28_800, 86_400];

function niceStep(raw: number, unit: Unit): number {
  if (unit === "seconds") return CLOCK.find((s) => s >= raw) ?? Math.ceil(raw / 86_400) * 86_400;
  const mag = 10 ** Math.floor(Math.log10(raw));
  const norm = raw / mag;
  const step = (norm <= 1 ? 1 : norm <= 2 ? 2 : norm <= 2.5 ? 2.5 : norm <= 5 ? 5 : 10) * mag;
  return unit === "count" ? Math.max(1, Math.ceil(step)) : step;
}

/** Ticks from zero to the first round number at or above `max`. */
export function ticks(max: number, unit: Unit, count: number): number[] {
  if (!(max > 0)) return unit === "percent" ? [0, 50, 100] : [0, 1];
  const step = niceStep(max / count, unit);
  const top = Math.ceil(max / step - 1e-9);
  const out = Array.from({ length: top + 1 }, (_, i) => Number((i * step).toPrecision(12)));
  return unit === "percent" ? out.filter((v) => v <= 100) : out;
}

/** An axis number. One style for the whole axis, so it is written for its top. */
export function tickText(v: number, top: number, unit: Unit): string {
  if (unit === "percent") return `${Number(v.toFixed(1))}%`;
  if (unit === "seconds") return v === 0 ? "0" : duration(v);
  if (unit === "ratio") return String(Number(v.toFixed(2)));
  if (top < 10_000 || v === 0) return num(v);
  const k = v / (top >= 1_000_000 ? 1_000_000 : 1000);
  return `${Number(k.toFixed(1))}${top >= 1_000_000 ? "M" : "K"}`;
}

/** A value read off a chart, in full. */
export function valueText(v: number, unit: Unit): string {
  if (unit === "percent") return `${Number(v.toFixed(1))}%`;
  if (unit === "seconds") return duration(v);
  if (unit === "ratio") return v.toFixed(v >= 100 ? 0 : 2);
  return Math.abs(v) >= 10_000_000 ? compact(v) : num(v);
}

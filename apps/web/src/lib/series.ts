/**
 * The one rule for a time series whose last bucket is still open: the bucket
 * is drawn, marked as partial, and left out of every trend reading. A day that
 * is half over always reads as a fall, so no peak, rise or fall is read off it.
 */

/**
 * The index of the first bucket that has not ended yet, or `times.length` when
 * every bucket is whole. `times` are bucket starts in milliseconds, ascending;
 * a bucket ends where the next one starts, and the last one after the same
 * step as the one before it.
 */
export function partialFrom(times: number[], now: number = Date.now()): number {
  const n = times.length;
  if (n < 2) return n;
  // Some stores send seconds, some milliseconds.
  const ms = (t: number) => (t < 1e12 ? t * 1000 : t);
  const step = ms(times[n - 1]) - ms(times[n - 2]);
  if (step <= 0) return n;
  let i = n;
  while (i > 0 && ms(times[i - 1]) + step > now) i--;
  return i;
}

export interface Moves {
  /** Largest value, or -1 with no data. */
  peakAt: number;
  /** Smallest value, or -1 with no data. */
  lowAt: number;
  /** Largest relative rise from one bucket to the next, as a fraction. */
  rise: number;
  riseAt: number;
  /** Largest relative fall from one bucket to the next, as a fraction (negative). */
  fall: number;
  fallAt: number;
  /** Largest absolute rise from one bucket to the next. */
  surgeBy: number;
  surgeAt: number;
}

/** The peak and the steepest moves, read over whole buckets only. */
export function moves(values: (number | null)[], times: number[], now: number = Date.now()): Moves {
  const end = Math.min(values.length, partialFrom(times, now));
  const out: Moves = { peakAt: -1, lowAt: -1, rise: 0, riseAt: -1, fall: 0, fallAt: -1, surgeBy: 0, surgeAt: -1 };
  let peak = -Infinity;
  let low = Infinity;
  for (let i = 0; i < end; i++) {
    const v = values[i];
    if (v != null && v > peak) {
      peak = v;
      out.peakAt = i;
    }
    if (v != null && v < low) {
      low = v;
      out.lowAt = i;
    }
    if (i === 0) continue;
    const a = values[i - 1];
    if (a == null || v == null) continue;
    if (v - a > out.surgeBy) {
      out.surgeBy = v - a;
      out.surgeAt = i;
    }
    if (a <= 0) continue;
    const d = (v - a) / a;
    if (d > out.rise) {
      out.rise = d;
      out.riseAt = i;
    }
    if (d < out.fall) {
      out.fall = d;
      out.fallAt = i;
    }
  }
  return out;
}

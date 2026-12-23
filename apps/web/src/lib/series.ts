/**
 * The one rule for a time series whose last bucket is still open: it is drawn,
 * marked as open, and never compared. A day that is half over reads as a fall.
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

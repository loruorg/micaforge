/**
 * Host strings for the SDK's own requests. Apart from `core.ts`, which the tracker
 * bundles under a hard size budget.
 */

/** `s` without its trailing slashes. A loop: `/\/+$/` is quadratic on a long run of slashes. */
export const trimSlashes = (s: string): string => {
  let end = s.length;
  while (end && s[end - 1] == "/") end--;
  return s.slice(0, end);
};

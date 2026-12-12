/**
 * Motion for the dashboard: where a value or a shape changes, it moves from
 * the old state to the new one, so the reader sees which way it went.
 *
 * Every function here is a no-op under `prefers-reduced-motion`: the new state
 * is written at once. Every animation is interruptible: a new target starts
 * from what is on screen, never from the old start.
 */
import { animate } from "motion";
import { useEffect, useLayoutEffect, useRef } from "react";

/** The motion tokens in tokens.css, for code that animates in JavaScript. */
export const EASE_OUT = [0.23, 1, 0.32, 1] as const;
export const EASE_IN_OUT = [0.77, 0, 0.175, 1] as const;
/** A figure counting to its new value. */
export const FIGURE_S = 0.32;
/** A chart changing shape. */
export const MORPH_S = 0.42;
/** A row moving to its new rank. */
export const REORDER_MS = 280;

export function reducedMotion(): boolean {
  return typeof window === "undefined" || !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

/* ── figures ─────────────────────────────────────────────────────────────── */

type Parsed = { pre: string; n: number; post: string; decimals: number; grouped: boolean };

/**
 * A formatted figure split into the number and the words around it:
 * "48,213", "3.2%", "1.4k", "$120". A string with more than one number in it
 * ("2m 14s") is not a single quantity and does not count.
 */
export function parseFigure(text: string): Parsed | null {
  const m = /^([^\d-]*?)(-?\d[\d,]*(?:\.\d+)?)(\D*)$/.exec(text);
  if (!m) return null;
  const raw = m[2];
  const n = Number(raw.replace(/,/g, ""));
  if (!Number.isFinite(n)) return null;
  const dot = raw.indexOf(".");
  return { pre: m[1], n, post: m[3], decimals: dot < 0 ? 0 : raw.length - dot - 1, grouped: raw.includes(",") };
}

function formatLike(p: Parsed, n: number): string {
  const body = n.toLocaleString("en-US", {
    minimumFractionDigits: p.decimals,
    maximumFractionDigits: p.decimals,
    useGrouping: p.grouped || Math.abs(n) >= 10_000,
  });
  return `${p.pre}${body}${p.post}`;
}

/**
 * Writes `text` into the element, counting from the figure on screen to the
 * new one when both are the same kind of number (same words around them).
 * Anything else is swapped at once.
 */
export function useCountTo(text: string) {
  const ref = useRef<HTMLSpanElement>(null);
  const shown = useRef<{ text: string; n: number | null }>({ text, n: parseFigure(text)?.n ?? null });
  const run = useRef<{ stop(): void } | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const before = shown.current;
    const to = parseFigure(text);
    const from = parseFigure(before.text);
    run.current?.stop();
    run.current = null;
    const same = to && from && to.pre === from.pre && to.post === from.post && before.n != null;
    if (!same || reducedMotion() || before.text === text) {
      el.textContent = text;
      shown.current = { text, n: to?.n ?? null };
      return;
    }
    const start = before.n as number;
    el.textContent = formatLike(to, start);
    run.current = animate(start, to.n, {
      duration: FIGURE_S,
      ease: EASE_OUT,
      onUpdate: (v: number) => {
        el.textContent = formatLike(to, v);
        shown.current = { text: el.textContent, n: v };
      },
      onComplete: () => {
        el.textContent = text;
        shown.current = { text, n: to.n };
      },
    });
  }, [text]);

  useEffect(() => () => run.current?.stop(), []);
  return ref;
}

/* ── rows that move to their new rank ───────────────────────────────────── */

/**
 * FLIP for a list whose items carry `data-flip-key`. When the order changes,
 * each item that stayed slides from its old place to its new one, and a new
 * item fades in. Nothing moves on the first render.
 */
export function useReorder<T extends HTMLElement>(order: string) {
  const ref = useRef<T>(null);
  const tops = useRef<Map<string, number> | null>(null);

  useLayoutEffect(() => {
    const host = ref.current;
    if (!host) return;
    const items = Array.from(host.querySelectorAll<HTMLElement>("[data-flip-key]"));
    const base = host.getBoundingClientRect().top;
    const next = new Map<string, number>();
    for (const el of items) {
      el.getAnimations().forEach((a) => a.cancel());
      next.set(el.dataset.flipKey as string, el.getBoundingClientRect().top - base);
    }
    const prev = tops.current;
    tops.current = next;
    if (!prev || reducedMotion()) return;
    for (const el of items) {
      const key = el.dataset.flipKey as string;
      const was = prev.get(key);
      const now = next.get(key) as number;
      if (was == null) {
        el.animate([{ opacity: 0 }, { opacity: 1 }], { duration: REORDER_MS, easing: "ease-out" });
      } else if (Math.abs(was - now) > 0.5) {
        el.animate([{ transform: `translateY(${was - now}px)` }, { transform: "translateY(0)" }], {
          duration: REORDER_MS,
          easing: `cubic-bezier(${EASE_IN_OUT.join(",")})`,
        });
      }
    }
  }, [order]);

  return ref;
}

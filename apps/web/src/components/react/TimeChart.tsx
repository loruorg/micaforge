/**
 * The time-series chart used across the dashboard.
 *
 * Four rules keep it readable and honest:
 *
 *   1. THE SCALE STARTS AT ZERO AND REACHES THE HIGHEST VALUE. Nothing is cut
 *      off, and every label on the axis is a round number.
 *   2. A LINE NEVER LEAVES ITS DATA. People are a smooth line and AI crawlers a
 *      stepped one, so the two differ by shape as well as by colour. The smooth
 *      line is monotone: between two points it stays between their values.
 *   3. AN OPEN BUCKET LOOKS OPEN. The part that leads to a day still running is
 *      dashed, so half a day never reads as a fall.
 *   4. ONE READING, ONE PLACE. The cursor line snaps to a bucket and one card
 *      gives its date and every value on it. The arrow keys do the same.
 *
 * Series that share a scale lie over each other. Series that do not are drawn
 * in rows, each on its own axis: two scales on one plot would invent a relation
 * that is not in the data.
 */
import type { CSSProperties, KeyboardEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { animate } from "motion";
import { EASE_IN_OUT, MORPH_S, reducedMotion } from "./motion";
import { delta as change, pct } from "../../lib/format";
import { ticks as ticksTo, tickText, valueText } from "../../lib/scale";
import type { Unit } from "../../lib/scale";
import { partialFrom } from "../../lib/series";
import { axisText, bucketText, clockText, dayKey, stepOf } from "../../lib/time";
import type { Step } from "../../lib/time";

export type { Unit } from "../../lib/scale";

export interface ChartSeries {
  id: string;
  label: string;
  /** A CSS colour, normally var(--mf-people) or var(--mf-ai). */
  color: string;
  values: (number | null)[];
  /** `line` for people, `step` for AI crawlers, `bar` for counts per minute. */
  shape?: "line" | "step" | "bar";
  /** The earlier period: a thin dashed line on the scale of the series it is compared with. */
  compare?: boolean;
  /** The series' own bucket starts, where they differ from the chart's. */
  times?: number[];
  /** Said beside the label in the legend, for example the dates it covers. */
  note?: string;
}

/** Something a person wrote about a moment, or a stretch, of the chart. */
export interface ChartNote {
  id: string;
  /** Index into `times`. */
  at: number;
  /** The last index, for a note that covers a stretch. */
  to?: number;
  label: string;
  color?: string;
}

export interface TimeChartProps {
  times: number[];
  series: ChartSeries[];
  unit?: Unit;
  /** `rows` draws each series in its own row with its own axis. */
  layout?: "overlay" | "rows";
  /** In rows: every row on one scale, so their heights compare. */
  sharedScale?: boolean;
  height?: number;
  /** The zone the buckets were cut in. */
  timeZone?: string;
  notes?: ChartNote[];
  /** Called with the first and last bucket of a stretch dragged with the mouse. */
  onSelectRange?: (from: number, to: number) => void;
  /** Called with a bucket that was clicked. */
  onPick?: (index: number) => void;
  /** What a click on a bucket does, for the reading: "Click to open this day". */
  pickHint?: string;
  /** Example data. Said in the legend. */
  demo?: boolean;
  /** Off for a chart that is refreshed in place on a timer. */
  animated?: boolean;
  emptyLabel?: string;
  /** Controls for this chart, at the end of its legend row. */
  tools?: ReactNode;
  className?: string;
}

type Point = [number, number];

const ROW_GAP = 14;
const ROW_HEAD = 20;
/** Width of one digit of the 11px axis face, and of one letter of its dates. */
const DIGIT_W = 6.4;
const LETTER_W = 6.1;
const DOTS_UP_TO = 14;

const STRIDES: Record<Step, number[]> = {
  minute: [1, 2, 5, 10, 15, 30, 60, 120, 240],
  hour: [1, 2, 3, 6, 12, 24, 48, 72, 168],
  day: [1, 2, 3, 7, 14, 28, 56],
  week: [1, 2, 4, 8, 13, 26],
  month: [1, 2, 3, 6, 12, 24],
};

function useWidth() {
  const ref = useRef<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(960);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const read = () => setWidth((w) => (Math.abs(el.clientWidth - w) > 1 && el.clientWidth > 0 ? el.clientWidth : w));
    read();
    if (typeof ResizeObserver === "undefined") return;
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return [ref, width] as const;
}

/* ── the lines ───────────────────────────────────────────────────────────── */

const f = (n: number): string => n.toFixed(2);

/**
 * A smooth line that never overshoots (Fritsch and Carlson): the tangent at a
 * peak or a low is flat, so no part of the curve is higher or lower than the
 * points around it.
 */
function smoothPath(p: Point[]): string {
  const n = p.length;
  if (n === 0) return "";
  if (n === 1) return `M${f(p[0][0])},${f(p[0][1])}`;
  const slope: number[] = [];
  for (let i = 0; i < n - 1; i++) slope.push((p[i + 1][1] - p[i][1]) / (p[i + 1][0] - p[i][0] || 1));
  const tangent: number[] = [slope[0]];
  for (let i = 1; i < n - 1; i++) {
    const [a, b] = [slope[i - 1], slope[i]];
    tangent.push(a * b <= 0 ? 0 : (2 * a * b) / (a + b));
  }
  tangent.push(slope[n - 2]);
  let d = `M${f(p[0][0])},${f(p[0][1])}`;
  for (let i = 0; i < n - 1; i++) {
    const h = (p[i + 1][0] - p[i][0]) / 3;
    d += `C${f(p[i][0] + h)},${f(p[i][1] + tangent[i] * h)} ${f(p[i + 1][0] - h)},${f(p[i + 1][1] - tangent[i + 1] * h)} ${f(p[i + 1][0])},${f(p[i + 1][1])}`;
  }
  return d;
}

/** A crawler fetches in jumps, so its line changes level halfway between two buckets. */
function stepPath(p: Point[]): string {
  if (p.length === 0) return "";
  let d = `M${f(p[0][0])},${f(p[0][1])}`;
  for (let i = 1; i < p.length; i++) {
    d += `H${f((p[i - 1][0] + p[i][0]) / 2)}V${f(p[i][1])}H${f(p[i][0])}`;
  }
  return d;
}

/** A column with a rounded top, standing on the baseline. */
function barPath(x: number, y: number, w: number, base: number): string {
  const h = base - y;
  if (h <= 0) return "";
  const r = Math.min(3, w / 2, h);
  return `M${f(x)},${f(base)}V${f(y + r)}q0,${f(-r)} ${f(r)},${f(-r)}h${f(w - 2 * r)}q${f(r)},0 ${f(r)},${f(r)}V${f(base)}Z`;
}

/** The height of a drawn line at `x`, read off the straight run around it. */
function heightAt(p: Point[], x: number): number {
  if (x <= p[0][0]) return p[0][1];
  const last = p[p.length - 1];
  if (x >= last[0]) return last[1];
  let lo = 0;
  let hi = p.length - 1;
  while (hi - lo > 1) {
    const mid = (lo + hi) >> 1;
    if (p[mid][0] <= x) lo = mid;
    else hi = mid;
  }
  const [x0, y0] = p[lo];
  const [x1, y1] = p[hi];
  return x1 === x0 ? y1 : y0 + ((y1 - y0) * (x - x0)) / (x1 - x0);
}

interface Drawn {
  whole: string;
  open: string;
  area: string;
}

/** One series as paths: the closed buckets, the stretch to an open one, and the wash under both. */
function draw(p: Point[], openAt: number, shape: ChartSeries["shape"], base: number): Drawn {
  const line = shape === "step" ? stepPath : smoothPath;
  const closed = p.slice(0, Math.max(0, openAt));
  const rest = p.slice(Math.max(0, openAt - 1));
  const whole = line(closed.length ? closed : p);
  const open = closed.length && rest.length > 1 ? line(rest) : "";
  const all = open ? `${whole}${open.replace(/^M[^A-Z]+/, "")}` : whole;
  const area = p.length > 1 ? `${all}V${f(base)}H${f(p[0][0])}Z` : "";
  return { whole, open, area };
}

/* ── keys ────────────────────────────────────────────────────────────────── */

/** A short piece of the line itself, so a series is named by its shape too. */
function Key({ series }: { series: Pick<ChartSeries, "color" | "shape" | "compare"> }) {
  if (series.shape === "bar") {
    return (
      <svg className="mf-chart__key" width="14" height="10" viewBox="0 0 14 10" aria-hidden="true">
        <rect x="2" y="1" width="4" height="9" rx="1" fill={series.color} />
        <rect x="8" y="4" width="4" height="6" rx="1" fill={series.color} />
      </svg>
    );
  }
  const d = series.compare ? "M1 5H15" : series.shape === "step" ? "M1 8H6V3H15" : "M1 7C5 7 6 3 9 3S13 5 15 4";
  return (
    <svg className="mf-chart__key" width="16" height="10" viewBox="0 0 16 10" aria-hidden="true">
      <path
        d={d}
        fill="none"
        stroke={series.color}
        strokeWidth={series.compare ? 1.5 : 2}
        strokeDasharray={series.compare ? "3 2.5" : undefined}
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/* ── the chart ───────────────────────────────────────────────────────────── */

export function TimeChart({
  times,
  series,
  unit = "count",
  layout = "overlay",
  sharedScale = false,
  height = 300,
  timeZone,
  notes = [],
  onSelectRange,
  onPick,
  pickHint,
  demo = false,
  animated = true,
  emptyLabel = "No data for this period.",
  tools,
  className,
}: TimeChartProps) {
  const uid = useId().replace(/:/g, "");
  const [wrapRef, width] = useWidth();
  const [at, setAt] = useState<number | null>(null);
  const [drag, setDrag] = useState<{ a: number; b: number } | null>(null);
  const [byKey, setByKey] = useState(false);

  const n = times.length;
  const step = useMemo(() => stepOf(times), [times]);
  const openAt = useMemo(() => (demo ? n : partialFrom(times)), [times, n, demo]);
  const empty = n === 0 || series.every((s) => s.values.every((v) => v == null || v === 0));
  const bars = series.some((s) => s.shape === "bar");

  /* ── scale and rows ──────────────────────────────────────────────────── */

  const top = layout === "rows" ? 4 : 12;
  const bottom = 26;
  const right = 12;

  /** Each row holds one series and the earlier period it is compared with. */
  const rows = useMemo(() => {
    if (layout === "overlay") return [series.map((_, i) => i)];
    const out: number[][] = [];
    series.forEach((s, i) => {
      if (s.compare && out.length) out[out.length - 1].push(i);
      else out.push([i]);
    });
    return out;
  }, [layout, series]);

  const plan = useMemo(() => {
    const head = layout === "rows" ? ROW_HEAD : 0;
    const room = height - top - bottom - ROW_GAP * (rows.length - 1);
    const each = Math.max(24, room / Math.max(1, rows.length) - head);
    const maxOf = (ids: number[]) =>
      ids.reduce((m, i) => series[i].values.reduce<number>((a, v) => (v != null && v > a ? v : a), m), 0);
    const everything = maxOf(series.map((_, i) => i));
    return rows.map((ids, r) => {
      const marks = ticksTo(sharedScale ? everything : maxOf(ids), unit, each >= 180 ? 4 : each >= 70 ? 2 : 1);
      const y0 = top + r * (each + head + ROW_GAP) + head;
      return { ids, y0, base: y0 + each, high: each, marks, ceil: marks[marks.length - 1] };
    });
  }, [height, layout, rows, series, sharedScale, top, unit]);

  const left = useMemo(() => {
    const longest = Math.max(1, ...plan.flatMap((r) => r.marks.map((m) => tickText(m, r.ceil, unit).length)));
    return Math.ceil(longest * DIGIT_W) + 14;
  }, [plan, unit]);

  const innerW = Math.max(60, width - left - right);
  const slot = innerW / Math.max(1, n);
  const x = (i: number): number =>
    bars ? left + slot * (i + 0.5) : n <= 1 ? left + innerW / 2 : left + (i / (n - 1)) * innerW;

  const lines = useMemo(
    () =>
      plan.flatMap((row) =>
        row.ids.map((i) => {
          const s = series[i];
          const points: Point[] = [];
          let open = 0;
          for (let k = 0; k < n; k++) {
            const v = s.values[k];
            if (v == null || !Number.isFinite(v)) continue;
            points.push([x(k), row.base - (v / row.ceil) * row.high]);
            if (k < openAt) open = points.length;
          }
          // The earlier period is over, so none of it is open.
          const openFrom = s.compare ? points.length : open;
          return { s, row, points, openFrom, drawn: draw(points, openFrom, s.shape, row.base) };
        }),
      ),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [plan, series, n, openAt, left, innerW, bars],
  );

  /** The earlier period lies under the current one. */
  const painted = useMemo(() => [...lines].sort((a, b) => Number(!!b.s.compare) - Number(!!a.s.compare)), [lines]);

  /* ── the time axis ───────────────────────────────────────────────────── */

  const labels = useMemo(() => {
    if (!n) return [];
    const texts = times.map((t) => axisText(t, step, timeZone));
    const w = Math.max(...texts.map((t) => t.length)) * LETTER_W;
    const gap = bars ? slot : n > 1 ? innerW / (n - 1) : innerW;
    const stride = STRIDES[step].find((k) => k * gap >= w + 22) ?? Math.ceil((w + 22) / gap);
    /* Hours are labelled on the round ones. Days, weeks and months count back
       from the newest, so the latest date is always named. */
    const lands = (i: number) => {
      if (step === "hour" || step === "minute") {
        const [h, m] = clockText(times[i], timeZone).split(":").map(Number);
        return step === "hour" ? h % Math.min(stride, 24) === 0 : (h * 60 + m) % stride === 0;
      }
      return (n - 1 - i) % stride === 0;
    };
    const out: { i: number; text: string; anchor: "start" | "middle" | "end" }[] = [];
    let edge = -Infinity;
    for (let i = 0; i < n; i++) {
      if (!lands(i)) continue;
      const px = x(i);
      const half = (texts[i].length * LETTER_W) / 2;
      const anchor = px - half < 0 ? "start" : px + half > width ? "end" : "middle";
      const from = anchor === "start" ? px : anchor === "end" ? px - 2 * half : px - half;
      if (from < edge + 12) continue;
      out.push({ i, text: texts[i], anchor });
      edge = from + 2 * half;
    }
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [times, n, step, timeZone, bars, slot, innerW, left, width]);

  /* ── motion: a new range carries each line from its old shape ─────────── */

  const plot = useRef<SVGGElement>(null);
  const shown = useRef(new Map<string, Point[]>());
  const run = useRef<{ stop(): void } | null>(null);
  const signature = `${n}|${times[0] ?? ""}|${series.map((s) => `${s.id}:${s.values.reduce<number>((a, v) => a + (v ?? 0), 0)}`).join(",")}`;
  const drawnFor = useRef<string | null>(null);

  useLayoutEffect(() => {
    const settle = () => {
      shown.current = new Map(lines.map((l) => [l.s.id, l.points]));
    };
    const first = drawnFor.current === null;
    const changed = drawnFor.current !== signature;
    drawnFor.current = signature;
    const host = plot.current;
    if (first || !changed || !animated || !host || reducedMotion()) {
      if (!run.current) settle();
      return;
    }
    run.current?.stop();
    const jobs = lines
      .filter((l) => l.s.shape !== "bar" && l.points.length > 1 && (shown.current.get(l.s.id)?.length ?? 0) > 1)
      .map((l) => {
        const old = shown.current.get(l.s.id) as Point[];
        const part = (name: string) => host.querySelector<SVGPathElement>(`[data-part="${name}:${CSS.escape(l.s.id)}"]`);
        return { l, from: l.points.map(([px]) => heightAt(old, px)), whole: part("whole"), open: part("open"), area: part("area") };
      });
    if (!jobs.length) {
      settle();
      return;
    }
    const frame = (t: number) => {
      const next = new Map(shown.current);
      for (const j of jobs) {
        const p = j.l.points.map(([px, py], k): Point => [px, j.from[k] + (py - j.from[k]) * t]);
        const d = draw(p, j.l.openFrom, j.l.s.shape, j.l.row.base);
        j.whole?.setAttribute("d", d.whole);
        j.open?.setAttribute("d", d.open);
        j.area?.setAttribute("d", d.area);
        next.set(j.l.s.id, p);
      }
      shown.current = next;
    };
    frame(0);
    run.current = animate(0, 1, {
      duration: MORPH_S,
      ease: EASE_IN_OUT,
      onUpdate: frame,
      onComplete: () => {
        frame(1);
        settle();
        run.current = null;
      },
    });
  }, [lines, signature, animated]);
  useEffect(() => () => run.current?.stop(), []);

  /* ── reading ─────────────────────────────────────────────────────────── */

  const svgRef = useRef<SVGSVGElement>(null);
  const press = useRef<number | null>(null);

  const bucketUnder = (clientX: number): number | null => {
    const box = svgRef.current?.getBoundingClientRect();
    if (!box || !n) return null;
    const px = ((clientX - box.left) / box.width) * width - left;
    const i = bars ? Math.floor(px / slot) : Math.round((px / innerW) * (n - 1));
    return Math.max(0, Math.min(n - 1, i));
  };

  const onMove = (e: ReactPointerEvent) => {
    const i = bucketUnder(e.clientX);
    setByKey(false);
    setAt(i);
    if (press.current != null && i != null) setDrag(i === press.current ? null : { a: press.current, b: i });
  };
  const onDown = (e: ReactPointerEvent) => {
    if (empty || (!onSelectRange && !onPick)) return;
    // A finger scrubs the reading; only a mouse drags out a stretch.
    if (e.pointerType !== "mouse" || e.button !== 0) return;
    press.current = bucketUnder(e.clientX);
    svgRef.current?.setPointerCapture?.(e.pointerId);
  };
  const onUp = () => {
    const from = press.current;
    press.current = null;
    if (from == null) return;
    if (drag && onSelectRange) onSelectRange(Math.min(drag.a, drag.b), Math.max(drag.a, drag.b));
    else if (!drag) onPick?.(from);
    setDrag(null);
  };
  const onLeave = () => {
    if (press.current != null) return;
    setAt(null);
  };
  const onKey = (e: KeyboardEvent) => {
    if (!n) return;
    const from = at ?? n;
    const to: Record<string, number | null> = {
      ArrowLeft: Math.max(0, from - 1),
      ArrowRight: Math.min(n - 1, at == null ? 0 : from + 1),
      Home: 0,
      End: n - 1,
      Escape: null,
    };
    if (e.key === "Enter" && at != null && onPick) {
      e.preventDefault();
      onPick(at);
      return;
    }
    if (!(e.key in to)) return;
    e.preventDefault();
    setByKey(true);
    setAt(to[e.key]);
  };

  const here = at != null && at < n && !empty ? at : null;
  const notesHere = here == null ? [] : notes.filter((a) => (a.to != null ? here >= a.at && here <= a.to : here === a.at));

  const reading =
    here == null
      ? null
      : series.map((s, i) => {
          const v = s.values[here];
          const main = s.compare ? series.slice(0, i).reverse().find((o) => !o.compare) : undefined;
          const nowV = main?.values[here];
          return {
            s,
            text: v == null ? "–" : valueText(v, unit),
            when: s.compare && s.times?.[here] != null ? bucketText(s.times[here], step, timeZone) : null,
            // Half a day against a whole one is not a change.
            change: s.compare && here < openAt && nowV != null && v != null ? change(nowV, v) : null,
          };
        });

  const legend = series.length > 1 && layout === "overlay";
  const summary = `Chart of ${series.map((s) => s.label).join(" and ")}, ${n} ${step}${n === 1 ? "" : "s"}.`;

  const cardStyle = ((): CSSProperties => {
    if (here == null) return {};
    const px = x(here);
    const flip = px > left + innerW * 0.6;
    return flip ? { right: width - px + 14 } : { left: px + 14 };
  })();

  return (
    <div className={`mf-chart${className ? ` ${className}` : ""}`}>
      <div
        ref={wrapRef}
        className="mf-chart__plot"
        style={{ height }}
        role="group"
        tabIndex={empty ? undefined : 0}
        aria-label={`${summary} Use the left and right arrow keys to read each ${step}.`}
        onKeyDown={onKey}
        onBlur={() => setAt(null)}
      >
        <svg
          ref={svgRef}
          width="100%"
          height={height}
          viewBox={`0 0 ${width} ${height}`}
          aria-hidden="true"
          onPointerMove={onMove}
          onPointerDown={onDown}
          onPointerUp={onUp}
          onPointerCancel={() => {
            press.current = null;
            setDrag(null);
          }}
          onPointerLeave={onLeave}
          style={{ touchAction: "pan-y", cursor: !empty && onPick ? "pointer" : "default" }}
        >
          <defs>
            {lines.map(({ s }) =>
              s.compare || s.shape === "bar" ? null : (
                <linearGradient key={s.id} id={`wash-${uid}-${s.id}`} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0" stopColor={s.color} stopOpacity="0.18" />
                  <stop offset="1" stopColor={s.color} stopOpacity="0.02" />
                </linearGradient>
              ),
            )}
          </defs>

          {/* ── grid and axis ──────────────────────────────────────────── */}
          {plan.map((row, r) => (
            <g key={r}>
              {row.marks.map((m) => {
                const y = Math.round(row.base - (m / row.ceil) * row.high) + 0.5;
                return (
                  <g key={m}>
                    <line
                      x1={left}
                      x2={left + innerW}
                      y1={y}
                      y2={y}
                      stroke={m === 0 ? "var(--mf-rule-strong)" : "var(--mf-rule-minor)"}
                    />
                    {empty ? null : (
                      <text className="mf-chart__axis" x={left - 10} y={y} dy="0.32em" textAnchor="end">
                        {tickText(m, row.ceil, unit)}
                      </text>
                    )}
                  </g>
                );
              })}
            </g>
          ))}
          {empty
            ? null
            : labels.map(({ i, text, anchor }) => (
                <text key={i} className="mf-chart__axis" x={x(i)} y={height - 8} textAnchor={anchor}>
                  {text}
                </text>
              ))}

          {/* ── stretches: a note over several buckets, a dragged range ── */}
          {empty
            ? null
            : notes.map((a) =>
                a.to == null ? null : (
                  <rect
                    key={a.id}
                    x={x(a.at)}
                    y={top}
                    width={Math.max(2, x(Math.min(a.to, n - 1)) - x(a.at))}
                    height={height - top - bottom}
                    fill={a.color ?? "var(--mf-ink-2)"}
                    opacity="0.07"
                  />
                ),
              )}
          {drag ? (
            <rect
              x={Math.min(x(drag.a), x(drag.b))}
              y={top}
              width={Math.abs(x(drag.b) - x(drag.a))}
              height={height - top - bottom}
              fill="var(--mf-blue-wash)"
            />
          ) : null}

          {/* ── the cursor line, behind the data ──────────────────────── */}
          {here != null && !drag ? (
            bars ? (
              <rect
                x={left + slot * here}
                y={top}
                width={slot}
                height={height - top - bottom}
                fill="var(--mf-ground-3)"
              />
            ) : (
              <line x1={x(here)} x2={x(here)} y1={top} y2={height - bottom} stroke="var(--mf-rule-strong)" />
            )
          ) : null}

          {/* ── the data ───────────────────────────────────────────────── */}
          {empty ? null : (
            <g ref={plot} className={animated ? "mf-chart__ink" : undefined}>
              {painted.map(({ s, points, drawn, row, openFrom }) => {
                if (!points.length) return null;
                if (s.shape === "bar") {
                  const w = Math.min(24, Math.max(2, slot - 2));
                  return (
                    <g key={s.id} fill={s.color}>
                      {points.map(([px, py], k) => (
                        <path
                          key={k}
                          d={barPath(px - w / 2, py, w, row.base)}
                          opacity={k >= openFrom ? 0.45 : 1}
                        />
                      ))}
                    </g>
                  );
                }
                return (
                  <g key={s.id}>
                    {s.compare ? null : (
                      <path data-part={`area:${s.id}`} d={drawn.area} fill={`url(#wash-${uid}-${s.id})`} />
                    )}
                    <path
                      data-part={`whole:${s.id}`}
                      d={drawn.whole}
                      fill="none"
                      stroke={s.color}
                      strokeWidth={s.compare ? 1.5 : 2}
                      strokeDasharray={s.compare ? "4 4" : undefined}
                      strokeLinecap="round"
                      strokeLinejoin="round"
                      opacity={s.compare ? 0.6 : undefined}
                    />
                    <path
                      data-part={`open:${s.id}`}
                      d={drawn.open}
                      fill="none"
                      stroke={s.color}
                      strokeWidth="2"
                      strokeDasharray="1 5"
                      strokeLinecap="round"
                    />
                    {!s.compare && points.length <= DOTS_UP_TO
                      ? points.map(([px, py], k) => (
                          <circle
                            key={k}
                            cx={px}
                            cy={py}
                            r="3"
                            fill={k >= openFrom ? "var(--mf-ground-2)" : s.color}
                            stroke={s.color}
                            strokeWidth="1.5"
                          />
                        ))
                      : null}
                  </g>
                );
              })}
            </g>
          )}

          {/* ── a row's name, over its own axis ────────────────────────── */}
          {layout === "rows" && !empty
            ? plan.map((row, r) => {
                const s = series[row.ids[0]];
                return (
                  <g key={r} transform={`translate(${left}, ${row.y0 - 9})`}>
                    <line x1="0" x2="12" y1="-3" y2="-3" stroke={s.color} strokeWidth="2" strokeLinecap="round" />
                    <text className="mf-chart__row" x="18" y="1">
                      {s.label}
                    </text>
                  </g>
                );
              })
            : null}

          {/* ── flags: a note a person wrote ───────────────────────────── */}
          {empty
            ? null
            : notes.map((a) => {
                const px = Math.round(x(a.at)) + 0.5;
                const ink = a.color ?? "var(--mf-ink-2)";
                return (
                  <g key={a.id}>
                    <line x1={px} x2={px} y1={top - 8} y2={height - bottom} stroke={ink} opacity="0.35" />
                    <path d={`M${px},${top - 8}h9l-2.5,3 2.5,3h-9z`} fill={ink} />
                  </g>
                );
              })}

          {/* ── the value under the cursor ─────────────────────────────── */}
          {here != null && !drag
            ? painted.map(({ s, row }) => {
                const v = s.values[here];
                if (v == null || s.shape === "bar") return null;
                return (
                  <circle
                    key={s.id}
                    cx={x(here)}
                    cy={row.base - (v / row.ceil) * row.high}
                    r={s.compare ? 3 : 4.5}
                    fill={s.color}
                    stroke="var(--mf-ground-2)"
                    strokeWidth="2"
                  />
                );
              })
            : null}
        </svg>

        {empty ? <p className="mf-chart__empty">{emptyLabel}</p> : null}

        {here != null && reading && !drag ? (
          <div className="mf-chart__card" style={cardStyle} aria-hidden="true">
            <p className="mf-chart__when">
              {bucketText(times[here], step, timeZone)}
              {here >= openAt ? ", so far" : ""}
            </p>
            <dl className="mf-chart__reads">
              {reading.map((r) => (
                <div key={r.s.id} className="mf-chart__read">
                  <Key series={r.s} />
                  <dd>{r.text}</dd>
                  <dt>
                    {r.when ?? r.s.label}
                    {r.change != null ? (
                      <span className="mf-chart__change">
                        {r.change > 0 ? "+" : r.change < 0 ? "-" : ""}
                        {pct(Math.abs(r.change))}
                      </span>
                    ) : null}
                  </dt>
                </div>
              ))}
            </dl>
            {notesHere.map((a) => (
              <p key={a.id} className="mf-chart__note">
                <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
                  <path d="M1 0v10M1 .5h8l-2.2 2.7L9 6H1z" fill={a.color ?? "var(--mf-ink-2)"} stroke={a.color ?? "var(--mf-ink-2)"} />
                </svg>
                {a.label}
              </p>
            ))}
            {pickHint && onPick ? <p className="mf-chart__hint">{pickHint}</p> : null}
          </div>
        ) : null}

        <p className="mf-sr" aria-live="polite">
          {byKey && here != null && reading
            ? `${bucketText(times[here], step, timeZone)}${here >= openAt ? ", so far" : ""}: ${reading
                .map((r) => `${r.s.label} ${r.text}`)
                .join(", ")}${notesHere.length ? `. ${notesHere.map((a) => a.label).join(". ")}` : ""}`
            : ""}
        </p>
      </div>

      {legend || demo || tools ? (
        <div className="mf-chart__foot">
          <ul className="mf-chart__legend">
            {legend
              ? series.map((s) => (
                  <li key={s.id}>
                    <Key series={s} />
                    {s.label}
                    {s.note ? <span className="mf-chart__legend-note">{s.note}</span> : null}
                  </li>
                ))
              : null}
            {demo ? <li className="mf-chart__legend-note">Demo data, not real traffic</li> : null}
          </ul>
          {tools ? <div className="mf-chart__tools">{tools}</div> : null}
        </div>
      ) : null}

      {/* The same figures as a table, for a reader who cannot use the plot. The wrapper hides
          it: a table ignores a width of 1px and would widen the page on a phone. */}
      {!empty && n <= 400 ? (
        <div className="mf-sr">
          <table>
            <caption>{summary}</caption>
            <thead>
              <tr>
                <th scope="col">{step === "minute" || step === "hour" ? "Time" : "Date"}</th>
                {series.map((s) => (
                  <th key={s.id} scope="col">
                    {s.label}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {times.map((t, i) => (
                <tr key={t}>
                  <th scope="row">
                    {step === "minute" || step === "hour" ? bucketText(t, step, timeZone) : dayKey(t, timeZone)}
                  </th>
                  {series.map((s) => (
                    <td key={s.id}>{s.values[i] == null ? "none" : valueText(s.values[i] as number, unit)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : null}
    </div>
  );
}

export default TimeChart;

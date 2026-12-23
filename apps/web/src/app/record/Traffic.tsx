/**
 * The dashboard's main panel: the totals, and the selected one over time.
 *
 * The totals sit on top because they are the question; the chart is the same
 * number spread over the days. Both come from the same audience, days and
 * filters, so the buckets of a count add up to the figure above them.
 */
import { useMemo, useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../../lib/api";
import type { Audience, Compare, Granularity, Overview, Series } from "../../lib/api";
import { delta } from "../../lib/format";
import { daysText, days } from "../../lib/period";
import { valueText } from "../../lib/scale";
import { bucketText, dayKey, spanText, stepOf } from "../../lib/time";
import type { Step } from "../../lib/time";
import { Hint } from "../../components/react/Hint";
import { TimeChart } from "../../components/react/TimeChart";
import type { ChartSeries } from "../../components/react/TimeChart";
import { Button, Delta, ErrorState, Figure, Panel, Segmented } from "../../components/react/ui";
import { IconPlus } from "../../components/react/icons";
import { AnnotationForm, AnnotationList, annotationMarks, blankDraft, draftFrom, useAnnotations } from "./Annotations";
import type { AnnotationDraft } from "./Annotations";
import { metricsFor } from "./metrics";
import type { MetricDef } from "./metrics";
import { envelope, errorDetail, statsKey, toMs } from "./reading";
import type { Reading } from "./reading";

const STEP_NAMES: Record<Granularity, string> = {
  minute: "Minute",
  hour: "Hour",
  day: "Day",
  week: "Week",
  month: "Month",
};

/** The bucket widths that draw a readable line over this many days. */
function stepsFor(range: string, zone?: string): Granularity[] {
  const span = days(range, zone);
  const n = span ? Math.round((Date.parse(span.to) - Date.parse(span.from)) / 86_400_000) + 1 : range === "all" ? 400 : 1;
  if (n <= 1) return ["hour"];
  if (n <= 14) return ["hour", "day"];
  if (n <= 45) return ["day", "week"];
  return ["day", "week", "month"];
}

/** The days one bucket covers, as a range. An hour has none. */
function rangeOf(t: number, step: Step, zone?: string): string | null {
  const day = dayKey(t, zone);
  if (step === "day") return `${day}..${day}`;
  if (step === "week") return `${day}..${dayKey(t + 6.5 * 86_400_000, zone)}`;
  if (step === "month") {
    const [y, m] = day.split("-").map(Number);
    return `${day}..${y}-${String(m).padStart(2, "0")}-${new Date(Date.UTC(y, m, 0)).getUTCDate()}`;
  }
  return null;
}

const PICK_HINT: Partial<Record<Step, string>> = {
  day: "Click to open this day",
  week: "Click to open this week",
  month: "Click to open this month",
};

function Metric({
  def,
  now,
  before,
  active,
  onSelect,
}: {
  def: MetricDef;
  now: number | null | undefined;
  before: number | null | undefined;
  active: boolean;
  onSelect: () => void;
}) {
  return (
    <div className={`mfr-metric${active ? " is-active" : ""}`}>
      <button type="button" className="mfr-metric__pick" aria-pressed={active} onClick={onSelect}>
        <span className="mfr-metric__label">{def.label}</span>
        <Figure className="mfr-metric__value" value={now == null ? "–" : valueText(now, def.unit)} />
        <span className="mfr-metric__foot">
          {before != null && now != null ? (
            <>
              <Delta value={delta(now, before)} inverse={def.inverse} neutral={def.neutral} />
              <span className="mfr-metric__before">from {valueText(before, def.unit)}</span>
            </>
          ) : null}
        </span>
      </button>
      <Hint label={def.label.toLowerCase()}>{def.hint}</Hint>
    </div>
  );
}

export function Traffic({
  q,
  overview,
  compare,
  onRange,
}: {
  q: Reading;
  overview: { data?: Overview; isError: boolean; error: unknown; refetch: () => void };
  compare: Compare;
  onRange: (range: string) => void;
}) {
  const defs = metricsFor(q.audience);
  /* Remembered for each audience: they share field names, not questions. */
  const [picked, setPicked] = useState<Partial<Record<Audience, string>>>({});
  const metric = defs.find((d) => d.key === picked[q.audience]) ?? defs[0];
  const crawlers = q.audience === "agent";

  /* The width a reader chose holds while it still suits the range. */
  const [chosen, setChosen] = useState<Granularity | null>(null);
  const steps = stepsFor(q.range, q.timezone);
  const granularity = chosen && steps.includes(chosen) ? chosen : undefined;

  const series = useQuery({
    queryKey: statsKey("timeseries", q, metric.series, compare, granularity ?? "auto"),
    // The old line stays until the new one lands, and then moves to it.
    placeholderData: keepPreviousData,
    queryFn: () =>
      api
        .get<Series>("/api/stats/timeseries", envelope(q, { metric: metric.series, compare, granularity }))
        .then((r) => r.data),
    enabled: q.siteId != null,
    staleTime: 30_000,
  });

  const buckets = series.data?.buckets;
  const times = useMemo(() => (buckets ?? []).map((b) => toMs(b.t)), [buckets]);
  const step = stepOf(times);

  const lines = useMemo<ChartSeries[]>(() => {
    if (!buckets) return [];
    const shape = crawlers ? "step" : "line";
    const out: ChartSeries[] = [
      {
        id: "now",
        label: metric.label,
        color: crawlers ? "var(--mf-ai)" : "var(--mf-people)",
        shape,
        values: buckets.map((b) => b.v),
        note: daysText(q.range, q.timezone) ?? undefined,
      },
    ];
    const earlier = series.data?.compare;
    if (compare !== "none" && earlier?.length) {
      const at = earlier.map((b) => toMs(b.t));
      out.push({
        id: "before",
        label: compare === "year" ? "A year earlier" : "The period before",
        color: "var(--mf-ink-3)",
        shape,
        compare: true,
        values: buckets.map((_, i) => earlier[i]?.v ?? null),
        times: at,
        note: step === "hour" && at.length <= 25 ? bucketText(at[0], "day", q.timezone) : spanText(at[0], at[at.length - 1], q.timezone),
      });
    }
    return out;
  }, [buckets, series.data, crawlers, metric.label, compare, step, q.range, q.timezone]);

  /* ── annotations ─────────────────────────────────────────────────────── */

  const [draft, setDraft] = useState<AnnotationDraft | null>(null);
  const notes = useAnnotations(q.siteId, q.range);
  const flags = useMemo(() => annotationMarks(times, notes.data ?? []), [times, notes.data]);

  /* ── zoom: a click opens a bucket, a drag selects a stretch ───────────── */

  const zoomable = PICK_HINT[step] != null && times.length > 1;
  const onPick = (i: number) => {
    const next = rangeOf(times[i], step, q.timezone);
    if (next) onRange(next);
  };
  const onSelectRange = (a: number, b: number) => {
    const first = rangeOf(times[a], step, q.timezone);
    const last = rangeOf(times[b], step, q.timezone);
    if (first && last) onRange(`${first.split("..")[0]}..${last.split("..")[1]}`);
    else onRange(`${new Date(times[a]).toISOString()}..${new Date(times[b] + (times[1] - times[0])).toISOString()}`);
  };

  const o = overview.data;
  const before = compare === "none" ? null : o?.compare;

  return (
    <Panel className="mfr-traffic">
      <h2 className="mf-sr">Traffic</h2>
      {overview.isError ? (
        <ErrorState title="Could not load the totals" detail={errorDetail(overview.error)} onRetry={overview.refetch} />
      ) : (
        <div className="mfr-metrics" data-count={defs.length}>
          {defs.map((d) => (
            <Metric
              key={d.key}
              def={d}
              now={o?.[d.key]}
              before={before?.[d.key]}
              active={d.key === metric.key}
              onSelect={() => setPicked((p) => ({ ...p, [q.audience]: d.key }))}
            />
          ))}
        </div>
      )}

      <div className="mfr-traffic__chart">
        {series.isError ? (
          <ErrorState
            title="Could not load the chart"
            detail={errorDetail(series.error)}
            onRetry={() => void series.refetch()}
          />
        ) : (
          <TimeChart
            times={times}
            series={lines}
            unit={metric.unit}
            timeZone={q.timezone}
            notes={flags}
            onPick={zoomable ? onPick : undefined}
            pickHint={PICK_HINT[step]}
            onSelectRange={times.length > 2 ? onSelectRange : undefined}
            emptyLabel={
              series.isPending
                ? "Loading…"
                : crawlers
                  ? "No crawler fetches in this period. Your server or edge has to report them."
                  : "No visits in this period."
            }
            tools={
              <>
                {steps.length > 1 ? (
                  <Segmented<Granularity>
                    label="Each point covers"
                    value={granularity ?? (steps.includes(step) ? step : steps[0])}
                    onChange={setChosen}
                    options={steps.map((s) => ({ value: s, label: STEP_NAMES[s] }))}
                  />
                ) : null}
                <Button
                  size="sm"
                  tone="quiet"
                  icon={<IconPlus size={12} />}
                  aria-expanded={draft != null}
                  disabled={q.siteId == null}
                  onClick={() => setDraft((d) => d ?? blankDraft(times[times.length - 1] ?? Date.now(), q.timezone))}
                >
                  Add annotation
                </Button>
              </>
            }
          />
        )}

        {draft && q.siteId != null ? (
          <AnnotationForm
            key={draft.id ?? "new"}
            siteId={q.siteId}
            zone={q.timezone}
            draft={draft}
            onDraft={setDraft}
            onDone={() => setDraft(null)}
          />
        ) : null}
        {q.siteId != null ? (
          <AnnotationList
            query={notes}
            siteId={q.siteId}
            zone={q.timezone}
            onEdit={(a) => setDraft(draftFrom(a, q.timezone))}
          />
        ) : null}
      </div>
    </Panel>
  );
}

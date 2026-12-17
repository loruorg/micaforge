/**
 * The breakdown tables under the dashboard chart, and the plumbing the
 * dashboard and realtime screens share.
 *
 * The six tables are deliberately NOT a grid of identical cards. They sit at
 * three different widths, assigned by how much room the content needs: a page
 * path gets the wide table, a browser name does not, and the events table runs
 * the full width because its rows carry four figures. Each table also reports a
 * different pair of measures, because the useful question about a country is
 * not the useful question about a page.
 *
 * Every row is live: clicking one adds that value as a filter on the whole
 * screen, which is why the filter bar above is a real control and not a badge.
 */
import { useMemo } from "react";
import { Link } from "react-router";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api, ApiError } from "../../lib/api";
import type { Audience, BreakdownRow, Envelope, Filter, SiteSummary } from "../../lib/api";
import { duration, num, pct, shortPath } from "../../lib/format";
import { againstLeader, sourceName } from "../display";
import { Empty, ErrorState, Panel, PanelHead, Sheet } from "../../components/react/ui";
import type { Column } from "../../components/react/ui";
import { IconOut } from "../../components/react/icons";
import { useAppState } from "../state";
import { useSite } from "../providers";
import "../../styles/app/record.css";

/* ── the two hooks the router agent owns ─────────────────────────────────────
   Declared as the shapes this area was built against, so a change of signature
   upstream shows up here as one edit rather than forty. */

export interface RecordState {
  range: string;
  setRange: (v: string) => void;
  audience: Audience;
  setAudience: (v: Audience) => void;
  filters: Filter[];
  addFilter: (f: Filter) => void;
  removeFilter: (index: number) => void;
  clearFilters: () => void;
}

export function useRecordState(): RecordState {
  return useAppState() as unknown as RecordState;
}

export interface RecordSite {
  site?: SiteSummary | null;
  siteId: number | null;
  domain?: string;
  timezone?: string;
  isLoading: boolean;
}

export function useRecordSite(): RecordSite {
  return useSite() as unknown as RecordSite;
}

/* ── envelope, keys and honest number handling ───────────────────────────── */

/**
 * A range dragged on the chart is written back into the shared range as
 * `<startISO>..<endISO>`; every other value is one of the named ranges in
 * CONTRACT §3.1. This is the one place that distinction is unpicked.
 */
export function rangeEnvelope(range: string): Pick<Envelope, "range" | "start" | "end"> {
  const cut = range.indexOf("..");
  if (cut > 0) return { start: range.slice(0, cut), end: range.slice(cut + 2) };
  return { range };
}

const RANGE_LABELS: Record<string, string> = {
  today: "Today",
  yesterday: "Yesterday",
  "24h": "Last 24 hours",
  "7d": "Last 7 days",
  "30d": "Last 30 days",
  "90d": "Last 90 days",
  "12mo": "Last 12 months",
  mtd: "Month to date",
  ytd: "Year to date",
  all: "All time",
};

const dayLabel = (iso: string) => {
  const t = Date.parse(iso);
  return Number.isFinite(t)
    ? new Date(t).toLocaleDateString(undefined, { day: "numeric", month: "short" })
    : iso;
};

/** What the operator is looking at, said in words. */
export function rangeLabel(range: string): string {
  const cut = range.indexOf("..");
  if (cut > 0) return `${dayLabel(range.slice(0, cut))} to ${dayLabel(range.slice(cut + 2))}`;
  return RANGE_LABELS[range] ?? range;
}

export const isMeasuredRange = (range: string) => range.indexOf("..") > 0;

/**
 * A rate the API sends as a percentage (0 to 100: `bounce_rate`,
 * `verified_pct`, `delta_pct`, `conversion_rate`), as the fraction `pct`
 * formats. A `share` is already a fraction and is read as it is.
 */
export function fromPercent(v: number | null | undefined): number | null {
  return v == null || !Number.isFinite(v) ? null : v / 100;
}

/** Epoch values arrive in seconds from some stores and milliseconds from others. */
export const toMs = (t: number): number => (t < 1e12 ? t * 1000 : t);

/** The shared query key shape: ["stats", endpoint, site, range, audience, filters]. */
export function statsKey(
  endpoint: string,
  siteId: number | null,
  range: string,
  audience: Audience,
  filtersJson: string,
  ...extra: (string | number | boolean | null)[]
): (string | number | boolean | null)[] {
  return ["stats", endpoint, siteId, range, audience, filtersJson, ...extra];
}

export interface RecordQuery {
  siteId: number | null;
  range: string;
  audience: Audience;
  filters: Filter[];
  filtersJson: string;
  timezone?: string;
}

export function baseEnvelope(q: RecordQuery, extra?: Partial<Envelope>): Envelope {
  return {
    ...extra,
    site: q.siteId ?? 0,
    ...rangeEnvelope(q.range),
    audience: q.audience,
    ...(q.filters.length ? { filters: q.filters } : {}),
    ...(q.timezone ? { tz: q.timezone } : {}),
  };
}

export const errorDetail = (e: unknown): string =>
  e instanceof ApiError
    ? e.code === "network"
      ? "The Micaforge server did not answer. Check that it is running, then try again."
      : e.message
    : "Something went wrong between the dashboard and the server.";

/* ── one breakdown table ─────────────────────────────────────────────────── */

type Width = "lead" | "unit" | "full";

interface BenchSheetProps {
  title: string;
  /** Breakdown dimension, per CONTRACT §3.2. */
  dimension: string;
  width: Width;
  seeAll: string;
  q: RecordQuery;
  limit?: number;
  columns: Column<BreakdownRow>[];
  emptyTitle: string;
  emptyBody: string;
  onDrill: (row: BreakdownRow) => void;
  drillHint: string;
  /** Reads the rows from somewhere other than the pageview breakdown. */
  load?: (q: RecordQuery, limit: number) => Promise<BreakdownRow[]>;
}

/** One row of `GET /api/stats/events`. */
interface CustomEventRow {
  name: string;
  count: number;
  visitors: number;
}

/**
 * Custom events as breakdown rows. A pageview breakdown by event name counts
 * pageviews, which carry no event name, so the events come from their own
 * register: `pageviews` holds the times fired and `share` the share of the
 * period's visitors who fired it.
 */
async function loadEvents(q: RecordQuery, limit: number): Promise<BreakdownRow[]> {
  const res = await api.get<{ visitors: number; rows: CustomEventRow[] }>(
    "/api/stats/events",
    baseEnvelope(q, { limit }),
  );
  const all = res.data.visitors;
  return res.data.rows.map((r) => ({
    key: r.name,
    label: r.name,
    visitors: r.visitors,
    sessions: 0,
    pageviews: r.count,
    share: all > 0 ? r.visitors / all : 0,
  })) as BreakdownRow[];
}

function BenchSheet({
  title,
  dimension,
  width,
  seeAll,
  q,
  limit = 8,
  columns,
  emptyTitle,
  emptyBody,
  onDrill,
  drillHint,
  load,
}: BenchSheetProps) {
  const query = useQuery({
    queryKey: statsKey(`breakdown:${dimension}`, q.siteId, q.range, q.audience, q.filtersJson, limit),
    // A new range or filter keeps the old figures on screen until the new
    // ones land, so they count, morph and reorder from the old state.
    placeholderData: keepPreviousData,
    queryFn: () =>
      load
        ? load(q, limit)
        : api
            .get<BreakdownRow[]>("/api/stats/breakdown", baseEnvelope(q, { dimension, limit }))
            .then((r) => r.data),
    enabled: q.siteId != null,
    staleTime: 30_000,
  });

  const rows = Array.isArray(query.data) ? query.data : [];
  const loading = q.siteId == null || query.isPending;

  /* The bar behind a row is drawn against the leading row of THIS table, not
     against the whole site: at a typical share of eight per cent every row
     drew the same short stub. The figure in the share column is still the
     share of the whole, which is where that number belongs. */
  const inked = columns.map((c) =>
    c.share ? { ...c, share: againstLeader(rows, c.share) } : c,
  );

  return (
    <Panel className={`mfr-${width}`}>
      <PanelHead
        title={title}
        actions={
          <Link className="mf-btn mf-btn--quiet mf-btn--sm mfr-key" to={seeAll}>
            <span className="mf-btn__label">See all</span>
            <span className="mf-btn__icon">
              <IconOut size={13} />
            </span>
          </Link>
        }
      />
      <div className="mfr-body">
        {!query.isError && rows.length > 0 ? (
          <p className="mf-sr">
            {drillHint} The bar behind each row is its size against the leading row.
          </p>
        ) : null}
        {query.isError ? (
          <ErrorState
            title={`Could not load ${title.toLowerCase()}`}
            detail={errorDetail(query.error)}
            onRetry={() => void query.refetch()}
          />
        ) : (
          <Sheet<BreakdownRow>
            rows={rows}
            columns={inked}
            loading={loading}
            getKey={(r) => String(r.key)}
            onRowClick={onDrill}
            empty={<Empty title={emptyTitle} body={emptyBody} />}
          />
        )}
      </div>
    </Panel>
  );
}

/* ── column sets ─────────────────────────────────────────────────────────────
   Each table answers its own question, so no two share a column set. */

const shareOf = (r: BreakdownRow): number | undefined => r.share;

const visitorsCol: Column<BreakdownRow> = {
  key: "visitors",
  head: "Visitors",
  numeric: true,
  width: "6.5rem",
  render: (r) => <span className="mf-data">{num(r.visitors)}</span>,
};

/* ── the tables ──────────────────────────────────────────────────────────── */

export function TopSheets({
  q,
  base,
  onDrill,
}: {
  q: RecordQuery;
  base: string;
  onDrill: (f: Filter) => void;
}) {
  const sheets = useMemo(
    () => [
      {
        title: "Top pages",
        dimension: "pathname",
        agents: true,
        width: "lead" as Width,
        seeAll: `${base}/pages`,
        limit: 8,
        emptyTitle: "No pageviews yet",
        emptyBody: "Pages appear here as soon as the tracker reports its first pageview.",
        drillHint: "Choosing a row filters this screen to that page.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "pathname", op: "is", value: r.key }),
        columns: [
          {
            key: "path",
            head: "Path",
            share: shareOf,
            render: (r: BreakdownRow) => (
              <span className="mf-data" title={r.key}>
                {shortPath(r.label || r.key, 40)}
              </span>
            ),
          },
          {
            key: "pageviews",
            head: "Views",
            numeric: true,
            width: "6rem",
            render: (r: BreakdownRow) => <span className="mf-data">{num(r.pageviews)}</span>,
          },
          visitorsCol,
          {
            key: "time",
            head: "Time on page",
            numeric: true,
            width: "8rem",
            render: (r: BreakdownRow) => (
              <span className="mf-data">{duration(r.avg_duration_s)}</span>
            ),
          },
        ] as Column<BreakdownRow>[],
      },
      {
        title: "Sources",
        dimension: "source",
        width: "unit" as Width,
        seeAll: `${base}/sources`,
        limit: 8,
        emptyTitle: "No sources yet",
        emptyBody: "Referrers, campaigns and AI answers show here once visits arrive.",
        drillHint: "Choosing a row filters this screen to that source.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "source", op: "is", value: r.key }),
        columns: [
          {
            key: "source",
            head: "Source",
            share: shareOf,
            render: (r: BreakdownRow) => (
              /* The name is prose and is written the way the sender writes it:
                 the server's own label where there is one, the key cased for
                 reading where there is not. The key itself is untouched, and
                 it is what the row filters on. */
              <span className="mfr-name" title={r.key}>
                {sourceName(r)}
              </span>
            ),
          },
          visitorsCol,
        ] as Column<BreakdownRow>[],
      },
      {
        title: "Countries",
        dimension: "country",
        agents: true,
        width: "unit" as Width,
        seeAll: `${base}/locations`,
        limit: 7,
        emptyTitle: "No countries yet",
        emptyBody: "Country comes from the bundled geolocation database, never from a cookie.",
        drillHint: "Choosing a row filters this screen to that country.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "country", op: "is", value: r.key }),
        columns: [
          {
            key: "country",
            head: "Country",
            share: shareOf,
            render: (r: BreakdownRow) => (
              <span className="mfr-name">{r.label || r.key || "Unknown"}</span>
            ),
          },
          visitorsCol,
        ] as Column<BreakdownRow>[],
      },
      {
        title: "Browsers",
        dimension: "browser",
        width: "unit" as Width,
        seeAll: `${base}/devices`,
        limit: 7,
        emptyTitle: "No browsers yet",
        emptyBody: "The browser is read from the request header at ingest, never fingerprinted.",
        drillHint: "Choosing a row filters this screen to that browser.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "browser", op: "is", value: r.key }),
        columns: [
          {
            key: "browser",
            head: "Browser",
            share: shareOf,
            render: (r: BreakdownRow) => (
              <span className="mfr-name">{r.label || r.key || "Unknown"}</span>
            ),
          },
          visitorsCol,
        ] as Column<BreakdownRow>[],
      },
      {
        title: "Devices",
        dimension: "device_type",
        width: "unit" as Width,
        seeAll: `${base}/devices`,
        limit: 7,
        emptyTitle: "No devices yet",
        emptyBody: "Desktop, mobile, tablet and the rest show here once visits arrive.",
        drillHint: "Choosing a row filters this screen to that device type.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "device_type", op: "is", value: r.key }),
        columns: [
          {
            key: "device",
            head: "Device",
            share: shareOf,
            render: (r: BreakdownRow) => (
              <span className="mfr-name">{r.label || r.key || "Unknown"}</span>
            ),
          },
          {
            key: "sessions",
            head: "Sessions",
            numeric: true,
            width: "6.5rem",
            render: (r: BreakdownRow) => <span className="mf-data">{num(r.sessions)}</span>,
          },
        ] as Column<BreakdownRow>[],
      },
      {
        title: "Events",
        dimension: "event_name",
        load: loadEvents,
        width: "full" as Width,
        seeAll: `${base}/events`,
        limit: 6,
        emptyTitle: "No custom events yet",
        emptyBody:
          "Call mf.track(\"name\", props) from the tracker, or turn on auto-capture for outbound links, downloads and form submits.",
        drillHint: "Choosing a row filters this screen to that event.",
        onRow: (r: BreakdownRow) => onDrill({ dimension: "event_name", op: "is", value: r.key }),
        columns: [
          {
            key: "event",
            head: "Event",
            share: shareOf,
            render: (r: BreakdownRow) => (
              <span className="mf-data" title={r.key}>
                {r.label || r.key}
              </span>
            ),
          },
          {
            key: "count",
            head: "Fired",
            numeric: true,
            width: "7rem",
            render: (r: BreakdownRow) => <span className="mf-data">{num(r.pageviews)}</span>,
          },
          visitorsCol,
          {
            key: "share",
            head: "Share of visitors",
            numeric: true,
            width: "10rem",
            render: (r: BreakdownRow) => <span className="mf-data">{pct(r.share)}</span>,
          },
        ] as Column<BreakdownRow>[],
      },
    ],
    [base, onDrill],
  );

  return (
    /* Which audience these tables read. The bar behind a row takes that
       audience's colour: blue for people, orange for AI crawlers. */
    <div className="mfr-bench" data-trace={q.audience === "agent" ? "agent" : "human"}>
      {/* AI agent fetches record no source, browser, device or event, so
         their trace shows only the sheets it can fill. */}
      {sheets.filter((s) => q.audience !== "agent" || s.agents).map((s) => (
        <BenchSheet
          key={s.dimension}
          q={q}
          title={s.title}
          dimension={s.dimension}
          width={s.width}
          seeAll={s.seeAll}
          limit={s.limit}
          columns={s.columns}
          emptyTitle={s.emptyTitle}
          emptyBody={s.emptyBody}
          drillHint={s.drillHint}
          onDrill={s.onRow}
          load={"load" in s ? s.load : undefined}
        />
      ))}
    </div>
  );
}

/**
 * The Citation gap, at /app/:site/citation-gap
 *
 * The reason this product exists, in one image: AI crawler fetches drawn up
 * from the centre line and visits from AI answers drawn down from it. The
 * difference between the two sides IS the report.
 *
 * The screen deliberately ends in an instruction rather than a number. A ratio
 * nobody can act on is a statistic; a ratio with a decision attached is a
 * report.
 */
import { Fragment, useMemo, useState } from "react";
import { Link, useParams } from "react-router";
import { useQuery, keepPreviousData } from "@tanstack/react-query";

import { api } from "../../lib/api";
import type { GapRow, GapSummary, GapVerdict } from "../../lib/api";
import {
  Button,
  DemoNotice,
  Empty,
  Panel,
  PanelHead,
  Readout,
  Sheet,
  Verdict,
} from "../../components/react/ui";
import type { Column } from "../../components/react/ui";
import { TimeChart } from "../../components/react/TimeChart";
import { IconOut } from "../../components/react/icons";
import { delta, num, shortPath } from "../../lib/format";
import { gapRatio } from "../display";
import { demoRecord } from "../../lib/demo";
import { Reading, Waiting, sorted, useMachineEnv, useSort } from "./AgentDetail";
import type { MachineEnv } from "./AgentDetail";

const VERDICTS: {
  v: GapVerdict;
  means: string;
  action: string;
}[] = [
  {
    v: "extracted",
    means: "Fetched often by AI crawlers, almost never cited back.",
    action:
      "Decide whether you want to be in that corpus. Either tighten robots.txt for the operators taking the most, or make the page quotable enough to earn the citation: a clear answer near the top, named and dated.",
  },
  {
    v: "compounding",
    means: "Crawled, and the crawls come back as visitors.",
    action: "This is the shape that works. Write more pages like these, and keep them current so the re-crawl stays worth it.",
  },
  {
    v: "invisible",
    means: "Cited more than it is crawled: the AI tools know it from elsewhere.",
    action:
      "The AI tools are quoting a copy, not your page. Put it in the sitemap and in llms.txt so the current version is the one they read.",
  },
  {
    v: "quiet",
    means: "Too few crawls or visits to judge.",
    action: "Nothing to do yet. It will move into one of the other three once it is crawled or found.",
  },
];

/* ── the chart ──────────────────────────────────────────────────────────── */

function GapRecord({ summary, timezone }: { summary: ReturnType<typeof useGapSummary>; timezone?: string }) {
  const record = useMemo(() => {
    const trend = summary.data?.trend ?? [];
    return {
      times: trend.map((t) => t[0]),
      taken: trend.map((t) => t[1]),
      returned: trend.map((t) => t[2]),
    };
  }, [summary.data]);

  /* The example chart shown when nothing has been measured yet. It is
     labelled twice (once by the notice, once inside the chart's own legend)
     because an example figure that could be mistaken for measured traffic is
     the one thing this product may never ship. */
  const demo = useMemo(() => demoRecord(45, 20260821, Date.UTC(2026, 7, 21)), []);

  return (
    <Panel>
      <PanelHead
        title="Crawled and sent back"
        note="Page fetches by AI crawlers, and visits from AI answers. Each row has its own scale, so read the size of the gap from the totals."
      />
      <div className="mf-wedge__plot">
        <Reading
          query={summary}
          waiting={<Waiting rows={6} plot />}
          isEmpty={(d) => !d?.trend?.length || !d.trend.some((t) => t[1] || t[2])}
          empty={
            <div className="mf-wedge-demo">
              <Empty
                title="No crawls or AI visits in this period"
                body="Crawler fetches come from the server-side ingest path. Visits from AI answers come from referrals by ChatGPT, Perplexity, Claude, Gemini and similar tools. With both reporting, this is the report you get."
              />
              <DemoNotice>
                Below is example data, not this site. Every figure in it is an example.
              </DemoNotice>
              <TimeChart
                demo
                times={demo.times}
                timeZone="UTC"
                layout="rows"
                height={280}
                series={[
                  { id: "taken", label: "Crawler fetches", color: "var(--mf-ai)", shape: "step", values: demo.machines },
                  { id: "returned", label: "Visits from AI answers", color: "var(--mf-people)", values: demo.answers },
                ]}
              />
            </div>
          }
        >
          {() => (
            <TimeChart
              times={record.times}
              timeZone={timezone}
              layout="rows"
              height={340}
              series={[
                { id: "taken", label: "Crawler fetches", color: "var(--mf-ai)", shape: "step", values: record.taken },
                { id: "returned", label: "Visits from AI answers", color: "var(--mf-people)", values: record.returned },
              ]}
            />
          )}
        </Reading>
      </div>
    </Panel>
  );
}

/* ── the totals ─────────────────────────────────────────────────────────── */

function useGapSummary(bench: MachineEnv) {
  return useQuery({
    queryKey: bench.key("citation-gap/summary"),
    queryFn: async () => (await api.get<GapSummary>("/api/citation-gap/summary", bench.env)).data,
    enabled: bench.ready,
    placeholderData: keepPreviousData,
  });
}

function GapTotals({ summary }: { summary: ReturnType<typeof useGapSummary> }) {
  /** The trend is read off the data itself: the ratio in the second half of
      the period against the ratio in the first. A falling ratio is the good
      outcome, so the metric is marked inverse. */
  const trend = useMemo(() => {
    const t = summary.data?.trend ?? [];
    if (t.length < 4) return null;
    const mid = Math.floor(t.length / 2);
    const sum = (from: number, to: number, i: 1 | 2) => t.slice(from, to).reduce((a, r) => a + (r[i] ?? 0), 0);
    const early = { taken: sum(0, mid, 1), back: sum(0, mid, 2) };
    const late = { taken: sum(mid, t.length, 1), back: sum(mid, t.length, 2) };
    if (!early.back || !late.back) return null;
    return delta(late.taken / late.back, early.taken / early.back);
  }, [summary.data]);

  return (
    <Panel className="mf-panel--bank">
      <Reading
        query={summary}
        waiting={<Waiting rows={2} />}
        isEmpty={(d) => !d}
        empty={<Empty title="No data yet" body="The totals fill in with the first crawler fetch and the first visit from an AI answer." />}
      >
        {(d) => (
          <>
            <Readout
              channels={[
                { key: "taken", label: "AI crawler fetches", value: num(d.agent_fetches), note: "pages taken" },
                { key: "back", label: "Visits from AI answers", value: num(d.answer_arrivals), note: "people sent back" },
                {
                  key: "ratio",
                  label: "Fetches per visit",
                  value: gapRatio(d.agent_fetches, d.answer_arrivals),
                  delta: trend,
                  inverse: true,
                  note: "vs. the first half of the period",
                },
                {
                  key: "pages",
                  label: "Pages judged",
                  value: num(d.verdict_counts ? Object.values(d.verdict_counts).reduce((a, b) => a + b, 0) : 0),
                },
              ]}
            />
          </>
        )}
      </Reading>
    </Panel>
  );
}

/* ── the verdicts ────────────────────────────────────────────────────────── */

function VerdictBank({
  summary,
  selected,
  onSelect,
}: {
  summary: ReturnType<typeof useGapSummary>;
  selected: GapVerdict | null;
  onSelect: (v: GapVerdict | null) => void;
}) {
  const counts = summary.data?.verdict_counts;
  const total = counts ? Object.values(counts).reduce((a: number, b: number) => a + b, 0) : 0;

  return (
    <Panel className="mf-panel--bank">
      <PanelHead
        title="Verdicts"
        note="Every known page falls into one of four groups. Select one to show only those pages in the table below."
        actions={
          selected ? (
            <Button size="sm" tone="quiet" onClick={() => onSelect(null)}>
              Show all four
            </Button>
          ) : undefined
        }
      />
      <Reading
        query={summary}
        waiting={<Waiting rows={3} />}
        isEmpty={(d) => !d?.verdict_counts}
        empty={
          <Empty
            title="No page has enough data to judge"
            body="A page is judged once an AI crawler has fetched it or an AI answer has sent a visitor to it."
          />
        }
      >
        {(d) => (
          <div className="mf-verdicts">
            {VERDICTS.map(({ v, means }) => {
              const n = d.verdict_counts?.[v] ?? 0;
              const on = selected === v;
              return (
                <button
                  key={v}
                  type="button"
                  className="mf-verdicts__cell"
                  aria-pressed={on}
                  onClick={() => onSelect(on ? null : v)}
                >
                  <Verdict value={v} />
                  <span className="mf-verdicts__n mf-data">{num(n)}</span>
                  <span className="mf-verdicts__of">
                    {total ? `${Math.round((n / total) * 100)}% of pages · ${means}` : means}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </Reading>
    </Panel>
  );
}

/* ── the per-page table ─────────────────────────────────────────────────── */

type SortKey = "path" | "taken" | "back" | "humans" | "ratio" | "verdict";

function GapSheet({
  bench,
  selected,
  onSelect,
}: {
  bench: MachineEnv;
  selected: GapVerdict | null;
  onSelect: (v: GapVerdict | null) => void;
}) {
  const sort = useSort<SortKey>("taken");
  const { domain } = bench;

  const q = useQuery({
    queryKey: bench.key("citation-gap"),
    queryFn: async () => (await api.get<GapRow[]>("/api/citation-gap", { ...bench.env, limit: 200 })).data,
    enabled: bench.ready,
    placeholderData: keepPreviousData,
  });

  const maxTaken = useMemo(
    () => (q.data ?? []).reduce((m, r) => (r.agent_fetches > m ? r.agent_fetches : m), 0),
    [q.data],
  );

  const rows = useMemo(() => {
    const base = (q.data ?? []).filter((r) => !selected || r.verdict === selected);
    return sorted(
      base,
      (r) =>
        sort.by === "path"
          ? r.path
          : sort.by === "taken"
            ? r.agent_fetches
            : sort.by === "back"
              ? r.answer_arrivals
              : sort.by === "humans"
                ? r.human_pageviews
                : sort.by === "verdict"
                  ? r.verdict
                  : // A page that returned nothing has the largest gap there is.
                    (r.answer_arrivals ? r.agent_fetches / r.answer_arrivals : Number.MAX_SAFE_INTEGER),
      sort.dir,
    );
  }, [q.data, selected, sort.by, sort.dir]);

  const columns: Column<GapRow>[] = [
    {
      key: "path",
      head: sort.head("path", "Page"),
      width: "34%",
      render: (r) => (
        <span className="mf-wedge-stack">
          {domain ? (
            <a
              className="mf-path mf-cellkey"
              href={`https://${domain}${r.path}`}
              target="_blank"
              rel="noreferrer noopener"
              title={`Open ${r.path} in a new tab`}
            >
              {shortPath(r.path, 40)}
              <IconOut size={11} className="mf-dim" />
            </a>
          ) : (
            <span className="mf-path" title={r.path}>
              {shortPath(r.path, 40)}
            </span>
          )}
          {r.title ? <span className="mf-wedge-stack__sub">{r.title}</span> : null}
        </span>
      ),
      /* The bar behind the cell is the page's share of the most-crawled page. */
      share: (r) => (maxTaken ? r.agent_fetches / maxTaken : undefined),
    },
    {
      key: "taken",
      head: sort.head("taken", "Crawler fetches"),
      numeric: true,
      render: (r) => <span className="mf-data">{num(r.agent_fetches)}</span>,
    },
    {
      key: "back",
      head: sort.head("back", "AI visits"),
      numeric: true,
      render: (r) => (
        <span className={r.answer_arrivals ? "mf-data" : "mf-data mf-dim"}>{num(r.answer_arrivals)}</span>
      ),
    },
    {
      key: "humans",
      head: sort.head("humans", "Pageviews"),
      numeric: true,
      render: (r) => <span className="mf-data">{num(r.human_pageviews)}</span>,
    },
    {
      key: "ratio",
      head: sort.head("ratio", "Fetches per visit"),
      numeric: true,
      render: (r) => <span className="mf-data">{gapRatio(r.agent_fetches, r.answer_arrivals)}</span>,
    },
    {
      key: "verdict",
      head: sort.head("verdict", "Verdict"),
      render: (r) => <Verdict value={r.verdict} />,
    },
  ];

  const chosen = selected ? VERDICTS.find((v) => v.v === selected) : null;

  return (
    <Panel>
      <PanelHead
        title="Page by page"
        note={
          selected
            ? `Showing only the pages judged ${selected}.`
            : "Every judged page, ranked. Select a column head to sort, or a verdict above to filter. The bar behind each page shows its crawls against the most-crawled page."
        }
        actions={
          selected ? (
            <Button size="sm" onClick={() => onSelect(null)}>
              Clear verdict filter
            </Button>
          ) : undefined
        }
      />
      {chosen ? (
        <div className="mf-wedge__body">
          <p className="mf-wedge__prose">
            <strong>{chosen.means}</strong> {chosen.action}
          </p>
        </div>
      ) : null}
      <Reading
        query={q}
        waiting={<Waiting rows={7} />}
        isEmpty={(d) => !d?.length}
        empty={
          <Empty
            title="No page judged in this period"
            body="A page shows here once an AI crawler has fetched it or an AI answer has sent a visitor to it. The crawler job builds the page list from your sitemap, so a page with no traffic at all still gets a row after that job runs."
          />
        }
      >
        {() =>
          rows.length === 0 ? (
            <Empty
              title={`No page is judged ${selected} in this period`}
              body="Choose another group, or a longer period."
              action={<Button onClick={() => onSelect(null)}>Show all four verdicts</Button>}
            />
          ) : (
            <Sheet rows={rows} columns={columns} getKey={(r) => r.path} />
          )
        }
      </Reading>
    </Panel>
  );
}

/* ── what to do about it ────────────────────────────────────────────────── */

function ThePlan({ selected, site }: { selected: GapVerdict | null; site: string | undefined }) {
  return (
    <Panel>
      <PanelHead
        title="What to do about it"
        note="A ratio nobody can act on is a statistic. This is the decision attached to each verdict."
      />
      <div className="mf-wedge__body">
        <div className="mf-plan">
          <span className="mf-plan__head">Verdict</span>
          <span className="mf-plan__head">What it means</span>
          <span className="mf-plan__head">What to do</span>
          {VERDICTS.map(({ v, means, action }) => {
            const on = selected === v ? " mf-plan__row-on" : "";
            return (
              <Fragment key={v}>
                <span className={`mf-plan__cell${on}`}>
                  <Verdict value={v} />
                </span>
                <span className={`mf-plan__cell${on}`}>{means}</span>
                <span className={`mf-plan__cell${on}`}>{action}</span>
              </Fragment>
            );
          })}
        </div>
        <p className="mf-wedge__prose">
          The next question is usually whether a page is losing visitors while AI crawlers keep
          fetching it.
        </p>
        <Link className="mf-btn mf-btn--key mf-btn--md mf-linkkey" to={site ? `/app/${site}/content-decay` : "/app"}>
          <span className="mf-btn__label">Open content decay</span>
        </Link>
      </div>
    </Panel>
  );
}

/* ── the screen ─────────────────────────────────────────────────────────── */

export function CitationGapScreen() {
  const bench = useMachineEnv("all");
  const { site } = useParams();
  const [selected, setSelected] = useState<GapVerdict | null>(null);
  const summary = useGapSummary(bench);

  return (
    <div className="mf-wedge">
      <GapRecord summary={summary} timezone={bench.timezone} />
      <GapTotals summary={summary} />
      <VerdictBank summary={summary} selected={selected} onSelect={setSelected} />
      <GapSheet bench={bench} selected={selected} onSelect={setSelected} />
      <ThePlan selected={selected} site={site} />
    </div>
  );
}

export default CitationGapScreen;

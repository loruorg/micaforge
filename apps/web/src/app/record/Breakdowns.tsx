/**
 * Where the traffic came from, what it read, where it was and what it used:
 * one card per question, with the closely related lists behind tabs.
 *
 * A row is a button. Choosing it filters the whole dashboard to that value, and
 * the filter shows above the chart, where it can be removed again.
 */
import { useMemo, useState } from "react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../../lib/api";
import type { BreakdownRow, Filter, Overview } from "../../lib/api";
import { channelLabel, duration, num, pct, purposeLabel, shortPath } from "../../lib/format";
import { countryName, languageName } from "../../lib/places";
import { Flag } from "../../components/react/Flag";
import { Hint } from "../../components/react/Hint";
import { Empty, ErrorState, Panel, Segmented, Sheet } from "../../components/react/ui";
import type { Column } from "../../components/react/ui";
import { againstLeader, agentName, deviceName, sourceName } from "../display";
import { envelope, errorDetail, statsKey } from "./reading";
import type { Reading } from "./reading";

const ROWS = 8;

/** One row, whichever report it came from. */
interface Row {
  key: string;
  label: string;
  /** What the list is ranked by: visitors, views, times fired, or fetches. */
  main: number;
  /** A second count, where the list has one. */
  also?: number;
  seconds?: number | null;
}

interface List {
  id: string;
  /** The tab. */
  tab: string;
  /** The first column's head. */
  head: string;
  /** Said when the list is empty. */
  empty: string;
  main: string;
  also?: string;
  seconds?: string;
  hint?: string;
  name: (r: Row) => ReactNode;
  /** The filter a row sets. Absent where the value cannot be filtered on. */
  dimension?: string;
  load: (q: Reading) => Promise<Row[]>;
}

/** A ranked list from the breakdown endpoint. */
const byDimension =
  (dimension: string, metric: "visitors" | "pageviews" = "visitors", limit = ROWS) =>
  (q: Reading): Promise<Row[]> =>
    api
      .get<BreakdownRow[]>("/api/stats/breakdown", envelope(q, { dimension, metric, limit }))
      .then((r) => r.data.map((row) => ({ key: row.key, label: row.label, main: row[metric] })));

interface PageRow {
  pathname: string;
  pageviews: number;
  visitors: number;
  median_time_s: number | null;
}

const loadPages = (q: Reading): Promise<Row[]> =>
  api
    .get<{ rows: PageRow[] }>("/api/stats/pages", envelope(q, { limit: ROWS }))
    .then((r) =>
      r.data.rows.map((p) => ({
        key: p.pathname,
        label: p.pathname,
        main: p.pageviews,
        also: p.visitors,
        seconds: p.median_time_s,
      })),
    );

const loadEvents = (q: Reading): Promise<Row[]> =>
  api
    .get<{ rows: { name: string; count: number; visitors: number }[] }>("/api/stats/events", envelope(q, { limit: ROWS }))
    .then((r) => r.data.rows.map((e) => ({ key: e.name, label: e.name, main: e.visitors, also: e.count })));

const path = (r: Row) => (
  <span className="mf-data" title={r.key}>
    {shortPath(r.key, 42)}
  </span>
);
const plain = (text: string, title?: string) => (
  <span className="mfr-name" title={title}>
    {text}
  </span>
);

const list = (id: string, tab: string, head: string, empty: string, name: List["name"], rest?: Partial<List>): List => ({
  id,
  tab,
  head,
  empty,
  name,
  main: "Visitors",
  dimension: id,
  load: byDimension(id),
  ...rest,
});

const PEOPLE: { title: string; to: string; wide?: boolean; lists: List[] }[] = [
  {
    title: "Sources",
    to: "sources",
    lists: [
      list("source", "Sources", "Source", "Sites, search engines and AI answers that send visitors show here.", (r) => plain(sourceName(r), r.key), {
        hint: "The site, search engine or AI answer that started the session. Direct means the browser named none: a typed address, a bookmark, an app, or a redirect inside your site.",
      }),
      list("channel", "Channels", "Channel", "Channels show here with the first visit.", (r) => plain(channelLabel(r.key))),
      list("utm_campaign", "Campaigns", "Campaign", "Links with a utm_campaign tag show here.", (r) => plain(r.key), {
        // Most visits come from links without a tag. They are not a campaign.
        load: (q) => byDimension("utm_campaign", "visitors", ROWS + 1)(q).then((rows) => rows.filter((r) => r.key).slice(0, ROWS)),
      }),
    ],
  },
  {
    title: "Pages",
    to: "pages",
    lists: [
      list("pathname", "Pages", "Page", "Pages show here with the first pageview.", path, {
        main: "Views",
        also: "Visitors",
        seconds: "Time",
        hint: "Time is the middle visit to the page: half stayed longer and half left sooner.",
        load: loadPages,
      }),
      list("entry_path", "Entry", "First page", "The first page of each session shows here.", path),
      list("exit_path", "Exit", "Last page", "The last page of each session shows here.", path),
    ],
  },
  {
    title: "Locations",
    to: "locations",
    lists: [
      list(
        "country",
        "Countries",
        "Country",
        "Countries show here with the first visit.",
        (r) => (
          <>
            <Flag code={r.key} />
            {plain(countryName(r.key))}
          </>
        ),
        { hint: "The country of the visitor's network address. A person behind a VPN or a proxy shows in the country of that server." },
      ),
      list("city", "Cities", "City", "Cities show here when the location database knows them.", (r) => plain(r.key || "Unknown")),
      list("language", "Languages", "Language", "Browser languages show here with the first visit.", (r) => plain(languageName(r.key), r.key)),
    ],
  },
  {
    title: "Devices",
    to: "devices",
    lists: [
      list("browser", "Browsers", "Browser", "Browsers show here with the first visit.", (r) => plain(r.label)),
      list("os", "Systems", "System", "Operating systems show here with the first visit.", (r) => plain(r.label)),
      list("device_type", "Devices", "Device", "Desktops, phones and tablets show here with the first visit.", (r) => plain(deviceName(r.key))),
    ],
  },
  {
    title: "Events",
    to: "events",
    wide: true,
    lists: [
      list(
        "event_name",
        "Events",
        "Event",
        "Send one with mf.track(\"name\"), or turn on outbound links, downloads and forms in the tracker.",
        (r) => (
          <span className="mf-data" title={r.key}>
            {r.key}
          </span>
        ),
        { also: "Times", load: loadEvents },
      ),
    ],
  },
];

const fetched = (id: string, tab: string, head: string, name: List["name"]): List =>
  list(id, tab, head, "Crawler fetches show here once your server or edge reports them.", name, {
    main: "Fetches",
    load: byDimension(id, "pageviews"),
  });

const FORMATS: Record<string, string> = {
  html: "HTML pages",
  markdown: "Markdown",
  llms_txt: "llms.txt",
  robots_txt: "robots.txt",
  sitemap: "Sitemaps",
  feed: "Feeds",
  json: "JSON",
  other: "Other files",
};

const CRAWLERS: typeof PEOPLE = [
  {
    title: "AI crawlers",
    to: "agents",
    lists: [
      fetched("agent_id", "Crawlers", "Crawler", (r) => plain(agentName(r.label === r.key ? null : r.label, r.key))),
      fetched("operator", "Operators", "Operator", (r) => plain(agentName(r.label === r.key ? null : r.label, r.key))),
      fetched("purpose", "Purposes", "Purpose", (r) => plain(purposeLabel(r.key))),
    ],
  },
  {
    title: "Pages",
    to: "pages",
    lists: [
      fetched("pathname", "Pages", "Page", path),
      fetched("format", "Formats", "Format", (r) => plain(FORMATS[r.key] ?? r.key)),
    ],
  },
];

function Card({
  title,
  to,
  wide,
  lists,
  q,
  total,
  onFilter,
}: {
  title: string;
  to: string;
  wide?: boolean;
  lists: List[];
  q: Reading;
  /** What a row is a share of, for the count the list is ranked by. */
  total: (l: List) => number | null | undefined;
  onFilter: (f: Filter) => void;
}) {
  const [tab, setTab] = useState(lists[0].id);
  const active = lists.find((l) => l.id === tab) ?? lists[0];

  const query = useQuery({
    queryKey: statsKey(`list:${active.id}`, q),
    // Another range keeps the old rows until the new ones land, so they move
    // to their new rank. Another tab is another list and starts clean.
    placeholderData: (old, prev) => (prev?.queryKey[1] === `list:${active.id}` ? keepPreviousData(old) : undefined),
    queryFn: () => active.load(q),
    enabled: q.siteId != null,
    staleTime: 30_000,
  });
  const rows = query.data ?? [];
  const all = total(active);

  const columns = useMemo<Column<Row>[]>(() => {
    const count = (key: string, head: string, read: (r: Row) => string, width = "5.5rem"): Column<Row> => ({
      key,
      head,
      numeric: true,
      width,
      render: (r) => <span>{read(r)}</span>,
    });
    return [
      { key: "name", head: active.head, share: againstLeader(rows, (r) => r.main), render: active.name },
      count("main", active.main, (r) => num(r.main)),
      ...(active.also ? [count("also", active.also, (r) => num(r.also))] : []),
      ...(active.seconds ? [count("seconds", active.seconds, (r) => (r.seconds ? duration(r.seconds) : "–"))] : []),
      ...(active.also && active.main !== "Visitors"
        ? []
        : [count("share", "Share", (r) => (all ? pct(r.main / all) : "–"), "4.5rem")]),
    ];
  }, [active, rows, all]);

  return (
    <Panel className={wide ? "mfr-card mfr-card--wide" : "mfr-card"}>
      <div className="mfr-card__head">
        <h2 className="mfr-card__title">{title}</h2>
        {active.hint ? <Hint label={active.tab.toLowerCase()}>{active.hint}</Hint> : null}
        {lists.length > 1 ? (
          <Segmented
            label={title}
            className="mfr-card__tabs"
            value={active.id}
            onChange={setTab}
            options={lists.map((l) => ({ value: l.id, label: l.tab }))}
          />
        ) : null}
      </div>
      {query.isError ? (
        <ErrorState
          title={`Could not load ${active.tab.toLowerCase()}`}
          detail={errorDetail(query.error)}
          onRetry={() => void query.refetch()}
        />
      ) : (
        <Sheet<Row>
          rows={rows}
          columns={columns}
          waiting={ROWS}
          loading={q.siteId == null || query.isPending}
          getKey={(r) => r.key}
          onRowClick={
            active.dimension
              ? (r) =>
                  onFilter({ dimension: active.dimension as string, op: "is", value: r.key })
              : undefined
          }
          empty={<Empty title={`No ${active.tab.toLowerCase()} in this period`} body={active.empty} />}
        />
      )}
      <Link className="mfr-card__more" to={to}>
        All {title === "AI crawlers" ? title : title.toLowerCase()}
      </Link>
    </Panel>
  );
}

export function Breakdowns({
  q,
  base,
  overview,
  onFilter,
}: {
  q: Reading;
  base: string;
  overview: Overview | undefined;
  onFilter: (f: Filter) => void;
}) {
  const crawlers = q.audience === "agent";
  const total = (l: List) => (l.main === "Visitors" ? overview?.visitors : overview?.pageviews);
  return (
    <div className="mfr-cards" data-trace={crawlers ? "agent" : "human"}>
      {(crawlers ? CRAWLERS : PEOPLE).map((c) => (
        // The audience is part of the key: the two "Pages" cards hold different lists.
        <Card
          key={`${q.audience}:${c.title}`}
          {...c}
          to={`${base}/${c.to}`}
          q={q}
          total={total}
          onFilter={onFilter}
        />
      ))}
    </div>
  );
}

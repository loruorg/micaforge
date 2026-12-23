/**
 * The one bar above every report: whose traffic, which days, and the filters
 * that apply. It is in the same place on every screen, and it offers only what
 * the screen under it reads.
 */
import { useEffect, useRef } from "react";

import { ends, rangeName } from "../lib/period";
import { PeriodPicker } from "../components/react/PeriodPicker";
import { AudienceSwitch, Button } from "../components/react/ui";
import { FilterTrail } from "./FilterTrail";
import { useSite } from "./providers";
import { useAppState } from "./state";

export interface Controls {
  /** People or AI crawlers. A screen without it is about one of them. */
  audience?: boolean;
  range?: boolean;
  /** The earlier period the figures are compared with. */
  compare?: boolean;
  filters?: boolean;
  export?: boolean;
  /** The screen's heading, where the bar carries it. */
  title?: string;
}

const REPORT: Controls = { range: true, filters: true, export: true };
/* These export one table at the dimension it is grouped by, so the button is
   beside that table. */
const TABLE: Controls = { audience: true, range: true, filters: true };
const CRAWLERS = (title: string): Controls => ({ ...REPORT, title });

/** What each screen reads. The dashboard is "", because its address is `/app/<site>`. */
const SCREENS: Record<string, Controls> = {
  "": { ...REPORT, audience: true, compare: true },
  realtime: { filters: true },
  ask: { audience: true, range: true, filters: true },
  agents: CRAWLERS("AI crawlers"),
  "citation-gap": CRAWLERS("Citation gap"),
  policy: CRAWLERS("Robots.txt rules"),
  "content-decay": CRAWLERS("Content decay"),
  pages: TABLE,
  sources: TABLE,
  locations: TABLE,
  devices: TABLE,
  visitors: REPORT,
  sessions: { range: true, filters: true },
  replay: { range: true, filters: true },
  events: REPORT,
  goals: REPORT,
  funnels: REPORT,
  journeys: REPORT,
  retention: REPORT,
  frustration: REPORT,
  performance: REPORT,
  errors: REPORT,
  mcp: { range: true },
  revenue: { range: true },
  search: { range: true },
  dashboards: { audience: true, range: true, filters: true, export: true },
  query: TABLE,
};

export const controlsFor = (screen: string): Controls => SCREENS[screen] ?? {};

export function ReportBar({ controls }: { controls: Controls }) {
  const { range, setRange, audience, setAudience, compare, setCompare } = useAppState();
  const { timezone } = useSite();

  /* A screen about people alone reads people, whatever the last one showed. */
  const peopleOnly = !controls.audience && !controls.title;
  useEffect(() => {
    if (peopleOnly && audience !== "human") setAudience("human");
  }, [peopleOnly, audience, setAudience]);

  /* A click on the chart opens a day. This is the way back out. */
  const named = useRef(ends(range) ? "30d" : range);
  useEffect(() => {
    if (!ends(range)) named.current = range;
  }, [range]);

  if (!controls.range && !controls.filters) return null;
  return (
    <div className="mf-bar">
      {controls.title ? <h1 className="mf-bar__title">{controls.title}</h1> : null}
      {controls.audience ? <AudienceSwitch value={audience} onChange={setAudience} /> : null}
      {controls.range ? (
        <div className="mf-bar__end">
          {ends(range) ? (
            <Button size="sm" tone="quiet" onClick={() => setRange(named.current)}>
              Back to {rangeName(named.current).toLowerCase()}
            </Button>
          ) : null}
          <PeriodPicker
            value={range}
            onChange={setRange}
            zone={timezone}
            compare={compare}
            onCompare={controls.compare ? setCompare : undefined}
          />
        </div>
      ) : null}
      {controls.filters ? <FilterTrail /> : null}
    </div>
  );
}

/**
 * The dashboard: the totals with their chart, what AI took and sent back, and
 * the lists that explain them. The bar above it (ReportBar) sets whose traffic
 * and which days.
 *
 * People and AI crawlers are never added together. A crawler fetches a page a
 * hundred times to a person's one, so a sum of the two describes neither.
 */
import { useMemo } from "react";
import { useParams } from "react-router";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../../lib/api";
import type { Overview } from "../../lib/api";
import { rangeName } from "../../lib/period";
import { useSite } from "../providers";
import { useAppState } from "../state";
import { SamplingNote } from "../signals/SamplingNote";
import { AiTraffic } from "./AiTraffic";
import { Breakdowns } from "./Breakdowns";
import { FirstVisit } from "./FirstVisit";
import { Traffic } from "./Traffic";
import { envelope, statsKey } from "./reading";
import type { Reading } from "./reading";
import "../../styles/app/record.css";

export function OverviewScreen() {
  const { range, setRange, audience, compare, filters, addFilter } = useAppState();
  const { siteId, domain, timezone } = useSite();
  const { site } = useParams();
  const base = site ? `/app/${site}` : "/app";

  const filtersJson = JSON.stringify(filters);
  const q = useMemo<Reading>(
    () => ({ siteId, range, audience, filters, filtersJson, timezone }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [siteId, range, audience, filtersJson, timezone],
  );

  const overview = useQuery({
    queryKey: statsKey("overview", q, compare),
    // The old figures stay until the new ones land, and then count to them.
    placeholderData: keepPreviousData,
    queryFn: () => api.get<Overview>("/api/stats/overview", envelope(q, { compare })).then((r) => r.data),
    enabled: siteId != null,
    staleTime: 30_000,
  });
  const o = overview.data;
  const nothing = o != null && !o.visitors && !o.sessions && !o.pageviews;

  return (
    <div className="mfr-screen">
      <h1 className="mf-sr">Dashboard{domain ? ` for ${domain}` : ""}</h1>

      <SamplingNote />

      {nothing && !filters.length && audience !== "agent" ? (
        <FirstVisit
          domain={domain}
          siteId={siteId}
          period={rangeName(range, timezone)}
          onRecheck={() => void overview.refetch()}
        />
      ) : (
        <>
          <Traffic
            q={q}
            compare={compare}
            onRange={setRange}
            overview={{
              data: o,
              isError: overview.isError,
              error: overview.error,
              refetch: () => void overview.refetch(),
            }}
          />
          <AiTraffic q={q} base={base} />
          <Breakdowns q={q} base={base} overview={o} onFilter={addFilter} />
        </>
      )}
    </div>
  );
}

export default OverviewScreen;

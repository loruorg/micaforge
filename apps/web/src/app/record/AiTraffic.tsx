/**
 * What AI crawlers took and what AI answers sent back. On the crawlers' own
 * view the totals above already say what they took, so only the return is here.
 */
import { Link } from "react-router";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../../lib/api";
import type { AgentOverview, GapSummary } from "../../lib/api";
import { num, pct } from "../../lib/format";
import { ErrorState, Panel, PanelHead, Readout } from "../../components/react/ui";
import type { Channel } from "../../components/react/ui";
import { gapRatio } from "../display";
import { envelope, errorDetail, fromPercent, statsKey } from "./reading";
import type { Reading } from "./reading";

export function AiTraffic({ q: asked, base }: { q: Reading; base: string }) {
  // The Citation gap is a figure for the whole site, so its panel is too.
  const q: Reading = { ...asked, audience: "agent", filters: [], filtersJson: "[]" };
  const shared = { placeholderData: keepPreviousData, enabled: q.siteId != null, staleTime: 30_000 } as const;

  const agents = useQuery({
    ...shared,
    queryKey: statsKey("agents/overview", q),
    queryFn: () =>
      api.get<AgentOverview>("/api/agents/overview", envelope(q, { compare: "previous" })).then((r) => r.data),
  });
  const gap = useQuery({
    ...shared,
    queryKey: statsKey("citation-gap/summary", q),
    queryFn: () => api.get<GapSummary>("/api/citation-gap/summary", envelope(q)).then((r) => r.data),
  });

  const a = agents.data;
  const g = gap.data;
  const verified = a == null ? null : fromPercent(a.verified_pct);

  const taken: Channel[] = [
    {
      key: "fetches",
      label: "Crawler fetches",
      value: num(a?.fetches),
      delta: a ? fromPercent(a.delta_pct) : null,
      neutral: true,
    },
    {
      key: "agents",
      label: "AI crawlers",
      value: num(a?.unique_agents),
      note: verified == null ? undefined : `${pct(verified)} of fetches verified`,
    },
  ];
  const returned: Channel[] = [
    {
      key: "arrivals",
      label: "Visits from AI answers",
      value: num(g?.answer_arrivals),
      note: "ChatGPT, Gemini, Perplexity and others",
    },
    {
      key: "gap",
      label: "Citation gap",
      value: g == null ? "–" : gapRatio(g.agent_fetches, g.answer_arrivals),
      note: g == null ? undefined : g.answer_arrivals > 0 ? "fetches for each visit" : "no visit came back yet",
    },
  ];

  return (
    <Panel>
      <PanelHead
        title="AI traffic"
        note={asked.filters.length ? "For the whole site. Filters do not change these figures." : undefined}
        actions={
          <>
            <Link className="mf-btn mf-btn--quiet mf-btn--sm mfr-key" to={`${base}/agents`}>
              AI crawlers
            </Link>
            <Link className="mf-btn mf-btn--quiet mf-btn--sm mfr-key" to={`${base}/citation-gap`}>
              Citation gap
            </Link>
          </>
        }
      />
      {agents.isError || gap.isError ? (
        <ErrorState
          title="Could not load AI traffic"
          detail={errorDetail(agents.error ?? gap.error)}
          onRetry={() => {
            void agents.refetch();
            void gap.refetch();
          }}
        />
      ) : (
        <div className="mfr-ai">
          <Readout channels={asked.audience === "agent" ? returned : [...taken, ...returned]} dense />
        </div>
      )}
    </Panel>
  );
}

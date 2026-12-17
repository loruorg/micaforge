/**
 * Copied: the sections and code blocks people copy, on the Pages screen.
 *
 * A docs page that is copied from is a page that was used, which a pageview
 * count cannot say. Each row is one place on one page: the nearest heading
 * above it, whether it was code (with its language) or text, how often and by
 * how many people. The copied text itself never leaves the visitor's browser.
 *
 * Reads `GET /api/stats/copies` under the standard query envelope. The rows
 * come from the copy plugin (`data-copy` on the script tag).
 */
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api, ApiError } from "../../lib/api";
import { num, shortPath } from "../../lib/format";
import { Empty, ErrorState, Panel, PanelHead, Readout, Sheet } from "../../components/react/ui";
import type { Channel, Column } from "../../components/react/ui";
import { useAppState } from "../state";
import { useSite } from "../providers";

export interface CopiedBlock {
  pathname: string;
  section: string;
  kind: "code" | "text";
  lang: string;
  copies: number;
  visitors: number;
  median_chars: number;
}

export interface CopiedPage {
  pathname: string;
  copies: number;
  code: number;
  visitors: number;
  pageviews: number;
}

export interface CopiesReport {
  copies: number;
  code: number;
  visitors: number;
  pages: CopiedPage[];
  blocks: CopiedBlock[];
}

const EMPTY: CopiesReport = { copies: 0, code: 0, visitors: 0, pages: [], blocks: [] };

/** What was copied, in words: "Code, bash", "Code" or "Text". */
export function kindLabel(b: Pick<CopiedBlock, "kind" | "lang">): string {
  if (b.kind !== "code") return "Text";
  return b.lang ? `Code, ${b.lang}` : "Code";
}

export function CopiesPanel() {
  const { siteId, isLoading: siteLoading } = useSite();
  const { range, audience, filters, toEnvelope } = useAppState();
  const ready = siteId != null && !siteLoading;

  const query = useQuery({
    queryKey: ["stats", "copies", siteId, range, audience, JSON.stringify(filters ?? [])],
    queryFn: () =>
      api.get<CopiesReport>("/api/stats/copies", toEnvelope(siteId as number)).then((r) => r.data ?? EMPTY),
    enabled: ready,
    staleTime: 30_000,
    placeholderData: keepPreviousData,
  });

  const data = query.data ?? EMPTY;
  const waiting = query.isPending || siteLoading;
  const peak = Math.max(1, ...data.blocks.map((b) => b.copies));

  const channels: Channel[] = [
    { key: "copies", label: "Copies", value: num(data.copies) },
    { key: "code", label: "From code", value: num(data.code) },
    { key: "visitors", label: "Visitors who copied", value: num(data.visitors) },
  ];

  const columns: Column<CopiedBlock>[] = [
    {
      key: "section",
      head: "Section",
      width: "34%",
      render: (b) => <span title={b.section}>{b.section || "Top of the page"}</span>,
      share: (b) => b.copies / peak,
    },
    { key: "kind", head: "What", render: (b) => kindLabel(b) },
    {
      key: "page",
      head: "Page",
      render: (b) => (
        <span className="mf-data" title={b.pathname}>
          {shortPath(b.pathname, 36)}
        </span>
      ),
    },
    { key: "copies", head: "Copies", numeric: true, render: (b) => <span className="mf-data">{num(b.copies)}</span> },
    {
      key: "visitors",
      head: "Visitors",
      numeric: true,
      render: (b) => <span className="mf-data">{num(b.visitors)}</span>,
    },
    {
      key: "chars",
      head: "Typical length",
      numeric: true,
      render: (b) => <span className="mf-data">{b.median_chars ? `${num(b.median_chars)} chars` : "–"}</span>,
    },
  ];

  return (
    <Panel>
      <PanelHead
        title="Copied"
        note="The sections and code blocks people copy, under the nearest heading. The copied text is never sent."
      />
      {query.isError ? (
        <ErrorState
          title="Could not load copies"
          detail={query.error instanceof ApiError ? query.error.message : undefined}
          onRetry={() => void query.refetch()}
        />
      ) : (
        <>
          {waiting ? null : <Readout channels={channels} dense />}
          <Sheet
            rows={data.blocks}
            columns={columns}
            getKey={(b) => `${b.pathname}|${b.section}|${b.kind}|${b.lang}`}
            loading={waiting}
            empty={
              <Empty
                title="Nothing copied in this period"
                body="Copies are recorded once the script tag carries data-copy. With it on, this stays empty only while nobody copies."
              />
            }
          />
        </>
      )}
    </Panel>
  );
}

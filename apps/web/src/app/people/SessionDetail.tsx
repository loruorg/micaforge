/**
 * PEOPLE: one session as a timeline.
 *
 * The hits are not a table. They are a vertical timeline: a time line down the
 * left with each hit marked on it, the clock time beside it, and the gap
 * between two hits written between them. The gap is drawn taller when more
 * time passed, so a three-second bounce and an eleven-minute read do not look
 * alike.
 */
import type { CSSProperties, ReactNode } from "react";
import { Fragment, useMemo } from "react";
import { Link, useParams } from "react-router";
import { useQuery } from "@tanstack/react-query";

import { ApiError, api } from "../../lib/api";
import { channelLabel, duration, num } from "../../lib/format";
import { titleCase } from "../display";
import {
  Disclosure,
  Empty,
  ErrorState,
  Panel,
  PanelHead,
  Readout,
} from "../../components/react/ui";
import type { Channel } from "../../components/react/ui";
import {
  IconChevron,
  IconDownload,
  IconErrors,
  IconEvents,
  IconOut,
  IconPages,
  IconPerformance,
  IconReplay,
  IconVisitors,
} from "../../components/react/icons";
import { useSite } from "../providers";
import { Subject, apiMessage, clockAt, countryName, deviceLabel, stampAt, useBase } from "./SessionsScreen";
import { parseObject } from "./types";
import type { SessionDetailPayload, SessionHit, SessionRow } from "./types";
import "../../styles/app/people.css";

/* ── the hit marks ──────────────────────────────────────────────────────── */

const MARKS: Record<string, (p: { size?: number }) => ReactNode> = {
  pageview: IconPages,
  custom: IconEvents,
  outbound: IconOut,
  file_download: IconDownload,
  form: IconEvents,
  copy: IconEvents,
  error: IconErrors,
  web_vitals: IconPerformance,
  engagement: IconPerformance,
};

/**
 * The gap between two hits, as a 0..1 ratio the stylesheet turns into
 * a height. Logarithmic, because a session's gaps span three orders of
 * magnitude and a linear scale would leave every short gap invisible.
 */
const SESSION_GAP_S = 1800; // the 30-minute inactivity window that closes a session
function advance(gapS: number): number {
  if (!Number.isFinite(gapS) || gapS <= 0) return 0;
  const k = Math.log1p(gapS) / Math.log1p(SESSION_GAP_S);
  return Math.max(0, Math.min(1, k));
}

/** "+ 1m 12s": the time between two hits. */
function interval(gapS: number): string {
  if (!Number.isFinite(gapS)) return "";
  if (gapS < 1) return "+ under a second";
  return `+ ${duration(gapS)}`;
}

function hitTitle(hit: SessionHit): string {
  if (hit.event_name) return hit.event_name;
  if (hit.page_title) return hit.page_title;
  return hit.pathname || "/";
}

/* ── the screen ─────────────────────────────────────────────────────────── */

export function SessionDetail() {
  const { id } = useParams();
  const base = useBase();
  const { siteId, timezone } = useSite();

  const q = useQuery({
    // A session is addressed by its own id, so the interval, audience and
    // filters that scope every list read have no part in this key.
    queryKey: ["stats", "session", siteId, id],
    queryFn: () => api.get<SessionDetailPayload>(`/api/stats/sessions/${encodeURIComponent(id ?? "")}`, { site: siteId as number }),
    enabled: siteId != null && !!id,
  });

  const payload = q.data?.data;
  const session = payload?.session;
  const hits = useMemo(() => [...(payload?.hits ?? [])].sort((a, b) => a.timestamp - b.timestamp), [payload]);

  const missing = q.isError && q.error instanceof ApiError && q.error.status === 404;

  const channels: Channel[] = session
    ? [
        { key: "duration", label: "Engaged", value: duration(session.duration_s), note: "time on the pages" },
        { key: "pages", label: "Pageviews", value: num(session.pageviews) },
        { key: "events", label: "Hits recorded", value: num(session.events) },
        ...(session.revenue > 0 ? [{ key: "revenue", label: "Revenue", value: `${session.revenue}` }] : []),
      ]
    : [];

  return (
    <div className="mf-p-stack">
      <Link className="mf-p-back" to={`${base}/sessions`}>
        <IconChevron size={14} />
        All sessions
      </Link>

      {missing ? (
        <Panel>
          <Empty
            title="Session not found"
            body="It never existed, or it is older than the retention period this install keeps. Session ids cannot be recovered once the rows expire."
            action={
              <Link className="mf-btn mf-btn--key mf-btn--md" to={`${base}/sessions`}>
                <span className="mf-btn__label">Back to sessions</span>
              </Link>
            }
          />
        </Panel>
      ) : q.isError ? (
        <Panel>
          <ErrorState detail={apiMessage(q.error)} onRetry={() => q.refetch()} />
        </Panel>
      ) : (
        <>
          <Panel>
            <Subject
              id={q.isPending ? <span className="mf-wait mf-p-wait-line" /> : (id ?? "")}
              when={session ? stampAt(session.started, timezone) : undefined}
              actions={
                session ? (
                  <>
                    {session.has_replay ? (
                      <Link
                        className="mf-btn mf-btn--key mf-btn--sm"
                        to={`${base}/replay/${encodeURIComponent(session.id)}`}
                      >
                        <span className="mf-btn__icon">
                          <IconReplay size={14} />
                        </span>
                        <span className="mf-btn__label">Watch replay</span>
                      </Link>
                    ) : null}
                    {session.identified_id ? (
                      <Link
                        className="mf-btn mf-btn--key mf-btn--sm"
                        to={`${base}/visitors/${encodeURIComponent(session.identified_id)}`}
                      >
                        <span className="mf-btn__icon">
                          <IconVisitors size={14} />
                        </span>
                        <span className="mf-btn__label">{session.identified_id}</span>
                      </Link>
                    ) : null}
                  </>
                ) : null
              }
            />
            {channels.length ? <Readout channels={channels} dense /> : null}
          </Panel>

          <div className="mf-p-split">
            <Panel>
              <PanelHead
                title="Timeline"
                note="Every hit in order, with the time between them."
              />
              {q.isPending ? (
                <TrailWaiting />
              ) : hits.length === 0 ? (
                <Empty
                  title="No hits are left for this session"
                  body="On some installs the session summary is kept longer than the individual hits. Raise this site's retention if you need the detail."
                />
              ) : (
                <Trail hits={hits} session={session} tz={timezone} />
              )}
            </Panel>

            <div className="mf-p-stack">
              <Panel>
                <PanelHead title="Arrival" />
                {q.isPending ? <FactsWaiting rows={6} /> : <ArrivalFacts session={session} />}
              </Panel>
              <Panel>
                <PanelHead title="Device" />
                {q.isPending ? <FactsWaiting rows={6} /> : <ClientFacts session={session} />}
              </Panel>
            </div>
          </div>
        </>
      )}
    </div>
  );
}

/* ── the trail ──────────────────────────────────────────────────────────── */

function Trail({
  hits,
  session,
  tz,
}: {
  hits: SessionHit[];
  session?: SessionRow;
  tz?: string;
}) {
  return (
    <ol className="mf-p-trail">
      {hits.map((hit, i) => {
        const gapS = i > 0 ? (hit.timestamp - hits[i - 1].timestamp) / 1000 : Number.NaN;
        const kind = hit.kind || "pageview";
        const Mark = MARKS[kind] ?? IconEvents;
        const props = Object.entries(parseObject(hit.props));

        return (
          <li
            key={`${hit.timestamp}-${i}`}
            className="mf-p-trail__hit"
            data-kind={kind}
            data-still={Number.isFinite(gapS) && gapS >= 60 ? "true" : "false"}
          >
            {i > 0 ? (
              <span
                className="mf-p-trail__lead"
                style={{ "--mf-p-k": advance(gapS) } as CSSProperties}
              >
                <span className="mf-p-trail__int mf-data">{interval(gapS)}</span>
              </span>
            ) : null}

            <time className="mf-p-trail__t" dateTime={new Date(hit.timestamp).toISOString()}>
              {clockAt(hit.timestamp, tz)}
            </time>
            <span className="mf-p-trail__mark" aria-hidden="true">
              <Mark size={16} />
            </span>

            <div className="mf-p-trail__body">
              <p className="mf-p-trail__title">{hitTitle(hit)}</p>
              {hit.pathname ? (
                <p className="mf-p-trail__path">{hit.pathname}</p>
              ) : null}
              <p className="mf-p-trail__meta">
                {i === 0 ? <span><b>Entry</b></span> : null}
                {i === hits.length - 1 && hits.length > 1 ? <span><b>Exit</b></span> : null}
                {kind !== "pageview" ? <span>{kindLabel(kind)}</span> : null}
                {hit.duration_ms ? <span>Engaged {duration(hit.duration_ms / 1000)}</span> : null}
                {hit.scroll_pct ? <span>Scrolled {hit.scroll_pct}%</span> : null}
              </p>
              {props.length ? (
                <Disclosure summary={`${num(props.length)} ${props.length === 1 ? "property" : "properties"}`}>
                  <dl className="mf-p-facts mf-p-facts--flush">
                    {props.map(([k, v]) => (
                      <Fragment key={k}>
                        <dt className="mf-data">{k}</dt>
                        <dd className="mf-data">{formatProp(v)}</dd>
                      </Fragment>
                    ))}
                  </dl>
                </Disclosure>
              ) : null}
            </div>
          </li>
        );
      })}

      <li className="mf-p-trail__end">
        <span className="mf-p-trail__end-label">
          Session ends
          {session?.exit_path ? (
            <>
              {" "}
              at <span className="mf-data">{session.exit_path}</span>
            </>
          ) : null}
          .
        </span>
      </li>
    </ol>
  );
}

const KINDS: Record<string, string> = {
  custom: "Custom event",
  outbound: "Outbound link",
  file_download: "File download",
  form: "Form submitted",
  copy: "Copied",
  error: "Error",
  web_vitals: "Web vitals",
  engagement: "Engagement",
};
const kindLabel = (k: string): string => KINDS[k] ?? k;

function formatProp(v: unknown): string {
  if (v == null) return "–";
  if (typeof v === "string") return v;
  if (typeof v === "number" || typeof v === "boolean") return String(v);
  try {
    return JSON.stringify(v);
  } catch {
    return String(v);
  }
}

function TrailWaiting() {
  return (
    <div className="mf-p-trail" aria-busy="true" aria-live="polite">
      <span className="mf-p-sr">Loading…</span>
      {[0, 1, 2, 3, 4].map((i) => (
        <p key={i} className="mf-p-wait-row">
          <span className="mf-wait" style={{ width: `${44 + ((i * 17) % 40)}%` }} />
        </p>
      ))}
    </div>
  );
}

function FactsWaiting({ rows }: { rows: number }) {
  return (
    <div className="mf-p-facts" aria-busy="true">
      {Array.from({ length: rows }).map((_, i) => (
        <p key={i} className="mf-p-wait-row mf-p-wait-row--span">
          <span className="mf-wait" style={{ width: `${50 + ((i * 13) % 40)}%` }} />
        </p>
      ))}
    </div>
  );
}

/* ── the facts ──────────────────────────────────────────────────────────── */

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <>
      <dt>{label}</dt>
      <dd>{children}</dd>
    </>
  );
}

function ArrivalFacts({ session }: { session?: SessionRow }) {
  if (!session) return <Empty title="No arrival details for this session" />;
  const place = [session.city, session.region].filter(Boolean).join(", ");
  return (
    <dl className="mf-p-facts">
      <Fact label="Channel">{channelLabel(session.channel || "direct")}</Fact>
      {session.source ? <Fact label="Source">{titleCase(session.source)}</Fact> : null}
      {session.referrer_host ? (
        <Fact label="Referrer">
          <span className="mf-data">{session.referrer_host}</span>
        </Fact>
      ) : null}
      <Fact label="Entry">
        <span className="mf-data">{session.entry_path || "–"}</span>
      </Fact>
      <Fact label="Exit">
        <span className="mf-data">{session.exit_path || "–"}</span>
      </Fact>
      <Fact label="Country">{countryName(session.country)}</Fact>
      {place ? <Fact label="Place">{place}</Fact> : null}
    </dl>
  );
}

function ClientFacts({ session }: { session?: SessionRow }) {
  if (!session) return <Empty title="No device details for this session" />;
  return (
    <dl className="mf-p-facts">
      <Fact label="Device">{deviceLabel(session.device_type)}</Fact>
      <Fact label="Browser">{session.browser || "–"}</Fact>
      <Fact label="System">{session.os || "–"}</Fact>
      {session.visitor_id ? (
        <Fact label="Visitor">
          <span className="mf-p-facts__ua">{session.visitor_id}</span>
        </Fact>
      ) : null}
    </dl>
  );
}

export default SessionDetail;

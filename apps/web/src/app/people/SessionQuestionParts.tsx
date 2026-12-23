/**
 * The pieces the session questions panel is drawn from: the open question,
 * its progress while the model reads, its failure, and the answer as themes
 * that open to the sessions behind them.
 *
 * They live apart from the panel so that the panel file holds only asking a
 * question and keeping the list of past ones, and so that each piece here is
 * a plain function of the stored question it is handed.
 *
 * Two rules hold for every piece:
 *
 *   1. AN ANSWER IS MARKED AS AI, AND ONLY AN ANSWER. The "AI" badge from Ask
 *      AI is the one orange on the panel. A theme's bar is the people blue of
 *      every share bar, because what it counts is people's sessions.
 *   2. NO COUNT IS MADE HERE. Every count is the server's. The one figure
 *      worked out in this file is a share: a theme's count over the sessions
 *      the question applied to, both from the server.
 */
import { useMemo, useState } from "react";
import { Link } from "react-router";
import type { UseQueryResult } from "@tanstack/react-query";

import { ApiError } from "../../lib/api";
import type { SessionAnswer, SessionQuestion, SessionTheme } from "../../lib/api";
import { ago, num, pct } from "../../lib/format";
import { Button, ErrorState } from "../../components/react/ui";
import { IconAlert, IconChevron, IconClose } from "../../components/react/icons";
import { rangeName } from "../../lib/period";
import { AiBadge } from "../ask/AskParts";
import { apiMessage, countryName, dayAt, deviceLabel } from "./SessionsScreen";

/** "Last 30 days · 2 filters · recorded sessions only". */
export function scopeWords(range: string, filters: number, recorded: boolean): string {
  return [
    rangeName(range),
    filters ? `${num(filters)} ${filters === 1 ? "filter" : "filters"}` : "no filters",
    recorded ? "recorded sessions only" : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

const storedRange = (s: SessionQuestion["scope"]): string =>
  s.range || (s.start && s.end ? `${s.start}..${s.end}` : "");

export const nSessions = (n: number): string => `${num(n)} ${n === 1 ? "session" : "sessions"}`;

/* ── the open question ───────────────────────────────────────────────────── */

export function OpenQuestion({
  query,
  siteId,
  timezone,
  base,
  canAskAgain,
  asking,
  onAskAgain,
  onClose,
}: {
  query: UseQueryResult<SessionQuestion>;
  siteId: number | undefined;
  timezone: string | undefined;
  base: string;
  canAskAgain: boolean;
  asking: boolean;
  onAskAgain: (q: SessionQuestion) => void;
  onClose: () => void;
}) {
  if (query.isPending) {
    return (
      <div className="mf-sq-wait" aria-busy="true" aria-live="polite">
        <span className="mf-sr">Loading the answer…</span>
        <span className="mf-wait" style={{ width: "42%" }} />
        <span className="mf-wait" style={{ width: "88%" }} />
        <span className="mf-wait" style={{ width: "64%" }} />
      </div>
    );
  }

  const close = (
    <Button size="sm" tone="quiet" icon={<IconClose size={12} />} onClick={onClose}>
      Close
    </Button>
  );

  // A question from another site would link to sessions this site does not have.
  const gone =
    (query.isError && query.error instanceof ApiError && query.error.status === 404) ||
    (query.data != null && siteId != null && String(query.data.site) !== String(siteId));
  if (gone) {
    return (
      <div className="mf-sq-open__head">
        <p className="mf-sq-quiet">
          This question is not here. It was deleted, or it was asked on another site or by another person.
        </p>
        {close}
      </div>
    );
  }
  if (query.isError) {
    return <ErrorState title="Could not load this answer" detail={apiMessage(query.error)} onRetry={() => void query.refetch()} />;
  }

  const q = query.data;
  return (
    <section className="mf-sq-open" aria-label="The answer">
      <div className="mf-sq-open__head">
        <div className="mf-sq-open__text">
          <h3 className="mf-sq-open__q">{q.question}</h3>
          <p className="mf-sq-open__scope">
            Asked {ago(q.created_at)} about{" "}
            {scopeWords(storedRange(q.scope), q.scope.filters?.length ?? 0, q.scope.recorded === true)}.
          </p>
        </div>
        {close}
      </div>

      {q.status === "running" ? (
        <Reading progress={q.progress} matched={q.matched} />
      ) : q.status === "failed" ? (
        <div className="mf-sq-failed" role="alert">
          <p className="mf-sq-failed__title">
            <IconAlert size={14} />
            The question was not answered
          </p>
          <p className="mf-sq-failed__body">{q.error || "The server stopped and did not say why."}</p>
          {canAskAgain ? (
            <Button size="sm" disabled={asking} onClick={() => onAskAgain(q)}>
              {asking ? "Asking again…" : "Ask again"}
            </Button>
          ) : null}
        </div>
      ) : q.result ? (
        <Answer result={q.result} matched={q.matched} timezone={timezone} base={base} />
      ) : (
        <p className="mf-sq-quiet">The server finished and stored no answer.</p>
      )}
    </section>
  );
}

/** "Read 40 of 100 sessions", while the model is still reading. */
function Reading({ progress, matched }: { progress: SessionQuestion["progress"]; matched: number }) {
  const { read, total } = progress;
  return (
    <div className="mf-sq-reading">
      <p className="mf-sq-reading__line">
        <AiBadge />
        {total <= 0
          ? "Finding the sessions in this range…"
          : read >= total
            ? "Counting the answers…"
            : `Read ${num(read)} of ${nSessions(total)}…`}
      </p>
      {total > 0 ? (
        <span
          className="mf-sq-track"
          role="progressbar"
          aria-label="Sessions read"
          aria-valuemin={0}
          aria-valuemax={total}
          aria-valuenow={Math.min(read, total)}
        >
          <span className="mf-sq-track__fill" style={{ width: `${Math.min(1, read / total) * 100}%` }} />
        </span>
      ) : null}
      {total > 0 && matched > total ? (
        <p className="mf-sq-note">
          This range holds {nSessions(matched)}. A question reads the {num(total)} newest.
        </p>
      ) : null}
    </div>
  );
}

/* ── the answer ──────────────────────────────────────────────────────────── */

function Answer({
  result,
  matched,
  timezone,
  base,
}: {
  result: NonNullable<SessionQuestion["result"]>;
  matched: number;
  timezone: string | undefined;
  base: string;
}) {
  const bySession = useMemo(() => new Map(result.sessions.map((s) => [s.session_id, s])), [result.sessions]);
  const { read, relevant } = result;

  return (
    <div className="mf-sq-answer">
      <p className="mf-sq-answer__head">
        <AiBadge />
        Answer
      </p>
      {result.summary.trim() ? <p className="mf-sq-answer__summary">{result.summary}</p> : null}
      <p className="mf-sq-note">
        {read === 0
          ? "There were no sessions in this range to read. Choose a longer range or clear a filter."
          : `Read ${num(read)} of ${nSessions(matched)} in this range${read < matched ? `: the ${num(read)} newest` : ""}. ` +
            (relevant
              ? `The question applied to ${num(relevant)} of them, and each share below is of those ${num(relevant)}.`
              : "The question applied to none of them.")}
      </p>

      {result.themes.length ? (
        <div className="mf-sq-themes">
          <div className="mf-sq-themes__head" aria-hidden="true">
            <span>Answer</span>
            <span>Sessions</span>
            <span>Share</span>
          </div>
          <ol className="mf-sq-themes__list">
            {result.themes.map((t, i) => (
              <ThemeRow
                key={`${i}:${t.label}`}
                theme={t}
                relevant={relevant}
                sessions={t.sessions.flatMap((id) => bySession.get(id) ?? [])}
                timezone={timezone}
                base={base}
              />
            ))}
          </ol>
        </div>
      ) : relevant ? (
        <p className="mf-sq-quiet">The answers did not fall into any theme.</p>
      ) : null}
    </div>
  );
}

/**
 * One theme: its count and share, drawn as a soft bar behind the label as in
 * every ranked table, and opened to the sessions it counted.
 */
function ThemeRow({
  theme,
  relevant,
  sessions,
  timezone,
  base,
}: {
  theme: SessionTheme;
  relevant: number;
  sessions: SessionAnswer[];
  timezone: string | undefined;
  base: string;
}) {
  const [open, setOpen] = useState(false);
  const share = relevant > 0 ? theme.count / relevant : null;

  return (
    <li className="mf-sq-theme" data-open={open}>
      <button type="button" className="mf-sq-theme__row" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
        <span className="mf-sq-theme__label">
          {share != null && share > 0 ? (
            <span
              className="mf-sq-theme__ink"
              style={{ width: `${Math.min(1, share) * 100}%` }}
              aria-hidden="true"
            />
          ) : null}
          <IconChevron size={14} className="mf-sq-theme__caret" />
          <span className="mf-sq-theme__name">{theme.label}</span>
        </span>
        <span className="mf-sq-theme__fig mf-data">
          {num(theme.count)}
          <span className="mf-sr"> {theme.count === 1 ? "session" : "sessions"}</span>
        </span>
        <span className="mf-sq-theme__fig mf-data">
          {pct(share)}
          <span className="mf-sr"> of the sessions the question applied to</span>
        </span>
      </button>
      {open ? (
        <div className="mf-sq-theme__body">
          {theme.description.trim() ? <p className="mf-sq-theme__desc">{theme.description}</p> : null}
          <ul className="mf-sq-sessions">
            {sessions.map((s) => (
              <SessionLine key={s.session_id} s={s} timezone={timezone} base={base} />
            ))}
          </ul>
        </div>
      ) : null}
    </li>
  );
}

/** One session: the model's sentence, when and on what, and the way in. */
function SessionLine({ s, timezone, base }: { s: SessionAnswer; timezone: string | undefined; base: string }) {
  const id = encodeURIComponent(s.session_id);
  const when = dayAt(s.started, timezone);
  const what = [deviceLabel(s.device_type), s.browser, countryName(s.country)].filter((v) => v && v !== "–");

  return (
    <li className="mf-sq-session">
      <p className="mf-sq-session__answer">{s.answer.trim() || "The model wrote nothing for this session."}</p>
      <p className="mf-sq-session__meta">
        <span className="mf-data">{when}</span>
        {what.length ? <span>{what.join(" · ")}</span> : null}
        <Link className="mf-sq-link" to={`${base}/sessions/${id}`} aria-label={`Open the session from ${when}`}>
          Session
        </Link>
        {s.recorded ? (
          <Link className="mf-sq-link" to={`${base}/replay/${id}`} aria-label={`Watch the recording from ${when}`}>
            Recording
          </Link>
        ) : null}
      </p>
    </li>
  );
}

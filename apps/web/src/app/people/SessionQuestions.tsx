/**
 * PEOPLE: one question asked of many sessions, on the Sessions and Replay
 * screens.
 *
 * A question in plain words ("why did visitors leave the pricing page?") is
 * asked of the sessions in the list below it. The model reads each session on
 * its own and writes one sentence for it; the server then counts those
 * sentences into themes. This panel draws what the server counted, and every
 * count opens to the sessions behind it, so each figure can be checked against
 * the sessions and recordings it came from.
 *
 * Three decisions are worth knowing before changing anything here:
 *
 *  1. THE QUESTION CARRIES THE LIST'S SCOPE. The range, the timezone and the
 *     filters of the top bar go with the question, and so does any filter the
 *     list adds of its own (the path search on Sessions), so the sessions read
 *     are the sessions the reader is looking at. On Replay only recorded
 *     sessions are read.
 *  2. EVERY COUNT COMES FROM THE SERVER. "Read 100 of 340" is two of the
 *     server's numbers, a theme's count is the server's count, and a share is
 *     that count over the server's count of sessions the question applied to.
 *     The cap on sessions read is stated beside the answer, never hidden.
 *  3. A QUESTION IS STORED, THEN READ WHILE IT RUNS. Reading a hundred sessions
 *     takes a while, so the server saves the question first and this panel
 *     reads it again until it is done. The open question is in the address
 *     (`?question=`), so a reader can open a session, come back, and find the
 *     answer where it was.
 */
import { useEffect, useId, useRef, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { UseQueryResult } from "@tanstack/react-query";

import { ApiError, api } from "../../lib/api";
import type {
  AiStatus,
  Filter,
  SessionQuestion,
  SessionQuestionBody,
  SessionQuestionSummary,
} from "../../lib/api";
import { ago, num } from "../../lib/format";
import { Button, Disclosure, Panel, PanelHead } from "../../components/react/ui";
import { IconClose, IconOut } from "../../components/react/icons";
import { useAppState } from "../state";
import { useSite } from "../providers";
import { ASK_DOCS, FailureNote } from "../ask/AskParts";
import type { Failure } from "../ask/AskParts";
import { apiMessage, useBase } from "./SessionsScreen";
import { OpenQuestion, nSessions, scopeWords } from "./SessionQuestionParts";
import "../../styles/app/session-questions.css";

/** The server refuses a longer question, so the box stops at the same place. */
const MAX_QUESTION = 500;

/** The server reads at most this many sessions, the newest first. */
const MAX_SESSIONS = 100;

/** How often a question that is still running is read again. */
const POLL_MS = 1500;

const EXAMPLES = [
  "Why did visitors leave the pricing page?",
  "Did visitors compare plans before they chose one?",
  "What broke for visitors on Safari?",
];

const NO_FILTERS: Filter[] = [];

const STATUS_KEY = ["ai", "status"] as const;
const listKey = (siteId: number | undefined) => ["ai", "session-questions", siteId ?? null] as const;
const questionKey = (id: string | null) => ["ai", "session-question", id] as const;

/* ── the question, as the server wants it ────────────────────────────────── */

/**
 * Read from the store at the moment of asking, so a range changed while the
 * box was being typed in is the range the question is asked about.
 */
function askBody(
  siteId: number,
  question: string,
  tz: string | undefined,
  listFilters: Filter[],
  recorded: boolean,
): SessionQuestionBody {
  const env = useAppState.getState().toEnvelope(siteId);
  const body: SessionQuestionBody = { site: siteId, question };
  if (env.range) body.range = env.range;
  if (env.start) body.start = env.start;
  if (env.end) body.end = env.end;
  if (tz) body.tz = tz;
  const filters = [...(env.filters ?? []), ...listFilters];
  if (filters.length) body.filters = filters;
  if (recorded) body.recorded = true;
  return body;
}

/** The same question again, over the scope it was first asked about. */
function againBody(q: SessionQuestion): SessionQuestionBody {
  const s = q.scope;
  const body: SessionQuestionBody = { site: q.site, question: q.question };
  if (s.range) body.range = s.range;
  if (s.start) body.start = s.start;
  if (s.end) body.end = s.end;
  if (s.tz) body.tz = s.tz;
  if (s.filters?.length) body.filters = s.filters;
  if (s.recorded) body.recorded = true;
  return body;
}

/** A refusal, named as one of the ways a question can fail on Ask AI. */
function failureFrom(e: unknown): Failure {
  if (e instanceof ApiError) {
    if (e.code === "ai_not_configured") return { kind: "not_configured", message: e.message };
    if (e.status === 429 || e.code === "rate_limited") return { kind: "rate_limited", message: e.message };
    if (e.code === "network") return { kind: "network", message: e.message };
  }
  return { kind: "other", message: apiMessage(e) };
}

/* ── the panel ───────────────────────────────────────────────────────────── */

export function SessionQuestions({
  recorded = false,
  listFilters = NO_FILTERS,
}: {
  /** Read only sessions with a recording (the Replay screen). */
  recorded?: boolean;
  /** Filters the list adds on top of the top bar's, such as its path search. */
  listFilters?: Filter[];
}) {
  const qc = useQueryClient();
  const base = useBase();
  const { siteId, timezone } = useSite();
  const range = useAppState((s) => s.range);
  const barFilters = useAppState((s) => s.filters.length);
  const [params, setParams] = useSearchParams();
  const openId = params.get("question");
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const inputId = useId();

  const status = useQuery({
    queryKey: STATUS_KEY,
    queryFn: () => api.get<AiStatus>("/api/ai/status").then((r) => r.data),
    staleTime: 60_000,
  });

  const list = useQuery({
    queryKey: listKey(siteId),
    queryFn: () =>
      api
        .get<SessionQuestionSummary[]>(`/api/ai/sessions?site=${encodeURIComponent(String(siteId))}`)
        .then((r) => r.data),
    enabled: siteId != null,
  });

  const open = useQuery({
    queryKey: questionKey(openId),
    queryFn: () =>
      api.get<SessionQuestion>(`/api/ai/sessions/${encodeURIComponent(openId ?? "")}`).then((r) => r.data),
    enabled: openId != null,
    refetchInterval: (q) => (q.state.data?.status === "running" ? POLL_MS : false),
  });

  /** Opens a question, or closes the open one with `null`. */
  const show = (id: string | null, replace = false) =>
    setParams(
      (p) => {
        const next = new URLSearchParams(p);
        if (id) next.set("question", id);
        else next.delete("question");
        return next;
      },
      { replace },
    );

  const ask = useMutation({
    mutationFn: (body: SessionQuestionBody) =>
      api.post<SessionQuestion>("/api/ai/sessions", body).then((r) => r.data),
    onMutate: () => setFailure(null),
    onSuccess: (q) => {
      qc.setQueryData(questionKey(q.id), q);
      void qc.invalidateQueries({ queryKey: listKey(siteId) });
      setDraft("");
      show(q.id);
    },
    onError: (e) => {
      const f = failureFrom(e);
      setFailure(f);
      if (f.kind === "not_configured") void qc.invalidateQueries({ queryKey: STATUS_KEY });
    },
  });

  // A question that finishes changes its row in the list: read the list again.
  const state = open.data?.status;
  const wasRunning = useRef(false);
  useEffect(() => {
    if (state === "running") wasRunning.current = true;
    else if (state && wasRunning.current) {
      wasRunning.current = false;
      void qc.invalidateQueries({ queryKey: listKey(siteId) });
    }
  }, [state, qc, siteId]);

  const send = (text: string) => {
    const question = text.trim();
    if (!question || question.length > MAX_QUESTION || siteId == null || ask.isPending) return;
    ask.mutate(askBody(siteId, question, timezone || undefined, listFilters, recorded));
  };

  const onDeleted = (id: string) => {
    void qc.invalidateQueries({ queryKey: listKey(siteId) });
    qc.removeQueries({ queryKey: questionKey(id) });
    if (id === openId) show(null, true);
  };

  // Without a model the box is not drawn. While the status is unknown, or
  // could not be read, the box is drawn and the server has the last word.
  const configured = status.data?.configured !== false;
  const limit = status.data?.daily_limit;
  const canAsk = configured && !ask.isPending && siteId != null && draft.trim().length > 0;
  const scope = scopeWords(range, barFilters + listFilters.length, recorded);
  const noun = recorded ? "recordings" : "sessions";

  return (
    <Panel className="mf-sq">
      <PanelHead
        title={`Ask about these ${noun}`}
        note={
          `A model answers your question for each ${recorded ? "recording" : "session"} in this list, up to the ${MAX_SESSIONS} newest, and the server counts the answers.` +
          (recorded ? " It reads the clicks and inputs, never what was typed." : "")
        }
      />

      <div className="mf-sq-body">
        {configured ? (
          <>
            {failure && failure.kind !== "not_configured" ? (
              <FailureNote
                failure={failure}
                dailyLimit={limit}
                onRetry={() => send(draft)}
                onReload={() => send(draft)}
              />
            ) : null}
            <form
              className="mf-sq-ask"
              aria-busy={ask.isPending}
              onSubmit={(e) => {
                e.preventDefault();
                if (canAsk) send(draft);
              }}
            >
              <label className="mf-sr" htmlFor={inputId}>
                Your question about these {noun}
              </label>
              <input
                id={inputId}
                ref={inputRef}
                type="text"
                className="mf-sq-ask__box"
                value={draft}
                maxLength={MAX_QUESTION}
                readOnly={ask.isPending}
                autoComplete="off"
                placeholder={`Ask a question about these ${noun}`}
                onChange={(e) => setDraft(e.target.value)}
              />
              <Button type="submit" tone="primary" disabled={!canAsk}>
                {ask.isPending ? "Asking…" : "Ask"}
              </Button>
            </form>
            <p className="mf-sq-hint">
              Asked about <span className="mf-sq-hint__v">{scope}</span>. Change these in the top bar.
              {limit ? ` Each question uses one of the ${num(limit)} AI questions your organisation has a day.` : ""}
            </p>
            {openId == null ? (
              <div className="mf-sq-examples">
                <span>For example:</span>
                {EXAMPLES.map((x) => (
                  <button
                    key={x}
                    type="button"
                    className="mf-sq-example"
                    disabled={ask.isPending}
                    onClick={() => {
                      setDraft(x);
                      inputRef.current?.focus();
                    }}
                  >
                    {x}
                  </button>
                ))}
              </div>
            ) : null}
          </>
        ) : (
          <p className="mf-sq-off">
            Ask AI is not set up on this instance.{" "}
            <a className="mf-sq-link" href={ASK_DOCS}>
              How to set up Ask AI
              <IconOut size={12} />
            </a>
          </p>
        )}

        {openId ? (
          <OpenQuestion
            query={open}
            siteId={siteId}
            timezone={timezone}
            base={base}
            canAskAgain={configured}
            asking={ask.isPending}
            onAskAgain={(q) => ask.mutate(againBody(q))}
            onClose={() => show(null)}
          />
        ) : null}

        <PastQuestions list={list} openId={openId} onDeleted={onDeleted} />
      </div>
    </Panel>
  );
}

/* ── past questions ──────────────────────────────────────────────────────── */

function pastMeta(q: SessionQuestionSummary): string {
  const state =
    q.status === "running"
      ? "Reading sessions"
      : q.status === "failed"
        ? "Not answered"
        : `Read ${num(q.read)} of ${nSessions(q.matched)}`;
  return [state, q.recorded ? "recorded sessions only" : null, ago(q.created_at)].filter(Boolean).join(" · ");
}

function PastRow({
  q,
  active,
  onDeleted,
}: {
  q: SessionQuestionSummary;
  active: boolean;
  onDeleted: (id: string) => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const keepRef = useRef<HTMLButtonElement | null>(null);
  const deleteRef = useRef<HTMLButtonElement | null>(null);
  const asked = useRef(false);

  const del = useMutation({
    mutationFn: () => api.del<{ deleted: string }>(`/api/ai/sessions/${encodeURIComponent(q.id)}`),
    onSuccess: () => onDeleted(q.id),
  });

  // The control that was clicked disappears, so focus goes to the control
  // that replaced it rather than falling back to the top of the page.
  useEffect(() => {
    if (!asked.current) return;
    if (confirming) keepRef.current?.focus();
    else deleteRef.current?.focus();
  }, [confirming]);

  return (
    <li>
      <div className="mf-sq-past__row">
        <Link
          className="mf-sq-past__link"
          to={{ search: `?question=${encodeURIComponent(q.id)}` }}
          aria-current={active ? "true" : undefined}
        >
          <span className="mf-sq-past__q">{q.question}</span>
          <span className="mf-sq-past__meta">{pastMeta(q)}</span>
        </Link>
        {confirming ? null : (
          <Button
            ref={deleteRef}
            size="sm"
            tone="quiet"
            icon={<IconClose size={12} />}
            aria-label={`Delete the question "${q.question}"`}
            onClick={() => {
              asked.current = true;
              setConfirming(true);
            }}
          />
        )}
      </div>
      {confirming ? (
        <div className="mf-sq-past__confirm" role="group" aria-label={`Delete the question "${q.question}"`}>
          <span>Delete this question and its answer? This cannot be undone.</span>
          <Button size="sm" tone="danger" disabled={del.isPending} onClick={() => del.mutate()}>
            {del.isPending ? "Deleting…" : "Delete"}
          </Button>
          <Button ref={keepRef} size="sm" tone="quiet" disabled={del.isPending} onClick={() => setConfirming(false)}>
            Keep
          </Button>
        </div>
      ) : null}
      {del.isError ? (
        <p className="mf-sq-past__err" role="alert">
          {apiMessage(del.error)}
        </p>
      ) : null}
    </li>
  );
}

/** Kept out of sight until asked for, so the panel stays short when unused. */
function PastQuestions({
  list,
  openId,
  onDeleted,
}: {
  list: UseQueryResult<SessionQuestionSummary[]>;
  openId: string | null;
  onDeleted: (id: string) => void;
}) {
  if (list.isPending) return null;
  if (list.isError) {
    return (
      <p className="mf-sq-quiet">
        Could not load your past questions. {apiMessage(list.error)}{" "}
        <Button size="sm" tone="quiet" onClick={() => void list.refetch()}>
          Try again
        </Button>
      </p>
    );
  }
  if (!list.data.length) return null;
  return (
    <Disclosure summary={`Your past questions on this site (${num(list.data.length)})`}>
      <ul className="mf-sq-past__list">
        {list.data.map((q) => (
          <PastRow key={q.id} q={q} active={q.id === openId} onDeleted={onDeleted} />
        ))}
      </ul>
    </Disclosure>
  );
}

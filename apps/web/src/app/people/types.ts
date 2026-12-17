/**
 * PEOPLE: the response shapes, as the server serialises them.
 *
 * Each type mirrors a Rust struct or `json!` body field for field. A
 * `DateTime<Utc>` arrives as an RFC 3339 string; a time the server builds as
 * epoch milliseconds arrives as a number. Each field below says which.
 */

/** `micaforge_core::Paged<T>`: one page of rows and the count across pages. */
export interface Paged<T> {
  rows: T[];
  total: number;
}

/* ── sessions ─────────────────────────────────────────────────────────── */

/** `stats::SessionRow`. Every session comes from `events`: a person's visit. */
export interface SessionRow {
  id: string;
  visitor_id: string;
  /** Empty unless the site called `identify()`. */
  identified_id: string;
  /** RFC 3339. */
  started: string;
  /** RFC 3339. */
  ended: string;
  /** Engagement time summed over the session, in seconds. */
  duration_s: number;
  pageviews: number;
  /** All events, pageviews included. */
  events: number;
  entry_path: string;
  exit_path: string;
  channel: string;
  source: string;
  referrer_host: string;
  /** ISO 3166 alpha-2, or empty. */
  country: string;
  region: string;
  city: string;
  device_type: string;
  browser: string;
  os: string;
  is_bounce: boolean;
  /** Major units; 0 when none. */
  revenue: number;
}

/** One hit, as `routes::people::hit_json` writes it. */
export interface SessionHit {
  /** Epoch milliseconds; `timestamp` is the same number. */
  t: number;
  timestamp: number;
  kind: string;
  /** Empty for a pageview. */
  event_name: string;
  pathname: string;
  page_title: string;
  referrer: string;
  /** Engagement time on the previous page, in milliseconds. */
  duration_ms: number;
  /** 0 to 100. */
  scroll_pct: number;
  /** The event's props object as JSON text. */
  props: string;
}

/** `GET /api/stats/sessions/:id`. */
export interface SessionDetailPayload {
  session: SessionRow & { has_replay: boolean };
  hits: SessionHit[];
}

/* ── visitors ─────────────────────────────────────────────────────────── */

/** `stats::VisitorRow`. */
export interface VisitorRow {
  /** The daily visitor hash. */
  visitor_id: string;
  /** Empty unless the site called `identify()`. */
  identified_id: string;
  /** RFC 3339. */
  first_seen: string;
  /** RFC 3339. */
  last_seen: string;
  sessions: number;
  pageviews: number;
  /** All events, pageviews included. */
  events: number;
  country: string;
  device_type: string;
  browser: string;
  os: string;
  channel: string;
  source: string;
  revenue: number;
  /** The latest identify() traits as JSON text, `{}` when none. */
  traits: string;
}

/**
 * `GET /api/stats/visitors/:id`: the visitor row spread at the top level,
 * with its session count moved to `session_count` and `sessions` holding the
 * list (newest first, at most 100).
 */
export type VisitorDetailPayload = Omit<VisitorRow, "sessions"> & {
  session_count: number;
  sessions: SessionRow[];
  /** The most recent hits, oldest first. */
  recent: SessionHit[];
};

/** `DELETE /api/stats/visitors/:id`. */
export interface VisitorErased {
  erased: true;
  sessions: number;
  linked_visitors: number;
}

/* ── profiles ─────────────────────────────────────────────────────────── */

/** `stats::ProfileHit`, one row of `GET /api/stats/profiles?q=`. */
export interface ProfileHit {
  identified_id: string;
  traits: Record<string, unknown>;
  /** RFC 3339. */
  last_seen: string;
  /** Daily hashes linked to the id. */
  visitors: number;
}

/** `stats::TraitChange`. */
export interface TraitChange {
  /** RFC 3339. */
  t: string;
  traits: Record<string, unknown>;
  changed: string[];
}

/** `stats::AnonymousSession`. */
export interface AnonymousSession {
  session_id: string;
  visitor_id: string;
  /** RFC 3339. */
  started: string;
  /** RFC 3339. */
  ended: string;
  pageviews: number;
  entry_path: string;
  channel: string;
}

/** `stats::Profile`: `GET /api/stats/profiles/:id`, `null` for an id never identified. */
export interface ProfilePayload {
  identified_id: string;
  traits: Record<string, unknown>;
  history: TraitChange[];
  /** `linked_at` is RFC 3339. */
  linked: { visitor_id: string; linked_at: string }[];
  anonymous_sessions: AnonymousSession[];
}

/* ── goals ────────────────────────────────────────────────────────────── */

/** One goal of `GET /api/stats/goals`. */
export interface GoalRow {
  id: string;
  name: string;
  conversions: number;
  visitors: number;
  /** Percent, 0 to 100. */
  rate: number;
  revenue: number;
  trend: number[];
}

/** `GET /api/stats/goals`. */
export interface GoalsReport {
  goals: GoalRow[];
  conversions: number;
  converting_visitors: number | null;
  /** Percent, 0 to 100. */
  conversion_rate: number | null;
  revenue: number;
  sessions: number;
  visitors: number;
}

/* ── replay ───────────────────────────────────────────────────────────── */

/** The fields a recording's list row and its detail header share. */
export interface ReplaySummary {
  session_id: string;
  /** Epoch milliseconds of the first frame. */
  started: number;
  /** Epoch milliseconds of the last frame. */
  ended: number;
  /** Wall-clock length, first frame to last, in seconds. */
  duration_s: number;
  frames: number;
  /** Bytes on disk. */
  bytes: number;
  pageviews: number;
  /** Hits in `events` for the session. */
  events: number;
  identified_id: string;
  device_type: string;
  browser: string;
  os: string;
  country: string;
  /** Epoch milliseconds; `null` when replay retention is off. */
  expires_at: number | null;
}

/** One row of `GET /api/replay`. */
export interface ReplayRow extends ReplaySummary {
  /** Engagement time, in seconds. */
  engaged_s: number;
  is_agent: false;
}

/** `GET /api/replay`. */
export interface ReplayList extends Paged<ReplayRow> {
  retention_days: number;
}

/** One rrweb frame. */
export interface ReplayEvent {
  type: number;
  /** Epoch milliseconds. */
  timestamp: number;
  /** The rrweb payload is a union discriminated by `type` and `data.source`;
      each branch is narrowed where it is read. `null` for a frame stored
      malformed. */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  data: any;
}

/** `GET /api/replay/:session`. */
export interface ReplayDetailPayload {
  session: ReplaySummary;
  events: ReplayEvent[];
  /** True when the recording holds more frames than one response carries. */
  truncated: boolean;
}

/** `DELETE /api/replay/:session`. */
export interface ReplayErased {
  erased: true;
  session_id: string;
}

/** A JSON-text object from the server (`props`, `traits`), parsed. */
export function parseObject(text: string | null | undefined): Record<string, unknown> {
  if (!text) return {};
  try {
    const v: unknown = JSON.parse(text);
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

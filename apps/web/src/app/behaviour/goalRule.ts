/**
 * A goal's conditions on the wire are the contract's filter shape (§3.2): a
 * `{logic, filters}` group or a bare array. The editor works in a flat form.
 * These two functions are the only bridge between them.
 */
import type { Filter } from "../../lib/api";
import type { GoalConditions, GoalKind, MatchOp } from "./GoalEditor";

const MATCH_OPS: readonly string[] = ["is", "is_not", "contains", "starts_with", "ends_with", "matches"];

/** The dimension a goal kind's main value is matched on. */
function valueDimension(kind: GoalKind): string {
  return kind === "path" ? "pathname" : "event_name";
}

function leaves(raw: unknown): Filter[] {
  const list = Array.isArray(raw)
    ? raw
    : raw && typeof raw === "object" && Array.isArray((raw as { filters?: unknown }).filters)
      ? (raw as { filters: unknown[] }).filters
      : raw && typeof raw === "object" && "dimension" in raw
        ? [raw]
        : [];
  return list.filter(
    (f): f is Filter => !!f && typeof f === "object" && typeof (f as Filter).dimension === "string",
  );
}

const text = (v: Filter["value"]): string => (Array.isArray(v) ? String(v[0] ?? "") : String(v ?? ""));

/** Read stored conditions into the editor's form. */
export function readConditions(kind: GoalKind, raw: unknown): GoalConditions {
  const out: GoalConditions = {};
  const main = valueDimension(kind);
  for (const f of leaves(raw)) {
    if (f.dimension === main && kind !== "event" && kind !== "revenue") {
      if (MATCH_OPS.includes(f.op)) out.op = f.op as MatchOp;
      out.value = text(f.value);
    } else if (f.dimension === "event_name") {
      out.event_name = text(f.value);
    } else if (f.dimension.startsWith("props.") && MATCH_OPS.includes(f.op)) {
      (out.props ??= []).push({ key: f.dimension.slice(6), op: f.op as MatchOp, value: text(f.value) });
    } else if (f.dimension === "revenue" && f.op === "gte") {
      const n = Number(text(f.value));
      if (Number.isFinite(n)) out.min_value = n;
    }
  }
  return out;
}

/** Write the editor's form as the filter group the server stores. */
export function writeConditions(kind: GoalKind, c: GoalConditions): { logic: "and"; filters: Filter[] } {
  const filters: Filter[] = [];
  if (kind === "event" || kind === "revenue") {
    if (c.event_name) filters.push({ dimension: "event_name", op: "is", value: c.event_name });
    for (const p of c.props ?? []) {
      if (p.key.trim()) filters.push({ dimension: `props.${p.key.trim()}`, op: p.op, value: p.value });
    }
    if (kind === "revenue" && c.min_value != null) {
      filters.push({ dimension: "revenue", op: "gte", value: c.min_value });
    }
  } else if (c.value) {
    filters.push({ dimension: valueDimension(kind), op: c.op ?? "is", value: c.value });
  }
  return { logic: "and", filters };
}

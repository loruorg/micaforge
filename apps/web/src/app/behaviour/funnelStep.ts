/**
 * A funnel step on the wire is a label and a filter group (§3.2), so a step can
 * be any condition on one event. The editor offers the two common ones, a page
 * and an event. A step written another way, over the API, is kept as it is.
 */
import type { Filter } from "../../lib/api";
import type { MatchOp } from "./GoalEditor";

export interface FunnelStep {
  label: string;
  conditions: unknown;
}

/** A step as the editor's form holds it. */
export interface StepDraft {
  kind: "page" | "event" | "other";
  op: MatchOp;
  /** A path or an event name. */
  value: string;
  /** What the report calls the step. Falls back to the value. */
  label: string;
  /** The stored conditions of a step the form cannot show. */
  conditions?: unknown;
}

export const PATH_OPS: { value: MatchOp; label: string }[] = [
  { value: "is", label: "is exactly" },
  { value: "starts_with", label: "starts with" },
  { value: "ends_with", label: "ends with" },
  { value: "contains", label: "contains" },
  { value: "matches", label: "matches" },
];

export const emptyStep = (): StepDraft => ({ kind: "page", op: "is", value: "", label: "" });

/** The one condition a group holds, or null when it holds none or several. */
function only(raw: unknown): Filter | null {
  const list = Array.isArray(raw) ? raw : (raw as { filters?: unknown[] } | null)?.filters;
  const leaf = Array.isArray(list) && list.length === 1 ? (list[0] as Partial<Filter>) : null;
  return leaf && typeof leaf.dimension === "string" && typeof leaf.value === "string" ? (leaf as Filter) : null;
}

export function readStep(step: FunnelStep): StepDraft {
  const f = only(step.conditions);
  const value = String(f?.value ?? "");
  // A label that only repeats the value was filled in for the reader.
  const label = step.label === value ? "" : step.label;
  if (f?.dimension === "pathname" && PATH_OPS.some((o) => o.value === f.op)) {
    return { kind: "page", op: f.op as MatchOp, value, label };
  }
  if (f?.dimension === "event_name" && f.op === "is") return { kind: "event", op: "is", value, label };
  return { kind: "other", op: "is", value: "", label: step.label, conditions: step.conditions };
}

export function writeStep(step: StepDraft): FunnelStep {
  const value = step.value.trim();
  const label = step.label.trim() || value;
  if (step.kind === "other") return { label, conditions: step.conditions };
  const filter: Filter =
    step.kind === "page"
      ? { dimension: "pathname", op: step.op, value }
      : { dimension: "event_name", op: "is", value };
  return { label, conditions: { logic: "and", filters: [filter] } };
}

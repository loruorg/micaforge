/** The filters that apply to every report now, each with its own remove button. */
import type { Filter } from "../lib/api";
import { filterDimensionLabel, filterOpLabel, opTakesNoValue } from "../components/react/FilterBar";
import { Button } from "../components/react/ui";
import { IconClose } from "../components/react/icons";
import { valueName } from "./display";
import { useAppState } from "./state";

function words(f: Filter): { op: string; value: string } {
  // No source is what Direct means, so the filter says so.
  if (f.dimension === "source" && f.op === "is_not_set") return { op: "is", value: "Direct" };
  if (opTakesNoValue(f.op)) return { op: filterOpLabel(f.op), value: "" };
  const values = Array.isArray(f.value) ? f.value : [f.value];
  return { op: filterOpLabel(f.op), value: values.map((v) => valueName(f.dimension, String(v))).join(" or ") };
}

export function FilterTrail() {
  const { filters, removeFilter, clearFilters } = useAppState();
  if (!filters.length) return null;
  return (
    <ul className="mf-trail" aria-label="Active filters">
      {filters.map((f, i) => {
        const name = filterDimensionLabel(f.dimension);
        const { op, value } = words(f);
        return (
          <li className="mf-trail__clip" key={`${f.dimension}-${f.op}-${String(f.value)}`}>
            <span>
              {name} {op}
            </span>
            {value ? (
              <span className="mf-trail__value" title={value}>
                {value}
              </span>
            ) : null}
            <button
              type="button"
              className="mf-trail__drop"
              onClick={() => removeFilter(i)}
              aria-label={`Remove the filter ${name} ${op} ${value}`}
            >
              <IconClose size={12} />
            </button>
          </li>
        );
      })}
      {filters.length > 1 ? (
        <li>
          <Button tone="quiet" size="sm" onClick={clearFilters}>
            Clear all
          </Button>
        </li>
      ) : null}
    </ul>
  );
}

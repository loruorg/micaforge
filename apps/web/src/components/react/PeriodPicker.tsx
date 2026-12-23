/**
 * The date range control: which days are on screen, and a step to the ones
 * before and after them.
 *
 * The button always says the dates as well as the name, because "Last 30 days"
 * alone leaves the reader to work out whether today is in it. The arrows move
 * by the length of the range, so a week is compared with its neighbours in one
 * click each.
 */
import { useId, useState } from "react";
import * as Popover from "@radix-ui/react-popover";
import type { Compare } from "../../lib/api";
import { RANGE_NAMES, days, daysText, ends, rangeName, shift } from "../../lib/period";
import { dayKey } from "../../lib/time";
import { IconCheck, IconChevron, IconClock } from "./icons";
import { Button } from "./ui";

const GROUPS: string[][] = [
  ["today", "yesterday", "24h"],
  ["7d", "30d", "90d"],
  ["mtd", "ytd", "12mo", "all"],
];

const COMPARES: { value: Compare; label: string }[] = [
  { value: "previous", label: "The period before" },
  { value: "year", label: "A year earlier" },
  { value: "none", label: "No comparison" },
];

export function PeriodPicker({
  value,
  onChange,
  zone,
  compare,
  onCompare,
}: {
  value: string;
  onChange: (range: string) => void;
  /** The site's time zone, which decides what "today" is. */
  zone?: string;
  compare?: Compare;
  onCompare?: (c: Compare) => void;
}) {
  const [open, setOpen] = useState(false);
  const span = days(value, zone);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const fromId = useId();
  const toId = useId();
  const today = dayKey(Date.now(), zone);

  const onOpen = (next: boolean) => {
    if (next) {
      setFrom(span?.from ?? "");
      setTo(span?.to ?? today);
    }
    setOpen(next);
  };
  const pick = (range: string) => {
    onChange(range);
    setOpen(false);
  };

  const earlier = shift(value, -1, zone);
  const later = shift(value, 1, zone);
  const dates = daysText(value, zone);
  const written = ends(value) != null;
  const backwards = from !== "" && to !== "" && from > to;

  return (
    <div className="mf-period">
      <button
        type="button"
        className="mf-period__step"
        disabled={!earlier}
        onClick={() => earlier && onChange(earlier)}
        aria-label={earlier ? `Earlier: ${rangeName(earlier, zone)}` : "No earlier range"}
      >
        <IconChevron size={14} style={{ transform: "rotate(90deg)" }} />
      </button>

      <Popover.Root open={open} onOpenChange={onOpen}>
        <Popover.Trigger asChild>
          <button type="button" className="mf-period__now">
            <IconClock size={14} />
            <span className="mf-period__name">{rangeName(value, zone)}</span>
            {dates && !written ? <span className="mf-period__dates">{dates}</span> : null}
            <IconChevron size={12} className="mf-period__caret" />
          </button>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Content className="mfs-slip-panel mf-period__panel" sideOffset={8} align="end" collisionPadding={12}>
            <div className="mf-period__lists">
              {GROUPS.map((group, g) => (
                <ul key={g} className="mf-period__list">
                  {group.map((r) => (
                    <li key={r}>
                      <button
                        type="button"
                        className="mf-period__option"
                        aria-pressed={value === r}
                        onClick={() => pick(r)}
                      >
                        {RANGE_NAMES[r]}
                        {value === r ? <IconCheck size={14} /> : null}
                      </button>
                    </li>
                  ))}
                </ul>
              ))}
            </div>

            <form
              className="mf-period__own"
              onSubmit={(e) => {
                e.preventDefault();
                if (from && to && !backwards) pick(`${from}..${to}`);
              }}
            >
              <div className="mf-period__field">
                <label htmlFor={fromId}>From</label>
                <input
                  id={fromId}
                  type="date"
                  className="mfs-input"
                  value={from}
                  max={today}
                  onChange={(e) => setFrom(e.target.value)}
                />
              </div>
              <div className="mf-period__field">
                <label htmlFor={toId}>To</label>
                <input
                  id={toId}
                  type="date"
                  className="mfs-input"
                  value={to}
                  max={today}
                  onChange={(e) => setTo(e.target.value)}
                />
              </div>
              <Button type="submit" size="sm" tone="primary" disabled={!from || !to || backwards}>
                Apply
              </Button>
              {backwards ? (
                <p className="mfs-say" data-tone="warn" role="alert">
                  The first day is after the last one.
                </p>
              ) : null}
            </form>

            {onCompare ? (
              <fieldset className="mf-period__against">
                <legend>Compare with</legend>
                {COMPARES.map((c) => (
                  <button
                    key={c.value}
                    type="button"
                    className="mf-period__option"
                    aria-pressed={compare === c.value}
                    onClick={() => onCompare(c.value)}
                  >
                    {c.label}
                    {compare === c.value ? <IconCheck size={14} /> : null}
                  </button>
                ))}
              </fieldset>
            ) : null}

            {zone ? <p className="mf-period__zone">Days start at midnight in {zone.replace(/_/g, " ")}.</p> : null}
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>

      <button
        type="button"
        className="mf-period__step"
        disabled={!later}
        onClick={() => later && onChange(later)}
        aria-label={later ? `Later: ${rangeName(later, zone)}` : "No later range"}
      >
        <IconChevron size={14} style={{ transform: "rotate(-90deg)" }} />
      </button>
    </div>
  );
}

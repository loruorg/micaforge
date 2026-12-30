/**
 * BILLING: what an organisation used this month, and the plan it is on.
 *
 * The screen has three states, and the server says which one applies:
 *
 *   1. BILLING OFF (every self-hosted install). The month's usage only, and a
 *      plain statement that nothing is charged.
 *   2. BILLING ON, NO PAYMENTS. Usage, the current plan and its limits. No
 *      buy buttons, because there is nothing that could take the payment.
 *   3. BILLING ON WITH PAYMENTS. The plans, a monthly or yearly switch, a
 *      button per plan, and "Manage billing" once a subscription exists. By card
 *      a plan is a Stripe subscription. With crypto it is one month or one year
 *      paid in advance, which does not renew.
 *
 * An organisation owned by an instance admin is never limited, and a beta
 * organisation keeps unlimited use until its grace period ends; the server
 * says which ("standing").
 *
 * Usage over the quota is never hidden or rounded away: the server keeps
 * recording past the quota, and the screen prints the server's own sentence
 * about what happens then, word for word.
 */
import { useEffect, useState } from "react";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router";

import { Button, Empty, ErrorState, Panel, PanelHead, Segmented } from "../../components/react/ui";
import { api } from "../../lib/api";
import { ago, num } from "../../lib/format";
import { useCurrentOrg } from "./OrgSettings";
import { Block, Caution, Gauge, Note, Select, Spec, SpecRow, Stated, Waiting, errText } from "./SettingsLayout";
import "../../styles/app/workspace.css";
import { LOCALE } from "../../lib/time";

/* ── what the server sends ───────────────────────────────────────────────── */

interface Plan {
  id: string;
  name: string;
  /** Monthly event quota; null means none. */
  events: number | null;
  sites: number | null;
  members: number | null;
  /** Null for the free plan. Amounts are in cents. */
  prices: { currency: string; month: number; year: number } | null;
  /** The plan has prices and a way to pay is set up. */
  purchasable: boolean;
  current: boolean;
}

interface Subscription {
  status: string;
  interval: Interval | null;
  current_period_end: string | null;
  cancel_at_period_end: boolean;
  plan_id: string | null;
}

type Interval = "month" | "year";

/** How a plan is paid for: a card subscription, or crypto in advance. */
type Method = "card" | "crypto";

/** Time that is paid for in advance. */
interface Period {
  plan_id: string;
  interval: Interval;
  starts_at: string;
  ends_at: string;
}

interface Billing {
  enabled: boolean;
  stripe: boolean;
  crypto: boolean;
  /** What limits the organisation: no billing, an admin's (no limits), the beta grace (no limits), or a plan. */
  standing: "unbilled" | "exempt" | "grace" | "plan";
  grace_until: string | null;
  plan: Plan | null;
  subscription: Subscription | null;
  /** Paid time now and later, in order. */
  prepaid: Period[];
  payment_failed_at: string | null;
  plans: Plan[];
  usage: {
    month: string;
    events: number;
    agent_events: number;
    quota: number | null;
    overage: number;
    percent: number | null;
    updated_at: string | null;
  };
  limits: {
    sites: { used: number; max: number | null };
    members: { used: number; max: number | null };
  };
  overage_policy: string;
}

/* ── wording ─────────────────────────────────────────────────────────────── */

const STATUS_WORDS: Record<string, string> = {
  active: "Active",
  trialing: "In its trial period",
  past_due: "Payment overdue",
  unpaid: "Unpaid",
  canceled: "Cancelled",
  incomplete: "Waiting for the first payment",
  incomplete_expired: "The first payment did not complete",
  paused: "Paused",
};

function monthName(month: string): string {
  const d = new Date(`${month}-01T00:00:00`);
  return Number.isNaN(d.getTime()) ? month : d.toLocaleDateString(LOCALE, { month: "long", year: "numeric" });
}

function day(iso: string | null): string {
  if (!iso) return "–";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString(LOCALE, { year: "numeric", month: "long", day: "numeric" });
}

function money(cents: number, currency: string): string {
  return new Intl.NumberFormat(LOCALE, {
    style: "currency",
    currency: currency.toUpperCase(),
    minimumFractionDigits: cents % 100 === 0 ? 0 : 2,
  }).format(cents / 100);
}

/** "$49 a month", "$490 a year", or "Free". */
function priceText(plan: Plan, interval: Interval): string {
  if (!plan.prices) return "Free";
  return `${money(plan.prices[interval], plan.prices.currency)} a ${interval}`;
}

/** What a year costs less than twelve months, as "Save $98". */
function savingText(plan: Plan): string | null {
  if (!plan.prices) return null;
  const saved = plan.prices.month * 12 - plan.prices.year;
  return saved > 0 ? `Save ${money(saved, plan.prices.currency)} a year` : null;
}

/** What the plan list says above the plans. */
function planNote(b: Billing, isOwner: boolean, subscribed: boolean, method: Method): string {
  if (!b.stripe && !b.crypto) return "Payments are not set up on this install, so plans are changed by the operator.";
  if (!isOwner) return "Only the owner of this organisation can change its plan.";
  if (subscribed)
    return "Every plan has every feature. To change the plan or switch between monthly and yearly, use Manage billing.";
  if (method === "card")
    return "Every plan has every feature. Choosing a plan opens Stripe's checkout page, and the plan changes when the payment completes. It renews until you cancel it.";
  const last = b.prepaid.at(-1);
  return `Every plan has every feature. You pay for one month or one year in advance, and it does not renew. ${
    last ? `The new time starts on ${day(last.ends_at)}, when the time you paid for ends.` : "The plan starts when the payment is confirmed."
  }`;
}

const limitText = (n: number | null, unit: string) => (n == null ? `No limit on ${unit}` : `${num(n)} ${unit}`);

/* ── parts ───────────────────────────────────────────────────────────────── */

function Usage({ b }: { b: Billing }) {
  const u = b.usage;
  const pctUsed = u.percent;
  const level = pctUsed == null ? "none" : pctUsed >= 100 ? "over" : pctUsed >= 80 ? "warn" : "ok";
  return (
    <div className="mf-ws-usage" data-level={level}>
      <p className="mf-ws-usage__figure">
        <strong>{num(u.events)}</strong>
        <span>
          {u.quota != null ? `of ${num(u.quota)} events` : "events"} in {monthName(u.month)}
        </span>
      </p>
      {u.quota != null ? <Gauge value={u.events / Math.max(1, u.quota)} label="Events used this month" /> : null}
      {pctUsed != null ? (
        <p className="mf-ws-usage__level">
          {level === "over"
            ? `The quota is used up: ${num(u.overage)} event${u.overage === 1 ? "" : "s"} over it so far.`
            : `${Math.floor(pctUsed)}% of the quota is used.`}
        </p>
      ) : null}
      <Note>
        Page views and custom events count. Engagement, Web Vitals, errors and other automatic signals are free.{" "}
        {num(u.agent_events)} AI crawler and agent visit{u.agent_events === 1 ? " was" : "s were"} also recorded this
        month; those are free too.
        {u.updated_at ? ` Counted ${ago(u.updated_at)}.` : ""}
      </Note>
    </div>
  );
}

function PlanCard({
  plan,
  interval,
  canBuy,
  extend,
  busy,
  onChoose,
}: {
  plan: Plan;
  interval: Interval;
  canBuy: boolean;
  /** The current plan can be bought again, to add time. */
  extend: boolean;
  busy: boolean;
  onChoose: () => void;
}) {
  const saving = interval === "year" ? savingText(plan) : null;
  return (
    <article className="mf-ws-plan" data-current={plan.current ? "true" : undefined}>
      <div className="mf-ws-plan__head">
        <h4 className="mf-ws-plan__name">{plan.name}</h4>
        <span className="mf-ws-plan__price">{priceText(plan, interval)}</span>
      </div>
      {saving ? <span className="mf-ws-plan__saving">{saving}</span> : null}
      {plan.current ? <span className="mf-ws-plan__current">Your current plan</span> : null}
      <ul className="mf-ws-plan__facts">
        <li>{plan.events == null ? "No event quota" : `${num(plan.events)} events a month`}</li>
        <li>{limitText(plan.sites, "sites")}</li>
        <li>{limitText(plan.members, "members")}</li>
      </ul>
      {canBuy && plan.purchasable && (!plan.current || extend) ? (
        <div className="mf-ws-plan__act">
          <Button tone="primary" disabled={busy} onClick={onChoose}>
            {plan.current ? "Add time" : "Choose this plan"}
          </Button>
        </div>
      ) : null}
    </article>
  );
}

/* ── the screen ──────────────────────────────────────────────────────────── */

export function BillingSettings() {
  const { orgs, orgId, org, setChosen } = useCurrentOrg();
  const [query] = useSearchParams();
  const returned = query.get("billing");
  const returnedOrg = query.get("org");

  // A return from Stripe names the organisation it was for.
  useEffect(() => {
    if (returnedOrg && orgs.data?.some((o) => o.id === returnedOrg)) setChosen(returnedOrg);
  }, [returnedOrg, orgs.data, setChosen]);

  const billing = useQuery({
    queryKey: ["settings", "billing", orgId],
    // The dashboard deploys apart from the server, so for some minutes it can
    // read an answer from before `prepaid`.
    queryFn: () =>
      api
        .get<Omit<Billing, "prepaid"> & { prepaid?: Period[] }>(`/api/billing?org=${encodeURIComponent(orgId)}`)
        .then((r): Billing => ({ ...r.data, prepaid: r.data.prepaid ?? [] })),
    enabled: !!orgId,
  });

  const go = (url: string) => {
    window.location.href = url;
  };

  const [interval, setInterval] = useState<Interval>("month");
  const [chosenMethod, setMethod] = useState<Method>("card");

  const checkout = useMutation({
    mutationFn: ({ plan, method }: { plan: string; method: Method }) =>
      api
        .post<{ url: string }>(method === "crypto" ? "/api/billing/crypto/checkout" : "/api/billing/checkout", {
          org_id: orgId,
          plan,
          interval,
        })
        .then((r) => r.data),
    onSuccess: (d) => go(d.url),
  });

  const portal = useMutation({
    mutationFn: () => api.post<{ url: string }>("/api/billing/portal", { org_id: orgId }).then((r) => r.data),
    onSuccess: (d) => go(d.url),
  });

  const isOwner = org?.role === "owner";
  const b = billing.data;
  // A live subscription changes plan or interval in Stripe's portal; a second
  // Checkout would start a second subscription.
  const method: Method = !b?.stripe || (b.crypto && chosenMethod === "crypto") ? "crypto" : "card";
  const subscribed = !!b?.subscription && ["active", "trialing", "past_due"].includes(b.subscription.status);

  return (
    <Panel>
      <PanelHead
        title="Billing"
        note="What this organisation recorded this month, and the plan it is on."
        actions={
          (orgs.data?.length ?? 0) > 1 ? (
            <Select auto aria-label="Organisation" value={orgId} onChange={(e) => setChosen(e.target.value)}>
              {orgs.data?.map((o) => (
                <option key={o.id} value={o.id}>
                  {o.name}
                </option>
              ))}
            </Select>
          ) : undefined
        }
      />

      {returned === "success" ? (
        <div className="mf-set-block">
          <Note>
            Payment received. Stripe tells Micaforge about the new plan in a few seconds; reload this page if it
            does not show yet.
          </Note>
        </div>
      ) : returned === "crypto" ? (
        <div className="mf-set-block">
          <Note>
            The plan starts when the network has confirmed your payment. You then get an email. Reload this page to see
            the new plan.
          </Note>
        </div>
      ) : returned === "cancelled" ? (
        <div className="mf-set-block">
          <Note>The checkout was cancelled. Nothing was charged and the plan did not change.</Note>
        </div>
      ) : null}

      {orgs.isError ? (
        <ErrorState title="Could not load your organisations" detail={errText(orgs.error)} onRetry={() => void orgs.refetch()} />
      ) : orgs.isSuccess && !orgs.data.length ? (
        <Empty title="You are not in an organisation" body="Billing belongs to an organisation. Create one to begin." />
      ) : billing.isPending ? (
        <Waiting rows={4} />
      ) : billing.isError ? (
        <ErrorState title="Could not load billing" detail={errText(billing.error)} onRetry={() => void billing.refetch()} />
      ) : b ? (
        <>
          <Block title="This month">
            <Usage b={b} />
          </Block>

          {!b.enabled ? (
            <Block
              title="Plan"
              body="Billing is off on this install. Nothing is charged and there is no plan to choose."
            />
          ) : (
            <>
              <Block title="Plan">
                <Spec>
                  <SpecRow name="Current plan">
                    <Stated>
                      {b.standing === "exempt"
                        ? "None: an instance admin's organisation has no limits"
                        : b.standing === "grace"
                          ? `None: unlimited and free until ${day(b.grace_until)}, then the free plan unless you choose one`
                          : b.plan
                            ? `${b.plan.name}, ${priceText(b.plan, b.subscription?.interval ?? "month")}`
                            : "None"}
                    </Stated>
                  </SpecRow>
                  {b.subscription ? (
                    <>
                      <SpecRow name="Subscription">
                        <Stated>{STATUS_WORDS[b.subscription.status] ?? b.subscription.status}</Stated>
                      </SpecRow>
                      <SpecRow name={b.subscription.cancel_at_period_end ? "Ends on" : "Renews on"}>
                        <Stated>{day(b.subscription.current_period_end)}</Stated>
                      </SpecRow>
                    </>
                  ) : null}
                  {b.prepaid.map((p) => (
                    <SpecRow key={p.starts_at} name="Paid in advance">
                      <Stated>
                        {b.plans.find((plan) => plan.id === p.plan_id)?.name ?? p.plan_id}, {day(p.starts_at)} to{" "}
                        {day(p.ends_at)}
                      </Stated>
                    </SpecRow>
                  ))}
                  <SpecRow name="Sites">
                    <Stated>
                      {num(b.limits.sites.used)}
                      {b.limits.sites.max != null ? ` of ${num(b.limits.sites.max)}` : ", no limit"}
                    </Stated>
                  </SpecRow>
                  <SpecRow name="Members">
                    <Stated>
                      {num(b.limits.members.used)}
                      {b.limits.members.max != null ? ` of ${num(b.limits.members.max)}` : ", no limit"}
                    </Stated>
                  </SpecRow>
                  <SpecRow name="Past the quota">
                    <Stated>{b.overage_policy}</Stated>
                  </SpecRow>
                </Spec>
                {b.payment_failed_at ? (
                  <Caution>
                    The last payment failed {ago(b.payment_failed_at)}. Update the card in Manage billing to keep the
                    plan.
                  </Caution>
                ) : null}
              </Block>

              {b.plans.length ? (
                <Block
                  title="Plans"
                  body={planNote(b, isOwner, subscribed, method)}
                >
                  {b.plans.some((p) => p.prices) ? (
                    <Segmented<Interval>
                      className="mf-ws-interval"
                      label="Billed"
                      value={interval}
                      onChange={setInterval}
                      options={[
                        { value: "month", label: "Monthly" },
                        { value: "year", label: "Yearly, 2 months free" },
                      ]}
                    />
                  ) : null}
                  {b.stripe && b.crypto && isOwner && !subscribed ? (
                    <Segmented<Method>
                      className="mf-ws-interval"
                      label="Pay with"
                      value={method}
                      onChange={setMethod}
                      options={[
                        { value: "card", label: "Card" },
                        { value: "crypto", label: "Crypto" },
                      ]}
                    />
                  ) : null}
                  <div className="mf-ws-plans">
                    {b.plans.map((p) => (
                      <PlanCard
                        key={p.id}
                        plan={p}
                        interval={interval}
                        canBuy={(b.stripe || b.crypto) && isOwner && !subscribed}
                        extend={method === "crypto" && b.prepaid.length > 0}
                        busy={checkout.isPending || checkout.isSuccess}
                        onChoose={() => checkout.mutate({ plan: p.id, method })}
                      />
                    ))}
                  </div>
                </Block>
              ) : null}

              {checkout.isError || portal.isError || (b.stripe && isOwner && b.subscription) ? (
                <div className="mf-set-foot">
                  {checkout.isError ? (
                    <span className="mf-set-foot__say" data-tone="warn" role="alert">
                      {errText(checkout.error)}
                    </span>
                  ) : null}
                  {portal.isError ? (
                    <span className="mf-set-foot__say" data-tone="warn" role="alert">
                      {errText(portal.error)}
                    </span>
                  ) : null}
                  <span className="mf-set-foot__spacer" />
                  {b.stripe && isOwner && b.subscription ? (
                    <Button disabled={portal.isPending || portal.isSuccess} onClick={() => portal.mutate()}>
                      {portal.isPending ? "Opening…" : "Manage billing"}
                    </Button>
                  ) : null}
                </div>
              ) : null}
            </>
          )}
        </>
      ) : null}
    </Panel>
  );
}

export default BillingSettings;

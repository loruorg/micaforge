/**
 * The hosted plans, as the pricing page shows them. The server reads the same
 * numbers from MICAFORGE_BILLING_PLANS; keep the two in step.
 *
 * Every plan has every feature. Plans differ only by events, sites and
 * members. An event is a page view or a custom event; AI crawler, agent and
 * bot hits and the tracker's automatic signals are free.
 */
export interface Plan {
  id: string;
  name: string;
  /** Whole US dollars. Yearly is ten times monthly. */
  monthly: number;
  yearly: number;
  /** Page views and custom events a month. */
  events: number;
  /** null: no limit. */
  sites: number | null;
  members: number;
  /** Who it is for, in one line. */
  fits: string;
  highlight?: boolean;
}

export const PLANS: Plan[] = [
  { id: "free", name: "Free", monthly: 0, yearly: 0, events: 10_000, sites: 2, members: 2, fits: "A personal site or a side project." },
  {
    id: "starter",
    name: "Starter",
    monthly: 19,
    yearly: 190,
    events: 100_000,
    sites: 10,
    members: 3,
    fits: "A small product, a blog or a client's site.",
  },
  {
    id: "growth",
    name: "Growth",
    monthly: 49,
    yearly: 490,
    events: 1_000_000,
    sites: 50,
    members: 10,
    fits: "Docs sites, developer tools, SaaS and publishers who care about AI search.",
    highlight: true,
  },
  {
    id: "business",
    name: "Business",
    monthly: 149,
    yearly: 1490,
    events: 5_000_000,
    sites: null,
    members: 25,
    fits: "Many sites, a larger team, high traffic.",
  },
];

/** Where an Enterprise enquiry goes. */
export const CONTACT = "contact@micaforge.com";

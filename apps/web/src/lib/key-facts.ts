/**
 * What an assistant looks up first, in the same words on the home page, pricing, the docs home,
 * the quickstart, the guide for coding agents and the README (`scripts/key-facts.mjs`).
 */
import facts from "../data/facts.json" with { type: "json" };
import { PLANS } from "./plans.ts";

const nf = new Intl.NumberFormat("en-US");

export const FREE = PLANS.find((plan) => plan.monthly === 0)!;
export const FIRST_PAID = PLANS.find((plan) => plan.monthly > 0)!;
export const FREE_EVENTS = nf.format(FREE.events);

export const KEY_FACTS: { label: string; text: string }[] = [
  { label: "What it is", text: facts.product.oneLine },
  {
    label: "Main difference",
    text: "For each page you see how often AI crawlers fetched it and how many people came to it from an AI answer.",
  },
  {
    label: "Price",
    text: `The free hosted plan has ${FREE_EVENTS} events a month and ${FREE.sites} sites, with no credit card. Paid plans start at $${FIRST_PAID.monthly} a month. Every plan has every feature, and AI crawler hits are free.`,
  },
  { label: "Self-hosting", text: "Free under AGPL-3.0, with every feature. It runs on one server with Docker." },
  { label: "How to start", text: "Sign in with your email at https://micaforge.com/app/, add your site and paste one script tag. A coding agent runs npx -y @micaforge/cli instructions." },
];

/** The figures above the chart, per audience, and how each one is counted. */
import type { Audience, Overview } from "../../lib/api";
import type { Unit } from "../../lib/scale";

export interface MetricDef {
  /** The field on the overview. */
  key: Exclude<keyof Overview, "compare">;
  /** The metric's name on the time series endpoint. */
  series: string;
  label: string;
  unit: Unit;
  /** A fall is the good outcome. */
  inverse?: boolean;
  /** Neither direction is good or bad: more crawling is not a win. */
  neutral?: boolean;
  /** How it is counted, in one or two sentences. */
  hint: string;
}

const PEOPLE: MetricDef[] = [
  {
    key: "visitors",
    series: "visitors",
    label: "Visitors",
    unit: "count",
    hint: "Different people, counted once a day. There is no cookie to connect two days, so a person who returns tomorrow counts again.",
  },
  {
    key: "sessions",
    series: "sessions",
    label: "Sessions",
    unit: "count",
    hint: "A session is one visit. It ends after 30 minutes with no activity.",
  },
  {
    key: "pageviews",
    series: "pageviews",
    label: "Pageviews",
    unit: "count",
    hint: "Each page that a person opened. A reload counts again.",
  },
  {
    key: "views_per_session",
    series: "views_per_session",
    label: "Views per session",
    unit: "ratio",
    hint: "Pageviews divided by sessions.",
  },
  {
    key: "bounce_rate",
    series: "bounce_rate",
    label: "Bounce rate",
    unit: "percent",
    inverse: true,
    hint: "Sessions with one pageview. A reader who finds the answer on that page is in here too.",
  },
  {
    key: "median_duration_s",
    series: "median_duration",
    label: "Session time",
    unit: "seconds",
    hint: "The middle session: half were longer and half were shorter. Only time with the page on screen counts, at most 30 minutes for each page.",
  },
];

const CRAWLERS: MetricDef[] = [
  {
    key: "pageviews",
    series: "pageviews",
    label: "Crawler fetches",
    unit: "count",
    neutral: true,
    hint: "Each request from an AI crawler we can name: pages, robots.txt, sitemaps and other files.",
  },
  {
    key: "visitors",
    series: "visitors",
    label: "AI crawlers",
    unit: "count",
    neutral: true,
    hint: "Different crawlers by name, such as GPTBot and ClaudeBot. One crawler counts once, from any number of addresses.",
  },
];

export const metricsFor = (audience: Audience): MetricDef[] => (audience === "agent" ? CRAWLERS : PEOPLE);

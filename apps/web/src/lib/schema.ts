/** Structured data. Every node has an `@id`, and pages refer to the shared ones by it. */
import { version } from "../../package.json";
import { PRODUCT } from "./facts";
import { PLANS } from "./plans";

const SITE = "https://micaforge.com";
export const abs = (path: string): string => new URL(path, SITE).href;

export const ORG_ID = `${SITE}/#organization`;
export const SITE_ID = `${SITE}/#website`;
export const APP_ID = `${SITE}/#software`;
const ref = (id: string) => ({ "@id": id });

/** On every public page. */
export const siteGraph = [
  {
    "@type": "Organization",
    "@id": ORG_ID,
    name: PRODUCT.name,
    legalName: PRODUCT.company,
    url: `${SITE}/`,
    logo: abs("/logo.png"),
    description: PRODUCT.oneLine,
    email: PRODUCT.email,
    sameAs: [PRODUCT.repository],
  },
  { "@type": "WebSite", "@id": SITE_ID, name: PRODUCT.name, url: `${SITE}/`, inLanguage: "en", publisher: ref(ORG_ID) },
];

/** The product and its plans: the homepage, pricing and About. */
export const softwareNode = {
  "@type": "SoftwareApplication",
  "@id": APP_ID,
  name: PRODUCT.name,
  url: `${SITE}/`,
  description: PRODUCT.oneLine,
  applicationCategory: "BusinessApplication",
  operatingSystem: "Web",
  softwareVersion: version,
  license: "https://www.gnu.org/licenses/agpl-3.0.html",
  image: abs("/og/default.png"),
  publisher: ref(ORG_ID),
  offers: PLANS.map((p) => ({
    "@type": "Offer",
    name: p.name,
    price: String(p.monthly),
    priceCurrency: "USD",
    url: abs("/pricing/"),
  })),
};

export const faqNode = (path: string, faq: { q: string; a: string }[]) => ({
  "@type": "FAQPage",
  "@id": `${abs(path)}#faq`,
  mainEntity: faq.map((f) => ({
    "@type": "Question",
    name: f.q,
    acceptedAnswer: { "@type": "Answer", text: f.a },
  })),
});

/** One step of the path to a page. The last step is the page itself. */
export interface Crumb {
  name: string;
  href: string;
}

export const breadcrumbNode = (path: string, trail: Crumb[]) => ({
  "@type": "BreadcrumbList",
  "@id": `${abs(path)}#breadcrumb`,
  itemListElement: [{ name: "Home", href: "/" }, ...trail].map((c, i) => ({
    "@type": "ListItem",
    position: i + 1,
    name: c.name,
    item: abs(c.href),
  })),
});

export const articleNode = (a: {
  path: string;
  headline: string;
  description: string;
  published: string;
  updated?: string;
  type?: "Article" | "TechArticle";
}) => ({
  "@type": a.type ?? "Article",
  "@id": `${abs(a.path)}#article`,
  headline: a.headline,
  description: a.description,
  mainEntityOfPage: abs(a.path),
  image: abs("/og/default.png"),
  inLanguage: "en",
  datePublished: a.published,
  ...(a.updated && { dateModified: a.updated }),
  author: ref(ORG_ID),
  publisher: ref(ORG_ID),
  isPartOf: ref(SITE_ID),
});

/** A page that lists other pages. */
export const collectionNode = (c: { path: string; name: string; description: string; items: Crumb[] }) => ({
  "@type": "CollectionPage",
  "@id": `${abs(c.path)}#list`,
  name: c.name,
  description: c.description,
  url: abs(c.path),
  inLanguage: "en",
  isPartOf: ref(SITE_ID),
  publisher: ref(ORG_ID),
  mainEntity: {
    "@type": "ItemList",
    numberOfItems: c.items.length,
    itemListElement: c.items.map((item, i) => ({ "@type": "ListItem", position: i + 1, name: item.name, url: abs(item.href) })),
  },
});

export const graph = (...nodes: object[]) => ({ "@context": "https://schema.org", "@graph": nodes });

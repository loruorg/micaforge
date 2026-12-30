/** UTM parameters, and the channel that Micaforge files a visit with them in. */
export const UTM_FIELDS = ["utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content"] as const;
export type UtmField = (typeof UTM_FIELDS)[number];

/** As in the guide to UTM campaigns: a known medium decides the channel before the referrer. */
const CHANNELS: [string, string[]][] = [
  ["Email", ["email", "e-mail", "newsletter", "mail"]],
  ["Social", ["social", "social-media", "social_media", "sm"]],
  ["Paid", ["cpc", "ppc", "paid", "cpm", "display", "retargeting", "paid-social"]],
  ["Search", ["organic", "search", "organic-search"]],
  ["AI answers", ["ai", "llm", "genai", "answer_engine", "answer-engine"]],
  ["Referral", ["referral", "affiliate", "link"]],
];

export const channelOf = (medium: string): string | null =>
  CHANNELS.find(([, media]) => media.includes(medium.trim().toLowerCase()))?.[0] ?? null;

/** The tagged address, or `null` when the address is not a web address. */
export function tag(address: string, values: Partial<Record<UtmField, string>>): string | null {
  let url: URL;
  try {
    url = new URL(/^[a-z][a-z0-9+.-]*:/i.test(address.trim()) ? address.trim() : `https://${address.trim()}`);
  } catch {
    return null;
  }
  if (!/^https?:$/.test(url.protocol) || !url.hostname.includes(".")) return null;
  for (const field of UTM_FIELDS) {
    const value = values[field]?.trim();
    if (value) url.searchParams.set(field, value);
    else url.searchParams.delete(field);
  }
  return url.href;
}

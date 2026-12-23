/** Countries and languages by name. The interface is in English, so they are too. */
import { LOCALE } from "./time";

const names = new Map<string, Intl.DisplayNames | null>();

function display(type: "region" | "language"): Intl.DisplayNames | null {
  let d = names.get(type);
  if (d === undefined) {
    try {
      d = new Intl.DisplayNames(LOCALE, { type });
    } catch {
      d = null;
    }
    names.set(type, d);
  }
  return d;
}

function name(type: "region" | "language", code: string): string {
  try {
    return display(type)?.of(code) ?? code;
  } catch {
    return code;
  }
}

/** An ISO 3166 code as the country's name. */
export function countryName(code: string | null | undefined): string {
  const c = (code ?? "").trim().toUpperCase();
  return c ? name("region", c) : "Unknown";
}

/** A browser language tag as the language's name: `pt-BR` is "Brazilian Portuguese". */
export function languageName(tag: string | null | undefined): string {
  const t = (tag ?? "").trim();
  return t ? name("language", t) : "Unknown";
}

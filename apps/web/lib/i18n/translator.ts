import { defaultLocale, locales } from "./config";
import { getDefaultDictionary, getDictionary } from "./dictionaries";
import type { Locale, StandardLocale } from "./types";

/** Translate function shape used by every component (`t(key, { name: value })`). */
export type TranslateFn = (key: string, replacements?: Record<string, string>) => string;

export function normalizeLocale(value: unknown): Locale {
  if (value === "debug") {
    return "debug";
  }
  return (locales as readonly unknown[]).includes(value)
    ? (value as StandardLocale)
    : defaultLocale;
}

/**
 * Supported locale for an Accept-Language style list, or null when nothing matches.
 *
 * 1. Parse language tags with their quality factors (q-values), preserving order for ties.
 * 2. The first-priority entry wins when its primary tag is ko / en / zh.
 * 3. Otherwise the highest-priority supported primary anywhere in the list (en / zh / ko).
 */
export function matchAcceptLanguage(acceptLanguage: string | null | undefined): StandardLocale | null {
  if (!acceptLanguage || typeof acceptLanguage !== "string") {
    return null;
  }

  const entries: { primary: string; q: number; index: number }[] = [];

  const parts = acceptLanguage.split(",");
  for (let i = 0; i < parts.length; i++) {
    const part = parts[i].trim();
    if (!part) continue;

    const [rawTag, ...params] = part.split(";");
    const tag = rawTag.trim().toLowerCase();
    if (!tag || tag === "*") continue;

    let q = 1.0;
    for (const param of params) {
      const trimmed = param.trim();
      if (trimmed.startsWith("q=")) {
        const parsedQ = parseFloat(trimmed.slice(2));
        if (!isNaN(parsedQ)) {
          q = Math.max(0, Math.min(1, parsedQ));
        }
      }
    }

    if (q > 0) {
      entries.push({ primary: tag.split("-")[0], q, index: i });
    }
  }

  if (entries.length === 0) {
    return null;
  }

  // Sort descending by q value; preserve original position for ties
  entries.sort((a, b) => (b.q !== a.q ? b.q - a.q : a.index - b.index));

  const map = (primary: string): StandardLocale | null =>
    primary === "ko" ? "ko_KR" : primary === "en" ? "en_US" : primary === "zh" ? "zh_CN" : null;

  const first = map(entries[0].primary);
  if (first) return first;
  for (const entry of entries) {
    const found = map(entry.primary);
    if (found) return found;
  }
  return null;
}

/** v0.2.2 resolver: Accept-Language match, else the default locale. */
export function resolveLocaleFromAcceptLanguage(acceptLanguage: string | null | undefined): Locale {
  return matchAcceptLanguage(acceptLanguage) ?? defaultLocale;
}

export function translate(
  locale: Locale,
  key: string,
  replacements: Record<string, string> = {}
): string {
  // In debug mode (ADMIN staff only) every translation is replaced with its raw localization key
  if (locale === "debug") {
    return key;
  }

  // A locale whose dictionary has not arrived yet (lib/i18n/dictionaries.ts) reads the build default's text; the
  // provider keeps the page hidden until it arrives (data-locale-pending).
  const dictionary = getDictionary(locale) as Record<string, string> | undefined;
  const fallback = getDefaultDictionary() as Record<string, string>;
  const template = dictionary?.[key] ?? fallback[key] ?? key;

  return Object.entries(replacements).reduce(
    (text, [name, value]) => text.replaceAll(`{${name}}`, value),
    template
  );
}

export function createTranslator(locale: Locale): TranslateFn {
  return (key: string, replacements?: Record<string, string>) => translate(locale, key, replacements);
}

export function formatTag(tag: string, t: TranslateFn): string {
  const clean = tag.replace(/^#+/, "").trim();
  if (!clean) return tag;
  const slug = clean.toLowerCase().replace(/[\s-]+/g, "_");
  const key = `tag.${slug}`;
  const translated = t(key);
  return translated !== key ? translated : clean;
}

export function formatToneFlag(flag: string, t: TranslateFn): string {
  const clean = flag.trim();
  if (!clean) return flag;
  const slug = clean.toLowerCase().replace(/[\s-]+/g, "_");
  const key = `flag.${slug}`;
  const translated = t(key);
  return translated !== key ? translated : clean;
}

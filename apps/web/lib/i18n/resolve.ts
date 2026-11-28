// Client-side locale & theme resolution (no server cookies at build time).
// The inline boot script (./boot-script.ts) implements the same rules before first paint; tests keep them in sync.
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { normalizeThemePreference, type ThemePreference } from "@/lib/theme";
import { DEBUG_LOCALE, isStandardLocale } from "./config";
import { matchAcceptLanguage } from "./translator";
import type { Locale, StandardLocale } from "./types";

/** Non-HttpOnly preference cookies (contract §4); hz-server reads them too. */
export const LOCALE_COOKIE = "46hz_locale";
export const THEME_COOKIE = "46hz_theme";

export type LocaleSource = "cookie" | "navigator" | "default";

export interface ClientLocaleInput {
  /** Raw `46hz_locale` cookie value. */
  cookieLocale?: string | null;
  /** Server-confirmed staff role (`debug` is honored only for ADMIN). */
  staffRole?: string | null;
  /** `navigator.languages` (or `[navigator.language]`). */
  languages?: readonly string[] | null;
  /** Live `config.i18n.defaultLocale` once `/config/public` answered. */
  configDefault?: string | null;
  /** Build default (settings.toml). */
  buildDefault?: StandardLocale;
}

/**
 * cookie (standard locale) → cookie `debug` for ADMIN → first supported navigator language (Accept-Language rules)
 * → live config default → build default.
 */
export function resolveClientLocaleDetailed(input: ClientLocaleInput): { locale: Locale; source: LocaleSource } {
  const cookie = input.cookieLocale ?? null;
  if (isStandardLocale(cookie)) return { locale: cookie, source: "cookie" };
  if (cookie === DEBUG_LOCALE && input.staffRole === "ADMIN") return { locale: DEBUG_LOCALE, source: "cookie" };
  const fromNavigator = matchAcceptLanguage((input.languages ?? []).join(","));
  if (fromNavigator) return { locale: fromNavigator, source: "navigator" };
  const fallback = isStandardLocale(input.configDefault)
    ? input.configDefault
    : (input.buildDefault ?? BUILD_DEFAULTS.i18n.defaultLocale);
  return { locale: fallback, source: "default" };
}

export function resolveClientLocale(input: ClientLocaleInput): Locale {
  return resolveClientLocaleDetailed(input).locale;
}

/** Theme cookie when valid, else the given default (build default before config arrives). */
export function resolveClientTheme(
  cookieTheme: string | null | undefined,
  fallback: ThemePreference = BUILD_DEFAULTS.theme.defaultTheme
): ThemePreference {
  return normalizeThemePreference(cookieTheme, fallback);
}

/** Reads one cookie from a `document.cookie` string. */
export function readCookieFrom(cookieString: string, name: string): string | null {
  for (const part of cookieString.split(";")) {
    const index = part.indexOf("=");
    if (index < 0) continue;
    if (part.slice(0, index).trim() !== name) continue;
    const raw = part.slice(index + 1).trim();
    try {
      return decodeURIComponent(raw);
    } catch {
      return raw;
    }
  }
  return null;
}

/** `navigator.languages` with the v0.2.2 Accept-Language fallback to `navigator.language`. */
export function browserLanguages(): string[] {
  if (typeof navigator === "undefined") return [];
  if (Array.isArray(navigator.languages) && navigator.languages.length > 0) return [...navigator.languages];
  return navigator.language ? [navigator.language] : [];
}

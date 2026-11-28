// Locale & theme persistence without server cookies: non-HttpOnly cookies written by the browser, plus a
// fire-and-forget `PATCH /api/v1/session/preferences` (anonymous-capable; hz-server re-emits both cookies without
// HttpOnly, which also repairs v0.2.2's HttpOnly copies, and updates the user row when a session exists). It also
// writes the staff alert switch (`lib/crisis-alerts.ts`), a browser-only cookie limited to `/admin`.
import { updatePreferences } from "@/lib/api/endpoints";
import { DEBUG_LOCALE } from "@/lib/i18n/config";
import { LOCALE_COOKIE, THEME_COOKIE, readCookieFrom } from "@/lib/i18n/resolve";
import type { Locale } from "@/lib/i18n/types";
import { isThemePreference, themePreferences, type ThemePreference } from "@/lib/theme";

export { LOCALE_COOKIE, THEME_COOKIE };

/** One year, like v0.2.2. */
export const PREFERENCE_COOKIE_MAX_AGE = 60 * 60 * 24 * 365;

export function readCookie(name: string): string | null {
  if (typeof document === "undefined") return null;
  return readCookieFrom(document.cookie, name);
}

/** `name=value; Path=/; Max-Age=…; SameSite=Lax[; Secure]` (Secure on https). */
export function preferenceCookie(name: string, value: string, secure: boolean): string {
  return `${name}=${encodeURIComponent(value)}; Path=/; Max-Age=${PREFERENCE_COOKIE_MAX_AGE}; SameSite=Lax${secure ? "; Secure" : ""}`;
}

export function writePreferenceCookie(name: string, value: string): void {
  if (typeof document === "undefined") return;
  const secure = typeof location !== "undefined" && location.protocol === "https:";
  document.cookie = preferenceCookie(name, value, secure);
}

/**
 * `name=value; Path=<path>; Max-Age=…; SameSite=Strict[; Secure]`: a per-browser switch for the pages under `path`
 * only (the staff alert switch lives under `/admin`), so it never travels with an `/api/v1` call.
 */
export function scopedPreferenceCookie(name: string, value: string, path: string, secure: boolean): string {
  return `${name}=${encodeURIComponent(value)}; Path=${path}; Max-Age=${PREFERENCE_COOKIE_MAX_AGE}; SameSite=Strict${secure ? "; Secure" : ""}`;
}

export function writeScopedPreferenceCookie(name: string, value: string, path: string): void {
  if (typeof document === "undefined") return;
  const secure = typeof location !== "undefined" && location.protocol === "https:";
  document.cookie = scopedPreferenceCookie(name, value, path, secure);
}

/** Writes the locale and/or theme cookies (the boot script reads them on the next load). */
export function setPreferenceCookies(preferences: { locale?: Locale; theme?: ThemePreference }): void {
  if (preferences.locale) writePreferenceCookie(LOCALE_COOKIE, preferences.locale);
  if (preferences.theme && isThemePreference(preferences.theme)) writePreferenceCookie(THEME_COOKIE, preferences.theme);
}

const themeListeners = new Set<() => void>();

/** Subscribe to theme changes made through applyTheme (useSyncExternalStore). */
export function subscribeTheme(listener: () => void): () => void {
  themeListeners.add(listener);
  return () => {
    themeListeners.delete(listener);
  };
}

/** Replaces the `theme-*` class on `<html>` (unknown values are ignored). */
export function applyTheme(theme: string): void {
  if (!isThemePreference(theme) || typeof document === "undefined") return;
  const root = document.documentElement;
  if (root.classList.contains(`theme-${theme}`) && themePreferences.every((p) => p === theme || !root.classList.contains(`theme-${p}`))) {
    return;
  }
  root.classList.remove(...themePreferences.map((preference) => `theme-${preference}`));
  root.classList.add(`theme-${theme}`);
  for (const listener of [...themeListeners]) listener();
}

/** The theme currently applied to `<html>` (falls back to the cookie, then null). */
export function currentTheme(): ThemePreference | null {
  if (typeof document === "undefined") return null;
  for (const preference of themePreferences) {
    if (document.documentElement.classList.contains(`theme-${preference}`)) return preference;
  }
  const cookie = readCookie(THEME_COOKIE);
  return isThemePreference(cookie) ? cookie : null;
}

/**
 * Cookies first (instant, works offline), then a best-effort server sync. `debug` is cookie-only: it is never sent
 * as a user language.
 */
export function persistPreferences(preferences: { locale?: Locale; theme?: ThemePreference }): Promise<void> {
  setPreferenceCookies(preferences);
  const body: { locale?: string; theme?: string } = {};
  if (preferences.locale && preferences.locale !== DEBUG_LOCALE) body.locale = preferences.locale;
  if (preferences.theme && isThemePreference(preferences.theme)) body.theme = preferences.theme;
  if (!body.locale && !body.theme) return Promise.resolve();
  return updatePreferences(body).then(
    () => undefined,
    () => undefined
  );
}

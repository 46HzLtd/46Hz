// The "under 14" answer at onboarding, remembered on this device only (compliance P10).
//
// Answering "under 14" makes no account and sends nothing to hz-server. The browser remembers the answer for
// UNDER14_HOLD_HOURS in a cookie that holds nothing but the time the age question opens again. The cookie's path is
// the onboarding page, so the browser never attaches it to an API request (`/api/v1/*`): the server does not learn the
// answer. It is not a secret and not a security control: clearing the browser's cookies forgets it.
import { readCookieFrom } from "@/lib/i18n/resolve";

export const UNDER14_COOKIE = "46hz_under14";
/** Only the onboarding page reads the cookie; with this path it is not sent with API calls. */
export const UNDER14_COOKIE_PATH = "/onboarding";
/** How long the answer is remembered (the native clients keep the same time in `Under14Gate`). */
export const UNDER14_HOLD_HOURS = 24;

const HOLD_MS = UNDER14_HOLD_HOURS * 60 * 60 * 1000;

/** `46hz_under14=<until ms>; Path=/onboarding; Max-Age=…; SameSite=Lax[; Secure]`. */
export function under14Cookie(until: number, now: number, secure: boolean): string {
  const maxAge = Math.max(0, Math.ceil((until - now) / 1000));
  return `${UNDER14_COOKIE}=${until}; Path=${UNDER14_COOKIE_PATH}; Max-Age=${maxAge}; SameSite=Lax${secure ? "; Secure" : ""}`;
}

/**
 * When the age question opens again (epoch milliseconds), or null when nothing is remembered: no value, a value that
 * is no time, or a time that has passed. A time further away than the hold (the clock was set back, or the value was
 * edited) is cut down to one hold from `now`, so a device is never held longer than that.
 */
export function parseUnder14Hold(raw: string | null | undefined, now: number): number | null {
  if (!raw || !/^\d{1,16}$/.test(raw)) return null;
  const until = Number(raw);
  if (!Number.isSafeInteger(until) || until <= now) return null;
  return Math.min(until, now + HOLD_MS);
}

/** The hold remembered by this browser, if any (null during prerendering). */
export function readUnder14Hold(now: number = Date.now()): number | null {
  if (typeof document === "undefined") return null;
  return parseUnder14Hold(readCookieFrom(document.cookie, UNDER14_COOKIE), now);
}

/**
 * Remembers the answer from `now` and returns when the question opens again. A browser that refuses cookies still
 * gets the returned time, so the page that asked holds for as long as it stays open.
 */
export function startUnder14Hold(now: number = Date.now()): number {
  const until = now + HOLD_MS;
  if (typeof document !== "undefined") {
    const secure = typeof location !== "undefined" && location.protocol === "https:";
    document.cookie = under14Cookie(until, now, secure);
  }
  return until;
}

import type { Locale } from "@/lib/i18n/types";

/**
 * Parses an API timestamp. RFC 3339 strings carry their zone; legacy strings without a zone suffix
 * (`"2026-10-17 03:05:00"`) are treated as UTC.
 */
export function databaseDate(value: Date | string | number): Date {
  if (value instanceof Date) return value;
  if (typeof value === "number") return new Date(value);
  const text = value.replace(" ", "T");
  return new Date(/(?:Z|[+-]\d{2}(?::?\d{2})?)$/i.test(text) ? text : `${text}Z`);
}

/** BCP 47 tag for a UI locale (`debug` renders Korean dates, like the default locale). */
export function intlLocale(locale: Locale | string): string {
  switch (locale) {
    case "en_US":
      return "en-US";
    case "zh_CN":
      return "zh-CN";
    case "ko_KR":
    case "debug":
      return "ko-KR";
    default:
      return locale.includes("_") ? locale.replace("_", "-") : locale;
  }
}

/** ISO string for `<time dateTime>`. */
export function isoDate(value: Date | string | number): string {
  return databaseDate(value).toISOString();
}

/** Minutes east of UTC for the admin `tzOffset` query (`-getTimezoneOffset()`). */
export function timezoneOffsetMinutes(at: Date = new Date()): number {
  return -at.getTimezoneOffset();
}

/** The browser's IANA zone (admin `tz` query), or null when unavailable. */
export function browserTimeZone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone ?? null;
  } catch {
    return null;
  }
}

/** `mm:ss` for a non-negative number of seconds (lease countdown). */
export function formatCountdown(totalSeconds: number): string {
  const safe = Math.max(0, Math.floor(totalSeconds));
  const minutes = Math.floor(safe / 60);
  const seconds = safe % 60;
  return `${String(minutes).padStart(2, "0")}:${String(seconds).padStart(2, "0")}`;
}

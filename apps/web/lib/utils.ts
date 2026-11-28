import { databaseDate, intlLocale } from "@/lib/dates";
import type { Locale } from "@/lib/i18n/types";

export type ClassValue =
  | ClassValue[]
  | Record<string, boolean | number | string | null | undefined>
  | string
  | number
  | boolean
  | null
  | undefined;

/**
 * Minimalist, zero-dependency class name joining utility.
 * Recursively flattens strings, booleans, objects, and arrays.
 */
export function cn(...inputs: ClassValue[]): string {
  const classes: string[] = [];

  for (const input of inputs) {
    if (!input) continue;

    if (typeof input === "string" || typeof input === "number") {
      classes.push(String(input));
    } else if (Array.isArray(input)) {
      const inner = cn(...input);
      if (inner) classes.push(inner);
    } else if (typeof input === "object") {
      for (const [key, value] of Object.entries(input)) {
        if (value) classes.push(key);
      }
    }
  }

  return classes.join(" ");
}

const dateFormatters = new Map<string, Intl.DateTimeFormat>();

function getDateFormatter(tag: string): Intl.DateTimeFormat {
  let formatter = dateFormatters.get(tag);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(tag, {
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit"
    });
    dateFormatters.set(tag, formatter);
  }
  return formatter;
}

/**
 * Short date + time in the UI locale (`ko_KR` | `en_US` | `zh_CN`; `debug` → Korean). v0.2.2 always printed
 * Korean dates; pass the current `useI18n().locale`.
 */
export function formatDate(value: Date | string | number, locale: Locale | string = "ko_KR"): string {
  return getDateFormatter(intlLocale(locale)).format(databaseDate(value));
}

const datedFormatters = new Map<string, Intl.DateTimeFormat>();

/**
 * Date + time with the year, in the UI locale: for times that may lie in another year than today (the keep-until
 * dates on "My records").
 */
export function formatDateWithYear(value: Date | string | number, locale: Locale | string = "ko_KR"): string {
  const tag = intlLocale(locale);
  let formatter = datedFormatters.get(tag);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(tag, {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "numeric",
      minute: "2-digit"
    });
    datedFormatters.set(tag, formatter);
  }
  return formatter.format(databaseDate(value));
}

export function excerpt(text: string, length = 160): string {
  if (text.length <= length) {
    return text;
  }

  return `${text.slice(0, length).trim()}...`;
}

export function nonNullTags(tags: readonly (string | null)[] | null | undefined): string[] {
  return (tags ?? []).filter((tag): tag is string => typeof tag === "string");
}

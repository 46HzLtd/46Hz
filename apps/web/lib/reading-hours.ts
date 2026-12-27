import type { ConfigReadingHours } from "@/lib/api/types.gen";
import { browserTimeZone, intlLocale } from "@/lib/dates";
import type { TranslateFn } from "@/lib/i18n/translator";
import type { Locale } from "@/lib/i18n/types";

/** `readingDays` names, Monday first (hz-core `WEEKDAYS`): `WEEKDAYS[0]` is ISO weekday 1. */
export const WEEKDAYS = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"] as const;

/** Weekday (ISO, 1 is Monday) and `HH:MM` of a moment in a time zone; null when the browser does not know the zone. */
function clockIn(timeZone: string, now: Date): { day: number; time: string } | null {
  try {
    const parts = new Intl.DateTimeFormat("en-GB", { timeZone, weekday: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(now);
    const part = (type: string) => parts.find((each) => each.type === type)?.value ?? "";
    const day = WEEKDAYS.findIndex((name) => name === part("weekday").toUpperCase()) + 1;
    return day > 0 ? { day, time: `${part("hour")}:${part("minute")}` } : null;
  } catch {
    return null;
  }
}

/** Whether nobody reads at that moment. Public holidays are not known, so the opposite is never claimed. */
export function readingIsClosed(hours: ConfigReadingHours, now: Date = new Date()): boolean {
  const there = clockIn(hours.timeZone, now);
  return there !== null && !(hours.days.includes(there.day) && there.time >= hours.start && there.time < hours.end);
}

/** The name of a weekday (ISO, 1 is Monday). */
export function weekdayName(day: number, locale: Locale | string): string {
  // 5 January 2026 is a Monday.
  return new Intl.DateTimeFormat(intlLocale(locale), { weekday: "long", timeZone: "UTC" }).format(new Date(Date.UTC(2026, 0, 4 + day)));
}

function clockTime(time: string, locale: Locale | string): string {
  const [hour, minute] = time.split(":").map(Number);
  return new Intl.DateTimeFormat(intlLocale(locale), { hour: "numeric", minute: "2-digit", timeZone: "UTC" }).format(new Date(Date.UTC(2026, 0, 5, hour, minute)));
}

function zoneName(timeZone: string, locale: Locale | string, now: Date): string {
  const name = (style: "shortGeneric" | "short") =>
    new Intl.DateTimeFormat(intlLocale(locale), { timeZone, timeZoneName: style }).formatToParts(now).find((part) => part.type === "timeZoneName")?.value;
  try {
    return name("shortGeneric") ?? timeZone;
  } catch {
    return timeZone;
  }
}

/** When staff read, in one sentence. It names the time zone to whoever's own clock shows another time. */
export function readingHoursText(hours: ConfigReadingHours, locale: Locale | string, t: TranslateFn, now: Date = new Date()): string {
  const named = [...hours.days].sort((a, b) => a - b);
  const days =
    named.length === WEEKDAYS.length
      ? t("letter.readingDaysAll")
      : named.join() === "1,2,3,4,5"
        ? t("letter.readingDaysWeek")
        : t("letter.readingDaysSome", { days: named.map((day) => weekdayName(day, locale)).join(t("letter.readingDaysSeparator")) });
  const here = clockIn(browserTimeZone() ?? hours.timeZone, now);
  const there = clockIn(hours.timeZone, now);
  const elsewhere = here?.day !== there?.day || here?.time !== there?.time;
  return t(elsewhere ? "letter.readingHoursZone" : "letter.readingHours", {
    days,
    start: clockTime(hours.start, locale),
    end: clockTime(hours.end, locale),
    ...(elsewhere ? { zone: zoneName(hours.timeZone, locale, now) } : {})
  });
}

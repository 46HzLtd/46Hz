"use client";

import type { SettingsFields } from "@/components/admin-settings-fields";
import { useI18n } from "@/lib/i18n/context";
import { WEEKDAYS, readingHoursText, weekdayName } from "@/lib/reading-hours";
import { cn } from "@/lib/utils";

/** When staff read what comes in: the weekdays, the times, and the sentence a writer gets to see. */
export function AdminReadingHours({
  fields,
  timeZone,
  inputClassName
}: {
  fields: SettingsFields;
  /** The server's: the times are in it. */
  timeZone: string;
  inputClassName: string;
}) {
  const { t, locale } = useI18n();
  const { draft, disabled } = fields;
  const named = new Set(draft.readingDays.split(",").map((name) => name.trim().toUpperCase()));
  const days = WEEKDAYS.flatMap((name, index) => (named.has(name) ? [index + 1] : []));
  const toggle = (name: string, on: boolean) =>
    fields.patch({ readingDays: WEEKDAYS.filter((day) => (day === name ? on : named.has(day))).join() });
  const inOrder = draft.readingStart !== "" && draft.readingEnd > draft.readingStart;

  const time = (name: "readingStart" | "readingEnd", labelKey: string) => (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={name} className="block text-xs font-semibold leading-snug text-foreground">
        {t(labelKey)}
      </label>
      <input
        id={name}
        name={name}
        type="time"
        required
        // Later than the start, by a minute at least.
        min={name === "readingEnd" && draft.readingStart ? nextMinute(draft.readingStart) : undefined}
        disabled={disabled}
        value={draft[name]}
        onChange={(event) => fields.patch({ [name]: event.target.value })}
        aria-describedby={name === "readingEnd" && fields.isInvalid(name) ? "readingEnd-error" : undefined}
        {...fields.events(name)}
        className={cn(inputClassName, "tabular-nums", fields.isInvalid(name) && "user-invalid-fallback")}
      />
      {name === "readingEnd" ? (
        <p id="readingEnd-error" className="field-error-msg text-2xs text-danger">
          {t("admin.settingsReadingEndError")}
        </p>
      ) : null}
    </div>
  );

  return (
    <div className="space-y-4">
      <p className="text-xs leading-relaxed text-muted-foreground">{t("admin.settingsReadingDesc")}</p>
      <div role="group" aria-label={t("admin.settingsReadingDaysLabel")} className="flex flex-wrap gap-x-5">
        {WEEKDAYS.map((name, index) => (
          <label key={name} className="inline-flex min-h-[44px] cursor-pointer items-center gap-2 text-sm text-foreground">
            <input
              type="checkbox"
              name={index === 0 ? "readingDays" : undefined}
              disabled={disabled}
              checked={named.has(name)}
              onChange={(event) => toggle(name, event.target.checked)}
              className="h-5 w-5 shrink-0 accent-accent"
            />
            {weekdayName(index + 1, locale)}
          </label>
        ))}
      </div>
      <div className="grid max-w-md grid-cols-2 gap-x-6 gap-y-5">
        {time("readingStart", "admin.settingsReadingStartLabel")}
        {time("readingEnd", "admin.settingsReadingEndLabel")}
      </div>
      <p data-testid="reading-preview" className="text-sm leading-relaxed text-foreground">
        {days.length === 0
          ? t("admin.settingsReadingUnset")
          : inOrder
            ? t("admin.settingsReadingShown", {
                text: readingHoursText({ days, start: draft.readingStart, end: draft.readingEnd, timeZone }, locale, t)
              })
            : null}
      </p>
    </div>
  );
}

function nextMinute(time: string): string {
  const [hour, minute] = time.split(":").map(Number);
  const next = Math.min(hour * 60 + minute + 1, 24 * 60 - 1);
  return `${String(Math.floor(next / 60)).padStart(2, "0")}:${String(next % 60).padStart(2, "0")}`;
}

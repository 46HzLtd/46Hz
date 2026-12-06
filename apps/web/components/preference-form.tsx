"use client";

import { useEffect, useId, useState, useTransition } from "react";
import { Sun, Moon, Monitor, Check, Loader2 } from "lucide-react";
import { TactileSelect, type TactileIconName } from "@/components/ui";
import { useI18n } from "@/lib/i18n/context";
import type { Locale } from "@/lib/i18n/types";
import { applyTheme, persistPreferences } from "@/lib/preferences-client";
import type { ThemePreference } from "@/lib/theme";

type Option<T extends string> = {
  value: T;
  label: string;
};

const THEME_ICONS: Record<ThemePreference, TactileIconName> = { light: "sun", dark: "moon", system: "monitor" };

/**
 * Locale + theme picker. No server action: the choice applies instantly (`setLocale`, `applyTheme`), is written to
 * the preference cookies and synced with a fire-and-forget `PATCH /session/preferences`.
 */
export function PreferenceForm({
  locale,
  theme,
  localeLabel,
  themeLabel,
  localeOptions,
  themeOptions,
  title,
  variant = "compact"
}: {
  locale: Locale;
  theme: ThemePreference;
  localeLabel: string;
  themeLabel: string;
  localeOptions: Array<Option<Locale>>;
  themeOptions: Array<Option<ThemePreference>>;
  title?: string;
  variant?: "compact" | "full";
}) {
  const { setLocale } = useI18n();
  const [localeValue, setLocaleValue] = useState<Locale>(locale);
  const [themeValue, setThemeValue] = useState<ThemePreference>(theme);
  const [isPending, startTransition] = useTransition();
  const groupId = useId();

  const isCompact = variant === "compact";

  useEffect(() => {
    setLocaleValue(locale);
  }, [locale]);

  useEffect(() => {
    setThemeValue(theme);
  }, [theme]);

  function handlePreferenceChange(nextLocale: Locale, nextTheme: ThemePreference) {
    // Optimistic UI updates
    setLocaleValue(nextLocale);
    setThemeValue(nextTheme);
    applyTheme(nextTheme);
    if (nextLocale !== localeValue) setLocale(nextLocale);

    startTransition(async () => {
      await persistPreferences({ locale: nextLocale, theme: nextTheme });
    });
  }

  const getThemeIcon = (val: ThemePreference, className = "h-4 w-4") => {
    switch (val) {
      case "light":
        return <Sun className={className} aria-hidden="true" />;
      case "dark":
        return <Moon className={className} aria-hidden="true" />;
      case "system":
      default:
        return <Monitor className={className} aria-hidden="true" />;
    }
  };

  if (isCompact) {
    // Two select-only comboboxes (TactileSelect): arrow keys, Home/End, Enter/Space and Escape work on the trigger,
    // which keeps the focus the whole time, so choosing or closing never drops focus to the page.
    return (
      <div className="flex items-center gap-1.5 sm:gap-2 relative">
        <TactileSelect
          name="locale"
          variant="icon"
          icon="languages"
          ariaLabel={localeLabel}
          value={localeValue}
          options={localeOptions.map((option) => ({
            value: option.value,
            label: option.label,
            lang: option.value === "debug" ? undefined : option.value.replace("_", "-")
          }))}
          onChange={(next) => handlePreferenceChange(next as Locale, themeValue)}
        />
        <TactileSelect
          name="theme"
          variant="icon"
          ariaLabel={themeLabel}
          value={themeValue}
          options={themeOptions.map((option) => ({
            value: option.value,
            label: option.label,
            icon: THEME_ICONS[option.value] ?? "monitor"
          }))}
          onChange={(next) => handlePreferenceChange(localeValue, next as ThemePreference)}
        />

        {/* Loader Status Overlay (corner badge so it never overlaps the EXIT button to the left) */}
        {isPending && (
          <div className="pointer-events-none absolute -right-1 -top-1 flex h-4 w-4 items-center justify-center rounded-full bg-surface shadow-2xs ring-1 ring-border">
            <Loader2 className="h-3 w-3 animate-spin text-accent" aria-hidden="true" />
          </div>
        )}
      </div>
    );
  }
  // Full representation in settings page
  return (
    <div className="mt-6 rounded-2xl border border-border/85 bg-surface p-6 shadow-soft">
      {title && (
        <div className="flex items-center justify-between border-b border-border/60 pb-3 mb-5">
          <h2 className="text-base font-semibold tracking-tight text-foreground">{title}</h2>
          {isPending && <Loader2 className="h-4 w-4 animate-spin text-accent" aria-hidden="true" />}
        </div>
      )}

      {/* Language Section */}
      <div role="group" aria-labelledby={`${groupId}-locale`}>
        <span
          id={`${groupId}-locale`}
          className="text-xs font-semibold uppercase tracking-wider text-muted-foreground block mb-2.5"
        >
          {localeLabel}
        </span>
        <div className="flex flex-wrap gap-2.5">
          {localeOptions.map((option) => {
            const isActive = localeValue === option.value;
            return (
              <button
                key={option.value}
                type="button"
                aria-pressed={isActive}
                lang={option.value === "debug" ? undefined : option.value.replace("_", "-")}
                onClick={() => handlePreferenceChange(option.value, themeValue)}
                className={`relative flex min-h-[44px] min-w-fit grow basis-0 items-center justify-center gap-2 py-3 px-3 rounded-xl border text-sm font-medium transition-all ${
                  isActive
                    ? "border-accent bg-accent/10 text-foreground ring-1 ring-accent/30 font-semibold"
                    : "border-border/80 bg-surface hover:border-border hover:bg-muted/40 text-muted-foreground hover:text-foreground"
                }`}
              >
                <span>{option.label}</span>
                {isActive && <Check className="h-3.5 w-3.5 text-accent" aria-hidden="true" />}
              </button>
            );
          })}
        </div>
      </div>

      {/* Theme Section */}
      <div className="mt-6" role="group" aria-labelledby={`${groupId}-theme`}>
        <span
          id={`${groupId}-theme`}
          className="text-xs font-semibold uppercase tracking-wider text-muted-foreground block mb-2.5"
        >
          {themeLabel}
        </span>
        <div className="flex flex-wrap gap-2.5">
          {themeOptions.map((option) => {
            const isActive = themeValue === option.value;
            return (
              <button
                key={option.value}
                type="button"
                aria-pressed={isActive}
                onClick={() => handlePreferenceChange(localeValue, option.value)}
                className={`relative flex min-h-[44px] min-w-fit grow basis-0 flex-col items-center gap-1.5 py-3 px-3 rounded-xl border text-xs font-medium transition-all ${
                  isActive
                    ? "border-accent bg-accent/10 text-foreground ring-1 ring-accent/30 font-semibold"
                    : "border-border/80 bg-surface hover:border-border hover:bg-muted/40 text-muted-foreground hover:text-foreground"
                }`}
              >
                {getThemeIcon(option.value, "h-4 w-4 text-foreground/85")}
                <span>{option.label}</span>
              </button>
            );
          })}
        </div>
      </div>
    </div>
  );
}

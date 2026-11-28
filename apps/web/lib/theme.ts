import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import type { TranslationKey } from "@/lib/i18n/types";

/** Theme preferences, in display order (`system` first). */
export const themePreferences = ["system", "light", "dark"] as const;

export type ThemePreference = (typeof themePreferences)[number];

export const defaultThemePreference: ThemePreference = BUILD_DEFAULTS.theme.defaultTheme;

export const themeOptions: ReadonlyArray<{ value: ThemePreference; labelKey: TranslationKey }> = [
  { value: "system", labelKey: "theme.system" },
  { value: "light", labelKey: "theme.light" },
  { value: "dark", labelKey: "theme.dark" }
];

export function isThemePreference(value: unknown): value is ThemePreference {
  return (themePreferences as readonly unknown[]).includes(value);
}

export function normalizeThemePreference(value: unknown, fallback: ThemePreference = defaultThemePreference): ThemePreference {
  return isThemePreference(value) ? value : fallback;
}

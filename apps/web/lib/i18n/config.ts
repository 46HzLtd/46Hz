import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { LOCALE_ENDONYMS } from "./endonyms.gen";
import { type Locale, type LocaleOption, type StandardLocale, type TranslationKey, locales } from "./types";

export { locales, type Locale, type LocaleOption };

/** Build-time default locale (settings.toml `i18n.default_locale`); the live value comes from `/config/public`. */
export const defaultLocale: StandardLocale = BUILD_DEFAULTS.i18n.defaultLocale;

/** The admin-only pseudo locale that renders raw translation keys. */
export const DEBUG_LOCALE = "debug" as const;

/** Endonym label keys (same catalog keys hz-server uses for `localeOptions`). */
export const localeLabelKeys: Record<StandardLocale, TranslationKey> = {
  ko_KR: "common.langKo",
  en_US: "common.langEn",
  zh_CN: "common.langZh"
};

/**
 * Supported locales labelled in their own language (labels are not translated). The labels come from a small generated
 * map (endonyms.gen.ts, the `localeLabelKeys` of each locale's own file), not from the dictionaries, so the client does
 * not bundle every language to name them.
 */
export const localeOptions: LocaleOption[] = locales.map((value) => ({ value, label: LOCALE_ENDONYMS[value] }));

export const debugLocaleOption: LocaleOption = {
  value: DEBUG_LOCALE,
  label: DEBUG_LOCALE
};

export function getAvailableLocaleOptions(isSysAdmin = false): LocaleOption[] {
  if (isSysAdmin) {
    return [...localeOptions, debugLocaleOption];
  }
  return localeOptions;
}

export function isStandardLocale(value: unknown): value is StandardLocale {
  return (locales as readonly unknown[]).includes(value);
}

/** `<html lang>` value for a UI locale (`ko_KR` → `ko-KR`, `debug` → `debug`). */
export function htmlLang(locale: Locale): string {
  return locale === DEBUG_LOCALE ? DEBUG_LOCALE : locale.replace("_", "-");
}

// The dictionaries the client has, as an external store. Only the build's default locale (settings.toml
// i18n.default_locale, locales/default.gen.ts) is bundled statically: it is the prerendered language and the fallback of
// every translation. The others load with import() into their own chunk when a visitor uses them, so a Korean page does
// not carry the English and Chinese text (and the reverse). Server Components and tests may import @/locales directly.
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { defaultDictionary } from "@/locales/default.gen";
import type { Locale, StandardLocale, Translations } from "./types";

const DEFAULT_LOCALE: StandardLocale = BUILD_DEFAULTS.i18n.defaultLocale;

const loaders: Record<StandardLocale, () => Promise<Translations>> = {
  ko_KR: () => import("@/locales/ko_KR").then((module) => module.koKR),
  en_US: () => import("@/locales/en_US").then((module) => module.enUS),
  zh_CN: () => import("@/locales/zh_CN").then((module) => module.zhCN)
};

const loaded = new Map<StandardLocale, Translations>([[DEFAULT_LOCALE, defaultDictionary]]);
const inFlight = new Map<StandardLocale, Promise<Translations>>();
const listeners = new Set<() => void>();
let version = 0;

function isStandard(locale: Locale): locale is StandardLocale {
  return Object.hasOwn(loaders, locale);
}

/** The dictionary of a locale, or undefined while it is not loaded (`translate` then falls back to the default). */
export function getDictionary(locale: Locale): Translations | undefined {
  return isStandard(locale) ? loaded.get(locale) : undefined;
}

/** The build default's dictionary: always present. */
export function getDefaultDictionary(): Translations {
  return defaultDictionary;
}

/** True when `locale` can render now: its dictionary is loaded, or it is the key-showing debug locale. */
export function hasDictionary(locale: Locale): boolean {
  return !isStandard(locale) || loaded.has(locale);
}

/** Adds a dictionary (tests, or a caller that already has one) and notifies subscribers. */
export function registerDictionary(locale: StandardLocale, dictionary: Translations): void {
  if (loaded.get(locale) === dictionary) return;
  loaded.set(locale, dictionary);
  version += 1;
  for (const listener of [...listeners]) listener();
}

/** Loads a locale's dictionary once (concurrent callers share the request); resolves at once when it is loaded. */
export function loadDictionary(locale: Locale): Promise<void> {
  if (!isStandard(locale) || loaded.has(locale)) return Promise.resolve();
  let request = inFlight.get(locale);
  if (!request) {
    request = loaders[locale]();
    inFlight.set(locale, request);
    request.then(
      (dictionary) => {
        inFlight.delete(locale);
        registerDictionary(locale, dictionary);
      },
      () => inFlight.delete(locale)
    );
  }
  return request.then(() => undefined);
}

/** Increments whenever a dictionary arrives (a useSyncExternalStore snapshot). */
export function getDictionaryVersion(): number {
  return version;
}

export function subscribeDictionaries(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

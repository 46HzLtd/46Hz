"use client";

import React, { createContext, useContext, useEffect, useLayoutEffect, useMemo, useSyncExternalStore } from "react";
import { defaultLocale } from "./config";
import { LOCALE_PENDING_ATTR } from "./boot-script";
import { getDictionaryVersion, hasDictionary, loadDictionary, subscribeDictionaries } from "./dictionaries";
import { getClientLocale, getServerLocale, setClientLocale, subscribeLocale } from "./store";
import { createTranslator, type TranslateFn } from "./translator";
import type { Locale } from "./types";

export interface I18nContextValue {
  locale: Locale;
  t: TranslateFn;
  /** Switches the UI language without a reload (also updates `<html lang>`). Persist with lib/preferences-client. */
  setLocale: (locale: Locale) => void;
}

const I18nContext = createContext<I18nContextValue>({
  locale: defaultLocale,
  t: createTranslator(defaultLocale),
  setLocale: setClientLocale
});

/** Hydration snapshot of the dictionary store: the prerender had the default dictionary only. */
const SERVER_DICTIONARY_VERSION = 0;

/**
 * Provides `{ locale, t, setLocale }`. Without `locale` the value follows the client locale store (boot script →
 * providers → user choice); a `locale` prop pins it (tests, previews). The translator re-renders when a dictionary
 * arrives (lib/i18n/dictionaries.ts loads every language but the build default on demand).
 */
export function I18nProvider({ locale: pinned, children }: { locale?: Locale; children: React.ReactNode }) {
  const storeLocale = useSyncExternalStore(subscribeLocale, getClientLocale, getServerLocale);
  const dictionaryVersion = useSyncExternalStore(subscribeDictionaries, getDictionaryVersion, () => SERVER_DICTIONARY_VERSION);
  const locale = pinned ?? storeLocale;
  const ready = hasDictionary(locale);

  useEffect(() => {
    if (!ready) loadDictionary(locale).catch(() => undefined);
  }, [locale, ready]);

  const value = useMemo<I18nContextValue>(
    () => ({ locale, t: createTranslator(locale), setLocale: setClientLocale }),
    // A new dictionary changes what `t` returns for the same locale.
    [locale, dictionaryVersion]
  );

  // Reveal the page once it renders in the locale the boot script resolved, with that locale's dictionary (no flash of
  // the prerendered language). The boot script's 1.5 s timer reveals it anyway if the dictionary is slow.
  useLayoutEffect(() => {
    if (pinned) return;
    const html = document.documentElement;
    if (!html.hasAttribute(LOCALE_PENDING_ATTR)) return;
    const target = html.getAttribute("data-locale");
    if (!target || (target === locale && ready)) html.removeAttribute(LOCALE_PENDING_ATTR);
  }, [locale, pinned, ready]);

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}

export function useTranslation(): I18nContextValue {
  return useContext(I18nContext);
}

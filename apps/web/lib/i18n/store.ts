// The client's UI locale as an external store (read with useSyncExternalStore).
// Server render / hydration use the build default; the first client render switches to the locale the boot script
// resolved (`<html data-locale>`), so hydration never mismatches. A locale other than the build default renders once its
// dictionary has arrived (lib/i18n/dictionaries.ts): the boot locale's starts loading as soon as this module runs, and
// setClientLocale switches only after the new locale's has loaded, so text never flips to the default language first.
import { DEBUG_LOCALE, defaultLocale, htmlLang, isStandardLocale } from "./config";
import { LOCALE_SOURCE_ATTR } from "./boot-script";
import { hasDictionary, loadDictionary } from "./dictionaries";
import type { LocaleSource } from "./resolve";
import type { Locale } from "./types";

let clientLocale: Locale | null = null;
/** The locale the last setClientLocale asked for (a slower earlier request never overrides a later one). */
let requestedLocale: Locale | null = null;
const listeners = new Set<() => void>();

function isLocale(value: unknown): value is Locale {
  return value === DEBUG_LOCALE || isStandardLocale(value);
}

function initialLocale(): Locale {
  if (typeof document === "undefined") return defaultLocale;
  const value = document.documentElement.getAttribute("data-locale");
  return isLocale(value) && value !== DEBUG_LOCALE ? value : defaultLocale;
}

export function getClientLocale(): Locale {
  if (clientLocale === null) clientLocale = initialLocale();
  return clientLocale;
}

/** Hydration snapshot: what the static HTML was rendered with. */
export function getServerLocale(): Locale {
  return defaultLocale;
}

/** How the boot script chose the initial locale (`default` ⇒ the live config default may replace it). */
export function getLocaleSource(): LocaleSource | null {
  if (typeof document === "undefined") return null;
  const value = document.documentElement.getAttribute(LOCALE_SOURCE_ATTR);
  return value === "cookie" || value === "navigator" || value === "default" ? value : null;
}

export function setClientLocale(next: Locale): void {
  if (!isLocale(next)) return;
  requestedLocale = next;
  if (hasDictionary(next)) {
    applyClientLocale(next);
    return;
  }
  // Load first, then switch (a failed load still switches: the text falls back to the default language).
  const apply = () => {
    if (requestedLocale === next) applyClientLocale(next);
  };
  loadDictionary(next).then(apply, apply);
}

function applyClientLocale(next: Locale): void {
  if (typeof document !== "undefined") {
    const html = document.documentElement;
    html.lang = htmlLang(next);
    html.setAttribute("data-locale", next);
  }
  if (getClientLocale() === next) return;
  clientLocale = next;
  for (const listener of [...listeners]) listener();
}

export function subscribeLocale(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Test helper: forget the cached locale (re-read from the DOM on next access). */
export function resetLocaleStoreForTests(): void {
  clientLocale = null;
  requestedLocale = null;
}

// The boot script may have chosen another language than the prerendered one: fetch its dictionary right away, while
// the rest of the page hydrates (the page stays hidden until it renders in that language, at most 1.5 s).
if (typeof document !== "undefined") {
  loadDictionary(initialLocale()).catch(() => undefined);
}

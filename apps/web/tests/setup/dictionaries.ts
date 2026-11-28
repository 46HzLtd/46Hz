// Vitest setup: every dictionary is available synchronously, as if the client had loaded them all. The app bundles only
// the build default and loads the others on demand (lib/i18n/dictionaries.ts); tests render any locale at once.
// tests/i18n/dictionary-loading.test.ts covers the on-demand path with a fresh module registry.
import { registerDictionary } from "@/lib/i18n/dictionaries";
import { dictionaries } from "@/locales";
import type { StandardLocale } from "@/lib/i18n/types";

for (const [locale, dictionary] of Object.entries(dictionaries)) {
  registerDictionary(locale as StandardLocale, dictionary);
}

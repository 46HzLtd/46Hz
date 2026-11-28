"use client";

import "./globals.css";
import { useEffect, useSyncExternalStore } from "react";
import { AlertCircle, RotateCcw } from "lucide-react";
import { defaultLocale, htmlLang } from "@/lib/i18n/config";
import { getDictionaryVersion, loadDictionary, subscribeDictionaries } from "@/lib/i18n/dictionaries";
import { LOCALE_COOKIE, browserLanguages, readCookieFrom, resolveClientLocale } from "@/lib/i18n/resolve";
import { createTranslator } from "@/lib/i18n/translator";
import type { Locale } from "@/lib/i18n/types";

function errorLocale(): Locale {
  if (typeof document === "undefined") return defaultLocale;
  const fromDom = document.documentElement.getAttribute("data-locale");
  if (fromDom === "ko_KR" || fromDom === "en_US" || fromDom === "zh_CN") return fromDom;
  return resolveClientLocale({ cookieLocale: readCookieFrom(document.cookie, LOCALE_COOKIE), languages: browserLanguages() });
}

/** Root error boundary (replaces the root layout, so it renders its own <html>). */
export default function GlobalError({
  error,
  reset
}: {
  error: Error & { digest?: string };
  reset: () => void;
}) {
  const locale = errorLocale();
  // The app usually has this locale's dictionary already; if not, it loads here and the text follows.
  useSyncExternalStore(subscribeDictionaries, getDictionaryVersion, () => 0);
  const t = createTranslator(locale);

  useEffect(() => {
    console.error("[global error]", error);
  }, [error]);

  useEffect(() => {
    loadDictionary(locale).catch(() => undefined);
  }, [locale]);

  return (
    <html lang={htmlLang(locale)}>
      <body className="min-h-screen bg-stone-50 text-stone-900 flex items-center justify-center p-4 antialiased">
        <div role="alert" className="max-w-md w-full rounded-3xl border border-stone-200 bg-white p-8 shadow-sm text-center">
          <div className="mx-auto flex h-14 w-14 items-center justify-center rounded-2xl bg-rose-50 text-rose-600 mb-5">
            <AlertCircle className="h-7 w-7" aria-hidden="true" />
          </div>
          <h1 className="text-xl font-bold tracking-tight text-stone-900">{t("common.globalErrorTitle")}</h1>
          <p className="mt-2 text-sm text-stone-600 leading-relaxed">{t("common.globalErrorDesc")}</p>
          <div className="mt-6">
            <button
              type="button"
              onClick={() => reset()}
              className="inline-flex min-h-[44px] items-center justify-center gap-2 rounded-xl bg-teal-700 px-5 py-2.5 text-sm font-semibold text-white shadow-xs hover:bg-teal-800 transition-all active:scale-98"
            >
              <RotateCcw className="h-4 w-4" aria-hidden="true" />
              <span>{t("common.retry")}</span>
            </button>
          </div>
        </div>
      </body>
    </html>
  );
}

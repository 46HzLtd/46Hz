"use client";

import { useEffect, useState } from "react";
import { AlertCircle, ChevronDown, Languages, Loader2, RefreshCw } from "lucide-react";
import { ApiError, errorKey } from "@/lib/api/client";
import { translateAdminContent, translateContent } from "@/lib/api/endpoints";
import type { ContentTranslationView, TranslationTargetType } from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import {
  detectTextLocale,
  needsTranslationClient,
  toBcp47,
  translationLanguageLabel
} from "@/lib/translation-locale";
import { cn } from "@/lib/utils";

export interface TranslatedContentBoxProps {
  /** The masked original text (always shown inside `<details>` when translated, or directly when untranslated). */
  originalText: string;
  /** Pre-loaded / auto-cached translation from the server (shown immediately with 0 extra API calls). */
  initialTranslation?: ContentTranslationView | null;
  /** When set alongside `targetId`, enables on-demand translation via `POST /translations` or `/admin/translations`. */
  targetType?: TranslationTargetType;
  targetId?: string;
  /** Target locale for on-demand translation (e.g. `"ko_KR"`, `"en_US"`, `"zh_CN"`). */
  targetLocale?: string;
  /** `"user"` calls `POST /translations`; `"admin"` calls `POST /admin/translations`. */
  scope?: "user" | "admin";
  /** Whether AI translation is enabled in live server config (`publicConfig?.ai?.translation`). */
  translationEnabled?: boolean;
  /** Show "자동 번역" badge instead of "AI 번역" when hydrated from server auto-translation. */
  autoBadge?: boolean;
  /** Optional header title & hint above the translated content (used on `/write/review`). */
  headerTitle?: string;
  headerHint?: string;
  /**
   * When true, renders nothing for the original text before translation is requested (only the
   * on-demand translate button strip). Ideal when the parent already displays `originalText`
   * (e.g. `LetterInteractiveReader` or `LetterCard` inside `ReplyPoolView`).
   */
  hideOriginalWhenUntranslated?: boolean;
  /** Compact padding & typography (used on pool cards and secondary context blocks). */
  compact?: boolean;
  /** Visual framing around the content box. `"card"` adds a rounded surface border; `"plain"` blends into a parent card. */
  variant?: "card" | "plain";
  /** Optional CSS classes for the outer wrapper. */
  className?: string;
  /** Optional CSS classes for the primary body text container. */
  textClassName?: string;
  /** Optional `data-testid` on the root wrapper. */
  testId?: string;
  /** Optional translator override for unit tests. */
  t?: (key: string, values?: Record<string, string>) => string;
}

/**
 * Displays either a translated text with a native `<details>`/`<summary>` dropdown for the original
 * text, or the original text with an on-demand "Translate" button when the text is in another language.
 *
 * Accessibility & modern web semantics:
 * - Uses native `<details>` + `<summary>` (first child, no interactive controls nested inside `<summary>`)
 *   so keyboard disclosure, screen-reader state, and browser Find-in-Page auto-expansion work natively.
 * - Attaches BCP 47 `lang` attributes (`ko`, `en`, `zh-Hans`) to translated and original blocks.
 */
export function TranslatedContentBox({
  originalText,
  initialTranslation = null,
  targetType,
  targetId,
  targetLocale = "ko_KR",
  scope = "user",
  translationEnabled = false,
  autoBadge = false,
  headerTitle,
  headerHint,
  hideOriginalWhenUntranslated = false,
  compact = false,
  variant = "plain",
  className,
  textClassName,
  testId,
  t: customT
}: TranslatedContentBoxProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const handleAuthError = useAuthErrorHandler();

  const [fetched, setFetched] = useState<{
    translation: ContentTranslationView;
    cached: boolean;
  } | null>(null);
  const [loading, setLoading] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  // Reset local on-demand state whenever the target item or target locale changes.
  useEffect(() => {
    setFetched(null);
    setLoading(false);
    setErrorMessage(null);
  }, [targetType, targetId, targetLocale, originalText]);

  const activeTranslation = fetched?.translation ?? initialTranslation ?? null;
  const isFromAuto = !fetched && Boolean(initialTranslation) && autoBadge;
  const isFromCache = Boolean(fetched?.cached);
  const canRequestTranslation =
    Boolean(targetType && targetId) &&
    translationEnabled &&
    needsTranslationClient(originalText, targetLocale);

  async function handleTranslate() {
    if (!targetType || !targetId || loading) return;
    setLoading(true);
    setErrorMessage(null);
    try {
      const request = { targetType, targetId, targetLocale };
      const response =
        scope === "admin"
          ? await translateAdminContent(request)
          : await translateContent(request);
      setFetched({ translation: response.translation, cached: response.cached });
    } catch (failure) {
      if (handleAuthError(failure, scope === "admin" ? "staff" : "user")) return;
      if (failure instanceof ApiError && failure.code === "AI_UNAVAILABLE") {
        setErrorMessage(t("translation.unavailable"));
      } else {
        setErrorMessage(t(errorKey(failure)));
      }
    } finally {
      setLoading(false);
    }
  }

  // Translated view: translated text as primary + native `<details>` dropdown for original text.
  if (activeTranslation) {
    const sourceLocale = activeTranslation.sourceLocale ?? detectTextLocale(originalText);
    const fromLabel = translationLanguageLabel(sourceLocale, t);
    const toLabel = translationLanguageLabel(activeTranslation.targetLocale, t);
    const directionLabel =
      fromLabel && toLabel && sourceLocale !== activeTranslation.targetLocale
        ? t("translation.translatedFromTo", { from: fromLabel, to: toLabel })
        : null;
    const originalSummaryLabel = fromLabel
      ? t("translation.showOriginalWithLang", { language: fromLabel })
      : t("translation.showOriginal");

    const badgeLabel = isFromAuto
      ? t("translation.autoTranslatedBadge")
      : isFromCache
        ? t("translation.cachedBadge")
        : t("translation.translatedBadge");

    return (
      <div
        data-testid={testId ?? "translated-content-box"}
        className={cn(
          variant === "card" &&
            "rounded-2xl border border-accent/30 bg-accent/[0.04] shadow-2xs",
          variant === "card" && (compact ? "p-3.5 sm:p-4" : "p-4 sm:p-5"),
          className
        )}
      >
        {headerTitle ? (
          <div className="mb-3">
            <h2 className="flex items-center gap-1.5 text-sm font-bold text-foreground">
              <Languages className="h-4 w-4 text-accent shrink-0" aria-hidden="true" />
              <span>{headerTitle}</span>
            </h2>
            {headerHint ? (
              <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{headerHint}</p>
            ) : null}
          </div>
        ) : null}

        <div className="flex flex-wrap items-center gap-1.5 text-2xs">
          <span className="inline-flex items-center gap-1 rounded-full border border-accent/30 bg-accent/10 px-2.5 py-0.5 font-semibold text-accent">
            <Languages className="h-3 w-3" aria-hidden="true" />
            <span>{badgeLabel}</span>
          </span>
          {directionLabel ? (
            <span className="rounded-full border border-border/70 bg-muted/40 px-2 py-0.5 font-medium text-muted-foreground">
              {directionLabel}
            </span>
          ) : null}
        </div>

        <div
          data-testid="translated-text"
          lang={toBcp47(activeTranslation.targetLocale)}
          className={cn(
            "mt-2.5 font-letter whitespace-pre-wrap break-words leading-relaxed text-foreground",
            compact ? "text-sm" : "text-base",
            textClassName
          )}
        >
          {activeTranslation.translatedText}
        </div>

        <details
          data-testid="translation-original-details"
          className="group mt-3 rounded-xl border border-border/70 bg-muted/25 transition-colors open:bg-muted/35"
        >
          <summary className="flex min-h-[44px] cursor-pointer list-none items-center justify-between gap-2 px-3.5 py-2 text-xs font-semibold text-muted-foreground hover:text-foreground select-none [&::-webkit-details-marker]:hidden">
            <span>{originalSummaryLabel}</span>
            <ChevronDown
              className="h-4 w-4 shrink-0 text-muted-foreground transition-transform duration-200 group-open:rotate-180"
              aria-hidden="true"
            />
          </summary>
          <div
            data-testid="translation-original-text"
            lang={toBcp47(sourceLocale)}
            className={cn(
              "border-t border-border/60 px-3.5 py-3 font-letter whitespace-pre-wrap break-words leading-relaxed text-muted-foreground",
              compact ? "text-xs" : "text-sm"
            )}
          >
            {originalText}
          </div>
        </details>
      </div>
    );
  }

  // Untranslated view.
  if (hideOriginalWhenUntranslated && !canRequestTranslation && !errorMessage) {
    return null;
  }

  const detectedOriginal = detectTextLocale(originalText);
  const buttonLabel = loading
    ? t("translation.translating")
    : errorMessage
      ? t("translation.retryButton")
      : scope === "admin" && targetLocale === "ko_KR"
        ? t("translation.translateToKoreanButton")
        : t("translation.translateButton");

  return (
    <div
      data-testid={testId}
      className={cn(
        variant === "card" && !hideOriginalWhenUntranslated && "rounded-xl border border-border/80 bg-background/50 p-4",
        className
      )}
    >
      {!hideOriginalWhenUntranslated ? (
        <div
          lang={toBcp47(detectedOriginal)}
          className={cn(
            "font-letter whitespace-pre-wrap break-words leading-relaxed text-foreground/90 font-normal",
            compact ? "text-sm" : "text-base",
            textClassName
          )}
        >
          {originalText}
        </div>
      ) : null}

      {canRequestTranslation ? (
        <div className={cn("flex flex-wrap items-center gap-2.5", !hideOriginalWhenUntranslated && "mt-3")}>
          <button
            type="button"
            data-testid="translate-action-button"
            onClick={() => void handleTranslate()}
            disabled={loading}
            aria-busy={loading}
            className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border/80 bg-surface px-3.5 py-1.5 text-xs font-semibold text-foreground shadow-2xs transition-colors hover:border-accent/50 hover:text-accent disabled:opacity-60"
          >
            {loading ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin text-accent" aria-hidden="true" />
            ) : errorMessage ? (
              <RefreshCw className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
            ) : (
              <Languages className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
            )}
            <span>{buttonLabel}</span>
          </button>

          {errorMessage ? (
            <p
              role="alert"
              data-testid="translation-error"
              className="flex items-center gap-1.5 text-xs font-semibold text-danger"
            >
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{errorMessage}</span>
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

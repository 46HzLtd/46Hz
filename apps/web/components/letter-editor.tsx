"use client";

import { useRef, useState } from "react";
import { useRouter } from "next/navigation";
import { AlertCircle, Check, ClipboardCheck, Copy, Heart, PenLine, Shield, ShieldAlert, Sparkles } from "lucide-react";
import { SubmitButton } from "@/components/ui/submit-button";
import { WritingSparksHelper } from "@/components/writing-sparks-helper";
import { ApiError, errorKey } from "@/lib/api/client";
import { cancelLetterDraft, previewLetter } from "@/lib/api/endpoints";
import { useConfig } from "@/lib/config/provider";
import { useConsentGiven, withoutConsentError } from "@/lib/guards";
import { createTranslator, type Locale } from "@/lib/i18n";
import { formatLetterLengthError, validateLetterLength } from "@/lib/letter-validation";
import { checkedUnsentLetter, keepUnsentLetter, unsentLetter } from "@/lib/unsent-letter";
import { cn } from "@/lib/utils";

const PROMPT_KEYS = [
  "write.prompt1",
  "write.prompt2",
  "write.prompt3",
  "write.prompt4"
] as const;

const RAW_TEXT_ERROR_ID = "rawText-error";

interface SpamNoticeState {
  reasonCode: string | null;
  copied: boolean;
  manualCopied: boolean;
}

function spamReasonKey(code: string | null): string {
  switch (code) {
    case "spam_repetitive":
      return "write.spamReasonRepetitive";
    case "spam_links":
      return "write.spamReasonLinks";
    case "spam_duplicate":
      return "write.spamReasonDuplicate";
    case "spam_ai":
      return "write.spamReasonAi";
    default:
      return "write.spamReasonGeneric";
  }
}

async function copyLetterToClipboard(value: string): Promise<boolean> {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(value);
      return true;
    }
  } catch {
    // Clipboard permission denied or unavailable; fallback copy button stays visible.
  }
  return false;
}

export function LetterEditor({
  locale,
  labels
}: {
  locale: Locale;
  labels: {
    title: string;
    subtitle: string;
    label: string;
    placeholder: string;
    review: string;
  };
}) {
  const router = useRouter();
  const { config, publicConfig, status: configStatus } = useConfig();
  // What was being written before the check page or another page of this tab was opened.
  const [text, setText] = useState(() => unsentLetter()?.text ?? "");
  const [insertedStarter, setInsertedStarter] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);
  useConsentGiven(() => setError(withoutConsentError));
  const [spamNotice, setSpamNotice] = useState<SpamNoticeState | null>(null);
  const [submitting, setSubmitting] = useState(false);
  // Validation feedback appears only after blur (when edited) or a failed submit—never prematurely on initial load.
  const [showValidation, setShowValidation] = useState(false);
  const [announceValidation, setAnnounceValidation] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const t = createTranslator(locale);

  // Said unless the server says that AI is off: a server that could not be asked may still have it on.
  const mayUseAi = publicConfig ? publicConfig.ai?.enabled !== false : configStatus === "error";
  const minLength = config.validation.letterMin;
  const maxLength = config.validation.letterMax;
  // Unicode-safe and whitespace-aware character counting
  const currentLength = [...text.trim()].length;
  const isSatisfied = currentLength >= minLength && text.trim().length <= maxLength;
  const lengthIssue = validateLetterLength(text, minLength, maxLength);
  const isInvalid = showValidation && lengthIssue !== null;
  const validationMessage = isInvalid ? formatLetterLengthError(lengthIssue, t) : null;
  const remainingChars =
    lengthIssue?.kind === "tooShort"
      ? lengthIssue.remaining
      : lengthIssue?.kind === "empty"
        ? lengthIssue.min
        : 0;

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (submitting) return;
    setError(null);
    setSpamNotice(null);

    const issue = validateLetterLength(text, minLength, maxLength);
    if (issue) {
      setShowValidation(true);
      setAnnounceValidation(true);
      textareaRef.current?.focus();
      textareaRef.current?.scrollIntoView?.({ behavior: "smooth", block: "center" });
      return;
    }

    setSubmitting(true);
    try {
      const draft = await previewLetter({
        rawText: text,
        language: locale === "debug" ? null : locale
      });
      // The draft of an earlier version, left with Back, is replaced: nobody would come back to it.
      const earlier = unsentLetter()?.draftId;
      if (earlier && earlier !== draft.id) void cancelLetterDraft(earlier).catch(() => undefined);
      checkedUnsentLetter(text, draft.id);
      router.push(`/write/review?id=${encodeURIComponent(draft.id)}`);
    } catch (failure) {
      if (failure instanceof ApiError && failure.code === "SPAM_DETECTED") {
        // NEVER clear the user's text on spam detection: preserve it in the editor AND
        // copy the original letter to the clipboard so false positives never lose prose.
        const reasonCode =
          failure.fields?.find((f) => f.field === "rawText")?.code ?? failure.fields?.[0]?.code ?? null;
        const copied = await copyLetterToClipboard(text);
        setSpamNotice({ reasonCode, copied, manualCopied: false });
      } else {
        setError(failure);
      }
    } finally {
      setSubmitting(false);
    }
  }

  async function handleManualCopyOriginal() {
    const ok = await copyLetterToClipboard(text);
    setSpamNotice((prev) => (prev ? { ...prev, copied: prev.copied || ok, manualCopied: ok } : prev));
  }

  function handleChange(nextValue: string) {
    setText(nextValue);
    keepUnsentLetter(nextValue);
    setError(null);
    // Clear validation styling immediately once the draft satisfies the length bounds.
    if (showValidation && validateLetterLength(nextValue, minLength, maxLength) === null) {
      setShowValidation(false);
      setAnnounceValidation(false);
    }
  }

  function handleBlur() {
    // Only validate on blur when the user has entered text; tabbing past an untouched empty field stays quiet.
    if (text.trim().length > 0 && validateLetterLength(text, minLength, maxLength) !== null) {
      setShowValidation(true);
      setAnnounceValidation(false);
    }
  }

  const prompts = PROMPT_KEYS.map((key) => t(key));

  // User has not typed anything custom if the textarea is empty
  // or only contains an unedited prompt or unedited spark starter
  const isUntouchedStarter =
    !text.trim() ||
    prompts.some((p) => text.trim() === `${p}...` || text.trim() === p) ||
    (insertedStarter !== null && text.trim() === insertedStarter.trim());

  function handleSelectPrompt(prompt: string) {
    const formatted = `${prompt}...\n\n`;
    if (isUntouchedStarter) {
      handleChange(formatted);
      setInsertedStarter(formatted);
    }
  }

  function handleSelectSpark(sparkText: string) {
    const formatted = `${sparkText} `;
    if (isUntouchedStarter) {
      handleChange(formatted);
      setInsertedStarter(formatted);
    } else {
      handleChange(`${text.trim()}\n\n${sparkText} `);
    }
  }

  return (
    <div className="space-y-6">
      {/* AI Writing Sparks Helper */}
      <WritingSparksHelper locale={locale} onSelectSpark={handleSelectSpark} />

      {/* Emotional Reflection Sparks */}
      <div className="rounded-2xl border border-border/80 bg-surface/80 p-4 shadow-2xs backdrop-blur-xs">
        <div className="flex items-center gap-1.5 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
          <Sparkles className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
          <span>{t("write.sparks")}</span>
        </div>
        <div className="mt-2.5 flex flex-wrap gap-2">
          {prompts.map((prompt) => {
            const isSelected =
              text.trim() === `${prompt}...` || text.trim() === prompt;
            return (
              <button
                key={prompt}
                type="button"
                onClick={() => handleSelectPrompt(prompt)}
                aria-pressed={isSelected}
                className={`inline-flex min-h-[44px] items-center gap-1.5 rounded-full border px-3 py-1.5 text-xs transition-all active:scale-95 ${
                  isSelected
                    ? "border-accent bg-accent/15 text-accent font-medium shadow-xs ring-1 ring-accent/30"
                    : "border-border/80 bg-background/80 text-foreground/85 hover:border-accent/40 hover:bg-accent/5 hover:text-foreground"
                }`}
              >
                <Heart
                  className={`h-3 w-3 transition-colors ${
                    isSelected ? "text-accent fill-accent/25" : "text-accent/70"
                  }`}
                />
                <span>{prompt}</span>
              </button>
            );
          })}
        </div>
      </div>

      {/* Main Stationery Paper Form */}
      <form
        noValidate
        onSubmit={(event) => void handleSubmit(event)}
        className="stationery-paper p-6 sm:p-8 transition-all"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-3">
          <label
            className="flex items-center gap-2 text-sm font-semibold tracking-tight text-foreground"
            htmlFor="rawText"
          >
            <PenLine className="h-4 w-4 text-accent" aria-hidden="true" />
            <span>{labels.label}</span>
            <span
              className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger"
              aria-hidden="true"
            >
              {t("common.requiredTag")}
            </span>
          </label>

          {/* Passive: read with the textarea (aria-describedby), never announced on each keystroke. */}
          <div className="flex flex-wrap items-center gap-2 text-xs font-mono">
            <span
              id="rawText-counter"
              className={cn(
                "transition-colors font-medium",
                isInvalid ? "font-semibold text-danger" : isSatisfied ? "text-accent" : "text-muted-foreground"
              )}
            >
              {t("write.counter", { current: String(currentLength), min: String(minLength) })}
            </span>
            {isInvalid && remainingChars > 0 ? (
              <span
                data-testid="rawText-remaining-badge"
                className="rounded-full bg-danger/12 px-2 py-0.5 font-sans text-2xs font-semibold text-danger"
              >
                {t("write.remainingBadge", { remaining: String(remainingChars) })}
              </span>
            ) : null}
            {isSatisfied && (
              <span aria-hidden="true" className="pulse-brief inline-block h-2 w-2 rounded-full bg-accent" />
            )}
          </div>
        </div>

        <textarea
          ref={textareaRef}
          id="rawText"
          name="rawText"
          rows={13}
          required
          aria-invalid={isInvalid ? "true" : "false"}
          aria-describedby={isInvalid ? `rawText-counter ${RAW_TEXT_ERROR_ID}` : "rawText-counter"}
          minLength={minLength}
          maxLength={maxLength}
          value={text}
          onChange={(e) => handleChange(e.target.value)}
          onBlur={handleBlur}
          className={cn(
            "mt-4 font-letter w-full resize-y rounded-xl border p-4 sm:p-5 text-base leading-relaxed text-foreground transition-all break-words",
            isInvalid
              ? "border-2 border-danger bg-danger/5 focus:border-danger"
              : "border-input bg-background/50 focus:border-accent focus:bg-background"
          )}
          placeholder={labels.placeholder}
        />

        {validationMessage ? (
          <div
            id={RAW_TEXT_ERROR_ID}
            role={announceValidation ? "alert" : "status"}
            aria-live={announceValidation ? "assertive" : "polite"}
            className="mt-3 flex items-start gap-2 rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-2.5 text-sm font-semibold text-danger"
          >
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
            <span>{validationMessage}</span>
          </div>
        ) : null}

        {/* Security & Anonymization Assurance */}
        <div className="mt-4 flex items-start gap-2.5 rounded-xl bg-muted/40 p-3.5 text-xs leading-relaxed text-muted-foreground">
          <Shield className="h-4 w-4 text-accent shrink-0 mt-0.5" aria-hidden="true" />
          <div className="space-y-1">
            <p>{t("write.privacyAssurance")}</p>
            {mayUseAi ? <p>{t("write.privacyAssuranceAi")}</p> : null}
          </div>
        </div>

        {spamNotice ? (
          <div
            role="alert"
            data-testid="spam-blocked-notice"
            className="mt-4 rounded-2xl border border-amber-500/45 bg-amber-500/10 p-4 sm:p-5 text-sm leading-relaxed text-foreground shadow-2xs"
          >
            <div className="flex items-start gap-2.5">
              <ShieldAlert className="mt-0.5 h-5 w-5 shrink-0 text-amber-700 dark:text-amber-300" aria-hidden="true" />
              <div className="min-w-0 flex-1 space-y-2">
                <p className="font-bold text-foreground">{t("write.spamNoticeTitle")}</p>
                <p data-testid="spam-blocked-reason" className="text-xs sm:text-sm font-medium text-foreground/90">
                  {t(spamReasonKey(spamNotice.reasonCode))}
                </p>
                <p className="text-xs text-muted-foreground">{t("write.spamReassurance")}</p>
                <div className="flex flex-wrap items-center justify-between gap-2.5 pt-1">
                  <span
                    data-testid="spam-clipboard-status"
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-semibold",
                      spamNotice.copied || spamNotice.manualCopied
                        ? "border border-emerald-500/35 bg-emerald-500/12 text-emerald-800 dark:text-emerald-300"
                        : "border border-amber-500/35 bg-background/70 text-muted-foreground"
                    )}
                  >
                    <ClipboardCheck className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                    <span>
                      {spamNotice.copied || spamNotice.manualCopied
                        ? t("write.spamClipboardCopied")
                        : t("write.spamClipboardFallback")}
                    </span>
                  </span>
                  <button
                    type="button"
                    data-testid="spam-copy-button"
                    onClick={() => void handleManualCopyOriginal()}
                    className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border bg-surface px-3.5 py-2 text-xs font-semibold text-foreground transition-colors hover:bg-muted/70 active:scale-[0.98]"
                  >
                    {spamNotice.manualCopied ? (
                      <Check className="h-3.5 w-3.5 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
                    ) : (
                      <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                    )}
                    <span>
                      {spamNotice.manualCopied ? t("write.spamCopiedButton") : t("write.spamCopyOriginal")}
                    </span>
                  </button>
                </div>
              </div>
            </div>
          </div>
        ) : null}

        {error ? (
          <p role="alert" className="mt-4 flex items-start gap-2 text-sm font-semibold text-danger">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
            <span>{t(errorKey(error))}</span>
          </p>
        ) : null}

        <div className="mt-6 flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-border/60">
          <span className="text-xs text-muted-foreground">
            {t("write.peacePacing")}
          </span>
          <SubmitButton pending={submitting}>{labels.review}</SubmitButton>
        </div>
      </form>
    </div>
  );
}

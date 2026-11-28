"use client";

import { useState } from "react";
import { useRouter } from "next/navigation";
import { PenLine, Sparkles, Shield, Heart } from "lucide-react";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { previewLetter } from "@/lib/api/endpoints";
import { useConfig } from "@/lib/config/provider";
import { createTranslator, type Locale } from "@/lib/i18n";

import { WritingSparksHelper } from "@/components/writing-sparks-helper";

const PROMPT_KEYS = [
  "write.prompt1",
  "write.prompt2",
  "write.prompt3",
  "write.prompt4"
] as const;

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
  const { config } = useConfig();
  const [text, setText] = useState("");
  const [insertedStarter, setInsertedStarter] = useState<string | null>(null);
  const [error, setError] = useState<unknown>(null);
  const t = createTranslator(locale);

  async function handleProcess(formData: FormData) {
    setError(null);
    try {
      const draft = await previewLetter({
        rawText: String(formData.get("rawText") ?? ""),
        language: locale === "debug" ? null : locale
      });
      router.push(`/write/review?id=${encodeURIComponent(draft.id)}`);
    } catch (failure) {
      setError(failure);
    }
  }
  const minLength = config.validation.letterMin;
  // Unicode-safe and whitespace-aware character counting
  const currentLength = [...text.trim()].length;
  const isSatisfied = currentLength >= minLength;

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
      setText(formatted);
      setInsertedStarter(formatted);
    }
  }

  function handleSelectSpark(sparkText: string) {
    const formatted = `${sparkText} `;
    if (isUntouchedStarter) {
      setText(formatted);
      setInsertedStarter(formatted);
    } else {
      setText((prev) => `${prev.trim()}\n\n${sparkText} `);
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
        action={handleProcess}
        className="stationery-paper p-6 sm:p-8 transition-all"
      >
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-3">
          <label
            className="flex items-center gap-2 text-sm font-semibold tracking-tight text-foreground"
            htmlFor="rawText"
          >
            <PenLine className="h-4 w-4 text-accent" aria-hidden="true" />
            <span>{labels.label}</span>
          </label>

          {/* Passive: read with the textarea (aria-describedby), never announced on each keystroke. */}
          <div className="flex items-center gap-2 text-xs font-mono">
            <span
              id="rawText-counter"
              className={`transition-colors font-medium ${
                isSatisfied ? "text-accent" : "text-muted-foreground"
              }`}
            >
              {t("write.counter", { current: String(currentLength), min: String(minLength) })}
            </span>
            {isSatisfied && (
              <span aria-hidden="true" className="pulse-brief inline-block h-2 w-2 rounded-full bg-accent" />
            )}
          </div>
        </div>

        <textarea
          id="rawText"
          name="rawText"
          rows={13}
          required
          aria-describedby="rawText-counter"
          minLength={minLength}
          value={text}
          onChange={(e) => setText(e.target.value)}
          className="mt-4 font-letter w-full resize-y rounded-xl border border-input bg-background/50 p-4 sm:p-5 text-base leading-relaxed text-foreground transition-all focus:border-accent focus:bg-background break-words"
          placeholder={labels.placeholder}
        />

        {/* Security & Anonymization Assurance */}
        <div className="mt-4 flex items-start gap-2.5 rounded-xl bg-muted/40 p-3.5 text-xs leading-relaxed text-muted-foreground">
          <Shield className="h-4 w-4 text-accent shrink-0 mt-0.5" aria-hidden="true" />
          <span>{t("write.privacyAssurance")}</span>
        </div>

        {error ? (
          <p role="alert" className="mt-4 text-sm font-semibold text-danger">
            {t(errorKey(error))}
          </p>
        ) : null}

        <div className="mt-6 flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-border/60">
          <span className="text-xs text-muted-foreground">
            {t("write.peacePacing")}
          </span>
          <SubmitButton>{labels.review}</SubmitButton>
        </div>
      </form>
    </div>
  );
}

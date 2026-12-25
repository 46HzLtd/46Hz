"use client";

import { useEffect, useRef, useState } from "react";
import { AlertCircle, RotateCcw, ShieldCheck } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

interface ReviewEditorProps {
  initialProcessedText: string;
  minLength?: number;
  maxLength?: number;
  validationError?: string | null;
  focusRequestKey?: number;
  onTextChange?: (value: string) => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

/**
 * The write-review step: the letter with its personal details masked, for its writer to check and edit. There is no
 * other version to compare it with: the server seals what was typed on receipt, and neither staff nor the writer get
 * it back. Edits can be taken back to the text as it was masked.
 */
export function ReviewEditor({
  initialProcessedText,
  minLength,
  maxLength,
  validationError,
  focusRequestKey,
  onTextChange,
  t: customT
}: ReviewEditorProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const [currentText, setCurrentText] = useState(initialProcessedText);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const edited = currentText !== initialProcessedText;

  const focusEditor = () => {
    textareaRef.current?.focus();
    textareaRef.current?.scrollIntoView?.({ behavior: "smooth", block: "center" });
  };

  // The parent's submit validation asks for the focus.
  useEffect(() => {
    if (focusRequestKey) focusEditor();
  }, [focusRequestKey]);

  const change = (value: string) => {
    setCurrentText(value);
    onTextChange?.(value);
  };

  return (
    <div>
      <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/60 pb-3">
        <label
          htmlFor="processedText"
          className="flex min-h-[44px] items-center gap-2 text-sm font-semibold tracking-tight text-foreground"
        >
          <ShieldCheck className="h-4 w-4 text-accent" aria-hidden="true" />
          <span>{t("review.editable")}</span>
          <span className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger" aria-hidden="true">
            {t("common.requiredTag")}
          </span>
        </label>
        {edited ? (
          // It goes away with the edits, and the focus with it: on to the text it restored.
          <button
            type="button"
            onClick={() => {
              change(initialProcessedText);
              focusEditor();
            }}
            className="inline-flex min-h-[44px] items-center gap-1 rounded-md px-2.5 py-1 text-xs text-muted-foreground hover:bg-muted/50 hover:text-foreground transition-colors"
          >
            <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t("review.resetEdits")}</span>
          </button>
        ) : null}
      </div>

      <textarea
        ref={textareaRef}
        id="processedText"
        name="processedText"
        rows={12}
        required
        minLength={minLength}
        maxLength={maxLength}
        aria-invalid={validationError ? "true" : "false"}
        aria-describedby={validationError ? "processedText-error" : undefined}
        value={currentText}
        onChange={(event) => change(event.target.value)}
        className={cn(
          "mt-4 font-letter w-full resize-y rounded-xl border p-4 sm:p-5 text-base leading-relaxed text-foreground transition-all break-words",
          validationError
            ? "border-2 border-danger bg-danger/5 focus:border-danger"
            : "border-input bg-background/50 focus:border-accent focus:bg-background"
        )}
        placeholder={t("write.placeholder")}
      />
      {validationError ? (
        <div
          id="processedText-error"
          role="alert"
          className="mt-3 flex items-start gap-2 rounded-xl border border-danger/40 bg-danger/10 px-3.5 py-2.5 text-sm font-semibold text-danger"
        >
          <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
          <span>{validationError}</span>
        </div>
      ) : null}
      <div className="mt-2 flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs text-muted-foreground">
        <span>{t("write.privacyAssuranceBadge")}</span>
        <span className={cn(validationError && "font-semibold text-danger")}>
          {minLength
            ? t("write.counter", { current: String([...currentText.trim()].length), min: String(minLength) })
            : t("common.characterCount", { count: String(currentText.length) })}
        </span>
      </div>
    </div>
  );
}

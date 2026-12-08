"use client";

import { useEffect, useRef, useState } from "react";
import { AlertCircle, FileText, RotateCcw, ShieldCheck } from "lucide-react";
import { CopyButton } from "@/components/ui/copy-button";
import { SubTabPanel, SubTabs, type SubTab } from "@/components/ui/sub-tabs";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

interface ReviewComparisonViewerProps {
  rawText: string;
  initialProcessedText: string;
  minLength?: number;
  maxLength?: number;
  validationError?: string | null;
  focusRequestKey?: number;
  onTextChange?: (value: string) => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

type ReviewTab = "processed" | "raw" | "split";

/** How long the "restored" line stays before it empties again. */
const RESTORED_NOTICE_MS = 2000;

/**
 * The write-review step: the editable AI-processed text, the original draft, and both side by side, as the shared
 * sub-tab bar (arrow keys, Home/End, one Tab stop, one row). Every panel stays mounted, so the textarea keeps its
 * edits across tabs. Copying says its outcome next to its button; filling the editor with the original says so in a
 * status line that is always on the page.
 */
export function ReviewComparisonViewer({
  rawText,
  initialProcessedText,
  minLength,
  maxLength,
  validationError,
  focusRequestKey,
  onTextChange,
  t: customT
}: ReviewComparisonViewerProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const [activeTab, setActiveTab] = useState<ReviewTab>("processed");
  const [currentText, setCurrentText] = useState(initialProcessedText);
  const [restoredMessage, setRestoredMessage] = useState("");
  const [focusEditor, setFocusEditor] = useState(false);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const restoredTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (restoredTimer.current) clearTimeout(restoredTimer.current);
    },
    []
  );

  // The editor is focused once its panel is shown again (a hidden textarea cannot take the focus).
  useEffect(() => {
    if (!focusEditor || activeTab !== "processed") return;
    textareaRef.current?.focus();
    textareaRef.current?.scrollIntoView?.({ behavior: "smooth", block: "center" });
    setFocusEditor(false);
  }, [focusEditor, activeTab]);

  // Parent submit validation can request focusing the editor even when the user was viewing another tab.
  useEffect(() => {
    if (!focusRequestKey) return;
    setActiveTab("processed");
    setFocusEditor(true);
  }, [focusRequestKey]);

  const openEditor = () => {
    setActiveTab("processed");
    setFocusEditor(true);
  };

  const handleRestoreRaw = () => {
    setCurrentText(rawText);
    onTextChange?.(rawText);
    if (restoredTimer.current) clearTimeout(restoredTimer.current);
    setRestoredMessage(t("letter.restoredNotice"));
    restoredTimer.current = setTimeout(() => setRestoredMessage(""), RESTORED_NOTICE_MS);
    openEditor();
  };

  const tabs: SubTab[] = [
    { id: "processed", label: t("review.tabProcessed"), icon: "shield-check" },
    { id: "raw", label: t("review.tabRaw"), icon: "file-text" },
    { id: "split", label: t("review.tabComparison"), icon: "split-square" }
  ];

  const restoreButton = (
    <button
      type="button"
      onClick={handleRestoreRaw}
      className="inline-flex min-h-[44px] items-center gap-1 rounded-md px-2.5 py-1 text-xs text-muted-foreground hover:bg-muted/50 hover:text-foreground transition-colors"
    >
      <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
      <span>{t("letter.restoreRaw")}</span>
    </button>
  );

  return (
    <div className="space-y-4">
      <div>
        <SubTabs
          idPrefix="review"
          label={t("review.comparisonTitle")}
          tabs={tabs}
          selected={activeTab}
          onSelect={(id) => setActiveTab(id as ReviewTab)}
        />
        {/* Always on the page and empty when idle (no height then): says that the editor now holds the original. */}
        <p role="status" className="mt-2 text-xs font-semibold text-accent empty:mt-0">
          {restoredMessage}
        </p>
      </div>

      {/* Main Tab Panel: Processed & Editable Text */}
      <SubTabPanel idPrefix="review" id="processed" selected={activeTab === "processed"}>
        <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/60 pb-3">
          <label
            htmlFor="processedText"
            className="flex items-center gap-2 text-sm font-semibold tracking-tight text-foreground"
          >
            <ShieldCheck className="h-4 w-4 text-accent" aria-hidden="true" />
            <span>{t("review.editable")}</span>
            <span
              className="rounded-md bg-danger/12 px-1.5 py-0.5 text-2xs font-bold text-danger"
              aria-hidden="true"
            >
              {t("common.requiredTag")}
            </span>
          </label>
          <div className="flex items-center gap-2">
            {restoreButton}
            <span className="text-xs text-muted-foreground hidden sm:inline">
              {t("review.directlyEditable")}
            </span>
          </div>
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
          onChange={(e) => {
            setCurrentText(e.target.value);
            onTextChange?.(e.target.value);
          }}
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
      </SubTabPanel>

      {/* Raw Draft Tab Panel */}
      <SubTabPanel idPrefix="review" id="raw" selected={activeTab === "raw"}>
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-3">
          <div className="flex items-center gap-2 text-sm font-semibold tracking-tight text-foreground">
            <FileText className="h-4 w-4 text-muted-foreground" aria-hidden="true" />
            <span>{t("letter.rawDraftBadge")}</span>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <CopyButton text={rawText} copyLabel={t("letter.copyRaw")} />
            {restoreButton}
          </div>
        </div>

        <div className="mt-4 font-letter rounded-xl border border-border/60 bg-muted/20 p-4 sm:p-5 text-base leading-relaxed text-foreground whitespace-pre-wrap break-words min-h-[240px]">
          {rawText}
        </div>

        <p className="mt-3 text-xs leading-relaxed text-muted-foreground">
          {t("review.rawNotice")}
        </p>
      </SubTabPanel>

      {/* Side-by-Side Split Comparison Tab Panel */}
      <SubTabPanel idPrefix="review" id="split" selected={activeTab === "split"}>
        <div className="grid gap-4 md:grid-cols-2">
          {/* Left Column: Raw Draft */}
          <div className="rounded-xl border border-border/70 bg-muted/20 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/50 pb-2 mb-3">
              <span className="text-xs font-semibold text-muted-foreground flex items-center gap-1.5">
                <FileText className="h-3.5 w-3.5" aria-hidden="true" />
                {t("letter.viewRaw")} ({t("common.characterCount", { count: String(rawText.length) })})
              </span>
              <CopyButton text={rawText} copyLabel={t("letter.copyRaw")} />
            </div>
            <div className="font-letter text-sm leading-relaxed text-foreground/80 whitespace-pre-wrap break-words max-h-96 overflow-y-auto">
              {rawText}
            </div>
          </div>

          {/* Right Column: AI Processed */}
          <div className="rounded-xl border border-accent/40 bg-accent/5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/50 pb-2 mb-3">
              <span className="text-xs font-semibold text-accent flex items-center gap-1.5">
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
                {t("letter.viewProcessed")} ({t("common.characterCount", { count: String(currentText.length) })})
              </span>
              <button
                type="button"
                onClick={openEditor}
                className="inline-flex min-h-[44px] items-center text-xs text-accent hover:underline transition-colors"
              >
                {t("review.directlyEditable")}
              </button>
            </div>
            <div className="font-letter text-sm leading-relaxed text-foreground whitespace-pre-wrap break-words max-h-96 overflow-y-auto">
              {currentText}
            </div>
          </div>
        </div>

        <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3">
          <p className="text-xs text-muted-foreground">
            {t("review.comparisonHint")}
          </p>
          <button
            type="button"
            onClick={openEditor}
            className="inline-flex min-h-[44px] items-center text-xs font-semibold text-accent hover:underline"
          >
            <span aria-hidden="true">→&nbsp;</span>
            {t("review.editInEditor")}
          </button>
        </div>
      </SubTabPanel>
    </div>
  );
}

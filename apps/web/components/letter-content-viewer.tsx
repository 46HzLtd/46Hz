"use client";

import { useEffect, useRef, useState } from "react";
import { ShieldCheck, FileText, Quote, MessageSquareQuote } from "lucide-react";
import { CopyButton } from "@/components/ui/copy-button";
import { SubTabPanel, SubTabs, type SubTab } from "@/components/ui/sub-tabs";
import type { LetterPool, LetterStatus } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n";
import { maskedNoticeKey } from "@/lib/routing";

interface LetterContentViewerProps {
  processedText: string;
  rawText: string;
  isAuthor: boolean;
  maskContent: boolean;
  pendingMasking?: boolean;
  /** Picks the masked notice: a letter still waiting for review says that it waits. */
  status: LetterStatus;
  /** Picks the masked notice too: a counselor-pool letter says a counselor reads it. Absent = `PEER`. */
  pool?: LetterPool | null;
  highlightedQuotes?: string[];
  onSelectPassage?: (quote: string) => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

type ViewMode = "processed" | "raw" | "split";

/** Debounce for `selectionchange`, which fires on every step of a selection drag or a Shift+Arrow press. */
const SELECTION_DEBOUNCE_MS = 300;

function renderTextWithHighlights(text: string, quotes: string[], highlightTitle: string) {
  const validQuotes = quotes.filter((q) => q && q.trim().length > 0 && text.includes(q.trim()));
  if (validQuotes.length === 0) {
    return text;
  }

  const sortedQuotes = [...new Set(validQuotes)].sort((a, b) => b.length - a.length);
  const escapedQuotes = sortedQuotes.map((q) => q.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  const regex = new RegExp(`(${escapedQuotes.join("|")})`, "g");
  const parts = text.split(regex);

  return parts.map((part, index) => {
    if (sortedQuotes.includes(part)) {
      return (
        <mark
          key={index}
          className="rounded bg-accent/20 px-1 py-0.5 text-foreground border-b-2 border-accent font-medium select-text"
          title={highlightTitle}
        >
          {part}
        </mark>
      );
    }
    return part;
  });
}

export function LetterContentViewer({
  processedText,
  rawText,
  isAuthor,
  maskContent,
  pendingMasking = false,
  status,
  pool,
  highlightedQuotes = [],
  onSelectPassage,
  t: customT
}: LetterContentViewerProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const [viewMode, setViewMode] = useState<ViewMode>("processed");
  const [selectionSnippet, setSelectionSnippet] = useState("");
  const articleRef = useRef<HTMLElement>(null);

  const handleTextSelection = () => {
    if (!onSelectPassage) return;
    const selection = window.getSelection();
    const text = selection?.toString().trim();
    if (text && text.length >= 2 && text.length <= 400) {
      setSelectionSnippet(text);
    } else {
      setSelectionSnippet("");
    }
  };

  // A selection made from the keyboard (caret browsing, a screen reader) raises no pointer event: follow
  // `selectionchange` too, once it settles, for a selection inside this letter. A collapsed selection keeps the offer,
  // so moving to the "Comment on selection" button does not take it away.
  useEffect(() => {
    if (!onSelectPassage || maskContent || pendingMasking) return;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const onSelectionChange = () => {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        const selection = document.getSelection();
        if (!selection || selection.isCollapsed || selection.rangeCount === 0) return;
        const article = articleRef.current;
        if (!article || !article.contains(selection.getRangeAt(0).commonAncestorContainer)) return;
        const text = selection.toString().trim();
        if (text.length >= 2 && text.length <= 400) setSelectionSnippet(text);
      }, SELECTION_DEBOUNCE_MS);
    };
    document.addEventListener("selectionchange", onSelectionChange);
    return () => {
      document.removeEventListener("selectionchange", onSelectionChange);
      if (timer) clearTimeout(timer);
    };
  }, [onSelectPassage, maskContent, pendingMasking]);

  if (maskContent) {
    return (
      <article className="stationery-paper p-6 sm:p-8">
        <div className="font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
          {t(maskedNoticeKey(status, pool))}
        </div>
      </article>
    );
  }

  if (pendingMasking) {
    return (
      <article className="stationery-paper p-6 sm:p-8">
        <div className="font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
          {t("letter.maskingPendingNotice")}
        </div>
      </article>
    );
  }

  // Non-authors only see the approved processed text
  if (!isAuthor) {
    return (
      <article
        ref={articleRef}
        className="stationery-paper p-6 sm:p-8"
        onMouseUp={handleTextSelection}
        onTouchEnd={handleTextSelection}
      >
        <div className="font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
          {renderTextWithHighlights(processedText, highlightedQuotes, t("comment.highlightedQuoteTitle"))}
        </div>

        {selectionSnippet && onSelectPassage && (
          <div className="mt-4 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-accent/40 bg-accent/10 p-3 text-xs animate-entry">
            <div className="flex items-center gap-1.5 text-foreground font-medium truncate max-w-md">
              <Quote className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />
              <span className="font-letter truncate">&ldquo;{selectionSnippet}&rdquo;</span>
            </div>
            <button
              type="button"
              onClick={() => {
                onSelectPassage(selectionSnippet);
                setSelectionSnippet("");
              }}
              className="inline-flex min-h-[44px] shrink-0 items-center gap-1 rounded-lg bg-accent px-3 py-1 text-xs font-semibold text-accent-foreground shadow-xs hover:bg-accent/90"
            >
              <MessageSquareQuote className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{t("comment.commentOnSelection")}</span>
            </button>
          </div>
        )}
      </article>
    );
  }

  const viewTabs: SubTab[] = [
    { id: "processed", label: t("letter.viewProcessed"), icon: "shield-check" },
    { id: "raw", label: t("letter.viewRaw"), icon: "eye" },
    { id: "split", label: t("letter.viewComparison"), icon: "split-square" }
  ];
  const highlightTitle = t("comment.highlightedQuoteTitle");

  return (
    <article
      ref={articleRef}
      className="stationery-paper p-6 sm:p-8"
      onMouseUp={handleTextSelection}
      onTouchEnd={handleTextSelection}
    >
      {/* Author view modes: the shared sub-tab bar (arrow keys, Home/End, one Tab stop); every panel stays mounted. */}
      <div className="mb-5 flex flex-wrap items-center justify-between gap-3 border-b border-border/60 pb-3">
        <SubTabs
          idPrefix="letter-view"
          label={t("letter.viewModeAria")}
          tabs={viewTabs}
          selected={viewMode}
          onSelect={(id) => setViewMode(id as ViewMode)}
        />

        {viewMode !== "processed" && <CopyButton text={rawText} copyLabel={t("letter.copyRaw")} />}
      </div>

      <SubTabPanel idPrefix="letter-view" id="processed" selected={viewMode === "processed"} focusable>
        <div className="font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
          {renderTextWithHighlights(processedText, highlightedQuotes, highlightTitle)}
        </div>
      </SubTabPanel>

      <SubTabPanel idPrefix="letter-view" id="raw" selected={viewMode === "raw"} focusable>
        <div className="mb-3 inline-flex items-center gap-1.5 rounded-md bg-muted/60 px-2 py-1 text-xs font-medium text-muted-foreground">
          <FileText className="h-3 w-3" aria-hidden="true" />
          <span>{t("letter.rawDraftBadge")}</span>
        </div>
        <div className="font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
          {renderTextWithHighlights(rawText, highlightedQuotes, highlightTitle)}
        </div>
      </SubTabPanel>

      <SubTabPanel idPrefix="letter-view" id="split" selected={viewMode === "split"} focusable>
        <div className="grid gap-4 md:grid-cols-2">
          {/* Raw Column */}
          <div className="rounded-xl border border-border/60 bg-muted/20 p-4">
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/50 pb-2 mb-3">
              <span className="text-xs font-semibold text-muted-foreground flex items-center gap-1.5">
                <FileText className="h-3.5 w-3.5" aria-hidden="true" />
                {t("letter.rawDraftBadge")}
              </span>
              <span className="text-xs text-muted-foreground">{t("common.characterCount", { count: String(rawText.length) })}</span>
            </div>
            <div className="font-letter text-sm leading-relaxed text-foreground/80 whitespace-pre-wrap break-words max-h-96 overflow-y-auto">
              {renderTextWithHighlights(rawText, highlightedQuotes, highlightTitle)}
            </div>
          </div>

          {/* Processed Column */}
          <div className="rounded-xl border border-accent/30 bg-accent/5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b border-border/50 pb-2 mb-3">
              <span className="text-xs font-semibold text-accent flex items-center gap-1.5">
                <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
                {t("letter.processedBadge")}
              </span>
              <span className="text-xs text-muted-foreground">{t("common.characterCount", { count: String(processedText.length) })}</span>
            </div>
            <div className="font-letter text-sm leading-relaxed text-foreground whitespace-pre-wrap break-words max-h-96 overflow-y-auto">
              {renderTextWithHighlights(processedText, highlightedQuotes, highlightTitle)}
            </div>
          </div>
        </div>
      </SubTabPanel>
      {/* Floating Selection Tooltip Action */}
      {selectionSnippet && onSelectPassage && (
        <div className="mt-5 flex flex-wrap items-center justify-between gap-2 rounded-xl border border-accent/40 bg-accent/10 p-3 text-xs animate-entry">
          <div className="flex items-center gap-1.5 text-foreground font-medium truncate max-w-md">
            <Quote className="h-3.5 w-3.5 text-accent shrink-0" aria-hidden="true" />
            <span className="truncate">&ldquo;{selectionSnippet}&rdquo;</span>
          </div>
          <button
            type="button"
            onClick={() => {
              onSelectPassage(selectionSnippet);
              setSelectionSnippet("");
            }}
            className="inline-flex min-h-[44px] shrink-0 items-center gap-1 rounded-lg bg-accent px-3 py-1 text-xs font-semibold text-accent-foreground shadow-xs hover:bg-accent/90"
          >
            <MessageSquareQuote className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t("comment.commentOnSelection")}</span>
          </button>
        </div>
      )}
    </article>
  );
}

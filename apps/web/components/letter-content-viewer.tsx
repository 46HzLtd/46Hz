"use client";

import { type ReactNode, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { Quote, MessageSquareQuote } from "lucide-react";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import { LetterSheet } from "@/components/ui/letter-sheet";
import { CopyButton } from "@/components/ui/copy-button";
import type { LetterPool, LetterStatus } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n";
import { maskedNoticeKey } from "@/lib/routing";

interface LetterContentViewerProps {
  processedText: string;
  isAuthor: boolean;
  maskContent: boolean;
  pendingMasking?: boolean;
  /** Picks the masked notice: a letter still waiting for review says that it waits. */
  status: LetterStatus;
  /** Picks the masked notice too: a counselor-pool letter says a counselor reads it. Absent = `PEER`. */
  pool?: LetterPool | null;
  /** Who wrote the letter and when, above its first line. */
  when?: ReactNode;
  highlightedQuotes?: string[];
  onSelectPassage?: (quote: string) => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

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
          className="bg-accent/18 text-foreground select-text"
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
  isAuthor,
  maskContent,
  pendingMasking = false,
  status,
  pool,
  when,
  highlightedQuotes = [],
  onSelectPassage,
  t: customT
}: LetterContentViewerProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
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
      <LetterSheet when={when}>
        <p className="letter-lines">{t(maskedNoticeKey(status, pool))}</p>
        {/* The notice speaks of the support resources: they are one press away, as in the apps. */}
        <Link
          href="/support-resources"
          className="mt-5 inline-flex min-h-[44px] items-center gap-2 rounded-xl bg-exit px-4 py-2 text-sm font-bold text-exit-foreground transition hover:brightness-90"
        >
          <ExitIsoIcon className="h-4 w-4 shrink-0" />
          <span className="text-box-trim">{t("home.crisisButton")}</span>
        </Link>
      </LetterSheet>
    );
  }

  if (pendingMasking) {
    return (
      <LetterSheet when={when}>
        <p className="letter-lines">{t("letter.maskingPendingNotice")}</p>
      </LetterSheet>
    );
  }

  // One text for everyone, its writer included: the original is sealed on receipt and nobody gets it back.
  return (
    <LetterSheet
      ref={articleRef}
      when={when}
      onMouseUp={handleTextSelection}
      onTouchEnd={handleTextSelection}
    >
      <div className="letter-lines">
        {renderTextWithHighlights(processedText, highlightedQuotes, t("comment.highlightedQuoteTitle"))}
      </div>

      {isAuthor ? (
        <div className="mt-4 flex justify-end">
          <CopyButton text={processedText} copyLabel={t("letter.copy")} />
        </div>
      ) : null}

      {selectionSnippet && onSelectPassage && (
        <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3 text-base animate-entry">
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
            className="inline-flex min-h-[44px] shrink-0 items-center gap-1.5 rounded-lg bg-accent px-3.5 py-1 text-sm font-semibold text-accent-foreground hover:bg-accent/90"
          >
            <MessageSquareQuote className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t("comment.commentOnSelection")}</span>
          </button>
        </div>
      )}
    </LetterSheet>
  );
}

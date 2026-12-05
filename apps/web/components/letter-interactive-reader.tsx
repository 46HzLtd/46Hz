"use client";

import { useState } from "react";
import { LetterContentViewer } from "@/components/letter-content-viewer";
import { LetterPassageComments, CommentItem } from "@/components/letter-passage-comments";
import type { LetterPool, LetterStatus } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";

interface LetterInteractiveReaderProps {
  letterId: string;
  processedText: string;
  rawText: string;
  isAuthor: boolean;
  maskContent: boolean;
  pendingMasking?: boolean;
  status: LetterStatus;
  /** The letter's pool (its author only; absent = `PEER`): picks the masked notice. */
  pool?: LetterPool | null;
  comments: CommentItem[];
  /** Refetch after a comment was created or deleted. */
  onCommentsChanged?: () => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

export function LetterInteractiveReader({
  letterId,
  processedText,
  rawText,
  isAuthor,
  maskContent,
  pendingMasking = false,
  status,
  pool,
  comments,
  onCommentsChanged,
  t: customT
}: LetterInteractiveReaderProps) {
  const { t: contextT } = useI18n();
  const t = customT ?? contextT;
  const [prefilledSelectedText, setPrefilledSelectedText] = useState("");

  const highlightedQuotes = comments
    .map((c) => c.selectedText)
    .filter(Boolean);

  const handleSelectPassage = (quote: string) => {
    setPrefilledSelectedText(quote);
  };

  return (
    <div>
      <LetterContentViewer
        processedText={processedText}
        rawText={rawText}
        isAuthor={isAuthor}
        maskContent={maskContent}
        pendingMasking={pendingMasking}
        status={status}
        pool={pool}
        highlightedQuotes={highlightedQuotes}
        onSelectPassage={handleSelectPassage}
        t={t}
      />

      {!maskContent && !pendingMasking && (
        <LetterPassageComments
          letterId={letterId}
          comments={comments}
          onChanged={onCommentsChanged}
          prefilledSelectedText={prefilledSelectedText}
          onClearPrefill={() => setPrefilledSelectedText("")}
          t={t}
        />
      )}
    </div>
  );
}

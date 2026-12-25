"use client";

import { useEffect, useId, useRef, useState } from "react";
import Link from "next/link";
import { X } from "lucide-react";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import { OriginNotice } from "@/components/origin-notice";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { buttonVariants, textLinkClassName } from "@/components/ui/button";
import { ApiError, errorKey } from "@/lib/api/client";
import { createComment, deleteComment } from "@/lib/api/endpoints";
import type { CommentView } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { formatDate } from "@/lib/utils";
import { useConsentGiven, withoutConsentError } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";

/** A comment as the API returns it (`isMine` / `canDelete` instead of user ids). */
export type CommentItem = CommentView;

/** Comments the server's offline crisis screen did not post: the writer is shown the way to the support resources. */
const CRISIS_CODES: ReadonlySet<string> = new Set(["COMMENT_CRISIS_SIGNAL", "COMMENT_BLOCKED"]);

interface LetterPassageCommentsProps {
  letterId: string;
  comments: CommentItem[];
  prefilledSelectedText?: string;
  onClearPrefill?: () => void;
  /** Called after a comment was created or deleted (refetch the letter detail). */
  onChanged?: () => void;
  t?: (key: string, values?: Record<string, string>) => string;
}

export function LetterPassageComments({
  letterId,
  comments,
  prefilledSelectedText = "",
  onClearPrefill,
  onChanged,
  t: customT
}: LetterPassageCommentsProps) {
  const { t: contextT, locale } = useI18n();
  const t = customT ?? contextT;
  const { validation } = useConfig().config;
  const [error, setError] = useState<unknown>(null);
  useConsentGiven(() => setError(withoutConsentError));
  const [isAdding, setIsAdding] = useState(Boolean(prefilledSelectedText));
  const [selectedQuote, setSelectedQuote] = useState(prefilledSelectedText);
  // Controlled: React resets a form after its action runs, and a refused comment (the per-person cap, a dropped
  // connection) must keep what the user wrote.
  const [content, setContent] = useState("");
  // The comment whose deletion is being confirmed, and the polite line that says a deletion went through.
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [status, setStatus] = useState("");
  const composerId = `${useId()}-composer`;
  const headingRef = useRef<HTMLHeadingElement>(null);
  const addButtonRef = useRef<HTMLButtonElement>(null);
  const quoteRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLTextAreaElement>(null);
  const wasAdding = useRef<boolean | null>(null);

  // Focus follows the composer: into it when it opens (the comment field when a passage is already quoted, else the
  // quote field), back to the Add button when it closes, so focus never drops to the page.
  useEffect(() => {
    const previous = wasAdding.current;
    wasAdding.current = isAdding;
    if (previous === isAdding) return;
    if (isAdding) {
      (selectedQuote ? contentRef.current : quoteRef.current)?.focus();
    } else if (previous !== null) {
      addButtonRef.current?.focus();
    }
    // Only the open state moves focus; the quote typed into the open composer does not.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [isAdding]);

  // Sync if prefilled text changes from parent selection
  if (prefilledSelectedText && prefilledSelectedText !== selectedQuote) {
    setSelectedQuote(prefilledSelectedText);
    if (!isAdding) setIsAdding(true);
  }

  const handleOpenComposer = (quote = "") => {
    if (isAdding) {
      // Already open: take the person to it.
      (selectedQuote ? contentRef.current : quoteRef.current)?.focus();
      return;
    }
    setSelectedQuote(quote);
    setIsAdding(true);
  };

  async function handleDelete(commentId: string) {
    setError(null);
    setStatus("");
    try {
      await deleteComment(commentId);
      // The comment (and the button that was focused) goes away with the refetch: focus the section heading and say
      // that it worked.
      headingRef.current?.focus();
      setStatus(t("comment.deleted"));
      onChanged?.();
    } catch (failure) {
      setError(failure);
    }
  }

  const handleCloseComposer = () => {
    setIsAdding(false);
    setSelectedQuote("");
    setContent("");
    onClearPrefill?.();
  };

  return (
    <section
      aria-label={t("comment.title")}
      className="mt-8"
    >
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
        <h2 ref={headingRef} tabIndex={-1} className="text-base font-bold text-foreground">
          {t("comment.title")}
        </h2>
        <div className="flex items-center gap-4">
          {comments.length > 0 ? (
            <span className="text-base tabular-nums text-muted-foreground">
              <span aria-hidden="true">{t("comment.badge", { count: String(comments.length) })}</span>
              <span className="sr-only">{t("comment.countLabel", { count: String(comments.length) })}</span>
            </span>
          ) : null}

          {/* Always on the page: focus comes back here when the composer closes. */}
          <button
            ref={addButtonRef}
            type="button"
            onClick={() => handleOpenComposer()}
            aria-expanded={isAdding}
            aria-controls={isAdding ? composerId : undefined}
            className={`${textLinkClassName} text-foreground`}
          >
            <span>{t("comment.add")}</span>
          </button>
        </div>
      </div>

      <p role="status" aria-live="polite" className="sr-only">
        {status}
      </p>

      {error ? (
        <div role="alert" className="mt-3 space-y-2">
          <p className="text-xs font-semibold text-danger">{t(errorKey(error))}</p>
          {/* A comment the crisis screen kept back: the way to help is one press away. */}
          {error instanceof ApiError && CRISIS_CODES.has(error.code) ? (
            <Link
              href="/support-resources"
              className="inline-flex min-h-[44px] items-center gap-2 rounded-xl bg-exit px-4 py-2 text-xs font-bold text-exit-foreground hover:brightness-90 transition"
            >
              <ExitIsoIcon className="h-4 w-4 shrink-0" />
              <span className="text-box-trim">{t("home.crisisButton")}</span>
            </Link>
          ) : null}
        </div>
      ) : null}

      {/* Comment Composer Form */}
      {isAdding && (
        <form
          id={composerId}
          action={async () => {
            setError(null);
            try {
              await createComment(letterId, {
                content,
                selectedText: selectedQuote || null
              });
              handleCloseComposer();
              onChanged?.();
            } catch (failure) {
              setError(failure);
            }
          }}
          className="mt-4 border-t border-border/60 pt-4 animate-entry"
        >
          <input type="hidden" name="letterId" value={letterId} />

          <div className="mb-2 flex items-center justify-between">
            <span className="text-base font-bold text-foreground">{t("comment.add")}</span>
            <button
              type="button"
              onClick={handleCloseComposer}
              className="grid min-h-[44px] min-w-[44px] place-items-center rounded-md text-muted-foreground hover:bg-muted/50 hover:text-foreground transition-colors"
              aria-label={t("common.cancel")}
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </div>

          {/* Quoted passage field */}
          <div className="mb-3">
            <label
              htmlFor="comment-selectedText"
              className="mb-1 block text-sm text-muted-foreground"
            >
              {t("comment.selectedQuote")}
            </label>
            <input
              ref={quoteRef}
              id="comment-selectedText"
              name="selectedText"
              type="text"
              maxLength={validation.selectedTextMax}
              value={selectedQuote}
              onChange={(e) => setSelectedQuote(e.target.value)}
              placeholder={t("comment.quotePlaceholder")}
              className="font-letter min-h-[44px] w-full rounded-lg border border-input bg-surface px-3 py-2 text-base text-foreground focus:border-accent"
            />
          </div>

          {/* Comment content textarea */}
          <div className="mb-4">
            <label
              htmlFor="comment-content"
              className="mb-1 block text-sm text-muted-foreground"
            >
              {t("comment.contentLabel")}
            </label>
            <textarea
              ref={contentRef}
              id="comment-content"
              name="content"
              rows={3}
              required
              maxLength={validation.commentMax}
              value={content}
              onChange={(e) => setContent(e.target.value)}
              placeholder={t("comment.placeholder")}
              className="font-letter w-full resize-y rounded-lg border border-input bg-surface p-3 text-base leading-relaxed text-foreground focus:border-accent"
            />
          </div>

          <OriginNotice id="comment-origin-notice" className="mb-3" t={t} />

          <div className="flex items-center justify-end gap-2">
            <button
              type="button"
              onClick={handleCloseComposer}
              className={buttonVariants("ghost")}
            >
              {t("common.cancel")}
            </button>
            <SubmitButton variant="primary" aria-describedby="comment-origin-notice">
              {t("comment.submit")}
            </SubmitButton>
          </div>
        </form>
      )}

      {/* Comments List */}
      <div className="mt-1 divide-y divide-border/60">
        {comments.length === 0 && !isAdding ? (
          <p className="text-base leading-relaxed text-muted-foreground">{t("comment.subtitle")}</p>
        ) : null}

        {comments.map((item) => {
          const canDelete = item.canDelete;
          const pendingMasking = item.maskState === "PENDING";

          return (
            <article
              key={item.id}
              className="py-4"
            >
              {pendingMasking && (
                <div className="mb-2">
                  <StatusBadge tone="warning">{t("letter.maskingPending")}</StatusBadge>
                </div>
              )}

              {/* Quoted Excerpt if available */}
              {!pendingMasking && item.selectedText && (
                <p className="font-letter mb-1.5 line-clamp-3 break-words text-base text-muted-foreground">
                  &ldquo;{item.selectedText}&rdquo;
                </p>
              )}

              {/* Comment Content */}
              <p className="font-letter whitespace-pre-wrap break-words text-lg leading-relaxed text-foreground">
                {pendingMasking ? t("letter.maskingPendingNotice") : item.content}
              </p>

              {/* Footer: Date & Delete */}
              <div className="mt-1 flex items-center justify-between text-sm text-muted-foreground">
                <time dateTime={new Date(item.createdAt).toISOString()}>
                  {formatDate(item.createdAt, locale)}
                </time>

                {canDelete && (
                  <button
                    type="button"
                    aria-haspopup="dialog"
                    onClick={() => setConfirmDeleteId(item.id)}
                    className="inline-flex min-h-[44px] items-center px-2 text-sm text-muted-foreground transition-colors hover:text-danger"
                  >
                    <span>{t("comment.delete")}</span>
                  </button>
                )}
              </div>
            </article>
          );
        })}
      </div>

      <ConfirmDialog
        open={confirmDeleteId !== null}
        onClose={(confirmed) => {
          const commentId = confirmDeleteId;
          setConfirmDeleteId(null);
          if (confirmed && commentId) void handleDelete(commentId);
        }}
        title={t("comment.deleteConfirmTitle")}
        description={<p>{t("comment.deleteConfirmDesc")}</p>}
        confirmLabel={t("comment.delete")}
      />
    </section>
  );
}

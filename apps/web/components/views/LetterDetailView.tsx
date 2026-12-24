"use client";

import { type CSSProperties, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { ArrowLeft, CheckCircle2, Clock, Flag, MessageSquareHeart } from "lucide-react";
import { DeleteLetterButton } from "@/components/delete-letter-button";
import { DeleteReplyButton } from "@/components/delete-reply-button";
import { DesiredReplyTypeEditor } from "@/components/desired-reply-type-editor";
import { LetterInteractiveReader } from "@/components/letter-interactive-reader";
import { ResonanceMeter } from "@/components/resonance-meter";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { EmptyState } from "@/components/ui/empty-state";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { NotFoundView } from "@/components/ui/not-found-view";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey, isNotFoundError } from "@/lib/api/client";
import { getLetter, submitFeedback, submitSatisfaction } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { ReplyView } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useHzEvent } from "@/lib/events/provider";
import { useAuthErrorHandler, useRequireUser } from "@/lib/guards";
import { formatTag } from "@/lib/i18n/translator";
import { useI18n } from "@/lib/i18n/context";
import { useRouteParam } from "@/lib/route-param";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate, nonNullTags } from "@/lib/utils";

const FEEDBACK_FLAGS = [
  ["feltUnderstood", "feedback.feltUnderstood"],
  ["helpful", "feedback.helpful"],
  ["tooJudgmental", "feedback.judgmental"],
  ["tooMuchAdvice", "feedback.tooMuchAdvice"]
] as const;

function SatisfactionSaved() {
  const { t } = useI18n();
  return (
    <div className="mt-5 flex items-center gap-2 rounded-xl bg-accent/10 px-4 py-2.5 text-xs font-medium text-accent">
      <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden="true" />
      <span>{t("satisfaction.saved")}</span>
    </div>
  );
}

/** Optional 1-question anonymous satisfaction rating (1..5 integer only, no free text). */
function SatisfactionForm({ reply, onSaved }: { reply: ReplyView; onSaved: () => void }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const inputRef = useRef<HTMLInputElement>(null);
  const [score, setScore] = useState(0);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    const clear = () => inputRef.current?.style.removeProperty("--pointer-x");
    window.addEventListener("blur", clear);
    return () => window.removeEventListener("blur", clear);
  }, []);

  if (saved) return <SatisfactionSaved />;

  const inputId = `satisfaction-${reply.id}`;
  const clearPreview = () => inputRef.current?.style.removeProperty("--pointer-x");
  const valueText =
    score > 0 ? t("satisfaction.valueText", { score: String(score) }) : t("satisfaction.notSelected");

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (score < 1 || score > 5 || pending) return;
    setPending(true);
    setError(null);
    try {
      await submitSatisfaction(reply.id, { score });
      setSaved(true);
      onSaved();
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "FEEDBACK_EXISTS") {
        setSaved(true);
        onSaved();
        return;
      }
      if (isNotFoundError(failure)) {
        // Its writer deleted the reply meanwhile: read the letter again, without it.
        onSaved();
        return;
      }
      setError(failure);
    } finally {
      setPending(false);
    }
  }

  return (
    <form
      onSubmit={handleSubmit}
      className="mt-5 space-y-3 rounded-xl border border-border/70 bg-muted/20 p-4"
      data-testid={`satisfaction-form-${reply.id}`}
    >
      <div className="space-y-1">
        <label htmlFor={inputId} className="block text-sm font-semibold text-foreground">
          {t("satisfaction.title")}
        </label>
        <p className="text-xs text-muted-foreground">{t("satisfaction.hint")}</p>
      </div>

      <div className="flex flex-wrap items-center gap-3">
        <input
          ref={inputRef}
          id={inputId}
          type="range"
          min={0}
          max={5}
          step={1}
          value={score}
          disabled={pending}
          aria-valuetext={valueText}
          className="hz-rating"
          style={
            {
              "--min": 0,
              "--max": 5,
              "--step": 1,
              "--control-value": score
            } as CSSProperties
          }
          onChange={(event) => {
            clearPreview();
            setScore(Number(event.target.value));
          }}
          onPointerMove={(event) => {
            if (event.pointerType === "touch" || pending) return;
            const el = inputRef.current;
            if (!el) return;
            const { left, right, width } = el.getBoundingClientRect();
            if (width <= 0) return;
            const x = getComputedStyle(el).direction === "rtl" ? right - event.clientX : event.clientX - left;
            el.style.setProperty("--pointer-x", String(Math.min(1, Math.max(0, x / width))));
          }}
          onPointerLeave={clearPreview}
          onPointerCancel={clearPreview}
          onBlur={clearPreview}
        />
        <output htmlFor={inputId} aria-hidden="true" className="text-xs font-semibold tabular-nums text-foreground/85">
          {score > 0 ? t("satisfaction.scoreLabel", { score: String(score) }) : t("satisfaction.notSelected")}
        </output>
      </div>

      <div className="flex items-center justify-between text-2xs text-muted-foreground max-w-[18rem]">
        <span>1 · {t("satisfaction.scaleMin")}</span>
        <span>5 · {t("satisfaction.scaleMax")}</span>
      </div>

      {error ? (
        <p role="alert" className="text-sm font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}

      <div className="flex justify-end">
        <SubmitButton variant="secondary" pending={pending} disabled={score < 1 || pending}>
          {t("satisfaction.submit")}
        </SubmitButton>
      </div>
    </form>
  );
}

function FeedbackSaved() {
  const { t } = useI18n();
  return (
    <div className="mt-5 flex items-center gap-2 rounded-xl bg-accent/10 px-4 py-2.5 text-xs font-medium text-accent">
      <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden="true" />
      <span>{t("feedback.saved")}</span>
    </div>
  );
}

/** Author feedback on a delivered reply (`409 FEEDBACK_EXISTS` counts as saved). */
function FeedbackForm({ reply, onSaved }: { reply: ReplyView; onSaved: () => void }) {
  const { t } = useI18n();
  const { reportReasonMax } = useConfig().config.validation;
  const handleAuthError = useAuthErrorHandler();
  const [error, setError] = useState<unknown>(null);
  const [saved, setSaved] = useState(false);

  if (saved) return <FeedbackSaved />;

  async function handleSubmit(formData: FormData) {
    setError(null);
    const reportReason = String(formData.get("reportReason") ?? "").trim();
    try {
      await submitFeedback(reply.id, {
        feltUnderstood: formData.get("feltUnderstood") !== null,
        helpful: formData.get("helpful") !== null,
        tooJudgmental: formData.get("tooJudgmental") !== null,
        tooMuchAdvice: formData.get("tooMuchAdvice") !== null,
        reportReason: reportReason || null
      });
      setSaved(true);
      onSaved();
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (failure instanceof ApiError && failure.code === "FEEDBACK_EXISTS") {
        setSaved(true);
        onSaved();
        return;
      }
      if (isNotFoundError(failure)) {
        // Its writer deleted the reply meanwhile: read the letter again, without it.
        onSaved();
        return;
      }
      setError(failure);
    }
  }

  return (
    <form action={handleSubmit} className="mt-5 space-y-3.5 border-t border-border/60 pt-4">
      <input type="hidden" name="replyId" value={reply.id} />
      <div className="text-xs font-semibold text-muted-foreground uppercase tracking-wider">
        {t("letter.replyFeedbackTitle")}
      </div>
      <div className="grid gap-2 sm:grid-cols-2">
        {FEEDBACK_FLAGS.map(([name, key]) => (
          <label
            key={name}
            className="flex items-center min-h-[44px] gap-2.5 rounded-xl border border-border/70 p-3 text-xs text-foreground cursor-pointer hover:bg-muted/30 active:scale-98 transition-all"
          >
            <input className="accent-accent h-4.5 w-4.5 rounded" name={name} type="checkbox" />
            <span>{t(key)}</span>
          </label>
        ))}
      </div>

      <div className="pt-2">
        <label
          className="text-xs font-semibold text-muted-foreground mb-1.5 flex items-center gap-1"
          htmlFor={`report-${reply.id}`}
        >
          <Flag className="h-3 w-3" aria-hidden="true" />
          <span>{t("common.report")}</span>
        </label>
        <textarea
          id={`report-${reply.id}`}
          name="reportReason"
          rows={2}
          maxLength={reportReasonMax}
          className="w-full rounded-xl border border-input bg-background/50 p-3 text-base sm:text-xs leading-relaxed transition-all focus:border-accent focus:bg-background"
          placeholder={t("common.optionalReason")}
        />
      </div>

      {error ? (
        <p role="alert" className="text-sm font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}

      <div className="flex justify-end pt-1">
        <SubmitButton variant="secondary">{t("feedback.save")}</SubmitButton>
      </div>
    </form>
  );
}

/**
 * `/letters/[id]` — the author's letter (or one the viewer replied to): reader + passage comments, resonance meter,
 * replies and author feedback. Every mutation refetches; `reply.delivered` for this letter refetches live. A letter of
 * the counselor pool (someone aged 14 to 17) has no resonance meter and marks counselors' replies, which its writer
 * reads here even while the letter itself is masked (the server sends those and no peer reply).
 */
export function LetterDetailView() {
  const guard = useRequireUser();
  const id = useRouteParam("letters");
  const { t, locale } = useI18n();
  const { config, publicConfig } = useConfig();
  const uiLocale = locale === "debug" ? config.i18n.defaultLocale : locale;
  const translationEnabled = publicConfig?.ai?.translation === true;
  const ready = guard.status === "ready";
  const letterId = id.status === "ready" ? id.value : null;
  const detail = useApiQuery(
    ready && letterId ? `letter:${letterId}` : null,
    (signal) => getLetter(letterId as string, { signal }),
    { auth: "user" }
  );
  const [liveMessage, setLiveMessage] = useState("");
  const router = useRouter();
  const headingRef = usePageTitle(t(detail.data?.isAuthor === false ? "letter.othersTitle" : "letter.title"));
  const refetch = () => void detail.refetch();

  useHzEvent(
    "reply.delivered",
    () => {
      setLiveMessage(t("letter.newReplyArrived"));
      refetch();
    },
    { letterId, enabled: Boolean(ready && letterId) }
  );
  useHzEvent("resync", refetch, { enabled: Boolean(ready && letterId) });

  if (!ready) return <GuardFallback guard={guard} />;
  if (id.status === "missing") return <NotFoundView />;
  if (detail.error && !detail.data) {
    return isNotFoundError(detail.error) ? <NotFoundView /> : <ErrorPanel error={detail.error} onRetry={refetch} />;
  }
  const letter = detail.data;
  if (!letter || letter.id !== letterId) return <PageSkeleton />;

  const isAuthor = letter.isAuthor;
  const maskContent = letter.masked;
  const pendingMasking = letter.maskState === "PENDING";
  // A masked letter still waiting for review has not been routed away from peers (yet): replies are not "closed".
  const peerRepliesClosed = maskContent && letter.status !== "PENDING";
  const emotionTags = nonNullTags(letter.emotionTags);
  const situationTags = nonNullTags(letter.situationTags);
  const counselorPool = letter.pool === "COUNSELOR";
  // A masked letter shows no replies, except that the writer of a counselor-pool letter always reads the counselors'.
  const replies = !maskContent
    ? letter.replies
    : counselorPool && isAuthor
      ? letter.replies.filter((reply) => reply.fromCounselor === true)
      : [];

  return (
    <section className="mx-auto max-w-3xl py-2">
      <div role="status" aria-live="polite" className="sr-only">
        {liveMessage}
      </div>
      <div className="mb-6">
        <Link
          href="/inbox"
          className="inline-flex min-h-[44px] items-center gap-1 text-xs font-medium text-muted-foreground hover:text-foreground mb-3 transition-colors"
        >
          <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
          <span>{isAuthor ? t("letter.backToInbox") : t("letter.backToInboxSentReplies")}</span>
        </Link>

        <div className="flex flex-wrap items-center justify-between gap-3">
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {isAuthor ? t("letter.title") : t("letter.othersTitle")}
          </h1>
          <div className="flex items-center gap-3">
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Clock className="h-3.5 w-3.5" aria-hidden="true" />
              <time dateTime={new Date(letter.createdAt).toISOString()}>{formatDate(letter.createdAt, locale)}</time>
            </div>
            {isAuthor && (
              <DeleteLetterButton
                letterId={letter.id}
                retainedOnDelete={letter.retainedOnDelete}
                retainedUntil={letter.retainedUntil}
                retainedReason={letter.retainedReason}
                appealContact={letter.appealContact}
              />
            )}
          </div>
        </div>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <StatusBadge tone={letter.status === "APPROVED" ? "good" : "neutral"}>{t(`status.${letter.status}`)}</StatusBadge>
          <StatusBadge tone={letter.riskLevel === "NORMAL" ? "good" : "warning"}>
            {t(`status.${letter.riskLevel}`)}
          </StatusBadge>
          {pendingMasking ? (
            <StatusBadge tone="warning">{t("letter.maskingPending")}</StatusBadge>
          ) : null}
          <DesiredReplyTypeEditor
            letterId={letter.id}
            currentType={letter.desiredReplyType}
            isAuthor={isAuthor}
            onUpdated={refetch}
          />
          {emotionTags.map((tag) => (
            <span key={tag} className="text-xs font-medium text-muted-foreground">
              #{formatTag(tag, t)}
            </span>
          ))}
          {situationTags.length > 0 && (
            <span className="text-xs text-muted-foreground">
              · {situationTags.map((tag) => formatTag(tag, t)).join(", ")}
            </span>
          )}
        </div>
      </div>

      <LetterInteractiveReader
        letterId={letter.id}
        processedText={letter.processedText ?? ""}
        rawText={isAuthor ? (letter.rawText ?? "") : ""}
        isAuthor={isAuthor}
        maskContent={maskContent}
        pendingMasking={pendingMasking}
        status={letter.status}
        pool={letter.pool}
        comments={maskContent || pendingMasking ? [] : letter.comments}
        onCommentsChanged={refetch}
      />

      {!isAuthor && !maskContent && !pendingMasking && letter.processedText ? (
        <TranslatedContentBox
          className="mt-4"
          variant="card"
          hideOriginalWhenUntranslated
          originalText={letter.processedText}
          targetType="LETTER"
          targetId={letter.id}
          targetLocale={uiLocale}
          scope="user"
          translationEnabled={translationEnabled}
          testId="letter-detail-translation"
        />
      ) : null}

      {!maskContent && !counselorPool ? (
        <div className="mt-6">
          <ResonanceMeter
            current={letter.resonance.current}
            max={letter.resonance.max}
            letterId={letter.id}
            isAuthor={isAuthor && letter.resonance.canExpand}
            t={t}
            onExpanded={refetch}
          />
        </div>
      ) : null}

      <div className="mt-10">
        <div className="flex items-center gap-2 border-b border-border/60 pb-3">
          <MessageSquareHeart className="h-5 w-5 text-accent" aria-hidden="true" />
          <h2 className="text-xl font-bold tracking-tight text-foreground">{t("letter.approvedReplies")}</h2>
          <span className="ml-auto rounded-full bg-muted/60 px-2.5 py-0.5 text-xs font-semibold text-foreground">
            <span aria-hidden="true">{replies.length}</span>
            <span className="sr-only">{t("letter.replyCountLabel", { count: String(replies.length) })}</span>
          </span>
        </div>

        <div className="mt-6 space-y-5">
          {counselorPool && replies.length === 0 ? (
            // Masked or not, a counselor (not a peer) answers it, and the answer is shown here.
            <EmptyState title={t("letter.noRepliesTitle")} body={t("letter.counselorPoolNote")} />
          ) : null}

          {!counselorPool && peerRepliesClosed ? (
            <EmptyState title={t("letter.noPeerRepliesTitle")} body={t("letter.noPeerRepliesBody")} />
          ) : null}

          {!counselorPool && !peerRepliesClosed && replies.length === 0 ? (
            <EmptyState title={t("letter.noRepliesTitle")} body={t("letter.noRepliesBody")} />
          ) : null}

          {replies.map((reply) => (
            <article
              key={reply.id}
              className={`rounded-2xl border p-6 shadow-soft transition-all ${
                reply.isMine ? "border-accent/40 bg-accent/[0.02] ring-1 ring-accent/15" : "border-border/85 bg-surface"
              }`}
            >
              <div className="flex flex-wrap items-center justify-between border-b border-border/60 pb-3 text-xs text-muted-foreground gap-2">
                <div className="flex items-center gap-2">
                  <span className="font-semibold text-foreground/85">
                    {reply.fromCounselor ? t("letter.counselorReplyTitle") : t("letter.peerReplyTitle")}
                  </span>
                  {reply.fromCounselor ? (
                    <span className="inline-flex items-center rounded-full bg-emerald-500/10 border border-emerald-500/30 px-2.5 py-0.5 text-2xs font-bold text-emerald-700 dark:text-emerald-300">
                      {t("letter.counselorReplyBadge")}
                    </span>
                  ) : reply.isMine ? (
                    <span className="inline-flex items-center rounded-full bg-accent/15 border border-accent/30 px-2.5 py-0.5 text-2xs font-bold text-accent">
                      {t("letter.myReplyBadge")}
                    </span>
                  ) : (
                    <span className="inline-flex items-center rounded-full bg-muted/80 border border-border/70 px-2.5 py-0.5 text-2xs font-medium text-muted-foreground">
                      {t("letter.otherReplyBadge")}
                    </span>
                  )}
                  {reply.maskState === "PENDING" ? (
                    <StatusBadge tone="warning">{t("letter.maskingPending")}</StatusBadge>
                  ) : null}
                </div>
                <time dateTime={new Date(reply.createdAt).toISOString()}>{formatDate(reply.createdAt, locale)}</time>
              </div>

              {reply.maskState === "PENDING" ? (
                <p className="mt-4 font-letter whitespace-pre-wrap text-base leading-relaxed text-foreground/90 font-normal break-words">
                  {t("letter.maskingPendingNotice")}
                </p>
              ) : (
                <TranslatedContentBox
                  className="mt-4"
                  originalText={reply.coachedText}
                  initialTranslation={isAuthor && !reply.isMine ? reply.autoTranslation : null}
                  targetType="REPLY"
                  targetId={reply.id}
                  targetLocale={uiLocale}
                  scope="user"
                  translationEnabled={translationEnabled}
                  autoBadge={Boolean(isAuthor && !reply.isMine && reply.autoTranslation)}
                  testId={`reply-translation-${reply.id}`}
                />
              )}

              {reply.isMine && !reply.fromCounselor ? (
                <div className="mt-4 border-t border-border/60 pt-2">
                  {/* Without the reply this letter is closed to its writer: back to the inbox. */}
                  <DeleteReplyButton replyId={reply.id} onDeleted={() => router.push("/inbox?replyDeleted=1")} />
                </div>
              ) : null}

              {isAuthor && reply.status === "APPROVED" && !reply.isMine ? (
                <>
                  {reply.satisfactionGiven ? (
                    <SatisfactionSaved />
                  ) : (
                    <SatisfactionForm reply={reply} onSaved={refetch} />
                  )}
                  {reply.feedbackGiven ? (
                    <FeedbackSaved />
                  ) : (
                    <FeedbackForm reply={reply} onSaved={refetch} />
                  )}
                </>
              ) : null}
            </article>
          ))}
        </div>
      </div>
    </section>
  );
}

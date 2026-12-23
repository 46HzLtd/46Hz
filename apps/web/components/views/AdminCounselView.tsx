"use client";

import { useEffect, useId, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { ArrowLeft, Calendar, CheckCircle2, EyeOff, MessageCircleHeart, ShieldAlert } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { fieldErrorCode } from "@/components/staff-form-fields";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { riskLabelKey } from "@/components/views/AdminRepliesView";
import { EmptyState } from "@/components/ui/empty-state";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey, isNotFoundError } from "@/lib/api/client";
import { getCounselLetter, listCounselLetters, submitCounselReply, type CounselQueueState } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { CounselLetterItem, CounselReplyView } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { counselLiveText } from "@/lib/crisis-alerts";
import { useHzEvent } from "@/lib/events/provider";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { riskTone } from "@/lib/routing";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { formatDate } from "@/lib/utils";

const BASE = "/admin/counsel";
const STATES: readonly CounselQueueState[] = ["unanswered", "answered", "all"];

/** The queue part in the URL (`state`); anything else is the default, so a typo never becomes a 422. */
export function counselStateParam(value: string | null | undefined): CounselQueueState {
  const state = value?.trim().toLowerCase();
  return state === "answered" || state === "all" ? state : "unanswered";
}

/** The console URL for a queue part and, optionally, one letter (a query: the static export has no dynamic route). */
export function counselHref(state: CounselQueueState, letterId?: string | null): string {
  const search = new URLSearchParams();
  if (state !== "unanswered") search.set("state", state);
  if (letterId) search.set("letter", letterId);
  const query = search.toString();
  return query ? `${BASE}?${query}` : BASE;
}

/**
 * Whether the text can be sent: the reply bounds of `/config/public` (`replyMin`..`replyMax` UTF-16 units after trimming,
 * the server's own count), so the counselor hears it before a round trip.
 */
export function counselTextFits(text: string, min: number, max: number): boolean {
  const length = text.trim().length;
  return length >= min && length <= max;
}

/** The endonym of a letter's language (`ko_KR` → 한국어), else the code as sent. */
function useLanguageLabel(): (language: string) => string {
  const { localeOptions } = useSession();
  return (language) => localeOptions.find((option) => option.value === language)?.label ?? language;
}

function CounselQueue({ state }: { state: CounselQueueState }) {
  const { t, locale } = useI18n();
  const languageLabel = useLanguageLabel();
  const [liveMessage, setLiveMessage] = useState("");
  const queue = useApiQuery(`counsel-queue:${state}`, (signal) => listCounselLetters({ state }, { signal }), { auth: "staff" });

  useHzEvent("counsel.letter", (event) => {
    setLiveMessage(counselLiveText(event, t));
    void queue.refetch();
  });
  useHzEvent("resync", () => void queue.refetch());

  const items: CounselLetterItem[] = queue.data?.items ?? [];

  return (
    <div className="space-y-4">
      <nav aria-label={t("admin.counselStateLabel")} className="flex flex-wrap items-center gap-1.5">
        <span className="mr-1 text-xs font-semibold text-muted-foreground">{t("admin.counselStateLabel")}:</span>
        {STATES.map((option) => {
          const selected = option === state;
          return (
            <Link
              key={option}
              href={counselHref(option)}
              aria-current={selected ? "page" : undefined}
              className={`inline-flex min-h-[44px] items-center rounded-full px-3.5 py-1 text-xs font-medium transition-all ${
                selected
                  ? "border border-accent bg-accent text-accent-foreground shadow-2xs"
                  : "border border-border/80 bg-surface text-muted-foreground hover:border-accent/40 hover:text-foreground"
              }`}
            >
              {t(`admin.counselState.${option}`)}
            </Link>
          );
        })}
      </nav>

      <div role="status" aria-live="polite" className={liveMessage ? "rounded-xl border border-accent/30 bg-accent/10 px-4 py-2.5 text-xs font-semibold text-foreground" : "sr-only"}>
        {liveMessage}
      </div>

      {queue.error && !queue.data ? (
        <ErrorPanel error={queue.error} onRetry={() => void queue.refetch()} headingLevel={2} />
      ) : !queue.data ? (
        <PageSkeleton />
      ) : items.length === 0 ? (
        <EmptyState title={t("admin.counselEmptyTitle")} body={t("admin.counselEmptyBody")} />
      ) : (
        <ul className="space-y-3.5" aria-label={t(`admin.counselState.${state}`)}>
          {items.map((item) => (
            <li key={item.id}>
              <Link
                href={counselHref(state, item.id)}
                data-testid="counsel-queue-item"
                className={`group block rounded-2xl border bg-surface p-5 shadow-xs transition-all duration-200 hover:-translate-y-0.5 hover:shadow-tactile ${
                  item.riskLevel === "HIGH" ? "border-rose-500/40 ring-1 ring-rose-500/15" : "border-border/85 hover:border-accent/40"
                }`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <StatusBadge tone={riskTone(item.riskLevel)}>{t(riskLabelKey(item.riskLevel))}</StatusBadge>
                    <StatusBadge>{t(`status.${item.status}`)}</StatusBadge>
                    {item.answeredByMe ? <StatusBadge tone="good">{t("admin.counselAnsweredByMe")}</StatusBadge> : null}
                    {item.counselorReplyCount > 0 ? (
                      <StatusBadge tone="neutral">{t("admin.counselReplyCount", { count: String(item.counselorReplyCount) })}</StatusBadge>
                    ) : null}
                  </div>
                  <span className="flex items-center gap-1 text-xs text-muted-foreground">
                    <Calendar className="h-3.5 w-3.5 opacity-70" aria-hidden="true" />
                    <time dateTime={new Date(item.createdAt).toISOString()}>{formatDate(item.createdAt, locale)}</time>
                  </span>
                </div>
                <p className="mt-3.5 font-letter text-sm leading-relaxed text-foreground/90 line-clamp-3 break-words whitespace-pre-wrap">
                  {item.excerpt}
                </p>
                <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3 text-xs text-muted-foreground">
                  <span className="flex flex-wrap items-center gap-2">
                    <span>{t("admin.counselHopesFor", { type: t(`replyType.${item.preferredReplyType}`) })}</span>
                    <span aria-hidden="true">·</span>
                    <span>{t("admin.counselLanguage", { language: languageLabel(item.language) })}</span>
                  </span>
                  <span className="inline-flex items-center gap-1 font-semibold text-accent">
                    <MessageCircleHeart className="h-3.5 w-3.5" aria-hidden="true" />
                    {t("admin.counselOpen")}
                  </span>
                </div>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function CounselReplyCard({ reply }: { reply: CounselReplyView }) {
  const { t, locale } = useI18n();
  return (
    <article
      className={`rounded-2xl border p-5 shadow-xs ${reply.mine ? "border-accent/40 bg-accent/[0.03] ring-1 ring-accent/15" : "border-border/85 bg-surface"}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-2.5 text-xs text-muted-foreground">
        <div className="flex flex-wrap items-center gap-1.5">
          <StatusBadge tone={reply.mine ? "good" : "neutral"}>
            {reply.mine ? t("admin.counselMine") : t("admin.counselOtherCounselor")}
          </StatusBadge>
          <StatusBadge>{t(`status.${reply.status}`)}</StatusBadge>
        </div>
        <span className="flex flex-wrap items-center gap-2">
          <time dateTime={new Date(reply.createdAt).toISOString()}>{formatDate(reply.createdAt, locale)}</time>
          {reply.deliveredAt ? (
            <span>{t("admin.counselDeliveryTime", { time: formatDate(reply.deliveredAt, locale) })}</span>
          ) : null}
        </span>
      </div>
      <p className="mt-3 font-letter text-sm leading-relaxed text-foreground/90 whitespace-pre-wrap break-words">{reply.text}</p>
    </article>
  );
}

/** The reply form: the text as it will be sent, its bounds, and the server's refusals said next to it. */
function CounselComposer({ letterId, onSent }: { letterId: string; onSent: () => Promise<void> }) {
  const { t } = useI18n();
  const { replyMin, replyMax } = useConfig().config.validation;
  const handleAuthError = useAuthErrorHandler();
  const [text, setText] = useState("");
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const textRef = useRef<HTMLTextAreaElement>(null);
  const baseId = useId();
  const hintId = `${baseId}-hint`;
  const counterId = `${baseId}-counter`;
  const errorId = `${baseId}-error`;
  const bounds = { min: String(replyMin), max: String(replyMax) };

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    if (!counselTextFits(text, replyMin, replyMax)) {
      setMessage(t("admin.counselTextInvalid", bounds));
      textRef.current?.focus();
      return;
    }
    setMessage(null);
    setPending(true);
    try {
      await submitCounselReply({ letterId, text: text.trim() });
      setText("");
      await onSent();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      if (failure instanceof ApiError && failure.code === "ALREADY_REPLIED") {
        // Said here; the reply list shows the earlier reply after the next refresh.
        setMessage(t("admin.counselAlreadyReplied"));
      } else if (isNotFoundError(failure)) {
        setMessage(t("admin.counselNotFound"));
      } else if (fieldErrorCode(failure, "text")) {
        setMessage(t("admin.counselTextInvalid", bounds));
        textRef.current?.focus();
      } else {
        // 403 (the account changed), 409 CONFLICT (a first reply raced: send again), the network and the rest.
        setMessage(t(errorKey(failure)));
      }
    } finally {
      setPending(false);
    }
  }

  return (
    <form onSubmit={handleSubmit} className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft" aria-describedby={hintId}>
      <h2 className="text-base font-bold text-foreground">{t("admin.counselComposeTitle")}</h2>
      <p id={hintId} className="mt-1.5 text-xs leading-relaxed text-muted-foreground">
        {t("admin.counselComposeHint")}
      </p>
      <label htmlFor={`${baseId}-text`} className="mt-4 block text-xs font-semibold text-foreground">
        {t("admin.counselTextLabel")}
      </label>
      <textarea
        ref={textRef}
        id={`${baseId}-text`}
        name="text"
        rows={9}
        maxLength={replyMax}
        value={text}
        onChange={(event) => {
          setText(event.target.value);
          if (message) setMessage(null);
        }}
        aria-invalid={message ? true : undefined}
        aria-describedby={[counterId, message ? errorId : null].filter(Boolean).join(" ")}
        className="mt-1.5 w-full rounded-xl border border-input bg-background p-3.5 font-letter text-base leading-relaxed transition-colors focus:border-accent sm:text-sm"
      />
      <p id={counterId} className="mt-1 text-right text-2xs font-mono text-muted-foreground">
        {t("admin.counselCounter", { current: String(text.trim().length), ...bounds })}
      </p>
      {message ? (
        <p id={errorId} role="alert" className="mt-2 text-xs font-semibold text-danger">
          {message}
        </p>
      ) : null}
      <div className="mt-4">
        <SubmitButton pending={pending}>{t("admin.counselSend")}</SubmitButton>
      </div>
    </form>
  );
}

function CounselLetterPanel({ id, state }: { id: string; state: CounselQueueState }) {
  const { t, locale } = useI18n();
  const { publicConfig } = useConfig();
  const translationEnabled = publicConfig?.ai?.translation === true;
  const languageLabel = useLanguageLabel();
  const [sent, setSent] = useState(false);
  const sentRef = useRef<HTMLDivElement>(null);
  const detail = useApiQuery(`counsel-letter:${id}`, (signal) => getCounselLetter(id, { signal }), { auth: "staff" });
  useHzEvent("resync", () => void detail.refetch());

  useEffect(() => {
    if (sent) sentRef.current?.focus();
  }, [sent]);

  const back = (
    <Link
      href={counselHref(state)}
      className="mb-4 inline-flex min-h-[44px] items-center gap-1 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground"
    >
      <ArrowLeft className="h-3.5 w-3.5" aria-hidden="true" />
      <span>{t("admin.counselBack")}</span>
    </Link>
  );

  if (detail.error && !detail.data) {
    return (
      <div>
        {back}
        {isNotFoundError(detail.error) ? (
          <p
            role="status"
            className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-8 text-center text-sm leading-relaxed text-muted-foreground"
          >
            {t("admin.counselNotFound")}
          </p>
        ) : (
          <ErrorPanel error={detail.error} onRetry={() => void detail.refetch()} headingLevel={2} />
        )}
      </div>
    );
  }
  const letter = detail.data;
  if (!letter || letter.id !== id) {
    return (
      <div>
        {back}
        <PageSkeleton />
      </div>
    );
  }

  return (
    <div>
      {back}
      <div className="grid gap-6 lg:grid-cols-[1.1fr_0.9fr]">
        <article className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft" aria-labelledby="counsel-letter-title">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/50 pb-4">
            <h2 id="counsel-letter-title" className="text-base font-bold text-foreground">
              {t("admin.counselLetterTitle")}
            </h2>
            <span className="flex items-center gap-1 text-xs text-muted-foreground">
              <Calendar className="h-3.5 w-3.5 opacity-70" aria-hidden="true" />
              <time dateTime={new Date(letter.createdAt).toISOString()}>{formatDate(letter.createdAt, locale)}</time>
            </span>
          </div>
          <div className="mt-3 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
            <StatusBadge tone={riskTone(letter.riskLevel)}>{t(riskLabelKey(letter.riskLevel))}</StatusBadge>
            <StatusBadge>{t(`status.${letter.status}`)}</StatusBadge>
            <span>{t("admin.counselHopesFor", { type: t(`replyType.${letter.preferredReplyType}`) })}</span>
            <span aria-hidden="true">·</span>
            <span>{t("admin.counselLanguage", { language: languageLabel(letter.language) })}</span>
          </div>
          {letter.riskLevel === "HIGH" ? (
            <p
              role="note"
              className="mt-4 flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 p-3 text-xs leading-relaxed text-rose-800 dark:text-rose-300"
            >
              <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span>{t("admin.counselHighRiskNote")}</span>
            </p>
          ) : null}
          <p role="note" className="mt-4 flex items-start gap-2 text-xs leading-relaxed text-muted-foreground">
            <EyeOff className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>{t("admin.counselMaskedNote")}</span>
          </p>
          <TranslatedContentBox
            className="mt-3"
            variant="card"
            originalText={letter.processedText}
            initialTranslation={letter.koreanTranslation}
            targetType="LETTER"
            targetId={letter.id}
            targetLocale="ko_KR"
            scope="admin"
            translationEnabled={translationEnabled}
            autoBadge={Boolean(letter.koreanTranslation)}
            testId="admin-counsel-letter-translation"
          />
        </article>

        <div className="space-y-5">
          <div
            ref={sentRef}
            tabIndex={-1}
            role="status"
            aria-live="polite"
            className={sent ? "flex items-center gap-2 rounded-xl border border-accent/30 bg-accent/10 px-4 py-3 text-xs font-semibold text-foreground outline-none" : "sr-only"}
          >
            {sent ? (
              <>
                <CheckCircle2 className="h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
                <span>{t("admin.counselSent")}</span>
              </>
            ) : null}
          </div>
          {letter.answeredByMe ? null : (
            <CounselComposer
              letterId={letter.id}
              onSent={async () => {
                setSent(true);
                await detail.refetch();
              }}
            />
          )}
          <section aria-labelledby="counsel-replies-title" className="space-y-3">
            <h2 id="counsel-replies-title" className="text-sm font-bold text-foreground">
              {t("admin.counselRepliesTitle")}
            </h2>
            {letter.replies.length === 0 ? (
              <p className="text-xs text-muted-foreground">{t("admin.counselNoReplies")}</p>
            ) : (
              letter.replies.map((reply) => <CounselReplyCard key={reply.id} reply={reply} />)
            )}
          </section>
        </div>
      </div>
    </div>
  );
}

/**
 * `/admin/counsel` — the counselor console (COUNSELOR | ADMIN; a MODERATOR is shown the role panel and nothing is
 * asked of the server). The queue lists the letters of people aged 14 to 17 in the server's order (waiting letters HIGH
 * first, then oldest first; answered and all newest first), and `counsel.letter` refreshes it live. `?letter=<id>` opens one letter (a query instead of a
 * dynamic segment, so the static export needs no placeholder route): its processed (masked) text only, the counselor
 * replies already sent and the reply form. `?state=answered|all` picks the queue part. Every call is in the staff
 * access log.
 */
export function AdminCounselView() {
  const guard = useRequireStaff({ scope: "counsel" });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.counselTitle"));
  const params = useSearchParams();
  const state = counselStateParam(params.get("state"));
  const letterId = params.get("letter")?.trim() || null;

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="mb-6 flex items-center gap-3">
        <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
          <MessageCircleHeart className="h-5 w-5" aria-hidden="true" />
        </span>
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("admin.counselTitle")}
          </h1>
          <p className="mt-1 max-w-2xl text-xs leading-relaxed text-muted-foreground">{t("admin.counselSubtitle")}</p>
        </div>
      </div>
      <AdminNav role={guard.role} />
      {letterId ? <CounselLetterPanel key={letterId} id={letterId} state={state} /> : <CounselQueue state={state} />}
    </section>
  );
}

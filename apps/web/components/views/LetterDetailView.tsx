"use client";

import { useEffect, useId, useState } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { ChevronLeft } from "lucide-react";
import { DeleteLetterButton } from "@/components/delete-letter-button";
import { DesiredReplyTypeEditor } from "@/components/desired-reply-type-editor";
import { ClosedEnvelope } from "@/components/ui/envelope";
import { LetterInteractiveReader } from "@/components/letter-interactive-reader";
import { ReadingHours } from "@/components/reading-hours";
import { MoreReplies, ReplyLetter } from "@/components/reply-letter";
import { ResonanceMeter } from "@/components/resonance-meter";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { textLinkClassName } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { NotFoundView } from "@/components/ui/not-found-view";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { isNotFoundError } from "@/lib/api/client";
import { getLetter } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { LetterDetailResponse, ReplyView } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useHzEvent } from "@/lib/events/provider";
import { useRequireUser } from "@/lib/guards";
import { formatTag } from "@/lib/i18n/translator";
import { useI18n } from "@/lib/i18n/context";
import { useRouteParam } from "@/lib/route-param";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate, nonNullTags } from "@/lib/utils";

const arrivedAt = (reply: ReplyView) => new Date(reply.deliveredAt ?? reply.createdAt).getTime();

/** The replies the viewer may read, the newest first. A letter kept from others shows none, except that the writer of a
 * counselor-pool letter always reads the counselors'. */
function readableReplies(letter: LetterDetailResponse): ReplyView[] {
  const replies = !letter.masked
    ? letter.replies
    : letter.pool === "COUNSELOR" && letter.isAuthor
      ? letter.replies.filter((reply) => reply.fromCounselor === true)
      : [];
  return [...replies].sort((a, b) => arrivedAt(b) - arrivedAt(a));
}

/** Nothing to read yet: a closed envelope and what happens next, without a promise. */
function Waiting({ title, body, children }: { title: string; body: string; children?: React.ReactNode }) {
  return (
    <div className="mt-10 flex items-start gap-5">
      <ClosedEnvelope className="mt-1 w-20 shrink-0" />
      <div className="min-w-0">
        <h2 className="text-lg font-bold text-foreground">{title}</h2>
        <p className="mt-1 text-base leading-relaxed text-muted-foreground">{body}</p>
        {children}
      </div>
    </div>
  );
}

/**
 * `/letters/[id]` — a letter and its replies. Its writer comes here for the replies, so the newest lies open on top, the
 * others wait in their envelopes and the letter itself is folded below; without a reply the letter comes first. Someone
 * who replied to it reads the letter and their own reply. Every mutation refetches; `reply.delivered` for this letter
 * refetches live and never moves the reply being read. A counselor-pool letter (someone aged 14 to 17) has no reply
 * meter, and its writer reads the counselors' replies here even while the letter itself is masked.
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
  // The reply that lies open: it stays on top while the page is open, whatever arrives meanwhile.
  const [openReplyId, setOpenReplyId] = useState<string | null>(null);
  const [unfolded, setUnfolded] = useState(false);
  const letterPanelId = useId();
  const router = useRouter();

  const letter = detail.data && detail.data.id === letterId ? detail.data : null;
  const replies = letter ? readableReplies(letter) : [];
  const answered = letter?.isAuthor === true && replies.length > 0;
  const title = answered
    ? t("letter.repliesArrived", { count: String(replies.length) })
    : t(letter?.isAuthor === false ? "letter.othersTitle" : "letter.title");
  const headingRef = usePageTitle(title);
  const refetch = () => void detail.refetch();

  const newestId = replies[0]?.id ?? null;
  const openIsGone = openReplyId !== null && !replies.some((reply) => reply.id === openReplyId);
  useEffect(() => {
    if (newestId && (openReplyId === null || openIsGone)) setOpenReplyId(newestId);
  }, [newestId, openReplyId, openIsGone]);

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
  if (!letter) return <PageSkeleton />;

  const { isAuthor, masked } = letter;
  // The notice of a masked letter speaks of the support resources: it is never folded away.
  const foldable = !masked;
  const pendingMasking = letter.maskState === "PENDING";
  const counselorPool = letter.pool === "COUNSELOR";
  // Kept from other users, and staff do not answer it either. One that still waits for review is not kept from anyone (yet).
  const closedToReplies = masked && !counselorPool && letter.status !== "PENDING";
  const tags = [...nonNullTags(letter.emotionTags), ...nonNullTags(letter.situationTags)];
  const comments = masked || pendingMasking ? [] : letter.comments;
  const open = replies.find((reply) => reply.id === openReplyId) ?? replies[0];
  const more = replies.filter((reply) => reply !== open);
  const writtenAt = formatDate(letter.createdAt, locale);
  // The notice of a masked letter already carries the way to EXIT.
  const readingHours = isAuthor ? <ReadingHours exit={!masked} className="mt-2 text-base text-muted-foreground" /> : null;
  const replyProps = {
    isAuthor,
    uiLocale,
    translationEnabled,
    onChanged: refetch,
    onDeleted: () => router.push("/inbox?replyDeleted=1")
  };

  const reader = (
    <LetterInteractiveReader
      letterId={letter.id}
      processedText={letter.processedText ?? ""}
      isAuthor={isAuthor}
      maskContent={masked}
      pendingMasking={pendingMasking}
      status={letter.status}
      pool={letter.pool}
      when={
        <time dateTime={new Date(letter.createdAt).toISOString()}>{t("letter.writtenAt", { time: writtenAt })}</time>
      }
      comments={comments}
      onCommentsChanged={refetch}
    />
  );

  // What only the writer of the letter decides about it.
  const ownersPart = isAuthor ? (
    <div className="mt-8 space-y-6 border-t border-border/70 pt-6">
      <dl className="space-y-4">
        <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
          <dt className="text-base text-muted-foreground">{t("letter.whereItIs")}</dt>
          <dd className="text-base font-bold text-foreground">{t(`letter.status.${letter.status}`)}</dd>
        </div>
        {closedToReplies ? null : (
          <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
            <dt className="text-base text-muted-foreground">{t("letter.hopedReply")}</dt>
            <dd>
              <DesiredReplyTypeEditor
                letterId={letter.id}
                currentType={letter.desiredReplyType}
                isAuthor
                onUpdated={refetch}
              />
            </dd>
          </div>
        )}
        {tags.length > 0 ? (
          <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-1">
            <dt className="text-base text-muted-foreground">{t("letter.tagsTitle")}</dt>
            <dd className="text-base text-foreground">{tags.map((tag) => formatTag(tag, t)).join(", ")}</dd>
          </div>
        ) : null}
      </dl>
      {!masked && !counselorPool ? (
        <ResonanceMeter
          current={letter.resonance.current}
          max={letter.resonance.max}
          letterId={letter.id}
          isAuthor={letter.resonance.canExpand}
          t={t}
          onExpanded={refetch}
        />
      ) : null}
      <div className="-ml-4 flex">
        <DeleteLetterButton
          letterId={letter.id}
          retainedOnDelete={letter.retainedOnDelete}
          retainedUntil={letter.retainedUntil}
          appealContact={letter.appealContact}
        />
      </div>
    </div>
  ) : null;

  return (
    <section className="mx-auto max-w-xl">
      <div role="status" aria-live="polite" className="sr-only">
        {liveMessage}
      </div>
      <Link
        href="/inbox"
        className="-ml-1.5 inline-flex min-h-[44px] items-center gap-0.5 text-base text-foreground hover:underline hover:underline-offset-4"
      >
        <ChevronLeft className="h-5 w-5" aria-hidden="true" />
        <span>{isAuthor ? t("letter.backToInbox") : t("letter.backToInboxSentReplies")}</span>
      </Link>

      {answered ? (
        <>
          {/* The opened envelope says it to the eye. */}
          <h1 ref={headingRef} tabIndex={-1} className="sr-only">
            {title}
          </h1>
          <div className="mt-2">
            {/* The key: words written about a reply never stay behind for the next one. */}
            <ReplyLetter key={open.id} reply={open} opened {...replyProps} />
          </div>
          <MoreReplies replies={more} {...replyProps} />

          <section className="mt-10 border-t border-border/70 pt-6">
            <h2 className="text-base font-bold text-muted-foreground">{t("letter.mineTitle")}</h2>
            <div id={letterPanelId}>
              {unfolded || !foldable ? (
                <div className="mt-4">
                  {reader}
                  {ownersPart}
                </div>
              ) : pendingMasking ? null : (
                <p className="mt-1.5 line-clamp-2 font-letter text-lg leading-[1.85] text-muted-foreground">
                  {letter.processedText}
                </p>
              )}
            </div>
            {foldable ? (
              <button
                type="button"
                aria-expanded={unfolded}
                aria-controls={letterPanelId}
                onClick={() => setUnfolded(!unfolded)}
                className={`${textLinkClassName} mt-1 text-foreground`}
              >
                {unfolded
                  ? t("letter.fold")
                  : comments.length > 0
                    ? t("letter.unfoldWithComments", { count: String(comments.length) })
                    : t("letter.unfold")}
              </button>
            ) : null}
          </section>
        </>
      ) : (
        <>
          <h1 ref={headingRef} tabIndex={-1} className="mb-4 mt-2 text-2xl font-bold text-foreground">
            {title}
          </h1>
          {reader}

          {!isAuthor && !masked && !pendingMasking && letter.processedText ? (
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

          {replies.length > 0 ? (
            <div className="mt-10 space-y-8">
              {replies.map((reply) => (
                <ReplyLetter key={reply.id} reply={reply} {...replyProps} />
              ))}
            </div>
          ) : counselorPool ? (
            // Masked or not, a counselor (not a peer) answers it, and the answer is shown here.
            <Waiting title={t("letter.noRepliesTitle")} body={t("letter.counselorPoolNote")}>
              {readingHours}
            </Waiting>
          ) : closedToReplies ? (
            <Waiting title={t("letter.noPeerRepliesTitle")} body={t("letter.noPeerRepliesBody")} />
          ) : (
            <Waiting title={t("letter.noRepliesTitle")} body={t("letter.noRepliesBody")}>
              {readingHours}
            </Waiting>
          )}
          {ownersPart}
        </>
      )}
    </section>
  );
}

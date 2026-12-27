"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { ArrowRight, CheckCircle2, History, Inbox, Loader2, Send } from "lucide-react";
import { DeleteReplyButton } from "@/components/delete-reply-button";
import { LetterCard } from "@/components/letter-card";
import { ReadingHours } from "@/components/reading-hours";
import { buttonVariants } from "@/components/ui/button";
import { EmptyState } from "@/components/ui/empty-state";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { errorKey } from "@/lib/api/client";
import { getInbox } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { useHzEvent } from "@/lib/events/provider";
import { useRequireUser } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate } from "@/lib/utils";

/** `?param` banners, in display order. */
const BANNERS = [
  ["deleted", "letter.deleteSuccess"],
  ["submitted", "letter.submitSuccess"],
  ["replySubmitted", "inbox.replySubmittedSuccess"],
  ["replyDeleted", "reply.deleted"],
  ["restored", "inbox.restoredSuccess"]
] as const;

/** The banner text of `param`: a counselor-pool letter (`&counselor=1`) says a counselor will answer, maybe later. */
export function bannerKey(param: (typeof BANNERS)[number][0], params: { get(name: string): string | null }): string {
  if (param === "submitted" && params.get("counselor")) return "letter.counselorSubmitSuccess";
  return BANNERS.find(([name]) => name === param)?.[1] ?? "letter.submitSuccess";
}

/** Sent replies come in steps of this many, newest first, up to the server's most: each can be deleted from here. */
const SENT_STEP = 50;
const SENT_MAX = 500;

/**
 * `/inbox` — own letters (left) and sent replies (right); `reply.delivered` refetches with a polite announcement.
 * A letter a counselor has answered (someone aged 14 to 17) says so on its card; the answer is read on the letter page,
 * which shows it even while the letter is masked. Someone aged 14 to 17 is not pointed at the peer pool. A sent reply can
 * be deleted here: this list always shows it, a masked letter's page does not.
 */
export function InboxView() {
  const guard = useRequireUser();
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("inbox.title"));
  const { config } = useConfig();
  const params = useSearchParams();
  const ready = guard.status === "ready";
  const sentLimit = useRef(SENT_STEP);
  const inbox = useApiQuery(
    ready ? "inbox" : null,
    async (signal) => {
      const asked = sentLimit.current;
      return { ...(await getInbox({ sentLimit: asked }, { signal })), asked };
    },
    { auth: "user" }
  );
  // Keyed by a count: the same words twice in a row are said twice.
  const [live, setLive] = useState({ count: 0, text: "" });
  const announce = (text: string) => setLive((last) => ({ count: last.count + 1, text }));
  const sentHeadingRef = useRef<HTMLHeadingElement>(null);
  const sentListRef = useRef<HTMLUListElement>(null);
  const [older, setOlder] = useState<"idle" | "loading" | "tried">("idle");
  /** The first reply that "show older" adds: the focus goes on from there. */
  const olderFrom = useRef<number | null>(null);
  const sentCount = inbox.data?.sentReplies.length ?? 0;

  useHzEvent(
    "reply.delivered",
    () => {
      announce(t("letter.newReplyArrived"));
      void inbox.refetch();
    },
    { enabled: ready }
  );
  useHzEvent("resync", () => void inbox.refetch(), { enabled: ready });
  useEffect(() => {
    if (olderFrom.current === null || sentCount <= olderFrom.current) return;
    sentListRef.current?.children[olderFrom.current]?.querySelector("a")?.focus();
    olderFrom.current = null;
  }, [sentCount]);

  if (!ready) return <GuardFallback guard={guard} />;
  if (inbox.error && !inbox.data) return <ErrorPanel error={inbox.error} onRetry={() => void inbox.refetch()} />;
  if (!inbox.data) return <PageSkeleton />;

  const { letters, sentReplies: ownReplies, asked } = inbox.data;
  // As many as were asked for: there may be more.
  const hasOlder = ownReplies.length >= asked && asked < SENT_MAX;
  const sentTotal = `${ownReplies.length}${hasOlder ? "+" : ""}`;
  const counselorReplied = new Set(
    (inbox.data.receivedReplies ?? []).filter((reply) => reply.fromCounselor === true).map((reply) => reply.letterId)
  );
  const counselorOnly = guard.user?.counselorOnly === true;

  async function showOlder() {
    if (older === "loading") return;
    olderFrom.current = ownReplies.length;
    sentLimit.current = Math.min(asked + SENT_STEP, SENT_MAX);
    setOlder("loading");
    await inbox.refetch();
    setOlder("tried");
  }

  return (
    <div className="mx-auto max-w-4xl py-2">
      {BANNERS.filter(([param]) => params.get(param)).map(([param]) => (
        <div
          key={param}
          role="status"
          aria-live="polite"
          className="animate-entry mb-6 flex items-start gap-2.5 rounded-xl border border-border/80 bg-surface p-4 text-xs font-medium text-foreground shadow-xs"
        >
          <CheckCircle2 className="h-4 w-4 text-accent shrink-0" aria-hidden="true" />
          <div className="min-w-0">
            <p>{t(bannerKey(param, params))}</p>
            {param === "submitted" || param === "replySubmitted" ? <ReadingHours className="mt-1 text-muted-foreground" /> : null}
          </div>
        </div>
      ))}
      <div role="status" aria-live="polite" className="sr-only">
        <span key={live.count}>{live.text}</span>
      </div>

      <section className="grid gap-8 lg:grid-cols-[1.15fr_0.85fr]">
        <div>
          <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-5">
            <div className="grid h-8 w-8 place-items-center rounded-xl bg-accent/10 text-accent">
              <Inbox className="h-4.5 w-4.5" aria-hidden="true" />
            </div>
            <div>
              <h1 ref={headingRef} tabIndex={-1} className="text-xl font-bold tracking-tight text-foreground">
                {t("inbox.title")}
              </h1>
              <p className="text-xs text-muted-foreground">{t("inbox.subtitle")}</p>
            </div>
            <span className="ml-auto rounded-full bg-muted/70 px-2.5 py-0.5 text-xs font-semibold text-foreground">
              <span aria-hidden="true">{letters.length}</span>
              <span className="sr-only">{t("inbox.letterCountLabel", { count: String(letters.length) })}</span>
            </span>
          </div>

          <div>
            {letters.length === 0 ? (
              <EmptyState
                title={t("inbox.emptyLettersTitle")}
                body={t("inbox.emptyLettersBody")}
                href="/write"
                action={t("home.write")}
              />
            ) : (
              // role="list": Safari drops the list semantics of a list styled without markers.
              <ul role="list" className="space-y-4">
                {letters.map((letter) => (
                  <li key={letter.id}>
                    <LetterCard
                      letter={{ ...letter, replies: letter.replyCount }}
                      counselorReplied={counselorReplied.has(letter.id)}
                      href={`/letters/${encodeURIComponent(letter.id)}`}
                      expandedMaxReplies={config.resonance.expandedMaxReplies}
                      locale={locale}
                      t={t}
                    />
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>

        <aside>
          <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-5">
            <div className="grid h-8 w-8 place-items-center rounded-xl bg-muted text-muted-foreground">
              <Send className="h-4 w-4" aria-hidden="true" />
            </div>
            <h2 ref={sentHeadingRef} tabIndex={-1} className="text-base font-bold tracking-tight text-foreground">
              {t("inbox.sentReplies")}
            </h2>
            <span className="ml-auto rounded-full bg-muted/70 px-2.5 py-0.5 text-xs font-semibold text-muted-foreground">
              <span aria-hidden="true">{sentTotal}</span>
              <span className="sr-only">{t("letter.replyCountLabel", { count: sentTotal })}</span>
            </span>
          </div>

          <div>
            {ownReplies.length === 0 ? (
              counselorOnly ? (
                // Someone aged 14 to 17 answers no peer letter: no way into the pool, the reason instead.
                <EmptyState title={t("inbox.emptyRepliesTitle")} body={t("reply.counselorOnlyBody")} />
              ) : (
                <EmptyState
                  title={t("inbox.emptyRepliesTitle")}
                  body={t("inbox.emptyRepliesBody")}
                  href="/reply"
                  action={t("inbox.findLetter")}
                />
              )
            ) : (
              <ul ref={sentListRef} role="list" className="space-y-3.5">
                {ownReplies.map((reply) => (
                  <li
                    key={reply.id}
                    className="rounded-2xl border border-border/85 bg-surface shadow-xs transition-all duration-200 hover:border-accent/40 hover:shadow-tactile"
                  >
                    <Link href={`/letters/${encodeURIComponent(reply.letterId)}`} className="group block rounded-t-2xl p-5">
                      <div className="flex items-center justify-between gap-3 border-b border-border/50 pb-2.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <StatusBadge tone="neutral">{t("inbox.othersLetter")}</StatusBadge>
                          <StatusBadge tone={reply.status === "APPROVED" ? "good" : "neutral"}>
                            {t(`letter.status.${reply.status}`)}
                          </StatusBadge>
                          {reply.maskState === "PENDING" ? (
                            <StatusBadge tone="warning">{t("letter.maskingPending")}</StatusBadge>
                          ) : null}
                        </div>
                        <time dateTime={new Date(reply.createdAt).toISOString()} className="text-xs text-muted-foreground">
                          {formatDate(reply.createdAt, locale)}
                        </time>
                      </div>
                      <p className="mt-3 text-xs leading-relaxed text-muted-foreground">
                        {t("inbox.replyContext", {
                          type: t(`replyType.${reply.letterDesiredReplyType ?? "COMFORT"}`).toLowerCase()
                        })}
                      </p>
                      <p
                        id={`sent-reply-${reply.id}`}
                        className="mt-2 font-letter text-xs leading-relaxed text-foreground/80 font-normal line-clamp-2 break-words"
                      >
                        {reply.maskState === "PENDING" ? t("letter.maskingPendingNotice") : reply.coachedText}
                      </p>
                      <div className="mt-3 flex items-center justify-end gap-1 text-2xs font-semibold text-accent group-hover:translate-x-0.5 transition-all">
                        <span>{t("inbox.viewOthersLetterAndReplies")}</span>
                        <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                      </div>
                    </Link>
                    <div className="border-t border-border/50 px-3 py-1.5">
                      <DeleteReplyButton
                        replyId={reply.id}
                        describedBy={`sent-reply-${reply.id}`}
                        onDeleted={() => {
                          // The card goes at once, whether or not the list can be read again, and with it the focused
                          // button: say so, and put the focus on the list's heading.
                          inbox.setData((shown) =>
                            shown && { ...shown, sentReplies: shown.sentReplies.filter((sent) => sent.id !== reply.id) }
                          );
                          announce(t("reply.deleted"));
                          sentHeadingRef.current?.focus();
                          void inbox.refetch();
                        }}
                      />
                    </div>
                  </li>
                ))}
              </ul>
            )}
            {hasOlder && older === "tried" && inbox.error ? (
              <p role="alert" className="mt-4 text-xs font-semibold text-danger">
                {t(errorKey(inbox.error))}
              </p>
            ) : null}
            {hasOlder ? (
              <button
                type="button"
                onClick={() => void showOlder()}
                aria-disabled={older === "loading" || undefined}
                aria-busy={older === "loading" || undefined}
                className={`${buttonVariants("secondary")} mt-4 w-full aria-disabled:cursor-progress`}
              >
                {older === "loading" ? (
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                ) : (
                  <History className="h-4 w-4" aria-hidden="true" />
                )}
                <span>{t("inbox.olderReplies")}</span>
              </button>
            ) : null}
          </div>
        </aside>
      </section>
    </div>
  );
}

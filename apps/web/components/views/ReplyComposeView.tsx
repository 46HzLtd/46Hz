"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { ArrowLeft, HeartHandshake, Inbox, PenLine, Waves } from "lucide-react";
import { CounselorOnlyPanel } from "@/components/counselor-only-panel";
import { LeaseExpiredPanel, LeaseStatus } from "@/components/lease-status";
import { ReplyComposer } from "@/components/reply-composer";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { TrustRestrictedPanel } from "@/components/trust-restricted-panel";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { NotFoundView } from "@/components/ui/not-found-view";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey, isNotFoundError } from "@/lib/api/client";
import { claimLetter, releaseLetter } from "@/lib/api/endpoints";
import type { ClaimResponse } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useConsentGiven, useRequireUser, withoutConsentError } from "@/lib/guards";
import { formatTag } from "@/lib/i18n/translator";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus, usePageTitle } from "@/lib/use-page-title";
import { useRouteParam } from "@/lib/route-param";
import { nonNullTags } from "@/lib/utils";

type ClaimState =
  | { status: "loading" }
  | { status: "ok"; data: ClaimResponse }
  | { status: "error"; error: unknown };

/** Claim failures that render the not-found view (v0.2.2 `notFound()`). */
const NOT_FOUND_CODES = new Set(["NOT_FOUND", "CANNOT_REPLY_OWN_LETTER", "INELIGIBLE_LETTER"]);
/** Claim failures that end the compose page (panels or not-found). */
const PANEL_CODES = new Set([
  ...NOT_FOUND_CODES,
  "LOCKED_BY_ANOTHER",
  "ALREADY_REPLIED",
  "RESONANCE_LIMIT_REACHED",
  "MINOR_PEER_REPLY",
  "TRUST_RESTRICTED"
]);

function ClaimPanel({
  icon: Icon,
  title,
  body,
  actions
}: {
  icon: typeof PenLine;
  title: string;
  body: string;
  actions: React.ReactNode;
}) {
  // The page keeps the reply title; this heading takes the focus after a navigation.
  const headingRef = useHeadingFocus();
  return (
    <section className="mx-auto max-w-xl py-8">
      <div className="rounded-3xl border border-border/85 bg-surface p-8 sm:p-10 text-center shadow-soft">
        <div className="mx-auto mb-5 grid h-16 w-16 place-items-center rounded-2xl bg-accent/10 text-accent">
          <Icon className="h-7 w-7" aria-hidden="true" />
        </div>
        <h1 ref={headingRef} tabIndex={-1} className="text-2xl font-bold tracking-tight text-foreground">
          {title}
        </h1>
        <p className="mt-3 text-sm leading-relaxed text-muted-foreground max-w-md mx-auto">{body}</p>
        <div className="mt-8 flex flex-wrap justify-center gap-3">{actions}</div>
      </div>
    </section>
  );
}

/**
 * `/reply/[letterId]` — claims the letter on mount (`POST /letters/{id}/claim`, an idempotent lease refresh; a ref
 * keeps StrictMode's double effect from claiming twice), shows the live lease countdown and the coach/compose flow.
 * Someone aged 14 to 17 answers no peer letter: no claim is made for them (the profile says `counselorOnly`), and a
 * `403 MINOR_PEER_REPLY` shows the same counselor panel.
 */
export function ReplyComposeView() {
  const guard = useRequireUser({ writes: true });
  const id = useRouteParam("reply");
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("reply.title"));
  const { config, publicConfig } = useConfig();
  const uiLocale = locale === "debug" ? config.i18n.defaultLocale : locale;
  const translationEnabled = publicConfig?.ai?.translation === true;
  const router = useRouter();
  const handleAuthError = useAuthErrorHandler();
  const [claim, setClaim] = useState<ClaimState>({ status: "loading" });
  const [leaseEnded, setLeaseEnded] = useState(false);
  const [reclaiming, setReclaiming] = useState(false);
  const [releaseError, setReleaseError] = useState<unknown>(null);
  const [reclaimError, setReclaimError] = useState<unknown>(null);
  const requestRef = useRef(0);
  const claimedForRef = useRef<string | null>(null);
  const counselorOnly = guard.user?.counselorOnly === true;
  const ready = guard.status === "ready" && !counselorOnly;
  const letterId = id.status === "ready" ? id.value : null;

  const runClaim = useCallback(
    async (target: string, mode: "initial" | "refresh") => {
      const request = ++requestRef.current;
      if (mode === "initial") setClaim({ status: "loading" });
      else setReclaiming(true);
      setReclaimError(null);
      try {
        const data = await claimLetter(target);
        if (request !== requestRef.current) return;
        setClaim({ status: "ok", data });
        setLeaseEnded(false);
      } catch (failure) {
        if (request !== requestRef.current) return;
        if (handleAuthError(failure, "user")) return;
        const code = failure instanceof ApiError ? failure.code : null;
        // A refresh that fails for a transient reason keeps the page (and the drafts) and reports inline.
        if (mode === "refresh" && !(code && PANEL_CODES.has(code)) && !isNotFoundError(failure)) {
          setReclaimError(failure);
          return;
        }
        setClaim({ status: "error", error: failure });
      } finally {
        if (request === requestRef.current) setReclaiming(false);
      }
    },
    [handleAuthError]
  );

  useEffect(() => {
    if (!ready || !letterId || claimedForRef.current === letterId) return;
    claimedForRef.current = letterId;
    void runClaim(letterId, "initial");
  }, [ready, letterId, runClaim]);

  // A letter that was refused for want of the consent is asked for again once it is given.
  useConsentGiven(() => {
    setReclaimError(withoutConsentError);
    if (letterId && claim.status === "error" && withoutConsentError(claim.error) === null) void runClaim(letterId, "initial");
  });

  useEffect(
    () => () => {
      // Ignore a claim that answers after the view went away.
      requestRef.current += 1;
    },
    []
  );

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;
  if (counselorOnly) return <CounselorOnlyPanel />;
  if (id.status === "missing") return <NotFoundView />;
  if (!letterId || claim.status === "loading") return <PageSkeleton />;

  const minutes = String(config.claiming.leaseDurationMinutes);

  if (claim.status === "error") {
    const error = claim.error;
    const code = error instanceof ApiError ? error.code : null;
    if (code === "MINOR_PEER_REPLY") return <CounselorOnlyPanel />;
    if (code === "TRUST_RESTRICTED") return <TrustRestrictedPanel />;
    if (isNotFoundError(error) || (code && NOT_FOUND_CODES.has(code))) return <NotFoundView />;
    if (code === "LOCKED_BY_ANOTHER") {
      return (
        <ClaimPanel
          icon={PenLine}
          title={t("reply.reservedByOtherTitle")}
          body={t("reply.reservedByOtherDesc", { minutes })}
          actions={
            <Link href="/reply" className={buttonVariants("primary")}>
              <ArrowLeft className="h-4 w-4 mr-1" aria-hidden="true" />
              {t("reply.browseOtherLetters")}
            </Link>
          }
        />
      );
    }
    if (code === "ALREADY_REPLIED") {
      return (
        <ClaimPanel
          icon={Inbox}
          title={t("reply.alreadyRepliedTitle")}
          body={t("reply.alreadyRepliedDesc")}
          actions={
            <>
              <Link href="/inbox" className={buttonVariants("primary")}>
                {t("reply.inboxLink")}
              </Link>
              <Link href="/reply" className={buttonVariants("secondary")}>
                {t("reply.browseOtherLetters")}
              </Link>
            </>
          }
        />
      );
    }
    if (error instanceof ApiError && error.fields?.some((f) => f.code === "too_many_active")) {
      return (
        <ClaimPanel
          icon={Inbox}
          title={t("reply.tooManyHeldTitle")}
          body={t("reply.tooManyHeldDesc", { minutes })}
          actions={
            <Link href="/reply" className={buttonVariants("primary")}>
              <ArrowLeft className="h-4 w-4 mr-1" aria-hidden="true" />
              {t("reply.browseOtherLetters")}
            </Link>
          }
        />
      );
    }
    if (code === "RESONANCE_LIMIT_REACHED") {
      return (
        <ClaimPanel
          icon={Waves}
          title={t("reply.resonanceFullTitle")}
          body={t("reply.resonanceFullDesc")}
          actions={
            <Link href="/reply" className={buttonVariants("primary")}>
              {t("reply.browseOtherLetters")}
            </Link>
          }
        />
      );
    }
    return <ErrorPanel error={error} onRetry={() => void runClaim(letterId, "initial")} />;
  }

  const { letter, lease } = claim.data;
  const emotionTags = nonNullTags(letter.emotionTags);
  const situationTags = nonNullTags(letter.situationTags);

  async function handleRelease() {
    setReleaseError(null);
    try {
      await releaseLetter(letter.id);
      router.push("/reply");
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      // A lease that already ended has nothing to release.
      if (failure instanceof ApiError && (failure.status === 404 || failure.status === 409)) {
        router.push("/reply");
        return;
      }
      setReleaseError(failure);
    }
  }

  return (
    <section className="mx-auto max-w-3xl py-2">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/60 pb-4">
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("reply.title")}
          </h1>
          <p className="mt-1 text-xs text-muted-foreground">{t("reply.writingPaceNote")}</p>
        </div>

        <div className="flex flex-wrap items-center gap-3">
          {leaseEnded ? (
            <StatusBadge tone="warning">{t("reply.leaseExpiredTitle")}</StatusBadge>
          ) : (
            <LeaseStatus letterId={letter.id} lease={lease} onEnded={() => setLeaseEnded(true)} />
          )}
          <form action={handleRelease}>
            <input type="hidden" name="letterId" value={letter.id} />
            <SubmitButton variant="ghost">{t("reply.skipClaim")}</SubmitButton>
          </form>
        </div>
      </div>
      {releaseError || reclaimError ? (
        <p role="alert" className="mt-3 text-sm font-semibold text-danger">
          {t(errorKey(releaseError ?? reclaimError))}
        </p>
      ) : null}

      {leaseEnded ? (
        <LeaseExpiredPanel reclaiming={reclaiming} onReclaim={() => void runClaim(letter.id, "refresh")} />
      ) : null}

      <article className="mt-6 stationery-paper p-6 sm:p-8">
        <div className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-3">
          <StatusBadge tone="neutral">{t(`replyType.${letter.desiredReplyType}`)}</StatusBadge>
          {emotionTags.map((tag) => (
            <span key={tag} className="text-xs font-medium text-muted-foreground">
              #{formatTag(tag, t)}
            </span>
          ))}
          {situationTags.length > 0 && (
            <span className="text-xs text-muted-foreground hidden sm:inline">
              · {situationTags.map((tag) => formatTag(tag, t)).join(", ")}
            </span>
          )}
        </div>

        <TranslatedContentBox
          className="mt-5"
          originalText={letter.processedText}
          targetType="LETTER"
          targetId={letter.id}
          targetLocale={uiLocale}
          scope="user"
          translationEnabled={translationEnabled}
          testId="reply-compose-letter-translation"
        />
      </article>

      <div className="mt-5 rounded-2xl border border-border/80 bg-surface/70 p-4 sm:p-5 text-xs sm:text-sm leading-relaxed text-muted-foreground shadow-2xs backdrop-blur-xs flex items-start gap-3">
        <HeartHandshake className="h-4 w-4 text-accent shrink-0 mt-0.5" aria-hidden="true" />
        <p>{t("reply.guidance")}</p>
      </div>

      <div className="mt-6">
        <ReplyComposer
          letterId={letter.id}
          locale={locale}
          disabled={leaseEnded}
          onLeaseRequired={() => setLeaseEnded(true)}
          onStartOver={() => runClaim(letter.id, "refresh")}
          labels={{
            coach: t("reply.coach"),
            coachSuggestions: t("reply.coachSuggestions"),
            finalReply: t("reply.final"),
            flags: t("reply.flags"),
            placeholder: t("reply.placeholder"),
            send: t("reply.send"),
            startOver: t("reply.startOver"),
            yourReply: t("reply.yourReply"),
            draftEncouragement: t("reply.draftEncouragement"),
            aiHint: t("reply.aiHint"),
            coachEditableNote: t("reply.coachEditableNote")
          }}
        />
      </div>
    </section>
  );
}

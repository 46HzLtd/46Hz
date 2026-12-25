import Link from "next/link";
import { Clock, MessageCircleHeart, Sparkles } from "lucide-react";
import type { LetterPool, LetterStatus, MaskState, ReplyType, RiskLevel } from "@/lib/api/types.gen";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { formatTag } from "@/lib/i18n/translator";
import { isWithheldFromPeers, maskedNoticeKey, riskTone, shouldMaskLetterContent } from "@/lib/routing";
import { excerpt, formatDate, nonNullTags } from "@/lib/utils";
import { StatusBadge } from "@/components/ui/status-badge";

export function LetterCard({
  letter,
  href,
  mode = "writer",
  isResonanceRecommended = false,
  counselorReplied = false,
  resonanceReason,
  expandedMaxReplies = BUILD_DEFAULTS.resonance.expandedMaxReplies,
  locale = "ko_KR",
  t = (key: string) => key
}: {
  letter: {
    id: string;
    // null when the server masked the letter
    processedText: string | null;
    emotionTags: readonly (string | null)[] | null;
    situationTags: readonly (string | null)[] | null;
    desiredReplyType: ReplyType;
    riskLevel: RiskLevel;
    status: LetterStatus;
    maxReplies?: number;
    replies?: number | ReadonlyArray<unknown>;
    _count?: { replies: number };
    createdAt: Date | string;
    /** Server-side masking flag (inbox); masked cards show no text and no resonance count. */
    masked?: boolean;
    /** `COUNSELOR`: a letter of someone aged 14 to 17, answered by counselors (no peer resonance); absent = `PEER`. */
    pool?: LetterPool | null;
    /** `PENDING`: waiting for the local PII model to finish masking; absent = `FULL`. */
    maskState?: MaskState | null;
    /** Staff only: the screen found it HIGH or BLOCKED and no staff member has decided on it yet. */
    needsReview?: boolean | null;
  };
  href: string;
  mode?: "writer" | "responder" | "admin";
  isResonanceRecommended?: boolean;
  /** A counselor's reply to this letter has been delivered (the writer's inbox). */
  counselorReplied?: boolean;
  resonanceReason?: string;
  /** Live `config.resonance.expandedMaxReplies` (v0.2.2 hard-coded 15); the build default until passed. */
  expandedMaxReplies?: number;
  /** UI locale for dates. */
  locale?: string;
  t?: (key: string, replacements?: Record<string, string>) => string;
}) {
  const maskContent = mode !== "admin" && (letter.masked === true || shouldMaskLetterContent(letter));
  const pendingMasking = letter.maskState === "PENDING";
  // A masked letter still waiting for review has not been routed away from peers (yet): it says that it waits; a
  // counselor-pool letter says a counselor reads it (never the peer or moderation wording).
  const preview = maskContent
    ? t(maskedNoticeKey(letter.status, letter.pool))
    : pendingMasking
      ? t("letter.maskingPendingNotice")
      : excerpt(letter.processedText ?? "");

  const emotionTags = nonNullTags(letter.emotionTags);
  const situationTags = nonNullTags(letter.situationTags);
  const replyCount = typeof letter.replies === "number" ? letter.replies : letter._count?.replies;
  const counselorPool = letter.pool === "COUNSELOR";

  return (
    <Link
      href={href}
      className={`group block rounded-2xl border bg-surface p-5 shadow-xs transition-all duration-200 hover:-translate-y-0.5 hover:shadow-tactile active:scale-[0.99] ${
        isResonanceRecommended
          ? "border-accent/40 ring-1 ring-accent/15 bg-gradient-to-b from-surface to-accent/[0.03]"
          : "border-border/85 hover:border-accent/40"
      }`}
    >
      {/* Top Header: Metadata & Badges */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          {isResonanceRecommended && (
            <span className="inline-flex items-center gap-1 rounded-full bg-gradient-to-r from-accent/20 to-teal-500/20 border border-accent/40 px-2.5 py-0.5 text-2xs font-semibold text-accent shadow-2xs">
              <Sparkles className="h-3 w-3 text-accent" aria-hidden="true" />
              <span>{t("reply.aiResonanceBadge")}</span>
            </span>
          )}
          {/* What the safety check found is for staff: a writer or a replier never sees a letter marked with it. */}
          <StatusBadge tone={letter.status === "APPROVED" ? "good" : "neutral"}>
            {t(mode === "admin" ? `status.${letter.status}` : `letter.status.${letter.status}`)}
          </StatusBadge>
          {mode === "admin" ? (
            <StatusBadge tone={riskTone(letter.riskLevel)}>{t(`status.${letter.riskLevel}`)}</StatusBadge>
          ) : null}
          {mode === "admin" && letter.needsReview ? (
            <StatusBadge tone="danger">{t("admin.badgeUnreviewed")}</StatusBadge>
          ) : null}
          {mode === "admin" && isWithheldFromPeers(letter) ? (
            <StatusBadge tone="warning">{t("admin.badgeWithheld")}</StatusBadge>
          ) : null}
          {pendingMasking ? (
            <StatusBadge tone="warning">{t("letter.maskingPending")}</StatusBadge>
          ) : null}
          {counselorPool ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-accent/30 bg-accent/10 px-2.5 py-0.5 text-2xs font-semibold text-accent">
              <MessageCircleHeart className="h-3 w-3" aria-hidden="true" />
              <span>{mode === "admin" ? t("admin.pool.COUNSELOR") : t("letter.counselorPoolBadge")}</span>
            </span>
          ) : null}
          {counselorReplied ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-0.5 text-2xs font-semibold text-emerald-700 dark:text-emerald-300">
              <span>{t("letter.counselorReplyBadge")}</span>
            </span>
          ) : null}
          {letter.maxReplies && !counselorPool ? (
            <span className="inline-flex items-center gap-1 rounded-full bg-accent/10 px-2.5 py-0.5 text-2xs font-medium text-accent">
              <Sparkles className="h-3 w-3" aria-hidden="true" />
              <span>
                {letter.maxReplies >= expandedMaxReplies
                  ? t("resonance.expandedBadge", { max: String(letter.maxReplies) })
                  : t("resonance.seventhBadge", { max: String(letter.maxReplies) })}
              </span>
            </span>
          ) : null}
        </div>

        <div className="flex items-center gap-1 text-xs text-muted-foreground">
          <Clock className="h-3.5 w-3.5 opacity-70" aria-hidden="true" />
          <time dateTime={new Date(letter.createdAt).toISOString()}>{formatDate(letter.createdAt, locale)}</time>
        </div>
      </div>

      {/* Preview Text */}
      <p className="mt-3.5 font-letter text-sm leading-relaxed text-foreground/90 font-normal line-clamp-3 break-words">
        {preview}
      </p>

      {/* AI Resonance Match Reason */}
      {isResonanceRecommended && resonanceReason ? (
        <div className="mt-2.5 flex items-center gap-1.5 rounded-lg border border-accent/20 bg-accent/5 px-2.5 py-1 text-xs text-accent">
          <Sparkles className="h-3 w-3 shrink-0" aria-hidden="true" />
          <span className="font-sans text-2xs font-medium leading-tight">{resonanceReason}</span>
        </div>
      ) : null}

      {/* Footer: Desired Reply Type & Emotional Tags */}
      <div className="mt-4 flex flex-wrap items-center justify-between gap-2 border-t border-border/60 pt-3 text-xs">
        <div className="flex flex-wrap items-center gap-1.5 text-muted-foreground">
          <span className="inline-flex items-center rounded-md bg-muted/60 px-2 py-0.5 font-medium text-foreground/80">
            {t(`replyType.${letter.desiredReplyType}`)}
          </span>
          {emotionTags.length > 0 && (
            <span className="text-muted-foreground">
              {emotionTags.map((tag) => `#${formatTag(tag, t)}`).join(" ")}
            </span>
          )}
          {mode !== "writer" && situationTags.length > 0 && (
            <span className="text-muted-foreground hidden sm:inline">
              · {situationTags.map((tag) => formatTag(tag, t)).join(", ")}
            </span>
          )}
        </div>

        {replyCount !== undefined && !maskContent && (
          <span className="inline-flex items-center gap-1 text-xs font-medium text-accent">
            <MessageCircleHeart className="h-3.5 w-3.5" aria-hidden="true" />
            <span aria-hidden="true">{replyCount}</span>
            <span className="sr-only">{t("letter.replyCountLabel", { count: String(replyCount) })}</span>
          </span>
        )}
      </div>
    </Link>
  );
}

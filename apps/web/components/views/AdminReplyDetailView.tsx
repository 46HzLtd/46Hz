"use client";

import { useEffect, useRef, useState } from "react";
import { Ban, Calendar, CheckCircle2, FileText, Mail, ShieldAlert, Sparkles, User } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { ModerationSelect, type ModerationOption } from "@/components/moderation-select";
import { RestoreFalsePositiveForm } from "@/components/restore-false-positive-form";
import { fieldErrorCode } from "@/components/staff-form-fields";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { TrustScoreForm } from "@/components/trust-score-form";
import { riskLabelKey } from "@/components/views/AdminRepliesView";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { NotFoundView } from "@/components/ui/not-found-view";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey, isNotFoundError } from "@/lib/api/client";
import { getAdminReply, moderate } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { ModerateResponse, ReplyStatus, RiskLevel } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { useRouteParam } from "@/lib/route-param";
import { dismissLiveAlert } from "@/lib/live-alerts";
import { replyApprovalNeedsLowerRisk, riskTone } from "@/lib/routing";
import { formatDate } from "@/lib/utils";

/**
 * `/admin/replies/[id]` — coached + raw reply with the letter context, the automatic screen's result and the
 * moderation decision. A reply screened HIGH is approved only with a lower risk level chosen here; a BLOCKED one is
 * already rejected and comes back only through its own form, with a reason. The writer's trust score can be put right
 * here too.
 */
export function AdminReplyDetailView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const id = useRouteParam("admin/replies");
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.replyReviewTitle"));
  const { config, publicConfig } = useConfig();
  const { staffReasonMax } = config.validation;
  const translationEnabled = publicConfig?.ai?.translation === true;
  const handleAuthError = useAuthErrorHandler();
  const ready = guard.status === "ready";
  const replyId = id.status === "ready" ? id.value : null;
  const detail = useApiQuery(
    ready && replyId ? `admin-reply:${replyId}` : null,
    (signal) => getAdminReply(replyId as string, { signal }),
    { auth: "staff" }
  );
  const [moderationError, setModerationError] = useState<unknown>(null);
  const [spamRejecting, setSpamRejecting] = useState(false);
  // What a restore did, said in words: the form it came from is gone, so the focus goes here.
  const [outcome, setOutcome] = useState<{ replyId: string; text: string } | null>(null);
  const outcomeRef = useRef<HTMLParagraphElement>(null);
  // Opened here: its crisis alert has done its work.
  const openedId = detail.data?.id;
  useEffect(() => {
    if (openedId) dismissLiveAlert("REPLY", openedId);
  }, [openedId]);

  if (!ready) return <GuardFallback guard={guard} />;
  if (id.status === "missing") return <NotFoundView />;
  if (detail.error && !detail.data) {
    return isNotFoundError(detail.error) ? (
      <NotFoundView />
    ) : (
      <ErrorPanel error={detail.error} onRetry={() => void detail.refetch()} />
    );
  }
  const reply = detail.data;
  if (!reply || reply.id !== replyId) return <PageSkeleton />;

  const allOptions: Record<ReplyStatus, ModerationOption> = {
    PENDING: { value: "PENDING", label: t("admin.statusPending"), tone: "warning" },
    APPROVED: { value: "APPROVED", label: t("admin.replyStatusApproved"), tone: "good" },
    REJECTED: { value: "REJECTED", label: t("admin.statusRejected"), tone: "danger" }
  };
  const statusOptions = (Object.keys(allOptions) as ReplyStatus[])
    .filter((status) => status === reply.status || reply.allowedStatusTransitions.includes(status))
    .map((status) => allOptions[status]);
  const canRejectAsSpam = reply.allowedStatusTransitions.includes("REJECTED");
  const responderTrustScore = reply.responderTrustScore ?? 50;
  // A HIGH reply waits: it is approved only with a lower risk level, chosen here (hz-server refuses anything else).
  const needsLowerRisk = replyApprovalNeedsLowerRisk(reply.riskLevel) && reply.status === "PENDING";
  const lowerRiskOptions: ModerationOption[] = [
    { value: "HIGH", label: t("admin.replyKeepHighRisk"), tone: "danger" },
    { value: "SENSITIVE", label: t("admin.riskSensitive"), tone: "warning" },
    { value: "NORMAL", label: t("admin.riskNormal"), tone: "good" }
  ];

  async function handleModerate(formData: FormData) {
    setModerationError(null);
    const status = String(formData.get("status") ?? reply!.status);
    const picked = String(formData.get("riskLevel") ?? "");
    // Only a risk the moderator lowered is sent, and never with a rejection (a rejected reply keeps the screen's
    // risk); without one the decision keeps the plain status, as before.
    const riskLevel =
      needsLowerRisk && status !== "REJECTED" && (picked === "NORMAL" || picked === "SENSITIVE")
        ? (picked as RiskLevel)
        : undefined;
    try {
      await moderate({
        targetType: "REPLY",
        targetId: reply!.id,
        status,
        ...(riskLevel ? { riskLevel } : {}),
        reason: String(formData.get("reason") ?? "").trim() || null
      });
      await detail.refetch();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setModerationError(failure);
    }
  }

  async function handleRejectAsSpam() {
    if (spamRejecting) return;
    setModerationError(null);
    setSpamRejecting(true);
    try {
      await moderate({
        targetType: "REPLY",
        targetId: reply!.id,
        status: "REJECTED",
        spam: true
      });
      await detail.refetch();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setModerationError(failure);
    } finally {
      setSpamRejecting(false);
    }
  }

  async function handleRestored(result: ModerateResponse) {
    await detail.refetch();
    setOutcome({
      replyId: reply!.id,
      text: result.deliveredAt
        ? t("admin.replyOutcomeRestored", { time: formatDate(result.deliveredAt, locale) })
        : t("admin.letterOutcomeSaved")
    });
    requestAnimationFrame(() => outcomeRef.current?.focus());
  }

  const moderationMessage = moderationError
    ? fieldErrorCode(moderationError, "riskLevel")
      ? t("admin.replyLowerRiskRequired")
      : t(errorKey(moderationError))
    : null;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("admin.replyReviewTitle")}
          </h1>
          <p className="mt-1 text-xs text-muted-foreground font-mono">{t("admin.idPrefix", { id: reply.id })}</p>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {outcome?.replyId === reply.id ? (
        <p
          ref={outcomeRef}
          role="status"
          tabIndex={-1}
          data-testid="reply-outcome"
          className="animate-entry mb-6 flex items-start gap-2 rounded-xl border border-accent/30 bg-accent/10 px-4 py-3 text-sm font-semibold text-foreground"
        >
          <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
          <span>{outcome.text}</span>
        </p>
      ) : null}

      <div className="grid gap-6 lg:grid-cols-[1.1fr_0.9fr]">
        <article className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft">
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/50 pb-4">
            <div className="flex flex-wrap items-center gap-2">
              <StatusBadge>{t(`status.${reply.status}`)}</StatusBadge>
              <StatusBadge tone={riskTone(reply.riskLevel)}>
                {t("admin.replyRiskLabel")}: {reply.riskLevel ? t(riskLabelKey(reply.riskLevel)) : t("admin.replyRiskNone")}
              </StatusBadge>
              <span className="text-xs text-muted-foreground flex items-center gap-1">
                <Calendar className="h-3 w-3" aria-hidden="true" />
                <time dateTime={new Date(reply.createdAt).toISOString()}>{formatDate(reply.createdAt, locale)}</time>
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
              <User className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
              <span className="font-medium text-foreground">{reply.responderHandle || t("admin.anonymousFallback")}</span>
              <span className="rounded bg-muted px-1.5 py-0.5 text-3xs font-mono">
                {t("admin.trustScorePrefix")} {responderTrustScore}
              </span>
              {responderTrustScore < 30 ? (
                <StatusBadge tone="warning" data-testid="low-trust-badge">
                  {t("admin.lowTrustBadge", { score: String(responderTrustScore) })}
                </StatusBadge>
              ) : null}
            </div>
          </div>

          <div className="mt-6">
            <h2 className="text-sm font-bold text-foreground flex items-center gap-1.5">
              <Sparkles className="h-4 w-4 text-accent" aria-hidden="true" />
              {t("admin.coachedReplySection")}
            </h2>
            <TranslatedContentBox
              className="mt-2.5"
              variant="card"
              compact
              originalText={reply.coachedText}
              initialTranslation={reply.koreanTranslation}
              targetType="REPLY"
              targetId={reply.id}
              targetLocale="ko_KR"
              scope="admin"
              translationEnabled={translationEnabled}
              autoBadge={Boolean(reply.koreanTranslation)}
              testId="admin-reply-coached-translation"
            />
          </div>

          <div className="mt-6">
            <h2 className="text-sm font-bold text-foreground flex items-center gap-1.5">
              <FileText className="h-4 w-4 text-muted-foreground" aria-hidden="true" />
              {t("admin.rawReplySection")}
            </h2>
            <div className="mt-2.5 font-letter rounded-xl border border-border/60 bg-muted/40 p-4 text-xs leading-relaxed text-muted-foreground whitespace-pre-wrap break-words">
              {reply.rawText}
            </div>
          </div>

          <div className="mt-6">
            <h2 className="text-sm font-bold text-foreground flex items-center gap-1.5">
              <Mail className="h-4 w-4 text-accent" aria-hidden="true" />
              {t("admin.letterContextSection")}
            </h2>
            <TranslatedContentBox
              className="mt-2.5"
              variant="card"
              compact
              originalText={reply.letterProcessedText ?? ""}
              initialTranslation={reply.letterKoreanTranslation}
              targetType="LETTER"
              targetId={reply.letterId}
              targetLocale="ko_KR"
              scope="admin"
              translationEnabled={translationEnabled}
              autoBadge={Boolean(reply.letterKoreanTranslation)}
              testId="admin-reply-letter-translation"
            />
          </div>
        </article>

        <div className="space-y-5">
          <form
            key={`moderate-${reply.status}-${reply.riskLevel ?? ""}`}
            action={handleModerate}
            className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft"
          >
            <h2 className="text-base font-bold text-foreground">{t("admin.replyModerationTitle")}</h2>
            <p className="mt-1 text-xs text-muted-foreground">{t("admin.replyModerationDesc")}</p>
            {needsLowerRisk || reply.riskLevel === "BLOCKED" ? (
              <p
                role="note"
                className="mt-3 flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 p-3 text-xs leading-relaxed text-rose-800 dark:text-rose-300"
              >
                <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                <span>{t(reply.riskLevel === "BLOCKED" ? "admin.replyBlockedNotice" : "admin.replyHighRiskNotice")}</span>
              </p>
            ) : null}

            <input type="hidden" name="replyId" value={reply.id} />

            <div className="mt-4 space-y-3.5">
              <div>
                <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="status">
                  {t("admin.statusSelectLabel")}
                </label>
                <ModerationSelect
                  id="status"
                  name="status"
                  defaultValue={reply.status}
                  options={statusOptions}
                  ariaLabel={t("admin.statusSelectLabel")}
                />
              </div>

              {needsLowerRisk ? (
                <div>
                  <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="riskLevel">
                    {t("admin.replyApproveRiskLabel")}
                  </label>
                  <ModerationSelect
                    id="riskLevel"
                    name="riskLevel"
                    defaultValue="HIGH"
                    options={lowerRiskOptions}
                    ariaLabel={t("admin.replyApproveRiskLabel")}
                  />
                </div>
              ) : null}

              <div>
                <label className="text-xs font-semibold text-foreground" htmlFor="reason">
                  {t("admin.reasonLabel")}
                </label>
                <textarea
                  id="reason"
                  name="reason"
                  rows={3}
                  maxLength={staffReasonMax}
                  placeholder={t("admin.replyReasonPlaceholder")}
                  className="mt-1.5 w-full rounded-xl border border-input bg-background p-3 text-xs transition-colors focus:border-accent"
                />
              </div>
            </div>

            {moderationMessage ? (
              <p role="alert" className="mt-4 text-xs font-semibold text-danger">
                {moderationMessage}
              </p>
            ) : null}

            <div className="mt-5 flex flex-wrap items-center gap-2.5">
              <SubmitButton>{t("admin.saveModeration")}</SubmitButton>
              {canRejectAsSpam ? (
                <button
                  type="button"
                  data-testid="reject-as-spam-button"
                  disabled={spamRejecting}
                  aria-busy={spamRejecting}
                  onClick={() => void handleRejectAsSpam()}
                  className={buttonVariants("secondary")}
                >
                  <Ban className="h-4 w-4 text-danger" aria-hidden="true" />
                  <span>{t("admin.rejectAsSpamButton")}</span>
                </button>
              ) : null}
            </div>
          </form>

          {reply.status === "REJECTED" && reply.riskLevel === "BLOCKED" ? (
            <RestoreFalsePositiveForm
              key={`restore-${reply.id}`}
              targetType="REPLY"
              targetId={reply.id}
              risks={lowerRiskOptions.filter((option) => option.value !== "HIGH")}
              onRestored={handleRestored}
            />
          ) : null}

          {reply.fromCounselor ? null : (
            <TrustScoreForm
              key={`trust-${reply.id}`}
              targetType="REPLY"
              targetId={reply.id}
              score={responderTrustScore}
              onCorrected={detail.refetch}
            />
          )}
        </div>
      </div>
    </section>
  );
}

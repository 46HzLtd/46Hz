"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { ArrowLeft, Ban, Calendar, CheckCircle2, FileText, RotateCcw, ShieldAlert, Sparkles, Tag, User } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { ModerationSelect, type ModerationOption } from "@/components/moderation-select";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { NotFoundView } from "@/components/ui/not-found-view";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { fieldErrorCode } from "@/components/staff-form-fields";
import { errorKey, isNotFoundError } from "@/lib/api/client";
import { getAdminLetter, moderate, overrideLetterRisk } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { AdminLetterDetail, LetterStatus, ModerateResponse, RiskLevel } from "@/lib/api/types.gen";
import { RiskLevelValues } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { formatTag } from "@/lib/i18n/translator";
import { useI18n } from "@/lib/i18n/context";
import { dismissLiveAlert } from "@/lib/live-alerts";
import { isWithheldFromPeers, letterApprovalNeedsNormalRisk, riskTone } from "@/lib/routing";
import { usePageTitle } from "@/lib/use-page-title";
import { useRouteParam } from "@/lib/route-param";
import { formatDate, nonNullTags } from "@/lib/utils";

type TranslateFn = (key: string, values?: Record<string, string>) => string;

export function letterStatusOptions(t: TranslateFn): Record<LetterStatus, ModerationOption> {
  return {
    DRAFT: { value: "DRAFT", label: t("status.DRAFT"), tone: "neutral" },
    PENDING: { value: "PENDING", label: t("admin.statusPending"), tone: "warning" },
    APPROVED: { value: "APPROVED", label: t("admin.statusApproved"), tone: "good" },
    REJECTED: { value: "REJECTED", label: t("admin.statusRejected"), tone: "danger" },
    ROUTED_TO_SUPPORT: { value: "ROUTED_TO_SUPPORT", label: t("admin.statusRoutedSupport"), tone: "neutral" }
  };
}

export function riskOptions(t: TranslateFn): ModerationOption[] {
  const tones: Record<RiskLevel, ModerationOption["tone"]> = {
    NORMAL: "good",
    SENSITIVE: "warning",
    HIGH: "danger",
    BLOCKED: "danger"
  };
  const labels: Record<RiskLevel, string> = {
    NORMAL: "admin.riskNormal",
    SENSITIVE: "admin.riskSensitive",
    HIGH: "admin.riskHigh",
    BLOCKED: "admin.riskBlocked"
  };
  return RiskLevelValues.map((value) => ({ value, label: t(labels[value]), tone: tones[value] }));
}

const NOTE = "mt-3 rounded-xl border p-3 text-xs leading-relaxed";
const NOTE_INFO = `${NOTE} border-accent/25 bg-accent/5 text-foreground/85`;
const NOTE_WARNING = `${NOTE} border-amber-500/30 bg-amber-500/10 text-amber-800 dark:text-amber-300`;
const NOTE_DANGER = `${NOTE} border-rose-500/30 bg-rose-500/10 text-rose-800 dark:text-rose-300`;
const RISK_PROBLEM_ID = "letter-risk-problem";

/**
 * The decision about one letter. Approving a peer letter is the promise that the people who reply will see it, and they
 * see it only at NORMAL (hz-server refuses anything else). So choosing "approve" for a letter held at SENSITIVE, which
 * is how every letter waits while no AI is configured, chooses NORMAL with it and says so; a letter found HIGH or
 * BLOCKED is never lowered on its own: the moderator has to name NORMAL. Everything is kept when the save fails.
 */
function LetterDecisionForm({
  letter,
  statusOptions,
  risks,
  reasonMax,
  onDecided
}: {
  letter: AdminLetterDetail;
  statusOptions: ModerationOption[];
  risks: ModerationOption[];
  reasonMax: number;
  onDecided: (result: ModerateResponse) => Promise<void>;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [status, setStatus] = useState<LetterStatus>(letter.status);
  const [risk, setRisk] = useState<RiskLevel>(letter.riskLevel);
  const [lowered, setLowered] = useState(false);
  const [riskRefused, setRiskRefused] = useState(false);
  const [reason, setReason] = useState("");
  const [saving, setSaving] = useState<"decision" | "spam" | null>(null);
  const [error, setError] = useState<unknown>(null);

  const approving = status === "APPROVED" && letter.status !== "APPROVED";
  const unseen = status === "APPROVED" && letterApprovalNeedsNormalRisk(letter.pool, risk);
  const canRejectAsSpam = letter.allowedStatusTransitions.includes("REJECTED");

  function pickStatus(next: LetterStatus) {
    setStatus(next);
    setRiskRefused(false);
    const lowers =
      next === "APPROVED" &&
      letter.status !== "APPROVED" &&
      risk === "SENSITIVE" &&
      letterApprovalNeedsNormalRisk(letter.pool, risk);
    if (lowers) setRisk("NORMAL");
    else if (lowered && next !== "APPROVED") setRisk(letter.riskLevel);
    else return;
    setLowered(lowers);
  }

  function pickRisk(next: RiskLevel) {
    setRisk(next);
    setLowered(false);
    setRiskRefused(false);
  }

  function refuseRisk() {
    setRiskRefused(true);
    document.getElementById("riskLevel")?.focus();
  }

  async function decide(kind: "decision" | "spam") {
    if (saving) return;
    setError(null);
    if (kind === "decision" && approving && unseen) {
      refuseRisk();
      return;
    }
    setSaving(kind);
    try {
      const result = await moderate(
        kind === "spam"
          ? {
              targetType: "LETTER",
              targetId: letter.id,
              action: "MODERATE",
              status: "REJECTED",
              riskLevel: letter.riskLevel,
              spam: true
            }
          : {
              targetType: "LETTER",
              targetId: letter.id,
              action: "MODERATE",
              status,
              riskLevel: risk,
              reason: reason.trim() || null
            }
      );
      setReason("");
      await onDecided(result);
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      if (fieldErrorCode(failure, "riskLevel") === "required") refuseRisk();
      else setError(failure);
    } finally {
      setSaving(null);
    }
  }

  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void decide("decision");
      }}
      className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft"
    >
      <h2 className="text-base font-bold text-foreground">{t("admin.moderationDecisionTitle")}</h2>
      <p className="mt-1 text-xs text-muted-foreground">{t("admin.moderationDecisionDesc")}</p>
      {letter.needsReview ? (
        <p role="note" data-testid="letter-needs-review" className={NOTE_DANGER}>
          {t("admin.letterNeedsReviewNote")}
        </p>
      ) : null}
      {isWithheldFromPeers(letter) ? (
        <p role="note" data-testid="letter-withheld" className={NOTE_WARNING}>
          {t("admin.letterWithheldNote")}
        </p>
      ) : null}

      <div className="mt-4 space-y-3.5">
        <div>
          <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="status">
            {t("admin.statusSelectLabel")}
          </label>
          <ModerationSelect
            id="status"
            name="status"
            value={status}
            onChange={(next) => pickStatus(next as LetterStatus)}
            options={statusOptions}
            ariaLabel={t("admin.statusSelectLabel")}
          />
        </div>

        <div>
          <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="riskLevel">
            {t("admin.riskLevelSelectLabel")}
          </label>
          <ModerationSelect
            id="riskLevel"
            name="riskLevel"
            value={risk}
            onChange={(next) => pickRisk(next as RiskLevel)}
            options={risks}
            ariaLabel={t("admin.riskLevelSelectLabel")}
            ariaDescribedBy={lowered || unseen ? RISK_PROBLEM_ID : undefined}
            invalid={riskRefused}
          />
          {/* Mounted with the form, so that what a choice changes is read out. */}
          <div id={RISK_PROBLEM_ID} role={riskRefused ? "alert" : "status"} data-testid="letter-risk-note">
            {lowered ? (
              <p className={NOTE_INFO}>{t("admin.letterApproveLoweredNote")}</p>
            ) : approving && unseen ? (
              <p className={riskRefused ? NOTE_DANGER : NOTE_WARNING}>{t("admin.letterApproveNeedsNormal")}</p>
            ) : unseen && risk !== letter.riskLevel ? (
              <p className={NOTE_WARNING}>{t("admin.letterWillBeWithheldNote")}</p>
            ) : null}
          </div>
        </div>

        <div>
          <label className="text-xs font-semibold text-foreground" htmlFor="reason">
            {t("admin.reasonLabel")}
          </label>
          <textarea
            id="reason"
            name="reason"
            rows={3}
            maxLength={reasonMax}
            value={reason}
            onChange={(event) => setReason(event.target.value)}
            placeholder={t("admin.reasonPlaceholder")}
            className="mt-1.5 w-full rounded-xl border border-input bg-background p-3 text-xs transition-colors focus:border-accent"
          />
        </div>
      </div>

      {error ? (
        <p role="alert" className="mt-4 text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}

      <div className="mt-5 flex flex-wrap items-center gap-2.5">
        <SubmitButton pending={saving === "decision"} disabled={saving !== null}>
          {t("admin.saveModeration")}
        </SubmitButton>
        {canRejectAsSpam ? (
          <button
            type="button"
            data-testid="reject-as-spam-button"
            disabled={saving !== null}
            aria-busy={saving === "spam"}
            onClick={() => void decide("spam")}
            className={buttonVariants("secondary")}
          >
            <Ban className="h-4 w-4 text-danger" aria-hidden="true" />
            <span>{t("admin.rejectAsSpamButton")}</span>
          </button>
        ) : null}
      </div>
    </form>
  );
}

/** `/admin/letters/[id]` — full letter (raw + processed) with the moderation decision and quick risk override. */
export function AdminLetterDetailView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const id = useRouteParam("admin/letters");
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.letterReviewTitle"));
  const { config, publicConfig } = useConfig();
  const { staffReasonMax } = config.validation;
  const translationEnabled = publicConfig?.ai?.translation === true;
  const handleAuthError = useAuthErrorHandler();
  const ready = guard.status === "ready";
  const letterId = id.status === "ready" ? id.value : null;
  const detail = useApiQuery(
    ready && letterId ? `admin-letter:${letterId}` : null,
    (signal) => getAdminLetter(letterId as string, { signal }),
    { auth: "staff" }
  );
  const [overrideError, setOverrideError] = useState<unknown>(null);
  const [restoreError, setRestoreError] = useState<string | null>(null);
  const [restoring, setRestoring] = useState(false);
  // What the last saved decision did, said in words: the badges alone do not tell whether anyone will see the letter.
  const [outcome, setOutcome] = useState<{ letterId: string; text: string } | null>(null);
  const outcomeRef = useRef<HTMLParagraphElement>(null);
  // Opened here: its crisis alert has done its work.
  const openedId = detail.data?.id;
  useEffect(() => {
    if (openedId) dismissLiveAlert("LETTER", openedId);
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
  const letter = detail.data;
  if (!letter || letter.id !== letterId) return <PageSkeleton />;

  const allStatus = letterStatusOptions(t);
  const statusOptions = (Object.keys(allStatus) as LetterStatus[])
    .filter((status) => status === letter.status || letter.allowedStatusTransitions.includes(status))
    .map((status) => allStatus[status]);
  const risks = riskOptions(t);
  // Only a counselor-pool letter may come back at SENSITIVE: at that risk the people who reply never see a peer letter.
  const restoreRisks = risks.filter(
    (option) =>
      option.value === "NORMAL" || (option.value === "SENSITIVE" && !letterApprovalNeedsNormalRisk(letter.pool, "SENSITIVE"))
  );
  const canRestoreFalsePositive = letter.status === "REJECTED" && letter.riskLevel === "BLOCKED";
  const authorTrustScore = letter.authorTrustScore ?? 50;
  const tags = [...nonNullTags(letter.emotionTags), ...nonNullTags(letter.situationTags)].map((tag) => formatTag(tag, t));

  /** Reloads the letter, says what the decision did and takes the focus there (the form it came from is new). */
  async function handleDecided(result: ModerateResponse) {
    await detail.refetch();
    const seen = result.status === "APPROVED" && result.riskLevel === "NORMAL" && letter!.pool !== "COUNSELOR";
    const unseen = isWithheldFromPeers({
      status: result.status as LetterStatus,
      riskLevel: result.riskLevel ?? letter!.riskLevel,
      pool: letter!.pool
    });
    setOutcome({
      letterId: letter!.id,
      text:
        seen && result.availableAt
          ? t("admin.letterOutcomeSeen", { time: formatDate(result.availableAt, locale) })
          : t(unseen ? "admin.letterOutcomeWithheld" : "admin.letterOutcomeSaved")
    });
    requestAnimationFrame(() => outcomeRef.current?.focus());
  }

  async function handleRestoreFalsePositive(formData: FormData) {
    if (restoring) return;
    const reason = String(formData.get("reason") ?? "").trim();
    if (reason.length < 2) {
      setRestoreError(t("admin.restoreFalsePositiveReasonRequired"));
      return;
    }
    setRestoreError(null);
    setRestoring(true);
    try {
      const result = await moderate({
        targetType: "LETTER",
        targetId: letter!.id,
        action: "RESTORE_FALSE_POSITIVE",
        riskLevel: String(formData.get("riskLevel") ?? "NORMAL") as RiskLevel,
        reason
      });
      await handleDecided(result);
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setRestoreError(t(errorKey(failure)));
    } finally {
      setRestoring(false);
    }
  }

  async function handleOverride(formData: FormData) {
    setOverrideError(null);
    try {
      const result = await overrideLetterRisk(letter!.id, {
        riskLevel: String(formData.get("riskLevel") ?? letter!.riskLevel) as RiskLevel
      });
      await handleDecided(result);
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setOverrideError(failure);
    }
  }

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("admin.letterReviewTitle")}
          </h1>
          <p className="mt-1 text-xs text-muted-foreground font-mono">{t("admin.idPrefix", { id: letter.id })}</p>
        </div>
        <Link href="/admin/letters" className={buttonVariants("secondary")}>
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          <span>{t("admin.backToLetters")}</span>
        </Link>
      </div>

      <AdminNav role={guard.role} />

      {outcome?.letterId === letter.id ? (
        <p
          ref={outcomeRef}
          role="status"
          tabIndex={-1}
          data-testid="letter-outcome"
          className="animate-entry mb-6 flex items-start gap-2 rounded-xl border border-accent/30 bg-accent/10 px-4 py-3 text-sm font-semibold text-foreground"
        >
          <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
          <span>{outcome.text}</span>
        </p>
      ) : null}

      <div className="grid gap-6 lg:grid-cols-[1.1fr_0.9fr]">
        <article className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft">
          <div className="flex flex-wrap items-center gap-2 border-b border-border/50 pb-4">
            <StatusBadge>{t(`status.${letter.status}`)}</StatusBadge>
            <StatusBadge tone={riskTone(letter.riskLevel)}>{t(`status.${letter.riskLevel}`)}</StatusBadge>
            {letter.needsReview ? <StatusBadge tone="danger">{t("admin.badgeUnreviewed")}</StatusBadge> : null}
            {isWithheldFromPeers(letter) ? <StatusBadge tone="warning">{t("admin.badgeWithheld")}</StatusBadge> : null}
            <StatusBadge tone="neutral">{t(`replyType.${letter.desiredReplyType}`)}</StatusBadge>
          </div>

          <dl className="mt-4 grid grid-cols-2 gap-3 rounded-xl border border-border/60 bg-muted/20 p-3.5 text-xs">
            <div>
              <dt className="font-semibold text-muted-foreground flex items-center gap-1.5">
                <User className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                {t("admin.authorLabel")}
              </dt>
              <dd className="mt-1 flex flex-wrap items-center gap-1.5 font-medium text-foreground">
                <span>
                  {letter.authorHandle || t("admin.anonymousFallback")}{" "}
                  {t("admin.trustScoreSuffix", { score: String(authorTrustScore) })}
                </span>
                {authorTrustScore < 30 ? (
                  <StatusBadge tone="warning" data-testid="low-trust-badge">
                    {t("admin.lowTrustBadge", { score: String(authorTrustScore) })}
                  </StatusBadge>
                ) : null}
              </dd>
            </div>
            <div>
              <dt className="font-semibold text-muted-foreground flex items-center gap-1.5">
                <Calendar className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                {t("admin.createdDateLabel")}
              </dt>
              <dd className="mt-1 font-medium text-foreground">
                <time dateTime={new Date(letter.createdAt).toISOString()}>{formatDate(letter.createdAt, locale)}</time>
              </dd>
            </div>
            <div className="col-span-2 pt-2 border-t border-border/40">
              <dt className="font-semibold text-muted-foreground flex items-center gap-1.5">
                <Tag className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                {t("admin.tagsLabel")}
              </dt>
              <dd className="mt-1 font-medium text-foreground">{tags.join(", ") || t("admin.noTags")}</dd>
            </div>
          </dl>

          <div className="mt-6">
            <h2 className="text-sm font-bold text-foreground flex items-center gap-1.5">
              <Sparkles className="h-4 w-4 text-accent" aria-hidden="true" />
              {t("admin.processedTextSection")}
            </h2>
            <TranslatedContentBox
              className="mt-2.5"
              variant="card"
              compact
              originalText={letter.processedText}
              initialTranslation={letter.koreanTranslation}
              targetType="LETTER"
              targetId={letter.id}
              targetLocale="ko_KR"
              scope="admin"
              translationEnabled={translationEnabled}
              autoBadge={Boolean(letter.koreanTranslation)}
              testId="admin-letter-processed-translation"
            />
          </div>

          <div className="mt-6">
            <h2 className="text-sm font-bold text-foreground flex items-center gap-1.5">
              <FileText className="h-4 w-4 text-muted-foreground" aria-hidden="true" />
              {t("admin.rawTextSection")}
            </h2>
            <div className="mt-2.5 font-letter rounded-xl border border-border/60 bg-muted/40 p-4 text-xs leading-relaxed text-muted-foreground whitespace-pre-wrap break-words">
              {letter.rawText}
            </div>
          </div>
        </article>

        <div className="space-y-5">
          <LetterDecisionForm
            key={`moderate-${letter.id}-${letter.status}-${letter.riskLevel}`}
            letter={letter}
            statusOptions={statusOptions}
            risks={risks}
            reasonMax={staffReasonMax}
            onDecided={handleDecided}
          />

          {canRestoreFalsePositive ? (
            <form
              key={`restore-${letter.id}`}
              data-testid="restore-false-positive-form"
              onSubmit={(event) => {
                event.preventDefault();
                void handleRestoreFalsePositive(new FormData(event.currentTarget));
              }}
              className="rounded-2xl border border-amber-500/45 bg-amber-500/8 p-6 shadow-soft"
            >
              <div className="flex items-center gap-2">
                <RotateCcw className="h-4 w-4 text-amber-700 dark:text-amber-300" aria-hidden="true" />
                <h3 className="text-sm font-bold text-foreground">{t("admin.restoreFalsePositiveTitle")}</h3>
              </div>
              <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.restoreFalsePositiveDesc")}</p>

              <div className="mt-4 space-y-3">
                {restoreRisks.length > 1 ? (
                  <div>
                    <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="restore-risk-level">
                      {t("admin.riskLevelSelectLabel")}
                    </label>
                    <ModerationSelect
                      id="restore-risk-level"
                      name="riskLevel"
                      defaultValue="NORMAL"
                      options={restoreRisks}
                      ariaLabel={t("admin.riskLevelSelectLabel")}
                    />
                  </div>
                ) : null}
                <div>
                  <label className="text-xs font-semibold text-foreground" htmlFor="restore-reason">
                    {t("admin.reasonLabel")}
                  </label>
                  <textarea
                    id="restore-reason"
                    name="reason"
                    rows={2}
                    required
                    maxLength={staffReasonMax}
                    placeholder={t("admin.reasonPlaceholder")}
                    className="mt-1.5 w-full rounded-xl border border-input bg-background p-3 text-xs transition-colors focus:border-accent"
                  />
                </div>
              </div>

              {restoreError ? (
                <p role="alert" className="mt-3 text-xs font-semibold text-danger">
                  {restoreError}
                </p>
              ) : null}

              <div className="mt-4">
                <SubmitButton pending={restoring} variant="primary">
                  {t("admin.restoreFalsePositiveButton")}
                </SubmitButton>
              </div>
            </form>
          ) : null}

          <form
            key={`override-${letter.riskLevel}`}
            action={handleOverride}
            className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft"
          >
            <div className="flex items-center gap-2">
              <ShieldAlert className="h-4 w-4 text-warning-text" aria-hidden="true" />
              <h3 className="text-sm font-bold text-foreground">{t("admin.quickRiskOverrideTitle")}</h3>
            </div>
            <p className="mt-1 text-xs text-muted-foreground">{t("admin.quickRiskOverrideDesc")}</p>

            <input type="hidden" name="letterId" value={letter.id} />

            <div className="mt-3">
              <ModerationSelect
                id="risk-override"
                name="riskLevel"
                defaultValue={letter.riskLevel}
                options={risks}
                ariaLabel={t("admin.quickRiskOverrideAria")}
              />
            </div>
            {overrideError ? (
              <p role="alert" className="mt-3 text-xs font-semibold text-danger">
                {t(errorKey(overrideError))}
              </p>
            ) : null}
            <div className="mt-4">
              <SubmitButton variant="secondary">{t("admin.riskOverrideButton")}</SubmitButton>
            </div>
          </form>
        </div>
      </div>
    </section>
  );
}

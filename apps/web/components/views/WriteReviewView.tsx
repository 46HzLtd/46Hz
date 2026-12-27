"use client";

import { useState } from "react";
import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import { AlertCircle, ArrowLeft } from "lucide-react";
import { OperatorTrustCard } from "@/components/operator-trust-card";
import { OriginNotice } from "@/components/origin-notice";
import { ReadingHours } from "@/components/reading-hours";
import { ReviewEditor } from "@/components/review-editor";
import { TranslatedContentBox } from "@/components/translated-content-box";
import { StatusBadge } from "@/components/ui/status-badge";
import { buttonVariants } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey, isNotFoundError } from "@/lib/api/client";
import { cancelLetterDraft, confirmLetter, getLetterDraft } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { useConsentGiven, useRequireUser, withoutConsentError } from "@/lib/guards";
import { formatTag } from "@/lib/i18n/translator";
import { useI18n } from "@/lib/i18n/context";
import { formatLetterLengthError, validateLetterLength } from "@/lib/letter-validation";
import { useHeadingFocus, usePageTitle } from "@/lib/use-page-title";
import { shouldShowSupportResources } from "@/lib/routing";
import { forgetUnsentLetter } from "@/lib/unsent-letter";
import { nonNullTags } from "@/lib/utils";

function NoDraftPanel() {
  const { t } = useI18n();
  const headingRef = useHeadingFocus();
  return (
    <section className="mx-auto max-w-xl rounded-2xl border border-border/80 bg-surface p-8 shadow-soft text-center">
      <h1 ref={headingRef} tabIndex={-1} className="text-2xl font-bold tracking-tight text-foreground">
        {t("review.noDraftTitle")}
      </h1>
      <p className="mt-2.5 text-sm leading-relaxed text-muted-foreground">{t("review.noDraftBody")}</p>
      <div className="mt-6">
        <Link href="/write" className={buttonVariants("secondary")}>
          <ArrowLeft className="h-4 w-4 mr-1" aria-hidden="true" />
          {t("nav.write")}
        </Link>
      </div>
    </section>
  );
}

/**
 * `/write/review?id=` — check and edit the letter with its personal details masked, then send it, or discard it after a
 * question (it is the only copy of what was written). For someone aged 14 to 17 a note says a counselor will answer, and
 * the inbox banner says it again after a counselor-pool confirm.
 */
export function WriteReviewView() {
  const guard = useRequireUser();
  const { t } = useI18n();
  const { config } = useConfig();
  const headingRef = usePageTitle(t("review.title"));
  const router = useRouter();
  const id = useSearchParams().get("id");
  const ready = guard.status === "ready";
  // Someone aged 14 to 17: counselors, not peers, answer the letter (older servers never say so).
  const counselorOnly = guard.user?.counselorOnly === true;
  const draft = useApiQuery(ready && id ? `draft:${id}` : null, (signal) => getLetterDraft(id as string, { signal }), {
    auth: "user"
  });
  const [submitError, setSubmitError] = useState<unknown>(null);
  useConsentGiven(() => setSubmitError(withoutConsentError));
  const [validationError, setValidationError] = useState<string | null>(null);
  const [focusRequestKey, setFocusRequestKey] = useState(0);
  const [submitting, setSubmitting] = useState(false);
  const [askDiscard, setAskDiscard] = useState(false);
  const [discardError, setDiscardError] = useState<unknown>(null);
  const [discarding, setDiscarding] = useState(false);

  if (!ready) return <GuardFallback guard={guard} />;
  if (!id) return <NoDraftPanel />;
  if (draft.error) {
    const missing =
      isNotFoundError(draft.error) || (draft.error instanceof ApiError && draft.error.code === "DRAFT_NOT_FOUND");
    return missing ? <NoDraftPanel /> : <ErrorPanel error={draft.error} onRetry={() => void draft.refetch()} />;
  }
  const letter = draft.data;
  if (!letter) return <PageSkeleton />;
  if (letter.status !== "DRAFT") return <NoDraftPanel />;

  const safetyRouted = letter.safetyRouted || shouldShowSupportResources(letter.riskLevel);
  const emotionTags = nonNullTags(letter.emotionTags);
  const situationTags = nonNullTags(letter.situationTags);
  const letterId = letter.id;

  const { letterMin, letterMax } = config.validation;
  const draftDays = config.privacy.draftRetentionDays;

  async function handleConfirm(formData: FormData) {
    if (submitting) return;
    setSubmitError(null);
    const processedText = String(formData.get("processedText") ?? "");
    const lengthIssue = validateLetterLength(processedText, letterMin, letterMax);
    if (lengthIssue) {
      setValidationError(formatLetterLengthError(lengthIssue, t));
      setFocusRequestKey((value) => value + 1);
      return;
    }
    setValidationError(null);
    setSubmitting(true);
    try {
      const result = await confirmLetter({ letterId, processedText });
      forgetUnsentLetter();
      // A counselor-pool letter (the writer is 14 to 17) says on the inbox that a counselor will answer, maybe later.
      const counselor = result.letter.pool === "COUNSELOR";
      router.push(
        result.routedToSupport
          ? "/support-resources?routed=1"
          : counselor
            ? "/inbox?submitted=1&counselor=1"
            : "/inbox?submitted=1"
      );
    } catch (failure) {
      setSubmitError(failure);
    } finally {
      setSubmitting(false);
    }
  }

  async function handleDiscard() {
    setDiscardError(null);
    setDiscarding(true);
    try {
      await cancelLetterDraft(letterId);
      forgetUnsentLetter();
      router.replace("/write");
    } catch (failure) {
      if (isNotFoundError(failure)) {
        forgetUnsentLetter();
        router.replace("/write");
        return;
      }
      setDiscardError(failure);
      setDiscarding(false);
    }
  }

  return (
    <section className="mx-auto max-w-2xl py-2">
      <div className="mb-6">
        <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
          {t("review.title")}
        </h1>
        <p className="mt-2 text-sm leading-relaxed text-muted-foreground">{t("review.aiDraftNotice")}</p>

        <div className="mt-4 flex flex-wrap items-center gap-2">
          <StatusBadge tone="neutral">{t(`replyType.${letter.desiredReplyType}`)}</StatusBadge>
          {emotionTags.map((tag) => (
            <span key={tag} className="text-xs text-muted-foreground font-medium">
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

      {safetyRouted ? (
        <div
          data-testid="review-safety-notice"
          className="mb-6 rounded-2xl border border-warning/40 bg-warning/10 p-5 text-sm leading-relaxed text-foreground shadow-2xs"
        >
          <div className="flex items-center gap-2 font-semibold text-warning-text mb-1">
            <AlertCircle className="h-4.5 w-4.5" aria-hidden="true" />
            <span>{t("review.supportNoticeTitle")}</span>
          </div>
          <p className="text-muted-foreground">{t("review.safetyRouted")}</p>
        </div>
      ) : null}

      {letter.koreanTranslation ? (
        <TranslatedContentBox
          className="mb-6"
          variant="card"
          originalText={letter.processedText}
          initialTranslation={letter.koreanTranslation}
          autoBadge
          headerTitle={t("translation.koreanPreviewTitle")}
          headerHint={t("translation.koreanPreviewHint")}
          testId="review-korean-translation"
        />
      ) : null}

      <div className="stationery-paper p-6 sm:p-8">
        <form
          noValidate
          onSubmit={(event) => {
            event.preventDefault();
            void handleConfirm(new FormData(event.currentTarget));
          }}
        >
          <input type="hidden" name="letterId" value={letter.id} />

          <ReviewEditor
            key={letter.id}
            initialProcessedText={letter.processedText}
            minLength={letterMin}
            maxLength={letterMax}
            validationError={validationError}
            focusRequestKey={focusRequestKey}
            onTextChange={(nextValue) => {
              if (validationError && validateLetterLength(nextValue, letterMin, letterMax) === null) {
                setValidationError(null);
              }
            }}
          />

          {submitError ? (
            <p role="alert" className="mt-4 flex items-start gap-2 text-sm font-semibold text-danger">
              <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
              <span>{t(errorKey(submitError))}</span>
            </p>
          ) : null}

          <div className="mt-6 border-t border-border/60 pt-4">
            <OriginNotice id="letter-origin-notice" />
            {counselorOnly ? (
              <p role="note" data-testid="review-counselor-note" className="mt-3 text-xs leading-relaxed text-foreground/85">
                {t("letter.counselorPoolNote")}
              </p>
            ) : null}
            <div className="mt-3 flex flex-wrap items-center justify-between gap-x-6 gap-y-3">
              <div className="min-w-0 flex-1 basis-72 text-xs leading-relaxed text-muted-foreground">
                <p>{safetyRouted ? t("review.supportConnected") : t("review.moderationNotice")}</p>
                {/* A letter in danger leads to the helplines at once: nothing there about waiting. */}
                {safetyRouted ? null : <ReadingHours className="mt-1" />}
              </div>
              <SubmitButton pending={submitting} aria-describedby="letter-origin-notice">
                {t("review.submit")}
              </SubmitButton>
            </div>
          </div>
        </form>

        <div className="mt-3">
          {draftDays ? (
            <p data-testid="review-unsent-note" className="mb-2 text-xs leading-relaxed text-muted-foreground">
              {t("review.unsentNote", { draftDays: String(draftDays) })}
            </p>
          ) : null}
          <button
            type="button"
            onClick={() => {
              if (!discarding) setAskDiscard(true);
            }}
            aria-haspopup="dialog"
            aria-disabled={discarding || undefined}
            aria-busy={discarding || undefined}
            className={buttonVariants("ghost")}
          >
            {t("review.discard")}
          </button>
          {discardError ? (
            <p role="alert" className="mt-2 text-sm font-semibold text-danger">
              {t(errorKey(discardError))}
            </p>
          ) : null}
          <ConfirmDialog
            open={askDiscard}
            onClose={(confirmed) => {
              setAskDiscard(false);
              if (confirmed) void handleDiscard();
            }}
            title={t("review.discardConfirmTitle")}
            description={<p>{t("review.discardConfirmDesc")}</p>}
            confirmLabel={t("review.discardConfirmButton")}
          />
        </div>
      </div>

      <OperatorTrustCard variant="compact" className="mt-6" />
    </section>
  );
}

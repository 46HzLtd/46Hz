"use client";

import { useRef, useState } from "react";
import { Gauge } from "lucide-react";
import { CORRECTION_REASON_MIN } from "@/components/restore-false-positive-form";
import { FieldMessage, STAFF_INPUT, STAFF_LABEL, fieldErrorCode, useFieldIds } from "@/components/staff-form-fields";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { correctTrustScore } from "@/lib/api/endpoints";
import type { CorrectTrustScoreResponse } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** The bounds of a trust score (`hz_core::moderation::TRUST_MIN`, `TRUST_MAX`). */
const SCORE_MIN = 0;
const SCORE_MAX = 100;
const BOUNDS = { min: String(SCORE_MIN), max: String(SCORE_MAX) };

/** A whole number within the bounds, or `null`. */
export function parseTrustScore(text: string): number | null {
  if (!/^\d{1,3}$/.test(text.trim())) return null;
  const score = Number(text);
  return score >= SCORE_MIN && score <= SCORE_MAX ? score : null;
}

/**
 * Puts a person's trust score right, with a reason for the audit log. The person is named by the letter or reply on the
 * screen (or by the row of the user list), so no user id has to be shown.
 */
export function TrustScoreForm({
  targetType,
  targetId,
  score,
  onCorrected,
  className
}: {
  targetType: "LETTER" | "REPLY" | "USER";
  targetId: string;
  score: number;
  onCorrected: () => Promise<unknown> | void;
  className?: string;
}) {
  const { t } = useI18n();
  const { config } = useConfig();
  const handleAuthError = useAuthErrorHandler();
  const ids = useFieldIds(["title", "score", "score-now", "score-error", "reason", "reason-hint", "reason-error"]);
  const formRef = useRef<HTMLFormElement>(null);
  const scoreRef = useRef<HTMLInputElement>(null);
  const reasonRef = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState("");
  const [reason, setReason] = useState("");
  const [invalid, setInvalid] = useState<"score" | "reason" | null>(null);
  const [error, setError] = useState<unknown>(null);
  const [saving, setSaving] = useState(false);
  const [done, setDone] = useState<CorrectTrustScoreResponse | null>(null);

  function refuse(field: "score" | "reason") {
    setInvalid(field);
    (field === "score" ? scoreRef : reasonRef).current?.focus();
  }

  async function correct() {
    if (saving) return;
    setError(null);
    setInvalid(null);
    setDone(null);
    const next = parseTrustScore(value);
    if (next === null) return refuse("score");
    if (reason.trim().length < CORRECTION_REASON_MIN) return refuse("reason");
    setSaving(true);
    try {
      const result = await correctTrustScore({ targetType, targetId, trustScore: next, reason: reason.trim() });
      setDone(result);
      setValue("");
      setReason("");
      // Emptied, not refused: without this the two required fields would turn red (:user-invalid).
      formRef.current?.reset();
      await onCorrected();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      if (fieldErrorCode(failure, "trustScore")) refuse("score");
      else if (fieldErrorCode(failure, "reason")) refuse("reason");
      else setError(failure);
    } finally {
      setSaving(false);
    }
  }

  return (
    <form
      ref={formRef}
      data-testid="trust-score-form"
      aria-labelledby={ids.title}
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void correct();
      }}
      className={cn("rounded-2xl border border-border/80 bg-surface p-6 shadow-soft", className)}
    >
      <div className="flex items-center gap-2">
        <Gauge className="h-4 w-4 text-accent" aria-hidden="true" />
        <h2 id={ids.title} className="text-sm font-bold text-foreground">
          {t("admin.trustCorrectTitle")}
        </h2>
      </div>
      <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.trustCorrectDesc")}</p>

      <div className="mt-4 space-y-4">
        <div>
          <label htmlFor={ids.score} className={STAFF_LABEL}>
            {t("admin.trustCorrectScoreLabel", BOUNDS)}
          </label>
          <input
            ref={scoreRef}
            id={ids.score}
            name="trustScore"
            type="text"
            inputMode="numeric"
            autoComplete="off"
            required
            maxLength={3}
            value={value}
            onChange={(event) => setValue(event.target.value)}
            aria-invalid={invalid === "score" ? true : undefined}
            aria-describedby={invalid === "score" ? `${ids["score-now"]} ${ids["score-error"]}` : ids["score-now"]}
            className={cn(STAFF_INPUT, "max-w-32")}
          />
          <p id={ids["score-now"]} className="mt-1.5 text-xs text-muted-foreground">
            {t("admin.trustCorrectNow", { score: String(score) })}
          </p>
          <FieldMessage
            id={ids["score-error"]}
            message={invalid === "score" ? t("admin.trustCorrectInvalid", BOUNDS) : null}
          />
        </div>
        <div>
          <label htmlFor={ids.reason} className={STAFF_LABEL}>
            {t("admin.trustCorrectReasonLabel")}
          </label>
          <input
            ref={reasonRef}
            id={ids.reason}
            name="reason"
            type="text"
            autoComplete="off"
            required
            maxLength={config.validation.staffReasonMax}
            value={reason}
            onChange={(event) => setReason(event.target.value)}
            aria-invalid={invalid === "reason" ? true : undefined}
            aria-describedby={invalid === "reason" ? `${ids["reason-hint"]} ${ids["reason-error"]}` : ids["reason-hint"]}
            className={STAFF_INPUT}
          />
          <p id={ids["reason-hint"]} className="mt-1.5 text-xs text-muted-foreground">
            {t("admin.trustCorrectReasonHint")}
          </p>
          <FieldMessage
            id={ids["reason-error"]}
            message={invalid === "reason" ? t("admin.trustCorrectReasonRequired") : null}
          />
        </div>
      </div>

      {error ? (
        <p role="alert" className="mt-3 text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}
      <p role="status" className={done ? "mt-3 text-xs font-semibold text-foreground" : "sr-only"}>
        {done
          ? done.previousTrustScore === done.trustScore
            ? t("admin.trustCorrectKept", { score: String(done.trustScore) })
            : t("admin.trustCorrectDone", { previous: String(done.previousTrustScore), score: String(done.trustScore) })
          : null}
      </p>

      <div className="mt-4">
        <SubmitButton pending={saving} variant="secondary">
          {t("admin.trustCorrectButton")}
        </SubmitButton>
      </div>
    </form>
  );
}

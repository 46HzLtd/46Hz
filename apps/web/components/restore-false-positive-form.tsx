"use client";

import { useId, useState } from "react";
import { RotateCcw } from "lucide-react";
import { ModerationSelect, type ModerationOption } from "@/components/moderation-select";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { moderate } from "@/lib/api/endpoints";
import type { ModerateResponse, RiskLevel } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";

/** Shortest reason hz-server takes for undoing an automatic decision. */
export const CORRECTION_REASON_MIN = 2;

/**
 * Undoes a wrong BLOCKED decision about a letter or a reply: approves it at the chosen risk with a reason for the audit
 * log (`RESTORE_FALSE_POSITIVE`). The writer gets back the trust the decision took.
 */
export function RestoreFalsePositiveForm({
  targetType,
  targetId,
  risks,
  onRestored
}: {
  targetType: "LETTER" | "REPLY";
  targetId: string;
  /** The risks it may come back with; the choice shows only when there is more than one. */
  risks: ModerationOption[];
  onRestored: (result: ModerateResponse) => Promise<void>;
}) {
  const { t } = useI18n();
  const { config } = useConfig();
  const handleAuthError = useAuthErrorHandler();
  const reasonId = useId();
  const errorId = useId();
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  async function restore(formData: FormData) {
    if (saving) return;
    const reason = String(formData.get("reason") ?? "").trim();
    if (reason.length < CORRECTION_REASON_MIN) {
      setError(t("admin.restoreFalsePositiveReasonRequired"));
      document.getElementById(reasonId)?.focus();
      return;
    }
    setError(null);
    setSaving(true);
    try {
      const result = await moderate({
        targetType,
        targetId,
        action: "RESTORE_FALSE_POSITIVE",
        riskLevel: String(formData.get("riskLevel") ?? "NORMAL") as RiskLevel,
        reason
      });
      await onRestored(result);
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(t(errorKey(failure)));
    } finally {
      setSaving(false);
    }
  }

  return (
    <form
      data-testid="restore-false-positive-form"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        void restore(new FormData(event.currentTarget));
      }}
      className="rounded-2xl border border-amber-500/45 bg-amber-500/8 p-6 shadow-soft"
    >
      <div className="flex items-center gap-2">
        <RotateCcw className="h-4 w-4 text-amber-700 dark:text-amber-300" aria-hidden="true" />
        <h2 className="text-sm font-bold text-foreground">{t("admin.restoreFalsePositiveTitle")}</h2>
      </div>
      <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
        {t(targetType === "REPLY" ? "admin.restoreFalsePositiveReplyDesc" : "admin.restoreFalsePositiveDesc")}
      </p>

      <div className="mt-4 space-y-3">
        {risks.length > 1 ? (
          <div>
            <label className="text-xs font-semibold text-foreground block mb-1.5" htmlFor="restore-risk-level">
              {t("admin.riskLevelSelectLabel")}
            </label>
            <ModerationSelect
              id="restore-risk-level"
              name="riskLevel"
              defaultValue="NORMAL"
              options={risks}
              ariaLabel={t("admin.riskLevelSelectLabel")}
            />
          </div>
        ) : null}
        <div>
          <label className="text-xs font-semibold text-foreground" htmlFor={reasonId}>
            {t("admin.reasonLabel")}
          </label>
          <textarea
            id={reasonId}
            name="reason"
            rows={2}
            required
            maxLength={config.validation.staffReasonMax}
            placeholder={t("admin.restoreFalsePositiveReasonPlaceholder")}
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? errorId : undefined}
            className="mt-1.5 w-full rounded-xl border border-input bg-background p-3 text-xs transition-colors focus:border-accent"
          />
        </div>
      </div>

      {error ? (
        <p id={errorId} role="alert" className="mt-3 text-xs font-semibold text-danger">
          {error}
        </p>
      ) : null}

      <div className="mt-4">
        <SubmitButton pending={saving} variant="primary">
          {t("admin.restoreFalsePositiveButton")}
        </SubmitButton>
      </div>
    </form>
  );
}

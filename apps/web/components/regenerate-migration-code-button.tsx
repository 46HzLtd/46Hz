"use client";

import { useEffect, useRef, useState, useTransition } from "react";
import { RefreshCw, CheckCircle2 } from "lucide-react";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { errorKey } from "@/lib/api/client";
import { rotateMigrationCode } from "@/lib/api/endpoints";
import { useI18n } from "@/lib/i18n/context";

interface RegenerateMigrationCodeButtonProps {
  t?: (key: string, replacements?: Record<string, string>) => string;
  /** Receives the new plaintext code (shown once by the parent; never persisted). */
  onRotated?: (migrationCode: string) => void;
}

/**
 * Rotates the migration code after a native confirmation dialog (the old code stops working at once). The button stays
 * on the page, so focus comes back to it when the dialog closes; while the rotation runs it is busy (not disabled), and
 * the outcome is said next to it: a status line that is always on the page and only changes its text, or an alert.
 */
export function RegenerateMigrationCodeButton({ t: propT, onRotated }: RegenerateMigrationCodeButtonProps = {}) {
  const { t: contextT } = useI18n();
  const t = propT ?? contextT;
  const [confirming, setConfirming] = useState(false);
  const [success, setSuccess] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const [isPending, startTransition] = useTransition();
  const successTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(
    () => () => {
      if (successTimer.current) clearTimeout(successTimer.current);
    },
    []
  );

  const handleRegenerate = () => {
    setError(null);
    setSuccess(false);
    startTransition(async () => {
      try {
        const result = await rotateMigrationCode();
        setSuccess(true);
        onRotated?.(result.migrationCode);
        if (successTimer.current) clearTimeout(successTimer.current);
        successTimer.current = setTimeout(() => setSuccess(false), 5000);
      } catch (failure) {
        setError(failure);
      }
    });
  };

  return (
    <div className="mt-3">
      {/* Always on the page and empty when idle, so the success text is announced when it appears. */}
      <div role="status" aria-live="polite" className={success ? "mb-3" : undefined}>
        {success ? (
          <p className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 p-3 text-xs font-semibold text-emerald-800 dark:text-emerald-300 animate-entry">
            <CheckCircle2 className="h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
            <span>{t("settings.regenerateMigrationCodeSuccess")}</span>
          </p>
        ) : null}
      </div>

      <button
        type="button"
        onClick={() => {
          if (!isPending) setConfirming(true);
        }}
        aria-disabled={isPending || undefined}
        aria-busy={isPending || undefined}
        className="inline-flex min-h-[44px] items-center gap-2 rounded-xl border border-amber-500/40 bg-amber-500/10 px-3.5 py-2 text-xs font-bold text-amber-900 dark:text-amber-300 transition-all hover:bg-amber-500/20 active:scale-98 aria-disabled:cursor-progress aria-disabled:opacity-70"
      >
        <RefreshCw className={isPending ? "h-3.5 w-3.5 animate-spin" : "h-3.5 w-3.5"} aria-hidden="true" />
        <span>{isPending ? t("settings.regenerating") : t("settings.regenerateMigrationCode")}</span>
      </button>

      {error ? (
        <p role="alert" className="mt-2 text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}

      <ConfirmDialog
        open={confirming}
        onClose={(confirmed) => {
          setConfirming(false);
          if (confirmed) handleRegenerate();
        }}
        title={t("settings.regenerateMigrationCodeTitle")}
        description={<p>{t("settings.regenerateMigrationCodeConfirm")}</p>}
        confirmLabel={t("common.confirm")}
      />
    </div>
  );
}

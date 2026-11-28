"use client";

import { useState } from "react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { Loader2, Trash2 } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { troublingReasonKey } from "@/components/origin-summary";
import { errorKey } from "@/lib/api/client";
import { deleteLetter } from "@/lib/api/endpoints";
import { useI18n } from "@/lib/i18n/context";
import { formatDate } from "@/lib/utils";

export interface DeleteLetterButtonProps {
  letterId: string;
  retainedOnDelete?: boolean | null;
  retainedUntil?: string | null;
  retainedReason?: string | null;
  appealContact?: string | null;
  t?: (key: string, values?: Record<string, string>) => string;
  className?: string;
  variant?: "danger" | "ghost" | "secondary";
}

/**
 * Deletes the author's letter after a native confirmation dialog (components/ui/confirm-dialog.tsx). A letter kept as
 * a sealed copy (troubling, under a hold) says why, until when and whom to ask. The deletion runs after the dialog has
 * closed: the button is busy meanwhile, and a failure is said next to it.
 */
export function DeleteLetterButton({
  letterId,
  retainedOnDelete,
  retainedUntil,
  retainedReason,
  appealContact,
  t: customT,
  className = "",
  variant = "ghost"
}: DeleteLetterButtonProps) {
  const { t: contextT, locale } = useI18n();
  const t = customT ?? contextT;
  const isRetained = Boolean(retainedOnDelete);
  const contact = appealContact?.trim() || "";
  const router = useRouter();
  const [isOpen, setIsOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<unknown>(null);

  async function handleDelete() {
    setError(null);
    setDeleting(true);
    try {
      await deleteLetter(letterId);
      router.push("/inbox?deleted=1");
    } catch (failure) {
      setError(failure);
      setDeleting(false);
    }
  }

  const description = isRetained ? (
    <>
      <p>{t("letter.deleteRetainedDesc")}</p>
      <div className="space-y-1 rounded-xl border border-border/70 bg-muted/40 p-3 text-xs text-foreground">
        <p>{t("letter.deleteRetainedReason", { reason: t(troublingReasonKey(retainedReason)) })}</p>
        {retainedUntil ? <p>{t("letter.deleteRetainedUntil", { date: formatDate(retainedUntil, locale) })}</p> : null}
        <p className="text-muted-foreground">
          {contact ? t("letter.deleteRetainedAppeal", { contact }) : t("letter.deleteRetainedAppealFallback")}
        </p>
      </div>
    </>
  ) : (
    <p>{t("letter.deleteConfirmDesc")}</p>
  );

  return (
    <div className="flex flex-col items-end gap-1">
      <button
        type="button"
        onClick={() => {
          if (!deleting) setIsOpen(true);
        }}
        className={`${buttonVariants(variant)} text-danger hover:bg-danger/10 hover:text-danger min-h-[44px] aria-disabled:cursor-progress ${className}`}
        aria-haspopup="dialog"
        aria-disabled={deleting || undefined}
        aria-busy={deleting || undefined}
      >
        {deleting ? (
          <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
        ) : (
          <Trash2 className="h-4 w-4" aria-hidden="true" />
        )}
        <span>{t("letter.delete")}</span>
      </button>
      {error ? (
        <p role="alert" className="text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}

      <ConfirmDialog
        open={isOpen}
        onClose={(confirmed) => {
          setIsOpen(false);
          if (confirmed) void handleDelete();
        }}
        title={isRetained ? t("letter.deleteRetainedTitle") : t("letter.deleteConfirmTitle")}
        description={description}
        confirmLabel={t("letter.deleteConfirmButton")}
      >
        {isRetained && !contact ? (
          // Outside the dialog's description: the fallback points to the contact the privacy policy names.
          <Link
            href="/privacy"
            className="mt-1 inline-flex min-h-[44px] items-center text-xs font-semibold text-accent underline-offset-4 hover:underline"
          >
            {t("privacy.link")}
          </Link>
        ) : null}
      </ConfirmDialog>
    </div>
  );
}

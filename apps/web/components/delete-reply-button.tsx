"use client";

import { useState } from "react";
import { Loader2, Trash2 } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { ConfirmDialog } from "@/components/ui/confirm-dialog";
import { errorKey, isNotFoundError } from "@/lib/api/client";
import { deleteReply } from "@/lib/api/endpoints";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";

/**
 * Deletes a reply the person wrote, after the confirmation dialog. `describedBy` names the text of the reply, because a
 * list repeats the same button. A reply that is already gone (deleted on another device) counts as deleted.
 */
export function DeleteReplyButton({
  replyId,
  describedBy,
  onDeleted
}: {
  replyId: string;
  describedBy?: string;
  onDeleted: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [isOpen, setIsOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<unknown>(null);

  async function handleDelete() {
    setError(null);
    setDeleting(true);
    try {
      await deleteReply(replyId);
    } catch (failure) {
      if (handleAuthError(failure, "user")) return;
      if (!isNotFoundError(failure)) {
        setError(failure);
        setDeleting(false);
        return;
      }
    }
    onDeleted();
  }

  return (
    <div className="flex flex-col items-end gap-1">
      <button
        type="button"
        onClick={() => {
          if (!deleting) setIsOpen(true);
        }}
        className={`${buttonVariants("ghost")} min-h-[44px] text-danger hover:bg-danger/10 hover:text-danger aria-disabled:cursor-progress`}
        aria-haspopup="dialog"
        aria-describedby={describedBy}
        aria-disabled={deleting || undefined}
        aria-busy={deleting || undefined}
      >
        {deleting ? (
          <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
        ) : (
          <Trash2 className="h-4 w-4" aria-hidden="true" />
        )}
        <span>{t("reply.delete")}</span>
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
        title={t("reply.deleteConfirmTitle")}
        description={<p>{t("reply.deleteConfirmDesc")}</p>}
        confirmLabel={t("reply.delete")}
      />
    </div>
  );
}

"use client";

// The one confirmation dialog for actions that cannot be undone, or that close something the person relies on
// (modern-web-guidance: dialog, Rule 1). A native <dialog> opened with showModal(): the browser makes the page behind it
// inert, keeps focus inside, closes it on Escape or the back gesture and returns focus to the control that opened it,
// so there is no focus trap, no Escape handler and no role="dialog" here. Cancel and Confirm sit in a
// <form method="dialog">; the safe action (Cancel) takes the first focus. The owner runs its action after the dialog
// has closed (`onClose(true)`), and shows the outcome next to the control that opened it.
import { useEffect, useId, useLayoutEffect, useRef } from "react";
import { AlertTriangle } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

const useIsomorphicLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

export interface ConfirmDialogProps {
  /** Mounts the dialog and opens it as a modal; set it back to false from `onClose`. */
  open: boolean;
  /**
   * Called once the dialog has closed: true for the confirm button, false for Cancel, Escape or the back gesture. Focus
   * is already back on the control that opened the dialog.
   */
  onClose: (confirmed: boolean) => void;
  /** The question (the dialog's name, its h1). */
  title: string;
  /** What will happen, read with the title (the dialog's description). */
  description?: React.ReactNode;
  /** More content after the description and outside it, such as a link. */
  children?: React.ReactNode;
  confirmLabel: string;
  /** Defaults to `common.cancel`. */
  cancelLabel?: string;
  /** `danger` for a deletion or anything that cannot be undone; `primary` for a reversible step. */
  tone?: "danger" | "primary";
}

export function ConfirmDialog({
  open,
  onClose,
  title,
  description,
  children,
  confirmLabel,
  cancelLabel,
  tone = "danger"
}: ConfirmDialogProps) {
  const { t } = useI18n();
  const id = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);
  const onCloseRef = useRef(onClose);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useIsomorphicLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !dialog) return;

    function handleClose() {
      const confirmed = dialog?.returnValue === "confirm";
      // Escape sets no return value and browsers differ on clearing an old one: reset it for the next opening.
      if (dialog) dialog.returnValue = "";
      onCloseRef.current(confirmed);
    }
    dialog.addEventListener("close", handleClose);

    // React focuses `autoFocus` elements itself and never writes the attribute, which showModal() looks for: set it.
    cancelRef.current?.setAttribute("autofocus", "");
    if (!dialog.open) dialog.showModal();
    if (cancelRef.current && document.activeElement !== cancelRef.current) cancelRef.current.focus();

    return () => {
      dialog.removeEventListener("close", handleClose);
      // Unmounted while open (the owner went away): close it so focus returns to the opener.
      if (dialog.open) dialog.close();
    };
  }, [open]);

  if (!open) return null;

  const titleId = `${id}-title`;
  const descriptionId = description ? `${id}-description` : undefined;

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={titleId}
      aria-describedby={descriptionId}
      className="confirm-dialog m-auto w-[min(28rem,calc(100%-2rem))] rounded-2xl border border-border/90 bg-surface p-6 text-foreground shadow-xl"
    >
      <div className="flex items-start gap-3.5">
        <div
          className={cn(
            "grid h-10 w-10 shrink-0 place-items-center rounded-xl",
            tone === "danger" ? "bg-danger/10 text-danger" : "bg-accent/10 text-accent"
          )}
        >
          <AlertTriangle className="h-5 w-5" aria-hidden="true" />
        </div>
        <div className="min-w-0">
          <h1 id={titleId} className="text-lg font-bold tracking-tight text-foreground">
            {title}
          </h1>
          {description ? (
            <div id={descriptionId} className="mt-2 space-y-2 text-sm leading-relaxed text-muted-foreground">
              {description}
            </div>
          ) : null}
          {children}
        </div>
      </div>

      <form method="dialog" className="mt-6 flex flex-wrap items-center justify-end gap-3 border-t border-border/60 pt-4">
        <button ref={cancelRef} type="submit" value="cancel" className={buttonVariants("secondary")}>
          {cancelLabel ?? t("common.cancel")}
        </button>
        <button type="submit" value="confirm" className={buttonVariants(tone)}>
          {confirmLabel}
        </button>
      </form>
    </dialog>
  );
}

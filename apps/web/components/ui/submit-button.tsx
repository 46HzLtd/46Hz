"use client";

import { useFormStatus } from "react-dom";
import { Loader2 } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/**
 * Submit button with a pending spinner. Works with React 19 client form actions (`<form action={async fd => …}>`)
 * through `useFormStatus`; non-form callers pass `pending` explicitly.
 */
export function SubmitButton({
  children,
  variant = "primary",
  pending: pendingOverride,
  disabled = false,
  className,
  "aria-describedby": describedBy
}: {
  children: React.ReactNode;
  variant?: "primary" | "secondary" | "danger" | "ghost";
  pending?: boolean;
  disabled?: boolean;
  className?: string;
  /** The id of a note that belongs to this action (e.g. the origin notice), read with the button. */
  "aria-describedby"?: string;
}) {
  const { pending: formPending } = useFormStatus();
  const pending = pendingOverride ?? formPending;
  const { t } = useI18n();

  return (
    <button
      className={cn(buttonVariants(variant), className)}
      disabled={pending || disabled}
      type="submit"
      aria-busy={pending}
      aria-describedby={describedBy}
    >
      {pending ? (
        <>
          <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
          <span className="sr-only">{t("common.processingSrOnly")}</span>
        </>
      ) : null}
      {children}
    </button>
  );
}

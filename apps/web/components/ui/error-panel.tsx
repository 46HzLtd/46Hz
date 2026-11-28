"use client";

import Link from "next/link";
import { AlertCircle, Home, RotateCcw } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { errorKey } from "@/lib/api/client";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/**
 * Inline failure state: `common.errorTitle` + the translated `error.<CODE>` (never server prose) + retry.
 * Without an `error` it shows `common.errorFallback`.
 */
export function ErrorPanel({
  error,
  onRetry,
  showHome = false,
  headingLevel = 1,
  className
}: {
  error?: unknown;
  onRetry?: () => void;
  showHome?: boolean;
  headingLevel?: 1 | 2;
  className?: string;
}) {
  const { t } = useI18n();
  const Heading = headingLevel === 1 ? "h1" : "h2";
  const message = error === undefined || error === null ? t("common.errorFallback") : t(errorKey(error));

  return (
    <section
      role="alert"
      className={cn(
        "animate-entry mx-auto max-w-lg rounded-3xl border border-border/80 bg-surface/90 p-8 sm:p-10 shadow-soft text-center",
        className
      )}
    >
      <div className="mx-auto mb-5 flex h-14 w-14 items-center justify-center rounded-2xl bg-danger/10 text-danger">
        <AlertCircle className="h-7 w-7" aria-hidden="true" />
      </div>
      <Heading className="text-xl font-bold tracking-tight text-foreground">{t("common.errorTitle")}</Heading>
      <p className="mt-2.5 text-sm leading-relaxed text-muted-foreground">{message}</p>
      {onRetry || showHome ? (
        <div className="mt-8 flex flex-wrap items-center justify-center gap-3">
          {onRetry ? (
            <button type="button" onClick={onRetry} className={buttonVariants("primary")}>
              <RotateCcw className="h-4 w-4" aria-hidden="true" />
              <span>{t("common.retry")}</span>
            </button>
          ) : null}
          {showHome ? (
            <Link href="/" className={buttonVariants("secondary")}>
              <Home className="h-4 w-4" aria-hidden="true" />
              <span>{t("common.returnHome")}</span>
            </Link>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}

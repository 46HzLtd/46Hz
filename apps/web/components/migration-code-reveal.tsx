"use client";

import { useEffect, useRef } from "react";
import { ArrowRight, KeyRound } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/**
 * One-time migration-code reveal (§9.11): shown right after onboarding and after a rotation. The plaintext code lives
 * only in the caller's component state — never in storage or the URL — and disappears on navigation.
 */
export function MigrationCodeReveal({
  code,
  titleKey = "onboarding.codeRevealTitle",
  onContinue,
  className
}: {
  code: string;
  titleKey?: "onboarding.codeRevealTitle" | "settings.migrationCodeNewTitle";
  onContinue?: () => void;
  className?: string;
}) {
  const { t } = useI18n();
  const headingRef = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    headingRef.current?.focus();
  }, []);

  return (
    <section
      aria-labelledby="migration-code-reveal-title"
      className={cn("animate-entry rounded-2xl border border-accent/30 bg-accent/5 p-6 sm:p-8 shadow-soft", className)}
    >
      <div className="flex items-center gap-2 border-b border-border/60 pb-3 mb-4">
        <KeyRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2
          id="migration-code-reveal-title"
          ref={headingRef}
          tabIndex={-1}
          className="text-base font-semibold tracking-tight text-foreground outline-none"
        >
          {t(titleKey)}
        </h2>
      </div>
      <p className="text-sm leading-relaxed text-muted-foreground">{t("onboarding.codeRevealBody")}</p>
      <div className="mt-4 flex flex-wrap items-center gap-3">
        <code className="rounded-xl border border-border bg-surface px-4 py-2.5 font-mono text-base font-bold tracking-wider text-foreground select-all">
          {code}
        </code>
        <CopyButton text={code} copyLabel={t("common.copy")} copiedLabel={t("common.copied")} />
      </div>
      <p className="mt-4 rounded-xl border border-amber-500/25 bg-amber-500/10 p-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300">
        {t("settings.migrationCodeHelp")}
      </p>
      {onContinue ? (
        <div className="mt-6">
          <button type="button" onClick={onContinue} className={buttonVariants("primary")}>
            <span>{t("onboarding.codeRevealContinue")}</span>
            <ArrowRight className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      ) : null}
    </section>
  );
}

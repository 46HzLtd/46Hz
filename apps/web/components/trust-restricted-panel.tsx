"use client";

import Link from "next/link";
import { Inbox, LifeBuoy, PenLine, Shield } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus } from "@/lib/use-page-title";

/**
 * Calm notice shown in place of the peer reply pool (`/reply`, `/reply/[letterId]`) when an account's internal safety
 * trust score is below the configured reply-pool pause threshold (`trustRestricted: true` or `403 TRUST_RESTRICTED`).
 * Own letter writing, inbox reading, and EXIT support always remain open.
 */
export function TrustRestrictedPanel() {
  const { t } = useI18n();
  const headingRef = useHeadingFocus();
  return (
    <section className="mx-auto max-w-xl py-8" data-testid="trust-restricted-panel">
      <div className="rounded-3xl border border-border/85 bg-surface p-8 sm:p-10 text-center shadow-soft">
        <div className="mx-auto mb-5 grid h-16 w-16 place-items-center rounded-2xl bg-amber-500/12 text-amber-700 dark:text-amber-300">
          <Shield className="h-7 w-7" aria-hidden="true" />
        </div>
        <h1 ref={headingRef} tabIndex={-1} className="text-2xl font-bold tracking-tight text-foreground">
          {t("reply.trustRestrictedTitle")}
        </h1>
        <p className="mt-3 text-sm leading-relaxed text-muted-foreground max-w-md mx-auto">
          {t("reply.trustRestrictedBody")}
        </p>
        <div className="mt-8 flex flex-wrap justify-center gap-3">
          <Link href="/write" className={buttonVariants("primary")}>
            <PenLine className="h-4 w-4" aria-hidden="true" />
            {t("nav.write")}
          </Link>
          <Link href="/inbox" className={buttonVariants("secondary")}>
            <Inbox className="h-4 w-4" aria-hidden="true" />
            {t("nav.inbox")}
          </Link>
          <Link href="/support-resources" className={buttonVariants("ghost")}>
            <LifeBuoy className="h-4 w-4" aria-hidden="true" />
            {t("resources.title")}
          </Link>
        </div>
      </div>
    </section>
  );
}

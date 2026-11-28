"use client";

import Link from "next/link";
import { HeartHandshake, Inbox, PenLine } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus } from "@/lib/use-page-title";

/**
 * What someone aged 14 to 17 sees where the peer pool would be (`/reply`, `/reply/[letterId]`): the pool is for adults'
 * letters, and counselors answer their own letters instead. Shown when the profile or the pool says `counselorOnly`,
 * or when the server refuses with `MINOR_PEER_REPLY` (an older profile read, another tab).
 */
export function CounselorOnlyPanel() {
  const { t } = useI18n();
  // The page (`/reply`, `/reply/[letterId]`) keeps its own title; this heading takes the focus after a navigation.
  const headingRef = useHeadingFocus();
  return (
    <section className="mx-auto max-w-xl py-8" data-testid="counselor-only-panel">
      <div className="rounded-3xl border border-border/85 bg-surface p-8 sm:p-10 text-center shadow-soft">
        <div className="mx-auto mb-5 grid h-16 w-16 place-items-center rounded-2xl bg-accent/10 text-accent">
          <HeartHandshake className="h-7 w-7" aria-hidden="true" />
        </div>
        <h1 ref={headingRef} tabIndex={-1} className="text-2xl font-bold tracking-tight text-foreground">
          {t("reply.counselorOnlyTitle")}
        </h1>
        <p className="mt-3 text-sm leading-relaxed text-muted-foreground max-w-md mx-auto">{t("reply.counselorOnlyBody")}</p>
        <div className="mt-8 flex flex-wrap justify-center gap-3">
          <Link href="/write" className={buttonVariants("primary")}>
            <PenLine className="h-4 w-4" aria-hidden="true" />
            {t("nav.write")}
          </Link>
          <Link href="/inbox" className={buttonVariants("secondary")}>
            <Inbox className="h-4 w-4" aria-hidden="true" />
            {t("nav.inbox")}
          </Link>
        </div>
      </div>
    </section>
  );
}

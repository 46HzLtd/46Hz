"use client";

import Link from "next/link";
import { ShieldOff } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import type { GuardStatus } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus } from "@/lib/use-page-title";

/** A staff page the signed-in role does not use (`refused`): what it is, and the way back to the console home. */
function RoleRequiredPanel() {
  const { t } = useI18n();
  const headingRef = useHeadingFocus();
  return (
    <section className="mx-auto max-w-xl py-8">
      <div role="status" className="rounded-2xl border border-amber-500/30 bg-amber-500/10 p-6 text-sm shadow-soft">
        <div className="flex items-start gap-3">
          <ShieldOff className="mt-0.5 h-5 w-5 shrink-0 text-amber-600 dark:text-amber-400" aria-hidden="true" />
          <div>
            <h1 ref={headingRef} tabIndex={-1} className="font-bold text-foreground">
              {t("admin.roleRequiredTitle")}
            </h1>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.roleRequiredDesc")}</p>
            <Link href="/admin" className={`${buttonVariants("secondary")} mt-4`}>
              {t("admin.roleRequiredHome")}
            </Link>
          </div>
        </div>
      </div>
    </section>
  );
}

/**
 * What a guarded view renders until its guard is `ready`: a skeleton while loading/redirecting, an error panel with
 * retry when `/session/me` failed, the role panel for a staff page the role does not use. Returns null when ready.
 */
export function GuardFallback({
  guard
}: {
  guard: { status: GuardStatus; error: unknown; retry: () => void };
}) {
  if (guard.status === "ready") return null;
  if (guard.status === "error") return <ErrorPanel error={guard.error} onRetry={guard.retry} />;
  if (guard.status === "refused") return <RoleRequiredPanel />;
  return <PageSkeleton />;
}
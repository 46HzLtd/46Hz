"use client";

import Link from "next/link";
import { AlertTriangle, ArrowRight, Calendar, User } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { listReports } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate } from "@/lib/utils";

/** v0.2.2 showed the 50 newest reports. */
const REPORT_LIMIT = 50;

/** `/admin/reports` — feedback rows that carry a report reason. */
export function AdminReportsView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.reportsTitle"));
  const ready = guard.status === "ready";
  const list = useApiQuery(ready ? "admin-reports" : null, (signal) => listReports({ limit: REPORT_LIMIT }, { signal }), {
    auth: "staff"
  });

  if (!ready) return <GuardFallback guard={guard} />;
  const reports = list.data?.items ?? [];
  const anonymous = t("admin.anonymousFallback");

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-amber-500/15 text-amber-600 dark:text-amber-400">
            <AlertTriangle className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
                {t("admin.reportsTitle")}
              </h1>
              <StatusBadge tone={reports.length > 0 ? "warning" : "good"}>
                {t("admin.countUnit", { count: String(reports.length) })}
              </StatusBadge>
            </div>
            <p className="mt-1 text-xs text-muted-foreground">{t("admin.reportsSubtitle")}</p>
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {list.error && !list.data ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
      ) : !list.data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-3.5">
          {reports.map((report) => (
            <article
              key={report.id}
              className="rounded-2xl border border-border/80 bg-surface p-5 shadow-soft transition-all hover:border-accent/40"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/40 pb-2.5">
                <div className="flex items-center gap-2">
                  <StatusBadge tone="warning">{t("admin.reportReceivedBadge")}</StatusBadge>
                  <span className="text-xs text-muted-foreground flex items-center gap-1">
                    <Calendar className="h-3 w-3" aria-hidden="true" />
                    <time dateTime={new Date(report.createdAt).toISOString()}>{formatDate(report.createdAt, locale)}</time>
                  </span>
                </div>
                <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                  <User className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                  <span>
                    {t("admin.reporterPrefix")} {report.reporterHandle || anonymous}
                  </span>
                </div>
              </div>

              <div className="mt-3 rounded-xl border border-border/60 bg-muted/20 p-3.5 text-sm leading-relaxed text-foreground break-words">
                <span className="font-semibold text-xs text-danger block mb-1">{t("admin.reportReasonPrefix")}</span>
                {report.reportReason}
              </div>

              <div className="mt-3 flex flex-wrap items-center justify-between gap-2 text-xs pt-1">
                <span className="text-muted-foreground">
                  {t("admin.replyAuthorPrefix")} {report.responderHandle || anonymous}{" "}
                  {t("admin.trustScoreSuffix", { score: String(report.responderTrustScore ?? 50) })}
                </span>
                <Link
                  href={`/admin/replies/${encodeURIComponent(report.replyId)}`}
                  className="inline-flex min-h-[44px] items-center gap-1 font-semibold text-accent hover:underline"
                >
                  {t("admin.reviewReportedReplyAction")} <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                </Link>
              </div>
            </article>
          ))}

          {reports.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm text-muted-foreground shadow-soft">
              {t("admin.noReports")}
            </div>
          ) : null}
        </div>
      )}
    </section>
  );
}

"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { ArrowRight, MessageSquare, User } from "lucide-react";
import { AdminCalendarView } from "@/components/admin-calendar-view";
import {
  ActiveFilters,
  AdminListHeader,
  ADMIN_PAGE_SIZE,
  FilterChips,
  Pagination,
  StatusChips,
  adminParamsRecord,
  buildAdminUrl,
  readAdminListParams,
  type AdminUrlChanges
} from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge, type StatusBadgeTone } from "@/components/ui/status-badge";
import { listAdminReplies } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { RiskLevelValues, type ReplyStatus, type RiskLevel } from "@/lib/api/types.gen";
import { browserTimeZone } from "@/lib/dates";
import { useHzEvent } from "@/lib/events/provider";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { excerpt, formatDate } from "@/lib/utils";

const BASE = "/admin/replies";
const STATUS_KEYS = ["PENDING", "APPROVED", "REJECTED"] as const;
const KNOWN_RISKS = new Set<string>(RiskLevelValues);

export function replyStatusTone(status: ReplyStatus): StatusBadgeTone {
  return status === "APPROVED" ? "good" : status === "REJECTED" ? "danger" : "warning";
}

/** Badge tone of an automatic screening result. */
export function riskTone(risk: RiskLevel | string | null | undefined): StatusBadgeTone {
  if (risk === "NORMAL") return "good";
  if (risk === "SENSITIVE") return "warning";
  if (risk === "HIGH" || risk === "BLOCKED") return "danger";
  return "neutral";
}

/** Locale key of a screening result's label; a level a newer server adds reads as unknown. */
export function riskLabelKey(risk: string | null | undefined): string {
  return risk && KNOWN_RISKS.has(risk) ? `status.${risk}` : "status.unrecognized";
}

/** The `risk` URL parameter when it names a risk level (anything else is dropped instead of a 422 from the server). */
export function replyRiskParam(risk: string | undefined): RiskLevel | undefined {
  return risk && KNOWN_RISKS.has(risk) ? (risk as RiskLevel) : undefined;
}

/**
 * `/admin/replies` — filtered, paginated reply queue with an optional month calendar (the URL is the state). Each
 * reply shows the automatic screen's result, the list filters by it, and a crisis alert refetches it.
 */
export function AdminRepliesView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const { t, locale } = useI18n();
  usePageTitle(t("admin.repliesTitle"));
  const searchParams = useSearchParams();
  const params = readAdminListParams(searchParams);
  const current = { ...params, risk: replyRiskParam(params.risk), tag: undefined };
  const ready = guard.status === "ready";
  const list = useApiQuery(
    ready ? `admin-replies:${searchParams.toString()}` : null,
    (signal) =>
      listAdminReplies(
        {
          status: current.status,
          risk: current.risk,
          filter: current.filter,
          sort: current.sort,
          date: current.date,
          month: current.month,
          page: current.page,
          pageSize: ADMIN_PAGE_SIZE,
          tz: browserTimeZone() ?? undefined
        },
        { signal }
      ),
    { auth: "staff" }
  );
  useHzEvent("moderation.alert", () => void list.refetch(), { enabled: ready });
  useHzEvent("resync", () => void list.refetch(), { enabled: ready });

  if (!ready) return <GuardFallback guard={guard} />;
  const href = (changes: AdminUrlChanges) => buildAdminUrl(BASE, current, changes);
  const data = list.data;
  const replies = data?.items ?? [];
  const hasActiveFilters = Boolean(current.status || current.risk || current.filter || current.date);
  const anonymous = t("admin.anonymousFallback");
  const chips = [
    { key: "ALL", label: t("admin.statusAll"), count: data?.statusCounts.ALL ?? 0 },
    ...STATUS_KEYS.map((key) => ({ key, label: t(`status.${key}`), count: data?.statusCounts[key] ?? 0 }))
  ];
  const riskChips = [
    { key: "ALL", label: t("admin.statusAll") },
    ...RiskLevelValues.map((key) => ({ key, label: t(`status.${key}`) }))
  ];

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <AdminListHeader
        icon={MessageSquare}
        title={t("admin.repliesTitle")}
        subtitle={t("admin.repliesSubtitle")}
        count={replies.length}
        current={current}
        href={href}
      />

      <AdminNav role={guard.role} />

      <div className="mb-6 space-y-3">
        <StatusChips chips={chips} selected={current.status} href={href} />
        <FilterChips
          label={t("admin.filterRiskLabel")}
          chips={riskChips}
          selected={current.risk}
          href={(risk) => href({ risk, page: undefined })}
        />
        {hasActiveFilters ? <ActiveFilters base={BASE} current={current} href={href} /> : null}
      </div>

      {list.error && !data ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
      ) : !data ? (
        <PageSkeleton />
      ) : (
        <>
          {current.view === "calendar" ? (
            <div className="mb-6">
              <AdminCalendarView
                year={data.calendar.year}
                month={data.calendar.month - 1}
                selectedDate={current.date}
                statsByDate={data.calendar.statsByDate as Record<string, { total: number }>}
                baseUrl={BASE}
                currentParams={adminParamsRecord(current)}
                t={t}
              />
            </div>
          ) : null}

          <div className="space-y-4">
            {current.date ? (
              <div className="flex items-center justify-between rounded-xl bg-accent/10 px-4 py-2.5 text-xs text-accent">
                <span className="font-semibold">{t("admin.selectedDate", { date: current.date })}</span>
                <span className="font-mono">{t("admin.showingItemsCount", { count: String(replies.length) })}</span>
              </div>
            ) : null}

            {replies.map((reply) => (
              <Link
                key={reply.id}
                href={`${BASE}/${encodeURIComponent(reply.id)}`}
                className="group block rounded-2xl border border-border/80 bg-surface p-5 shadow-soft transition-all hover:border-accent/40 hover:shadow-tactile"
              >
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/40 pb-2.5">
                  <div className="flex items-center gap-2">
                    <StatusBadge tone={replyStatusTone(reply.status)}>{t(`status.${reply.status}`)}</StatusBadge>
                    {reply.riskLevel ? (
                      <StatusBadge tone={riskTone(reply.riskLevel)}>
                        {t("admin.filterRiskLabel")}: {t(riskLabelKey(reply.riskLevel))}
                      </StatusBadge>
                    ) : null}
                    <time dateTime={new Date(reply.createdAt).toISOString()} className="text-xs text-muted-foreground">
                      {formatDate(reply.createdAt, locale)}
                    </time>
                  </div>
                  <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <User className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                    <span>{reply.responderHandle || anonymous}</span>
                    <span className="rounded bg-muted px-1.5 py-0.5 text-3xs font-mono">
                      {t("admin.trustScorePrefix")} {reply.responderTrustScore ?? 50}
                    </span>
                  </div>
                </div>

                <p className="mt-3 font-letter text-sm leading-relaxed text-foreground">{excerpt(reply.coachedText)}</p>

                <div className="mt-3 flex items-center justify-between text-xs text-muted-foreground">
                  <span className="font-letter line-clamp-1 italic text-muted-foreground">
                    {t("admin.originalLetterPrefix")} &quot;{excerpt(reply.letterProcessedText ?? "", 60)}&quot;
                  </span>
                  <span className="inline-flex items-center gap-1 font-semibold text-accent group-hover:translate-x-0.5 transition-transform">
                    {t("admin.reviewReplyAction")} <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
                  </span>
                </div>
              </Link>
            ))}

            <Pagination
              total={data.filteredCount}
              page={data.page}
              pageSize={data.pageSize}
              totalPages={data.totalPages}
              href={href}
            />

            {replies.length === 0 ? (
              <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm text-muted-foreground shadow-soft">
                <p className="font-medium text-foreground">
                  {current.date ? t("admin.noRepliesOnDate") : t("admin.noPendingReplies")}
                </p>
                {hasActiveFilters ? (
                  <div className="mt-3">
                    <Link
                      href={BASE}
                      className="inline-flex min-h-[44px] items-center rounded-lg border border-border px-3 py-1.5 text-xs font-semibold text-accent hover:bg-surface"
                    >
                      {t("admin.clearFilters")}
                    </Link>
                  </div>
                ) : null}
              </div>
            ) : null}
          </div>
        </>
      )}
    </section>
  );
}

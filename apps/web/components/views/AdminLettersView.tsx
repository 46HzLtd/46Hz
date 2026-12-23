"use client";

import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { Mail } from "lucide-react";
import { AdminCalendarView } from "@/components/admin-calendar-view";
import {
  ActiveFilters,
  AdminListHeader,
  ADMIN_PAGE_SIZE,
  EmptyAdminPage,
  FilterChips,
  Pagination,
  StatusChips,
  adminParamsRecord,
  buildAdminUrl,
  readAdminListParams,
  type AdminUrlChanges
} from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { LetterCard } from "@/components/letter-card";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { listAdminLetters } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { browserTimeZone } from "@/lib/dates";
import { useHzEvent } from "@/lib/events/provider";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";

const BASE = "/admin/letters";
/** Every status of a sent letter: one its writer never sent (DRAFT) is not for staff. */
const STATUS_KEYS = ["PENDING", "APPROVED", "REJECTED", "ROUTED_TO_SUPPORT"] as const;

/**
 * `/admin/letters` — filtered, paginated letter queue with an optional month calendar (the URL is the state). What
 * waits for a person comes first: crisis letters no staff member has decided on, then the other pending ones. The
 * peer letters are listed by default; `?pool=COUNSELOR` lists the letters of people aged 14 to 17 instead (counselors
 * answer them; the status counts follow the pool shown).
 */
export function AdminLettersView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const { t, locale } = useI18n();
  usePageTitle(t("admin.lettersTitle"));
  const { config } = useConfig();
  const searchParams = useSearchParams();
  const current = readAdminListParams(searchParams);
  const ready = guard.status === "ready";
  const queryKey = `admin-letters:${searchParams.toString()}`;
  const list = useApiQuery(
    ready ? queryKey : null,
    (signal) =>
      listAdminLetters(
        {
          status: current.status,
          risk: current.risk,
          filter: current.filter,
          tag: current.tag,
          sort: current.sort,
          date: current.date,
          month: current.month,
          page: current.page,
          pageSize: ADMIN_PAGE_SIZE,
          tz: browserTimeZone() ?? undefined,
          pool: current.pool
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
  const letters = data?.items ?? [];
  const hasActiveFilters = Boolean(current.status || current.risk || current.filter || current.tag || current.date || current.pool);
  const poolChips = [
    { key: "ALL", label: t("admin.pool.PEER") },
    { key: "COUNSELOR", label: t("admin.pool.COUNSELOR") }
  ];

  const attentionChips = [
    { key: "ALL", label: t("admin.statusAll") },
    { key: "unreviewed", label: t("admin.filterUnreviewed") },
    { key: "withheld", label: t("admin.filterWithheld") }
  ];

  const calendarMonth = data?.calendar;
  const chips = [
    { key: "ALL", label: t("admin.statusAll"), count: data?.statusCounts.ALL ?? 0 },
    ...STATUS_KEYS.map((key) => ({ key, label: t(`status.${key}`), count: data?.statusCounts[key] ?? 0 }))
  ];

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <AdminListHeader
        icon={Mail}
        title={t("admin.lettersTitle")}
        subtitle={t("admin.lettersSubtitle")}
        count={letters.length}
        current={current}
        href={href}
      />

      <AdminNav role={guard.role} />

      <div className="mb-6 space-y-3">
        <FilterChips
          label={t("admin.filterPoolLabel")}
          chips={poolChips}
          selected={current.pool}
          href={(pool) => href({ pool, page: undefined, status: undefined })}
        />
        <FilterChips
          label={t("admin.filterAttentionLabel")}
          chips={attentionChips}
          selected={current.filter === "unreviewed" || current.filter === "withheld" ? current.filter : undefined}
          href={(filter) => href({ filter, page: undefined })}
        />
        <StatusChips chips={chips} selected={current.status} href={href} />
        {hasActiveFilters ? <ActiveFilters base={BASE} current={current} href={href} /> : null}
      </div>

      {list.error && !data ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
      ) : !data ? (
        <PageSkeleton />
      ) : (
        <>
          {current.view === "calendar" && calendarMonth ? (
            <div className="mb-6">
              <AdminCalendarView
                year={calendarMonth.year}
                month={calendarMonth.month - 1}
                selectedDate={current.date}
                statsByDate={calendarMonth.statsByDate as Record<string, { total: number }>}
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
                <span className="font-mono">{t("admin.showingItemsCount", { count: String(letters.length) })}</span>
              </div>
            ) : null}

            {letters.map((letter) => (
              <LetterCard
                key={letter.id}
                letter={{ ...letter, replies: letter.replyCount }}
                href={`${BASE}/${encodeURIComponent(letter.id)}`}
                mode="admin"
                expandedMaxReplies={config.resonance.expandedMaxReplies}
                locale={locale}
                t={t}
              />
            ))}

            <Pagination
              total={data.filteredCount}
              page={data.page}
              pageSize={data.pageSize}
              totalPages={data.totalPages}
              href={href}
            />

            {letters.length === 0 && data.filteredCount > 0 ? (
              <EmptyAdminPage total={data.filteredCount} href={href} />
            ) : letters.length === 0 ? (
              <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm text-muted-foreground shadow-soft">
                <p className="font-medium text-foreground">
                  {current.date
                    ? t("admin.noLettersOnDate")
                    : hasActiveFilters && current.status !== "PENDING"
                      ? t("admin.noMatchingLetters")
                      : t("admin.noPendingLetters")}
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

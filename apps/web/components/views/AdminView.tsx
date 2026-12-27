"use client";

import Link from "next/link";
import {
  AlertTriangle,
  ArrowUpRight,
  Clock,
  HeartHandshake,
  Mail,
  MessageCircleHeart,
  MessageSquare,
  ShieldAlert,
  ShieldX
} from "lucide-react";
import { OperationsReport } from "./OperationsReport";
import { AdminNav } from "@/components/admin-nav";
import { StaffSignIn } from "@/components/staff-sign-in";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge, type StatusBadgeTone } from "@/components/ui/status-badge";
import { getAdminDashboard } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { StaffRole } from "@/lib/api/types.gen";
import { browserTimeZone } from "@/lib/dates";
import { useHzEvent } from "@/lib/events/provider";
import { brandReplacements, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus, usePageTitle } from "@/lib/use-page-title";
import { formatDateWithYear } from "@/lib/utils";
import { useSession } from "@/lib/session/provider";
import { staffCanCounsel, staffCanModerate, staffRoleKey } from "@/lib/staff-roles";

const NOTE = "rounded-xl border border-amber-500/25 bg-amber-500/10 p-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300";

const percent = (value: number | null, fallback: string) => (value === null ? fallback : `${value}%`);

/**
 * The console home's header for every role: the title, the role, who is signed in, then the role's navigation.
 * Browser alert controls and sign-out live under `/admin/account` so the dashboard header stays uncluttered.
 */
function StaffHeader({ role, title, subtitle }: { role: StaffRole; title: string; subtitle: string }) {
  const { t } = useI18n();
  const { staff } = useSession();
  const headingRef = useHeadingFocus();

  return (
    <>
      <div className="mb-6">
        <div className="flex flex-wrap items-center gap-3">
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {title}
          </h1>
          <StatusBadge tone={role === "ADMIN" ? "good" : "neutral"}>{t(staffRoleKey(role))}</StatusBadge>
        </div>
        <p className="mt-2 text-sm text-muted-foreground leading-relaxed">{subtitle}</p>
        {staff ? (
          <p className="mt-1 text-xs font-medium text-muted-foreground">
            {t("admin.signedInAs", { displayName: staff.displayName, loginId: staff.loginId })}
          </p>
        ) : null}
      </div>
      <AdminNav role={role} />
    </>
  );
}

/**
 * `/admin` for a COUNSELOR: no moderation dashboard (the server refuses it), only what the role is for and the way
 * into the counselor queue, under the same header (navigation to the counselor queue and My account).
 */
function CounselorHome({ role }: { role: StaffRole }) {
  const { t } = useI18n();
  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <StaffHeader role={role} title={t("admin.counselTitle")} subtitle={t("admin.counselHomeDesc")} />
      <div className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft">
        <div className="flex items-start gap-3">
          <MessageCircleHeart className="mt-0.5 h-5 w-5 shrink-0 text-accent" aria-hidden="true" />
          <p className="text-sm leading-relaxed text-muted-foreground">{t("admin.counselSubtitle")}</p>
        </div>
        <Link href="/admin/counsel" className={`${buttonVariants("primary")} mt-5`}>
          {t("admin.counselHomeOpen")}
        </Link>
      </div>
    </section>
  );
}

function Dashboard({ role }: { role: StaffRole }) {
  const { t, locale } = useI18n();
  const { config } = useConfig();
  const { staffCapabilities } = useSession();
  const dashboard = useApiQuery(
    "admin-dashboard",
    (signal) => getAdminDashboard({ tz: browserTimeZone() ?? undefined }, { signal }),
    { auth: "staff" }
  );

  // The alert itself is shown by the console navigation (StaffAlertBar), here as on every other page.
  useHzEvent("moderation.alert", () => void dashboard.refetch());
  // ADMIN streams also carry new counselor-queue letters: the queue count follows them.
  useHzEvent("counsel.letter", () => void dashboard.refetch());
  useHzEvent("resync", () => void dashboard.refetch());

  const header = (
    <StaffHeader role={role} title={t("admin.dashboardTitle", brandReplacements(config))} subtitle={t("admin.dashboardSubtitle")} />
  );

  if (dashboard.error && !dashboard.data) {
    return (
      <section className="mx-auto max-w-5xl py-2 sm:py-4">
        {header}
        <ErrorPanel error={dashboard.error} onRetry={() => void dashboard.refetch()} headingLevel={2} />
      </section>
    );
  }
  const data = dashboard.data;
  if (!data) {
    return (
      <section className="mx-auto max-w-5xl py-2 sm:py-4">
        {header}
        <PageSkeleton />
      </section>
    );
  }

  const { lettersToday, pendingLetters, highRisk } = data.letters;
  // Crisis letters nobody has decided on, and approved letters nobody who replies can see (older servers send neither).
  const unreviewed = data.letters.unreviewed ?? null;
  const withheld = data.letters.withheld ?? 0;
  const { repliesToday, pendingReplies, rejectedReplyCount, replyCount } = data.replies;
  const { reports, feedbackCount, understoodCount } = data.feedback;
  const notAvailable = t("admin.notAvailable");
  const pending = pendingLetters + pendingReplies;

  const metrics: Array<{
    label: string;
    value: string | number;
    icon: typeof Mail;
    tone: StatusBadgeTone;
    href: string;
    detail: string;
  }> = [
    unreviewed === null
      ? {
          label: t("admin.metricsHighRisk"),
          value: highRisk,
          icon: ShieldAlert,
          tone: highRisk > 0 ? "danger" : "good",
          href: "/admin/letters?risk=HIGH",
          detail: t("admin.metricsHighRiskDetail")
        }
      : {
          label: t("admin.metricsUnreviewed"),
          value: unreviewed,
          icon: ShieldAlert,
          tone: unreviewed > 0 ? "danger" : "good",
          href: "/admin/letters?filter=unreviewed",
          detail: t("admin.metricsUnreviewedDetail")
        },
    {
      label: t("admin.metricsLettersToday"),
      value: lettersToday,
      icon: Mail,
      tone: "neutral",
      href: "/admin/letters?filter=today",
      detail: t("admin.metricsLettersTodayDetail")
    },
    {
      label: t("admin.metricsRepliesToday"),
      value: repliesToday,
      icon: MessageSquare,
      tone: "neutral",
      href: "/admin/replies?filter=today",
      detail: t("admin.metricsRepliesTodayDetail")
    },
    {
      label: t("admin.metricsPendingModeration"),
      value: pending,
      icon: Clock,
      tone: pending > 0 ? "warning" : "good",
      href: "/admin/letters?status=PENDING",
      detail: t("admin.metricsPendingDetail", { letters: String(pendingLetters), replies: String(pendingReplies) })
    },
    {
      label: t("admin.metricsReports"),
      value: reports,
      icon: AlertTriangle,
      tone: reports > 0 ? "warning" : "good",
      href: "/admin/reports",
      detail: t("admin.metricsReportsDetail")
    },
    {
      label: t("admin.metricsUnderstoodRate"),
      value: feedbackCount ? percent(data.rates.understoodPercent, notAvailable) : notAvailable,
      icon: HeartHandshake,
      tone: "good",
      href: "/admin/reports",
      detail: t("admin.metricsUnderstoodDetail", { positive: String(understoodCount), total: String(feedbackCount) })
    },
    {
      label: t("admin.metricsRejectedRate"),
      value: replyCount ? percent(data.rates.rejectedPercent, notAvailable) : notAvailable,
      icon: ShieldX,
      tone: "neutral",
      href: "/admin/replies?status=REJECTED",
      detail: t("admin.metricsRejectedDetail", { rejected: String(rejectedReplyCount), total: String(replyCount) })
    }
  ];
  // The counselor queue (letters of people aged 14 to 17, not in the pending counts above). Older servers send neither
  // number. Who can counsel opens the console; a moderator gets the admin list of that pool.
  const counselorQueue = data.counselorQueue ?? null;
  const activeCounselors = data.activeCounselors ?? null;
  if (counselorQueue !== null) {
    metrics.push({
      label: t("admin.metricsCounselQueue"),
      value: counselorQueue,
      icon: MessageCircleHeart,
      tone: counselorQueue > 0 ? (activeCounselors === 0 ? "danger" : "warning") : "good",
      href: staffCanCounsel(role, staffCapabilities) ? "/admin/counsel" : "/admin/letters?pool=COUNSELOR",
      detail: t("admin.metricsCounselQueueDetail", { count: String(counselorQueue), counselors: String(activeCounselors ?? 0) })
    });
  }

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      {header}

      {activeCounselors === 0 ? (
        <p role="note" data-testid="no-counselor-warning" className={`mb-4 ${NOTE}`}>
          {t("admin.noCounselorWarning")}
        </p>
      ) : null}

      {withheld > 0 ? (
        <p role="note" data-testid="withheld-letters-notice" className={`mb-4 ${NOTE}`}>
          {t("admin.withheldNotice", { count: String(withheld) })}{" "}
          <Link
            href="/admin/letters?filter=withheld"
            className="inline-flex min-h-[44px] items-center font-semibold underline underline-offset-4"
          >
            {t("admin.withheldOpen")}
          </Link>
        </p>
      ) : null}

      {(data.pendingMaskingCount ?? 0) > 0 ? (
        <p role="note" data-testid="pending-masking-warning" className={`mb-4 ${NOTE}`}>
          {t("admin.pendingMaskingWarning", { count: String(data.pendingMaskingCount ?? 0) })}
          {(data.pendingMaskingCrisis ?? 0) > 0 ? (
            <strong className="mt-1 block">
              {t("admin.pendingMaskingCrisis", { count: String(data.pendingMaskingCrisis ?? 0) })}
            </strong>
          ) : null}
        </p>
      ) : null}

      {data.aiPausedUntil ? (
        <p role="note" data-testid="ai-paused-notice" className={`mb-4 ${NOTE}`}>
          {t("admin.aiPausedNotice", { when: formatDateWithYear(data.aiPausedUntil, locale) })}{" "}
          {role === "ADMIN" ? (
            <Link href="/admin/settings?tab=ai" className="inline-flex min-h-[44px] items-center font-semibold underline underline-offset-4">
              {t("admin.aiPausedOpen")}
            </Link>
          ) : null}
        </p>
      ) : null}

      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        {metrics.map(({ label, value, icon: Icon, tone, href, detail }) => (
          <Link
            key={label}
            href={href}
            className="group flex flex-col justify-between rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft transition-all duration-200 hover:-translate-y-0.5 hover:border-accent/60 hover:shadow-tactile active:scale-[0.99]"
          >
            <div>
              <div className="flex items-center justify-between gap-2 text-xs font-semibold text-muted-foreground group-hover:text-accent transition-colors">
                <span>{label}</span>
                <span className="flex items-center gap-1">
                  <Icon className="h-4 w-4 opacity-75 group-hover:opacity-100" aria-hidden="true" />
                  <ArrowUpRight className="h-3 w-3 opacity-0 group-hover:opacity-100 transition-opacity" aria-hidden="true" />
                </span>
              </div>
              <div className="mt-3 flex items-baseline justify-between gap-2">
                <span className="text-2xl font-bold tracking-tight text-foreground">{value}</span>
                <StatusBadge tone={tone}>{String(value)}</StatusBadge>
              </div>
            </div>
            <p className="mt-3 border-t border-border/50 pt-2.5 text-2xs font-medium text-muted-foreground group-hover:text-accent transition-colors">
              {detail}
            </p>
          </Link>
        ))}
      </div>

      <div className="mt-6 flex flex-wrap gap-2.5">
        <Link
          href="/admin/letters?status=PENDING"
          className="inline-flex min-h-[44px] items-center transition-transform hover:scale-105 active:scale-95"
        >
          <StatusBadge tone={pendingLetters > 0 ? "warning" : "good"}>
            {t("admin.pendingLettersBadge", { count: String(pendingLetters) })} →
          </StatusBadge>
        </Link>
        <Link
          href="/admin/replies?status=PENDING"
          className="inline-flex min-h-[44px] items-center transition-transform hover:scale-105 active:scale-95"
        >
          <StatusBadge tone={pendingReplies > 0 ? "warning" : "good"}>
            {t("admin.pendingRepliesBadge", { count: String(pendingReplies) })} →
          </StatusBadge>
        </Link>
      </div>
      <OperationsReport zone={data.timeZone} />
    </section>
  );
}

/**
 * `/admin` — the staff login form without a staff session, the moderation dashboard for staff who moderate, and the
 * counselor home for a COUNSELOR (who moderates nothing).
 */
export function AdminView() {
  const { t } = useI18n();
  const { config } = useConfig();
  const { status, staffRole, staffCapabilities, error, refresh } = useSession();
  // Only a role that counsels and does not moderate gets the counselor home; anything else asks for the dashboard (and
  // a role a newer server adds is answered by the server).
  const counselorOnly = staffRole
    ? !staffCanModerate(staffRole, staffCapabilities) && staffCanCounsel(staffRole, staffCapabilities)
    : false;
  // The page is named like its heading: the sign-in, the counselor home or the dashboard.
  usePageTitle(
    t(!staffRole ? "admin.staffAccessTitle" : counselorOnly ? "admin.counselTitle" : "admin.dashboardTitle", brandReplacements(config))
  );
  if (status === "loading") return <PageSkeleton />;
  if (status === "error") return <ErrorPanel error={error} onRetry={() => void refresh()} />;
  if (!staffRole) return <StaffSignIn />;
  return counselorOnly ? <CounselorHome role={staffRole} /> : <Dashboard role={staffRole} />;
}

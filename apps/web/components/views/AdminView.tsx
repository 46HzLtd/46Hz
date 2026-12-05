"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import {
  Activity,
  AlertTriangle,
  ArrowUpRight,
  Clock,
  HeartHandshake,
  KeyRound,
  Mail,
  MessageCircleHeart,
  MessageSquare,
  ShieldAlert,
  ShieldX,
  Sparkles
} from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { RequestsConfirm } from "@/components/admin-requests-fields";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import { PasswordInput, fieldErrorCode } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge, type StatusBadgeTone } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { adminLogin, adminLogout, getAdminDashboard } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { StaffRole } from "@/lib/api/types.gen";
import { liveAlertText } from "@/lib/crisis-alerts";
import { browserTimeZone } from "@/lib/dates";
import { useHzEvent } from "@/lib/events/provider";
import { brandReplacements, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus, usePageTitle } from "@/lib/use-page-title";
import { dropPendingBundle, hasUnconfirmedBundle, usePendingBundle } from "@/lib/pending-bundle";
import { useSession } from "@/lib/session/provider";
import { staffCanCounsel, staffCanModerate, staffRoleKey } from "@/lib/staff-roles";

const RADAR = [
  { key: "lonely", labelKey: "admin.emotionRadarLonely", color: "bg-blue-500" },
  { key: "anxious", labelKey: "admin.emotionRadarAnxious", color: "bg-amber-500" },
  { key: "overwhelmed", labelKey: "admin.emotionRadarOverwhelmed", color: "bg-rose-500" },
  { key: "sad", labelKey: "admin.emotionRadarSad", color: "bg-indigo-500" }
] as const;

/** What the sign-in page shows for a refused attempt, and whether it is about the sign-in words. */
export interface LoginFailure {
  /** Locale key of the message. */
  key: string;
  /** The field that gets focus and `aria-invalid` (the sign-in words). */
  field: "passphrase" | null;
  /** The sign-in words are cleared: they were not right, expired before first sign-in, or the page is out of date. */
  clearSecrets: boolean;
}

/**
 * Maps a refused three-word sign-in to its message (`null`: say nothing, the page aborted its own request).
 * The server gives one answer for unknown words, a disabled account or a production-refused development account
 * (`INVALID_CREDENTIALS`), and `ENROLLMENT_EXPIRED` when newly issued or reset words were never used in time.
 * `INVALID_PASSCODE` and `CLIENT_UPDATE_REQUIRED` answer the bodies of outdated pages.
 */
export function loginFailure(error: unknown): LoginFailure | null {
  if (error instanceof ApiError) {
    switch (error.code) {
      case "INVALID_CREDENTIALS":
      case "ENROLLMENT_EXPIRED":
        return { key: `error.${error.code}`, field: "passphrase", clearSecrets: true };
      case "RATE_LIMITED":
        return { key: "admin.rateLimited", field: null, clearSecrets: false };
      case "INVALID_PASSCODE":
      case "CLIENT_UPDATE_REQUIRED":
        return { key: `error.${error.code}`, field: null, clearSecrets: true };
      case "VALIDATION_FAILED":
        return { key: "error.VALIDATION_FAILED", field: fieldErrorCode(error, "passphrase") ? "passphrase" : null, clearSecrets: false };
      default:
        return { key: errorKey(error), field: null, clearSecrets: false };
    }
  }
  if (error instanceof DOMException && error.name === "AbortError") return null;
  return { key: errorKey(error), field: null, clearSecrets: false };
}

const NOTE = "rounded-xl border border-amber-500/25 bg-amber-500/10 p-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300";

/**
 * Staff sign-in with three generated words: no login id, no passkey. `POST /admin/login` checks the words and sets the
 * HttpOnly `46hz_admin` cookie; no token is handled in JS, and the words live only in this component's state.
 */
function StaffLogin() {
  const { t } = useI18n();
  const { refresh } = useSession();
  const router = useRouter();
  const errorParam = useSearchParams().get("error");
  const [words, setWords] = useState("");
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<LoginFailure | null>(() =>
    // v0.2.2 links: `?error=rate_limited` | `?error=1`.
    errorParam === "rate_limited"
      ? { key: "admin.rateLimited", field: null, clearSecrets: false }
      : errorParam
        ? { key: "error.INVALID_CREDENTIALS", field: null, clearSecrets: false }
        : null
  );
  const wordsRef = useRef<HTMLInputElement>(null);
  const request = useRef<AbortController | null>(null);
  const headingRef = useHeadingFocus();

  useEffect(() => () => request.current?.abort(), []);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    request.current?.abort();
    const controller = new AbortController();
    request.current = controller;
    setFailure(null);
    setPending(true);
    try {
      await adminLogin({ passphrase: words }, { signal: controller.signal });
      setWords("");
      setPending(false);
      if (errorParam) router.replace("/admin");
      await refresh();
    } catch (error) {
      if (controller.signal.aborted) return;
      const next = loginFailure(error);
      setPending(false);
      if (next?.clearSecrets) setWords("");
      setFailure(next);
      if (next?.field === "passphrase") requestAnimationFrame(() => wordsRef.current?.focus());
    }
  }

  const errorId = "staff-login-error";

  return (
    <section className="mx-auto max-w-md py-6">
      <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
        {t("admin.staffAccessTitle")}
      </h1>
      <p className="mt-2 text-sm text-muted-foreground leading-relaxed">{t("admin.loginSubtitle")}</p>
      <form
        onSubmit={handleSubmit}
        aria-describedby={failure ? errorId : undefined}
        className="mt-6 space-y-4 rounded-2xl border border-border/80 bg-surface p-6 shadow-soft"
      >
        <div>
          <PasswordInput
            inputRef={wordsRef}
            id="staff-login-passphrase"
            name="passphrase"
            label={t("admin.loginPassphraseLabel")}
            autoComplete="current-password"
            enterKeyHint="done"
            value={words}
            onChange={(value) => {
              setWords(value);
              if (failure?.field === "passphrase") setFailure(null);
            }}
            invalid={failure?.field === "passphrase"}
            describedBy={["staff-login-passphrase-hint", failure?.field === "passphrase" ? errorId : null].filter(Boolean).join(" ")}
          />
          <p id="staff-login-passphrase-hint" className="mt-1.5 text-xs text-muted-foreground leading-relaxed">
            {t("admin.loginPassphraseHint")}
          </p>
        </div>
        {failure ? (
          <p id={errorId} className="text-xs font-medium text-danger" role="alert">
            {t(failure.key)}
          </p>
        ) : null}
        <SubmitButton pending={pending} className="w-full">
          <KeyRound className="h-4 w-4" aria-hidden="true" />
          {t("admin.loginSubmit")}
        </SubmitButton>
      </form>
      <p
        role="note"
        className="mt-5 rounded-xl border border-border/60 bg-muted/35 px-3.5 py-2.5 text-xs leading-relaxed text-muted-foreground"
      >
        {t("admin.staffAccessNotice")}
      </p>
    </section>
  );
}

const percent = (value: number | null, fallback: string) => (value === null ? fallback : `${value}%`);

/**
 * The console home's header for every role: the title, the role, who is signed in, the browser alert switch and the
 * sign-out (with the question about a requests bundle not yet confirmed as saved), then the role's navigation.
 */
function StaffHeader({ role, title, subtitle }: { role: StaffRole; title: string; subtitle: string }) {
  const { t } = useI18n();
  const { clear, staff } = useSession();
  const [logoutError, setLogoutError] = useState<unknown>(null);
  const [confirmingLogout, setConfirmingLogout] = useState(false);
  const pendingBundle = usePendingBundle();
  const headingRef = useHeadingFocus();

  async function logout() {
    setLogoutError(null);
    try {
      await adminLogout();
      // Signed out on purpose: a bundle still in memory goes (an unconfirmed one only after the question below).
      dropPendingBundle();
      clear("staff");
    } catch (error) {
      if (error instanceof ApiError && error.status === 401) {
        dropPendingBundle();
        clear("staff");
        return;
      }
      setLogoutError(error);
    }
  }

  async function handleLogout() {
    if (hasUnconfirmedBundle()) {
      setConfirmingLogout(true);
      return;
    }
    await logout();
  }

  return (
    <>
      <div className="flex flex-wrap items-start justify-between gap-4 mb-6">
        <div>
          <div className="flex items-center gap-3">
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
        <div className="flex max-w-sm flex-col items-start gap-2">
          <CrisisAlertToggle compact />
          <form action={handleLogout}>
            <SubmitButton variant="secondary">{t("admin.logout")}</SubmitButton>
            {logoutError ? (
              <p role="alert" className="mt-2 text-xs font-semibold text-danger">
                {t(errorKey(logoutError))}
              </p>
            ) : null}
            {confirmingLogout && pendingBundle && !pendingBundle.confirmed ? (
              <div className="mt-2">
                <RequestsConfirm
                  id="admin-logout-bundle-confirm"
                  prompt={t("admin.requestsBundleSignOutConfirm")}
                  actionLabel={t("admin.logout")}
                  onConfirm={() => {
                    setConfirmingLogout(false);
                    void logout();
                  }}
                  onCancel={() => setConfirmingLogout(false)}
                  pending={false}
                  danger
                />
              </div>
            ) : null}
          </form>
        </div>
      </div>
      <AdminNav role={role} />
    </>
  );
}

/**
 * `/admin` for a COUNSELOR: no moderation dashboard (the server refuses it), only what the role is for and the way
 * into the counselor queue, under the same header (sign-out, alert switch, navigation).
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
  const { t } = useI18n();
  const { config } = useConfig();
  const { staffCapabilities } = useSession();
  const [toast, setToast] = useState("");
  const dashboard = useApiQuery(
    "admin-dashboard",
    (signal) => getAdminDashboard({ tz: browserTimeZone() ?? undefined }, { signal }),
    { auth: "staff" }
  );

  useHzEvent("moderation.alert", (alert) => {
    setToast(liveAlertText(alert, t));
    void dashboard.refetch();
  });
  // ADMIN streams also carry new counselor-queue letters: the queue count follows them.
  useHzEvent("counsel.letter", () => void dashboard.refetch());
  useHzEvent("resync", () => void dashboard.refetch());

  const header = (
    <>
      <StaffHeader role={role} title={t("admin.dashboardTitle", brandReplacements(config))} subtitle={t("admin.dashboardSubtitle")} />
      <div role="status" aria-live="polite" className={toast ? "mb-4 rounded-xl border border-rose-500/30 bg-rose-500/10 px-4 py-2.5 text-xs font-semibold text-rose-800 dark:text-rose-300" : "sr-only"}>
        {toast}
      </div>
    </>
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
      label: t("admin.metricsHighRisk"),
      value: highRisk,
      icon: ShieldAlert,
      tone: highRisk > 0 ? "danger" : "good",
      href: "/admin/letters?risk=HIGH",
      detail: t("admin.metricsHighRiskDetail")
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

  const radarItems = RADAR.map((entry) => {
    const item = data.emotionRadar.items.find((candidate) => candidate.key === entry.key);
    return { ...entry, label: t(entry.labelKey), count: item?.count ?? 0, percent: item?.percent ?? 0 };
  });

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      {header}

      {activeCounselors === 0 ? (
        <p role="note" data-testid="no-counselor-warning" className={`mb-4 ${NOTE}`}>
          {t("admin.noCounselorWarning")}
        </p>
      ) : null}

      {(data.pendingMaskingCount ?? 0) > 0 ? (
        <p role="note" data-testid="pending-masking-warning" className={`mb-4 ${NOTE}`}>
          {t("admin.pendingMaskingWarning", { count: String(data.pendingMaskingCount ?? 0) })}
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

      <div className="mt-6 rounded-2xl border border-border/80 bg-surface p-5 sm:p-6 shadow-soft">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/60 pb-3">
          <div className="flex items-center gap-2">
            <Activity className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
            <h2 className="text-sm font-bold tracking-tight text-foreground">{t("admin.emotionRadarTitle")}</h2>
          </div>
          <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
            <Sparkles className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
            <span>
              {t("admin.emotionRadarTotalAnalyzed")}: <strong className="text-foreground">{data.emotionRadar.sampleSize}</strong>
            </span>
          </div>
        </div>

        <p className="mt-3 text-xs leading-relaxed text-muted-foreground">{t("admin.emotionRadarDesc")}</p>

        <div className="mt-4 grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3">
          {radarItems.map((item) => (
            <Link
              key={item.key}
              href={`/admin/letters?tag=${item.key}`}
              className="group rounded-xl border border-border/70 bg-background/60 p-3.5 shadow-soft transition-all duration-200 hover:-translate-y-0.5 hover:border-accent/60 hover:bg-surface hover:shadow-tactile active:scale-[0.99]"
              title={t("admin.viewTagLettersTitle", { tag: item.label })}
            >
              <div className="flex items-center justify-between text-xs">
                <span className="font-semibold text-foreground group-hover:text-accent transition-colors flex items-center gap-1">
                  {item.label}
                  <ArrowUpRight className="h-3 w-3 opacity-0 group-hover:opacity-100 transition-opacity" aria-hidden="true" />
                </span>
                <span className="font-mono text-muted-foreground">
                  {t("admin.radarCountFormat", { count: String(item.count), percent: String(item.percent) })}
                </span>
              </div>
              <div className="mt-2.5 h-2 w-full rounded-full bg-muted overflow-hidden" aria-hidden="true">
                <div
                  className={`h-full rounded-full ${item.color} transition-all duration-500`}
                  style={{ width: `${Math.min(100, item.percent)}%` }}
                />
              </div>
            </Link>
          ))}
        </div>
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
  if (!staffRole) return <StaffLogin />;
  return counselorOnly ? <CounselorHome role={staffRole} /> : <Dashboard role={staffRole} />;
}

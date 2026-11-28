"use client";

import { useState } from "react";
import { Calendar, UserCheck, Users, UserX } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { OriginSummaryText } from "@/components/origin-summary";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { listAdminUsers, suspendUser } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { AdminUserItem } from "@/lib/api/types.gen";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate } from "@/lib/utils";

/** v0.2.2 showed the 80 newest users. */
const USER_LIMIT = 80;

function UserRow({ user, onChanged }: { user: AdminUserItem; onChanged: () => void }) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [error, setError] = useState<unknown>(null);
  const suspended = user.suspended || Boolean(user.suspendedAt);

  async function handleSuspend() {
    setError(null);
    try {
      await suspendUser(user.id, {});
      onChanged();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(failure);
    }
  }

  return (
    <article className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft transition-all hover:border-accent/40">
      <div>
        <div className="flex flex-wrap items-center gap-2">
          <span className="font-bold text-foreground">{user.anonymousHandle}</span>
          <span className="rounded-full bg-accent/10 px-2 py-0.5 text-3xs font-bold text-accent">
            {t("admin.userTrustScorePrefix")} {user.trustScore}
          </span>
          {suspended ? (
            <StatusBadge tone="danger">
              <span className="flex items-center gap-1">
                <UserX className="h-3 w-3" aria-hidden="true" /> {t("admin.userSuspendedBadge")}
              </span>
            </StatusBadge>
          ) : (
            <StatusBadge tone="good">
              <span className="flex items-center gap-1">
                <UserCheck className="h-3 w-3" aria-hidden="true" /> {t("admin.userActiveBadge")}
              </span>
            </StatusBadge>
          )}
        </div>

        <div className="mt-2 flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
          <span className="flex items-center gap-1 font-mono">
            <Calendar className="h-3 w-3" aria-hidden="true" />
            <time dateTime={new Date(user.createdAt).toISOString()}>{formatDate(user.createdAt, locale)}</time>
          </span>
          <span aria-hidden="true">•</span>
          <span>{t("admin.userLettersCount", { count: String(user.letterCount) })}</span>
          <span aria-hidden="true">•</span>
          <span>{t("admin.userRepliesCount", { count: String(user.replyCount) })}</span>
          <span aria-hidden="true">•</span>
          <span>
            {t("admin.complianceOriginLabel")} <OriginSummaryText origin={user.latestOrigin} />
          </span>
          <span aria-hidden="true">•</span>
          <span className="font-mono text-2xs text-muted-foreground">{t("admin.idPrefix", { id: `${user.id.slice(0, 10)}...` })}</span>
        </div>
        {error ? (
          <p role="alert" className="mt-2 text-xs font-semibold text-danger">
            {t(errorKey(error))}
          </p>
        ) : null}
      </div>

      {!suspended ? (
        <form action={handleSuspend}>
          <input type="hidden" name="userId" value={user.id} />
          <SubmitButton variant="danger">{t("admin.suspendUserButton")}</SubmitButton>
        </form>
      ) : (
        <span className="text-xs text-danger font-medium">{t("admin.userSuspendedStatus")}</span>
      )}
    </article>
  );
}

/** `/admin/users` (ADMIN content; MODERATOR sees the admin-required panel). */
export function AdminUsersView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.usersTitle"));
  const canLoad = guard.status === "ready" && guard.isAdmin;
  const list = useApiQuery(canLoad ? "admin-users" : null, (signal) => listAdminUsers({ limit: USER_LIMIT }, { signal }), {
    auth: "staff"
  });

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;
  const users = list.data?.items ?? [];

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <Users className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
                {t("admin.usersTitle")}
              </h1>
              {guard.adminRequired ? null : (
                <StatusBadge tone="neutral">{t("admin.personUnit", { count: String(users.length) })}</StatusBadge>
              )}
            </div>
            {guard.adminRequired ? null : <p className="mt-1 text-xs text-muted-foreground">{t("admin.usersSubtitle")}</p>}
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {guard.adminRequired ? (
        <AdminRequiredPanel />
      ) : list.error && !list.data ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
      ) : !list.data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-3">
          {/* Visible once per list: the OS family in each origin is self-reported. */}
          <p className="text-2xs text-muted-foreground">{t("admin.originDeviceHint")}</p>
          {users.map((user) => (
            <UserRow key={user.id} user={user} onChanged={() => void list.refetch()} />
          ))}
        </div>
      )}
    </section>
  );
}

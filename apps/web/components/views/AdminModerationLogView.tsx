"use client";

import { ArrowRight, Calendar, History, UserRound } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { getModerationLog } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { ActorRole, ModerationEventDto } from "@/lib/api/types.gen";
import { useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { staffRoleKey } from "@/lib/staff-roles";
import { formatDate } from "@/lib/utils";

/** v0.2.2 showed the 100 newest events. */
const LOG_LIMIT = 100;

/** Locale key of a staff role, or of the system for automatic actions (a role a newer server adds reads as unknown). */
export function actorRoleKey(role: ActorRole | string): string {
  if (role === "SYSTEM") return "admin.actorSystem";
  return staffRoleKey(role);
}

/**
 * Who acted: the account's current display name with its role, the role alone for rows written before personal
 * accounts (no `actorId`) or by an older server, and the system for automatic actions.
 */
export function eventActor(event: Pick<ModerationEventDto, "actorRole" | "actorId" | "actorName">): {
  name: string | null;
  roleKey: string;
} {
  const roleKey = actorRoleKey(event.actorRole);
  if (event.actorRole === "SYSTEM") return { name: null, roleKey };
  const name = event.actorId && event.actorName ? event.actorName : null;
  return { name, roleKey };
}

function ActorLine({ event }: { event: ModerationEventDto }) {
  const { t } = useI18n();
  const actor = eventActor(event);
  return (
    <p className="mt-2 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
      <UserRound className="h-3.5 w-3.5" aria-hidden="true" />
      <span className="font-semibold">{t("admin.logActorLabel")}</span>
      {actor.name ? <span className="font-semibold text-foreground">{actor.name}</span> : null}
      <StatusBadge tone={event.actorRole === "SYSTEM" ? "neutral" : "good"}>{t(actor.roleKey)}</StatusBadge>
    </p>
  );
}

/** `/admin/moderation-log` — the audit trail (codes and reasons are staff-facing audit data, shown as recorded). */
export function AdminModerationLogView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.logTitle"));
  const ready = guard.status === "ready";
  const log = useApiQuery(ready ? "admin-log" : null, (signal) => getModerationLog({ limit: LOG_LIMIT }, { signal }), {
    auth: "staff"
  });

  if (!ready) return <GuardFallback guard={guard} />;
  const events = log.data?.items ?? [];

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <History className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
                {t("admin.logTitle")}
              </h1>
              <StatusBadge tone="neutral">{t("admin.countUnit", { count: String(events.length) })}</StatusBadge>
            </div>
            <p className="mt-1 text-xs text-muted-foreground">{t("admin.logSubtitle")}</p>
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {log.error && !log.data ? (
        <ErrorPanel error={log.error} onRetry={() => void log.refetch()} headingLevel={2} />
      ) : !log.data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-3">
          {events.map((event) => (
            <article
              key={event.id}
              className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft transition-all hover:border-accent/40"
            >
              <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/40 pb-2.5">
                <div className="flex flex-wrap items-center gap-2">
                  <StatusBadge tone="neutral">{event.targetType.toUpperCase()}</StatusBadge>
                  <StatusBadge tone="neutral">{event.action}</StatusBadge>
                </div>
                <span className="text-xs text-muted-foreground flex items-center gap-1 font-mono">
                  <Calendar className="h-3 w-3" aria-hidden="true" />
                  <time dateTime={new Date(event.createdAt).toISOString()}>{formatDate(event.createdAt, locale)}</time>
                </span>
              </div>

              <div className="mt-3 flex flex-wrap items-center gap-2 text-xs font-mono">
                <span className="rounded bg-muted px-2 py-0.5 text-muted-foreground">
                  {event.previousStatus ?? t("admin.logInitialStatus")}
                </span>
                <ArrowRight className="h-3 w-3 text-muted-foreground" aria-hidden="true" />
                <span className="rounded bg-accent/15 px-2 py-0.5 font-bold text-accent">
                  {event.newStatus ?? t("admin.logUnspecifiedStatus")}
                </span>
              </div>

              <ActorLine event={event} />

              {event.reason ? (
                <p className="mt-2 text-xs leading-relaxed text-foreground bg-muted/20 rounded-lg p-2.5 border border-border/40 break-words">
                  <strong className="text-muted-foreground font-semibold">{t("admin.logReasonPrefix")} </strong>
                  {event.reason}
                </p>
              ) : null}

              <p className="mt-2 text-2xs font-mono text-muted-foreground break-all">
                {t("admin.logTargetIdPrefix")} {event.targetId}
              </p>
            </article>
          ))}

          {events.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm text-muted-foreground shadow-soft">
              {t("admin.noLogs")}
            </div>
          ) : null}
        </div>
      )}
    </section>
  );
}

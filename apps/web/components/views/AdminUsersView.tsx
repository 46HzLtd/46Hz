"use client";

import { useEffect, useId, useRef, useState } from "react";
import { Calendar, Gauge, Search, Trash2, UserCheck, Users, UserX } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { OriginSummaryText } from "@/components/origin-summary";
import { FieldMessage, STAFF_INPUT, STAFF_LABEL, fieldErrorCode, useFieldIds } from "@/components/staff-form-fields";
import { TrustScoreForm } from "@/components/trust-score-form";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { deleteUserMailbox, listAdminUsers, suspendUser } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { AdminUserItem } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { formatDate } from "@/lib/utils";

/** v0.2.2 showed the 80 newest users. */
const USER_LIMIT = 80;
/** Longest handle filter hz-server takes. */
const HANDLE_FILTER_MAX = 64;

/**
 * Deletes a person's whole letterbox on their request. It cannot be undone, so the admin types the handle again
 * (hz-server refuses another one) and says why, for the audit log.
 */
function DeleteMailboxForm({
  user,
  onCancel,
  onDeleted
}: {
  user: AdminUserItem;
  onCancel: () => void;
  onDeleted: () => void;
}) {
  const { t } = useI18n();
  const { config } = useConfig();
  const handleAuthError = useAuthErrorHandler();
  const ids = useFieldIds(["title", "handle", "handle-error", "reason", "reason-hint"]);
  const handleRef = useRef<HTMLInputElement>(null);
  const [handle, setHandle] = useState("");
  const [reason, setReason] = useState("");
  const [error, setError] = useState<unknown>(null);
  const mismatch = fieldErrorCode(error, "anonymousHandle") !== null;

  async function handleDelete() {
    setError(null);
    try {
      await deleteUserMailbox(user.id, { anonymousHandle: handle, reason });
      onDeleted();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(failure);
      if (fieldErrorCode(failure, "anonymousHandle") !== null) handleRef.current?.focus();
    }
  }

  return (
    <form
      action={handleDelete}
      aria-labelledby={ids.title}
      className="basis-full rounded-xl border border-danger/30 bg-danger/5 p-4"
    >
      <h2 id={ids.title} className="text-sm font-bold text-foreground">
        {t("admin.userDeleteTitle", { handle: user.anonymousHandle })}
      </h2>
      <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.userDeleteDesc")}</p>
      <div className="mt-4 grid gap-4 sm:grid-cols-2">
        <div>
          <label htmlFor={ids.handle} className={STAFF_LABEL}>
            {t("admin.userDeleteHandleLabel", { handle: user.anonymousHandle })}
          </label>
          <input
            ref={handleRef}
            id={ids.handle}
            name="anonymousHandle"
            type="text"
            required
            autoFocus
            autoComplete="off"
            spellCheck={false}
            value={handle}
            onChange={(event) => setHandle(event.target.value)}
            aria-invalid={mismatch ? true : undefined}
            aria-describedby={mismatch ? ids["handle-error"] : undefined}
            className={STAFF_INPUT}
          />
          <FieldMessage id={ids["handle-error"]} message={mismatch ? t("admin.userDeleteHandleMismatch") : null} />
        </div>
        <div>
          <label htmlFor={ids.reason} className={STAFF_LABEL}>
            {t("admin.userDeleteReasonLabel")}
          </label>
          <input
            id={ids.reason}
            name="reason"
            type="text"
            required
            autoComplete="off"
            maxLength={config.validation.staffReasonMax}
            value={reason}
            onChange={(event) => setReason(event.target.value)}
            aria-describedby={ids["reason-hint"]}
            className={STAFF_INPUT}
          />
          <p id={ids["reason-hint"]} className="mt-1.5 text-xs text-muted-foreground">
            {t("admin.userDeleteReasonHint")}
          </p>
        </div>
      </div>
      {error && !mismatch ? (
        <p role="alert" className="mt-3 text-xs font-semibold text-danger">
          {t(errorKey(error))}
        </p>
      ) : null}
      <div className="mt-4 flex flex-wrap items-center justify-end gap-3">
        <button type="button" onClick={onCancel} className={buttonVariants("secondary")}>
          {t("common.cancel")}
        </button>
        <SubmitButton variant="danger">{t("admin.userDeleteButton")}</SubmitButton>
      </div>
    </form>
  );
}

function UserRow({
  user,
  onChanged,
  onDeleted
}: {
  user: AdminUserItem;
  onChanged: () => void;
  onDeleted: (handle: string) => void;
}) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [error, setError] = useState<unknown>(null);
  const [correcting, setCorrecting] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const deleteButtonRef = useRef<HTMLButtonElement>(null);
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

      <div className="flex flex-wrap items-center gap-3">
        {!suspended ? (
          <form action={handleSuspend}>
            <input type="hidden" name="userId" value={user.id} />
            <SubmitButton variant="danger">{t("admin.suspendUserButton")}</SubmitButton>
          </form>
        ) : (
          <span className="text-xs text-danger font-medium">{t("admin.userSuspendedStatus")}</span>
        )}
        <button
          type="button"
          onClick={() => setCorrecting((open) => !open)}
          aria-expanded={correcting}
          className={buttonVariants("ghost")}
        >
          <Gauge className="h-4 w-4" aria-hidden="true" />
          <span>{t("admin.trustCorrectTitle")}</span>
        </button>
        <button
          ref={deleteButtonRef}
          type="button"
          onClick={() => setDeleting((open) => !open)}
          aria-expanded={deleting}
          className={buttonVariants("ghost")}
        >
          <Trash2 className="h-4 w-4" aria-hidden="true" />
          <span>{t("admin.userDeleteButton")}</span>
        </button>
      </div>
      {correcting ? (
        <TrustScoreForm
          targetType="USER"
          targetId={user.id}
          score={user.trustScore}
          onCorrected={onChanged}
          className="basis-full p-4 shadow-none"
        />
      ) : null}
      {deleting ? (
        <DeleteMailboxForm
          user={user}
          onCancel={() => {
            setDeleting(false);
            deleteButtonRef.current?.focus();
          }}
          onDeleted={() => onDeleted(user.anonymousHandle)}
        />
      ) : null}
    </article>
  );
}

/** `/admin/users` (ADMIN content; MODERATOR sees the admin-required panel). */
export function AdminUsersView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.usersTitle"));
  const canLoad = guard.status === "ready" && guard.isAdmin;
  const searchId = useId();
  const searchRef = useRef<HTMLInputElement>(null);
  const [search, setSearch] = useState("");
  const [handle, setHandle] = useState("");
  const [deletedHandle, setDeletedHandle] = useState<string | null>(null);
  // The row and its form are gone: the focus goes to the line that says so.
  const deletedRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    if (deletedHandle) deletedRef.current?.focus();
  }, [deletedHandle]);
  const list = useApiQuery(
    canLoad ? `admin-users:${handle}` : null,
    (signal) => listAdminUsers({ limit: USER_LIMIT, handle: handle || undefined }, { signal }),
    { auth: "staff" }
  );

  function showOnly(next: string) {
    setDeletedHandle(null);
    setSearch(next);
    setHandle(next.trim());
  }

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
      ) : (
        <div className="space-y-3">
          {/* Outside the list's own states: a search keeps its field, and the focus in it, while its answer loads or fails. */}
          <form
            role="search"
            onSubmit={(event) => {
              event.preventDefault();
              showOnly(search);
            }}
            className="flex flex-wrap items-end gap-3"
          >
            <div className="min-w-0 grow sm:max-w-xs">
              <label htmlFor={searchId} className={STAFF_LABEL}>
                {t("admin.userSearchLabel")}
              </label>
              <input
                ref={searchRef}
                id={searchId}
                name="handle"
                type="search"
                autoComplete="off"
                spellCheck={false}
                maxLength={HANDLE_FILTER_MAX}
                value={search}
                onChange={(event) => setSearch(event.target.value)}
                className={STAFF_INPUT}
              />
            </div>
            <button type="submit" className={buttonVariants("secondary")}>
              <Search className="h-4 w-4" aria-hidden="true" />
              <span>{t("admin.userSearchSubmit")}</span>
            </button>
            {handle ? (
              <button
                type="button"
                onClick={() => {
                  showOnly("");
                  // This button goes away with the filter.
                  searchRef.current?.focus();
                }}
                className={buttonVariants("ghost")}
              >
                {t("admin.userSearchClear")}
              </button>
            ) : null}
          </form>
          <p
            ref={deletedRef}
            tabIndex={-1}
            role="status"
            className={deletedHandle ? "text-sm font-semibold text-foreground" : "text-sm text-muted-foreground empty:sr-only"}
          >
            {deletedHandle
              ? t("admin.userDeleteDone", { handle: deletedHandle })
              : handle && list.data
                ? users.length > 0
                  ? t("admin.userSearchResult", { count: String(users.length) })
                  : t("admin.userSearchEmpty")
                : ""}
          </p>
          {list.error && !list.data ? (
            <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
          ) : !list.data ? (
            <PageSkeleton />
          ) : (
            <>
              {/* Visible once per list: the OS family in each origin is self-reported. */}
              <p className="text-2xs text-muted-foreground">{t("admin.originDeviceHint")}</p>
              {users.map((user) => (
                <UserRow
                  key={user.id}
                  user={user}
                  onChanged={() => void list.refetch()}
                  onDeleted={(gone) => {
                    setDeletedHandle(gone);
                    void list.refetch();
                  }}
                />
              ))}
            </>
          )}
        </div>
      )}
    </section>
  );
}
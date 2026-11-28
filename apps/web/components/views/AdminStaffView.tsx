"use client";

import { useEffect, useRef, useState } from "react";
import Link from "next/link";
import { Calendar, History, KeyRound, ShieldCheck, UserCog } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import {
  FieldMessage,
  PasskeyFacts,
  PassphraseReveal,
  STAFF_INPUT,
  STAFF_LABEL,
  boundValues,
  fieldErrorCode
} from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge, type StatusBadgeTone } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { TactileSelect } from "@/components/ui/tactile-select";
import { ApiError, errorKey } from "@/lib/api/client";
import {
  createStaffAccount,
  listStaffAccountEvents,
  listStaffAccounts,
  listStaffPasskeys,
  removeStaffPasskey,
  resetStaffAccount,
  updateStaffAccount
} from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import {
  StaffAccountStatusValues,
  StaffEventActionValues,
  type StaffAccountEventDto,
  type StaffAccountLimits,
  type StaffAccountSummary,
  type StaffPasskeyDto,
  type StaffPassphraseResponse,
  type StaffRole
} from "@/lib/api/types.gen";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { parseStaffRole, staffRoleKey } from "@/lib/staff-roles";
import { formatDate } from "@/lib/utils";

type Translate = ReturnType<typeof useI18n>["t"];

const SYSTEM_EVENTS = new Set(["LOCKED", "DEV_ACCOUNT_DISABLED"]);

/** A role's label; a role a newer server adds reads as unknown. */
export function roleLabel(role: string, t: Translate): string {
  return t(staffRoleKey(role));
}

/** Locale key of an account status (a value a newer server adds reads as unknown). */
export function staffStatusKey(status: string): string {
  return (StaffAccountStatusValues as readonly string[]).includes(status) ? `admin.staffStatus.${status}` : "status.unrecognized";
}

/** Locale key of an account event action. */
export function staffEventKey(action: string): string {
  return (StaffEventActionValues as readonly string[]).includes(action) ? `admin.staffEvent.${action}` : "status.unrecognized";
}

const STATUS_TONE: Record<string, StatusBadgeTone> = { ACTIVE: "good", DISABLED: "danger" };

/**
 * An event's `detail` for people: roles localized (`MODERATOR->ADMIN`, or the role of `CREATED`), renamed values
 * formatted (`old->new` -> `old → new`, for an account or a passkey), else as stored (a passkey's nickname).
 */
export function eventDetail(detail: string | null, t: Translate, action?: string): string | null {
  if (!detail) return null;
  if (action === "RENAMED" || action === "PASSKEY_RENAMED") {
    const arrow = detail.indexOf("->");
    if (arrow > 0 && arrow + 2 < detail.length) {
      return `${detail.slice(0, arrow)} → ${detail.slice(arrow + 2)}`;
    }
  }
  const change = /^(ADMIN|MODERATOR|COUNSELOR)->(ADMIN|MODERATOR|COUNSELOR)$/.exec(detail);
  if (change) return `${roleLabel(change[1], t)} → ${roleLabel(change[2], t)}`;
  if (parseStaffRole(detail)) return roleLabel(detail, t);
  return detail;
}

/** Locale key and values for a refused display name (`length_<min>_<max>`, `control_chars`, `type`). */
function displayNameMessage(limits: StaffAccountLimits): { key: string; values: Record<string, string> } {
  return { key: "admin.staffDisplayNameInvalid", values: boundValues(limits.displayName) };
}

/**
 * The role picker's choices. A save keeps exactly the role picked (`parseStaffRole`): a counselor is never turned into
 * a moderator, or back, by a form that only knew two roles.
 */
function roleOptions(t: Translate) {
  return [
    { value: "MODERATOR", label: t("admin.roleModerator") },
    { value: "COUNSELOR", label: t("admin.roleCounselor") },
    { value: "ADMIN", label: t("admin.roleAdmin") }
  ];
}

function CreateStaffForm({
  limits,
  onCreated
}: {
  limits: StaffAccountLimits;
  onCreated: (response: StaffPassphraseResponse) => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [loginId, setLoginId] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [role, setRole] = useState<StaffRole>("MODERATOR");
  const [pending, setPending] = useState(false);
  const [loginIdError, setLoginIdError] = useState<string | null>(null);
  const [nameError, setNameError] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const loginIdRef = useRef<HTMLInputElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setLoginIdError(null);
    setNameError(null);
    setFailure(null);
    setPending(true);
    try {
      const created = await createStaffAccount({ loginId: loginId.trim(), displayName: displayName.trim(), role });
      setLoginId("");
      setDisplayName("");
      setRole("MODERATOR");
      onCreated(created);
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      if (error instanceof ApiError && error.code === "LOGIN_ID_TAKEN") {
        setLoginIdError(t("error.LOGIN_ID_TAKEN"));
        requestAnimationFrame(() => loginIdRef.current?.focus());
      } else if (fieldErrorCode(error, "loginId") || fieldErrorCode(error, "displayName")) {
        if (fieldErrorCode(error, "loginId")) setLoginIdError(t("admin.staffLoginIdInvalid"));
        if (fieldErrorCode(error, "displayName")) {
          const message = displayNameMessage(limits);
          setNameError(t(message.key, message.values));
        }
        requestAnimationFrame(() => (fieldErrorCode(error, "loginId") ? loginIdRef : nameRef).current?.focus());
      } else {
        setFailure(t(errorKey(error)));
      }
    } finally {
      setPending(false);
    }
  }

  return (
    <section aria-labelledby="staff-create-title" className="stationery-card mb-6 p-6">
      <h2 id="staff-create-title" className="flex items-center gap-2 border-b border-border/60 pb-3 text-base font-bold text-foreground">
        <UserCog className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        {t("admin.staffCreateTitle")}
      </h2>
      <form onSubmit={handleSubmit} className="mt-4 grid gap-4 sm:grid-cols-3">
        <div>
          <label className={STAFF_LABEL} htmlFor="staff-create-login-id">
            {t("admin.loginIdLabel")}
          </label>
          <input
            ref={loginIdRef}
            id="staff-create-login-id"
            name="loginId"
            type="text"
            required
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            autoCorrect="off"
            minLength={limits.loginId.min}
            maxLength={limits.loginId.max}
            value={loginId}
            onChange={(event) => {
              setLoginId(event.target.value);
              setLoginIdError(null);
            }}
            aria-invalid={loginIdError ? true : undefined}
            aria-describedby={["staff-create-login-id-hint", loginIdError ? "staff-create-login-id-error" : null].filter(Boolean).join(" ")}
            className={`${STAFF_INPUT} font-mono`}
          />
          <FieldMessage id="staff-create-login-id-error" message={loginIdError} />
          <p id="staff-create-login-id-hint" className="mt-1.5 text-2xs leading-relaxed text-muted-foreground">
            {t("admin.staffLoginIdHint", boundValues(limits.loginId))}
          </p>
        </div>
        <div>
          <label className={STAFF_LABEL} htmlFor="staff-create-display-name">
            {t("admin.staffDisplayNameLabel")}
          </label>
          <input
            ref={nameRef}
            id="staff-create-display-name"
            name="displayName"
            type="text"
            required
            autoComplete="off"
            value={displayName}
            onChange={(event) => {
              setDisplayName(event.target.value);
              setNameError(null);
            }}
            aria-invalid={nameError ? true : undefined}
            aria-describedby={["staff-create-display-name-hint", nameError ? "staff-create-display-name-error" : null].filter(Boolean).join(" ")}
            className={STAFF_INPUT}
          />
          <FieldMessage id="staff-create-display-name-error" message={nameError} />
          <p id="staff-create-display-name-hint" className="mt-1.5 text-2xs leading-relaxed text-muted-foreground">
            {t("admin.staffDisplayNameHint", boundValues(limits.displayName))}
          </p>
        </div>
        <div>
          <label className={STAFF_LABEL} htmlFor="staff-create-role">
            {t("admin.staffRoleLabel")}
          </label>
          <TactileSelect
            id="staff-create-role"
            name="role"
            className="mt-1.5"
            value={role}
            onChange={(value) => setRole((current) => parseStaffRole(value) ?? current)}
            options={roleOptions(t)}
          />
        </div>
        {failure ? (
          <p role="alert" className="text-xs font-medium text-danger sm:col-span-3">
            {failure}
          </p>
        ) : null}
        <div className="sm:col-span-3">
          <SubmitButton pending={pending}>{t("admin.staffCreateSubmit")}</SubmitButton>
        </div>
      </form>
    </section>
  );
}

function StaffEvents({ account, version }: { account: StaffAccountSummary; version: number }) {
  const { t, locale } = useI18n();
  const events = useApiQuery(
    `staff-events-${account.id}-${version}`,
    (signal) => listStaffAccountEvents(account.id, { signal }),
    { auth: "staff" }
  );
  const items: StaffAccountEventDto[] = events.data?.items ?? [];
  return (
    <section aria-label={t("admin.staffEventsTitle", { name: account.displayName })} className="mt-3 rounded-xl border border-border/60 bg-background/60 p-3">
      {events.error && !events.data ? (
        <p role="alert" className="text-xs font-medium text-danger">
          {t(errorKey(events.error))}
        </p>
      ) : !events.data ? (
        <p className="text-xs text-muted-foreground">{t("common.loadingAria")}</p>
      ) : items.length === 0 ? (
        <p className="text-xs text-muted-foreground">{t("admin.staffEventsEmpty")}</p>
      ) : (
        <ol className="space-y-2">
          {items.map((event) => {
            const detail = eventDetail(event.detail, t, event.action);
            const actor =
              event.actorName ??
              (event.actorId ? null : SYSTEM_EVENTS.has(event.action) ? t("admin.actorSystem") : t("admin.staffEventConsole"));
            return (
              <li key={event.id} className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs">
                <span className="flex items-center gap-1 font-mono text-muted-foreground">
                  <Calendar className="h-3 w-3" aria-hidden="true" />
                  <time dateTime={event.createdAt}>{formatDate(event.createdAt, locale)}</time>
                </span>
                <span className="font-semibold text-foreground">{t(staffEventKey(event.action))}</span>
                {detail ? <span className="text-muted-foreground">({detail})</span> : null}
                {actor ? (
                  <span className="text-muted-foreground">
                    {t("admin.logActorLabel")} {actor}
                  </span>
                ) : null}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}

/**
 * Another account's passkeys (names and dates only, ADMIN): remove one after a confirmation, which ends every sign-in
 * of the account (removing the last one leaves it waiting for a reset). Your own passkeys are managed in My account,
 * so your own row lists them without the remove button.
 */
function StaffPasskeys({
  account,
  isSelf,
  version,
  onRemoved
}: {
  account: StaffAccountSummary;
  isSelf: boolean;
  version: number;
  onRemoved: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const passkeys = useApiQuery(
    `staff-passkeys-${account.id}-${version}`,
    (signal) => listStaffPasskeys(account.id, { signal }),
    { auth: "staff" }
  );
  const [confirming, setConfirming] = useState<StaffPasskeyDto | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const promptRef = useRef<HTMLParagraphElement>(null);

  useEffect(() => {
    if (confirming) promptRef.current?.focus();
  }, [confirming]);

  async function remove(passkey: StaffPasskeyDto) {
    if (pending) return;
    setError(null);
    setPending(true);
    try {
      await removeStaffPasskey(account.id, passkey.id);
      setConfirming(null);
      // The parent bumps `version`: the list (and the history) load again.
      onRemoved();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(t(errorKey(failure)));
    } finally {
      setPending(false);
    }
  }

  const items = passkeys.data?.items ?? [];
  return (
    <section aria-label={t("admin.staffPasskeysTitle", { name: account.displayName })} className="mt-3 rounded-xl border border-border/60 bg-background/60 p-3">
      {passkeys.error && !passkeys.data ? (
        <p role="alert" className="text-xs font-medium text-danger">
          {t(errorKey(passkeys.error))}
        </p>
      ) : !passkeys.data ? (
        <p className="text-xs text-muted-foreground">{t("common.loadingAria")}</p>
      ) : items.length === 0 ? (
        <p className="text-xs text-muted-foreground">{t("admin.staffPasskeysEmpty")}</p>
      ) : (
        <ul className="space-y-2.5">
          {items.map((passkey) => (
            <li key={passkey.id} className="text-xs">
              <div className="flex flex-wrap items-center gap-2">
                <KeyRound className="h-3.5 w-3.5 text-accent" aria-hidden="true" />
                <span className="font-semibold text-foreground break-all">{passkey.nickname}</span>
                {isSelf || confirming?.id === passkey.id ? null : (
                  <button
                    type="button"
                    className={buttonVariants("ghost")}
                    aria-label={t("admin.staffPasskeyRemoveAria", { passkey: passkey.nickname })}
                    onClick={() => {
                      setError(null);
                      setConfirming(passkey);
                    }}
                  >
                    {t("admin.passkeyRemove")}
                  </button>
                )}
              </div>
              <PasskeyFacts passkey={passkey} />
              {confirming?.id === passkey.id ? (
                <div role="group" aria-describedby={`staff-passkey-${passkey.id}-prompt`} className="mt-2 rounded-xl border border-amber-500/30 bg-amber-500/10 p-3">
                  <p id={`staff-passkey-${passkey.id}-prompt`} ref={promptRef} tabIndex={-1} className="leading-relaxed text-foreground outline-none">
                    {t("admin.staffPasskeyRemoveConfirm", { passkey: passkey.nickname, name: account.displayName })}
                  </p>
                  <div className="mt-2 flex flex-wrap gap-2">
                    <button type="button" disabled={pending} aria-busy={pending} className={buttonVariants("danger")} onClick={() => void remove(passkey)}>
                      {t("admin.passkeyRemove")}
                    </button>
                    <button type="button" className={buttonVariants("ghost")} onClick={() => setConfirming(null)}>
                      {t("common.cancel")}
                    </button>
                  </div>
                </div>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      {error ? (
        <p role="alert" className="mt-2 text-xs font-semibold text-danger">
          {error}
        </p>
      ) : null}
    </section>
  );
}

type RowMode = "rename" | "role" | "disable" | "enable" | "reset" | null;

function StaffRow({
  account,
  isSelf,
  limits,
  onChanged,
  onReset,
  onSaved
}: {
  account: StaffAccountSummary;
  isSelf: boolean;
  limits: StaffAccountLimits;
  onChanged: () => void;
  onReset: (response: StaffPassphraseResponse) => void;
  onSaved: () => void;
}) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const { refresh } = useSession();
  const [mode, setMode] = useState<RowMode>(null);
  const [name, setName] = useState(account.displayName);
  const [role, setRole] = useState<StaffRole>(account.role);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [showEvents, setShowEvents] = useState(false);
  const [showPasskeys, setShowPasskeys] = useState(false);
  const [eventsVersion, setEventsVersion] = useState(0);
  const promptRef = useRef<HTMLParagraphElement>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const firstActionRef = useRef<HTMLButtonElement>(null);
  const returnFocusRef = useRef(false);

  useEffect(() => {
    if (mode === "rename") {
      nameRef.current?.focus();
    } else if (mode) {
      promptRef.current?.focus();
    } else if (returnFocusRef.current) {
      returnFocusRef.current = false;
      firstActionRef.current?.focus();
    }
  }, [mode]);

  function open(next: RowMode) {
    setError(null);
    setName(account.displayName);
    setRole(account.role);
    returnFocusRef.current = true;
    setMode(next);
  }

  async function run(
    action: () => Promise<StaffPassphraseResponse | StaffAccountSummary>,
    after?: (result: StaffPassphraseResponse | StaffAccountSummary) => void,
    returnFocus = true
  ) {
    if (pending) return;
    setError(null);
    setPending(true);
    try {
      const result = await action();
      returnFocusRef.current = returnFocus;
      setMode(null);
      setEventsVersion((value) => value + 1);
      after?.(result);
      onChanged();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      if (fieldErrorCode(failure, "displayName")) {
        const message = displayNameMessage(limits);
        setError(t(message.key, message.values));
      } else if (fieldErrorCode(failure, "status") === "needs_reset") {
        setError(t("admin.staffEnableNeedsReset"));
      } else {
        // 409 SELF_CHANGE_REFUSED / LAST_ADMIN, 404, 422 and the rest: said right here, next to the account.
        setError(t(errorKey(failure)));
      }
    } finally {
      setPending(false);
    }
  }

  const confirmPrompt: Record<"disable" | "enable" | "reset" | "role", string> = {
    disable: t("admin.staffDisableConfirm", { name: account.displayName }),
    enable: account.needsReset ? t("admin.staffEnableNeedsReset") : t("admin.staffEnableConfirm", { name: account.displayName }),
    reset: t("admin.staffResetConfirm", { name: account.displayName }),
    role: t("admin.staffRoleConfirm", { name: account.displayName })
  };
  const promptId = `staff-${account.id}-prompt`;
  const errorId = `staff-${account.id}-error`;
  const disabled = account.status === "DISABLED";

  return (
    <article
      aria-labelledby={`staff-${account.id}-name`}
      className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft transition-all hover:border-accent/40"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h3 id={`staff-${account.id}-name`} className="font-bold text-foreground">
          {account.displayName}
        </h3>
        <span className="font-mono text-xs text-muted-foreground">{account.loginId}</span>
        {isSelf ? <StatusBadge tone="neutral">{t("admin.staffYouBadge")}</StatusBadge> : null}
        <StatusBadge tone={account.role === "ADMIN" ? "good" : "neutral"}>{roleLabel(account.role, t)}</StatusBadge>
        <StatusBadge tone={STATUS_TONE[account.status] ?? "neutral"}>{t(staffStatusKey(account.status))}</StatusBadge>
        {account.needsReset ? <StatusBadge tone="warning">{t("admin.staffNeedsResetBadge")}</StatusBadge> : null}
        {account.enrollmentPending ? (
          account.needsReset ? null : <StatusBadge tone="warning">{t("admin.staffEnrollmentPendingBadge")}</StatusBadge>
        ) : (
          <StatusBadge tone="good">
            <span className="flex items-center gap-1">
              <KeyRound className="h-3 w-3" aria-hidden="true" />
              {t("admin.staffPasskeysBadge", { count: String(account.passkeys) })}
            </span>
          </StatusBadge>
        )}
      </div>
      <p className="mt-2 flex flex-wrap items-center gap-3 text-xs text-muted-foreground">
        <span>
          {account.lastLoginAt
            ? t("admin.staffLastLogin", { time: formatDate(account.lastLoginAt, locale) })
            : t("admin.staffNeverLoggedIn")}
        </span>
        <span aria-hidden="true">•</span>
        <span>
          {t("admin.accountCreatedLabel")} <time dateTime={account.createdAt}>{formatDate(account.createdAt, locale)}</time>
        </span>
      </p>
      {account.enrollmentPending && account.enrollmentExpiresAt && !account.needsReset ? (
        <p className="mt-1 text-xs text-muted-foreground">
          {t("admin.staffEnrollmentExpires", { time: formatDate(account.enrollmentExpiresAt, locale) })}
        </p>
      ) : null}

      {mode === null ? (
        <div className="mt-3 flex flex-wrap gap-2">
          <button ref={firstActionRef} type="button" className={buttonVariants("secondary")} onClick={() => open("rename")}>
            {t("admin.staffRename")}
          </button>
          {isSelf ? null : (
            <>
              <button type="button" className={buttonVariants("secondary")} onClick={() => open("role")}>
                {t("admin.staffRoleSave")}
              </button>
              {disabled ? (
                <button type="button" className={buttonVariants("secondary")} onClick={() => open("enable")}>
                  {t("admin.staffEnable")}
                </button>
              ) : (
                <button type="button" className={buttonVariants("secondary")} onClick={() => open("disable")}>
                  {t("admin.staffDisable")}
                </button>
              )}
              <button type="button" className={buttonVariants("secondary")} onClick={() => open("reset")}>
                {t("admin.staffReset")}
              </button>
            </>
          )}
          <button
            type="button"
            className={buttonVariants("ghost")}
            aria-expanded={showPasskeys}
            onClick={() => setShowPasskeys((value) => !value)}
          >
            <KeyRound className="h-4 w-4" aria-hidden="true" />
            {showPasskeys ? t("admin.staffPasskeysHide") : t("admin.staffPasskeysShow")}
          </button>
          <button
            type="button"
            className={buttonVariants("ghost")}
            aria-expanded={showEvents}
            onClick={() => setShowEvents((value) => !value)}
          >
            <History className="h-4 w-4" aria-hidden="true" />
            {showEvents ? t("admin.staffEventsHide") : t("admin.staffEventsShow")}
          </button>
        </div>
      ) : null}

      {isSelf && mode === null ? (
        <p className="mt-2 text-xs leading-relaxed text-muted-foreground">
          {t("admin.staffSelfNote")}{" "}
          <Link href="/admin/account" className="inline-flex min-h-[44px] items-center font-semibold text-accent hover:underline">
            {t("admin.navAccount")}
          </Link>
        </p>
      ) : null}

      {mode === "rename" ? (
        <form
          className="mt-3 flex flex-wrap items-end gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            void run(
              () => updateStaffAccount(account.id, { displayName: name.trim() }),
              () => {
                onSaved();
                if (isSelf) void refresh();
              }
            );
          }}
        >
          <div className="min-w-[200px] flex-1">
            <label className={STAFF_LABEL} htmlFor={`staff-${account.id}-rename`}>
              {t("admin.staffDisplayNameLabel")}
            </label>
            <input
              ref={nameRef}
              id={`staff-${account.id}-rename`}
              name="displayName"
              type="text"
              required
              autoComplete="off"
              value={name}
              onChange={(event) => setName(event.target.value)}
              aria-invalid={error ? true : undefined}
              aria-describedby={error ? errorId : undefined}
              className={STAFF_INPUT}
            />
          </div>
          <SubmitButton pending={pending}>{t("admin.staffRenameSave")}</SubmitButton>
          <button type="button" className={buttonVariants("ghost")} onClick={() => setMode(null)}>
            {t("common.cancel")}
          </button>
        </form>
      ) : null}

      {mode === "role" ? (
        <form
          className="mt-3 space-y-2"
          aria-describedby={promptId}
          onSubmit={(event) => {
            event.preventDefault();
            void run(() => updateStaffAccount(account.id, { role }), onSaved);
          }}
        >
          <p id={promptId} ref={promptRef} tabIndex={-1} className="text-xs leading-relaxed text-foreground outline-none">
            {confirmPrompt.role}
          </p>
          <div className="flex flex-wrap items-end gap-2">
            <div className="min-w-[200px]">
              <label className={STAFF_LABEL} htmlFor={`staff-${account.id}-role`}>
                {t("admin.staffRoleLabel")}
              </label>
              <TactileSelect
                id={`staff-${account.id}-role`}
                name="role"
                className="mt-1.5"
                value={role}
                onChange={(value) => setRole((current) => parseStaffRole(value) ?? current)}
                options={roleOptions(t)}
              />
            </div>
            <SubmitButton pending={pending} disabled={role === account.role}>
              {t("admin.staffRoleSave")}
            </SubmitButton>
            <button type="button" className={buttonVariants("ghost")} onClick={() => setMode(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </form>
      ) : null}

      {mode === "disable" || mode === "enable" || mode === "reset" ? (
        <div role="group" aria-describedby={promptId} className="mt-3 rounded-xl border border-amber-500/30 bg-amber-500/10 p-3">
          <p id={promptId} ref={promptRef} tabIndex={-1} className="text-xs leading-relaxed text-foreground outline-none">
            {confirmPrompt[mode]}
          </p>
          <div className="mt-2 flex flex-wrap gap-2">
            {mode === "enable" && account.needsReset ? null : (
              <button
                type="button"
                disabled={pending}
                aria-busy={pending}
                className={buttonVariants(mode === "enable" ? "primary" : "danger")}
                onClick={() => {
                  if (mode === "reset") {
                    void run(
                      () => resetStaffAccount(account.id),
                      (result) => onReset(result as StaffPassphraseResponse),
                      false
                    );
                  } else {
                    void run(() => updateStaffAccount(account.id, { status: mode === "enable" ? "ACTIVE" : "DISABLED" }), onSaved);
                  }
                }}
              >
                {mode === "reset" ? t("admin.staffReset") : mode === "enable" ? t("admin.staffEnable") : t("admin.staffDisable")}
              </button>
            )}
            <button type="button" className={buttonVariants("ghost")} onClick={() => setMode(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      ) : null}

      {error ? (
        <p id={errorId} role="alert" className="mt-2 text-xs font-semibold text-danger">
          {error}
        </p>
      ) : null}

      {showPasskeys ? (
        <StaffPasskeys
          account={account}
          isSelf={isSelf}
          version={eventsVersion}
          onRemoved={() => {
            setEventsVersion((value) => value + 1);
            onChanged();
            onSaved();
          }}
        />
      ) : null}
      {showEvents ? <StaffEvents account={account} version={eventsVersion} /> : null}
    </article>
  );
}

/**
 * `/admin/staff` (ADMIN; a MODERATOR sees the admin-required panel): every personal staff account. Create one (its
 * three enrollment words are shown once: the holder creates their first passkey with them before they expire), see
 * which accounts still wait for that first passkey, rename, change the role, disable or enable, list an account's
 * passkeys and remove one, reset (every passkey removed, new enrollment words shown once), and read each account's
 * history. The server refuses changing your own role, status or passkeys here (`SELF_CHANGE_REFUSED`), leaving no
 * active admin (`LAST_ADMIN`), or enabling an account with neither a passkey nor working words (`needs_reset`); all
 * are explained next to the account.
 */
export function AdminStaffView() {
  const guard = useRequireStaff({ adminOnly: true });
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.staffTitle"));
  const canLoad = guard.status === "ready" && guard.isAdmin;
  const list = useApiQuery(canLoad ? "admin-staff" : null, (signal) => listStaffAccounts({ signal }), { auth: "staff" });
  const revealSeq = useRef(0);
  const [reveal, setReveal] = useState<{ response: StaffPassphraseResponse; seq: number } | null>(null);
  const [announcement, setAnnouncement] = useState("");

  if (guard.status !== "ready") return <GuardFallback guard={guard} />;
  const accounts = list.data?.items ?? [];
  const selfId = guard.account?.id ?? null;

  function changed() {
    void list.refetch();
  }

  function showReveal(response: StaffPassphraseResponse) {
    revealSeq.current += 1;
    setReveal({ response, seq: revealSeq.current });
  }

  function saved() {
    setAnnouncement("");
    requestAnimationFrame(() => setAnnouncement(t("admin.staffSaved")));
  }

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="mb-6 flex flex-wrap items-center justify-between gap-3">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <ShieldCheck className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <div className="flex items-center gap-2">
              <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
                {t("admin.staffTitle")}
              </h1>
              {guard.adminRequired || !list.data ? null : (
                <StatusBadge tone="neutral">{t("admin.countUnit", { count: String(accounts.length) })}</StatusBadge>
              )}
            </div>
            {guard.adminRequired ? null : <p className="mt-1 text-xs text-muted-foreground">{t("admin.staffSubtitle")}</p>}
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      <div role="status" aria-live="polite" className="sr-only">
        {announcement}
      </div>

      {guard.adminRequired ? (
        <AdminRequiredPanel />
      ) : list.error && !list.data ? (
        <ErrorPanel error={list.error} onRetry={() => void list.refetch()} headingLevel={2} />
      ) : !list.data ? (
        <PageSkeleton />
      ) : (
        <>
          {reveal ? (
            <PassphraseReveal
              key={reveal.seq}
              id="staff-passphrase-title"
              title={t("admin.staffPassphraseTitle", { loginId: reveal.response.account.loginId })}
              body={t("admin.staffPassphraseBody")}
              passphrase={reveal.response.passphrase}
              note={
                reveal.response.account.enrollmentExpiresAt
                  ? t("admin.staffEnrollmentExpires", { time: formatDate(reveal.response.account.enrollmentExpiresAt, locale) })
                  : null
              }
              warning={t("admin.staffPassphraseWarning")}
              dismissLabel={t("admin.staffPassphraseDismiss")}
              onDismiss={() => setReveal(null)}
            />
          ) : null}
          <CreateStaffForm
            limits={list.data.limits}
            onCreated={(created) => {
              showReveal(created);
              changed();
            }}
          />
          <div className="space-y-3">
            {accounts.map((account) => (
              <StaffRow
                key={account.id}
                account={account}
                isSelf={account.id === selfId}
                limits={list.data!.limits}
                onChanged={changed}
                onSaved={saved}
                onReset={showReveal}
              />
            ))}
          </div>
        </>
      )}
    </section>
  );
}

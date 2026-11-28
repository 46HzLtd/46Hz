"use client";

import { useEffect, useRef, useState } from "react";
import { KeyRound, Plus, ShieldCheck } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import {
  FieldMessage,
  PasskeyFacts,
  STAFF_INPUT,
  STAFF_LABEL,
  boundValues,
  characterCount,
  fieldErrorCode
} from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import {
  addStaffPasskey,
  addStaffPasskeyOptions,
  getStaffAccount,
  listOwnStaffPasskeys,
  removeOwnStaffPasskey,
  renameOwnStaffPasskey
} from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type {
  AddPasskeyOptionsResponse,
  PasskeyAssertion,
  StaffOwnAccountResponse,
  StaffPasskeyDto,
  StaffPasskeyLimits
} from "@/lib/api/types.gen";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { staffRoleKey } from "@/lib/staff-roles";
import { formatDate } from "@/lib/utils";
import { ceremonyMessageKey, createPasskey, getPasskey, passkeySupport } from "@/lib/webauthn";

type Message = { key: string; values?: Record<string, string> };

/**
 * Copy for a refused passkey call: the server's code (the sign-in limiter guards adding one too; duplicate
 * passkeys get the add-flow wording), or the browser's own refusal of a ceremony (`null`: the page aborted it,
 * say nothing).
 */
export function passkeyMessage(error: unknown): Message | null {
  if (error instanceof ApiError) {
    if (error.code === "RATE_LIMITED") return { key: "admin.rateLimited" };
    if (error.code === "CONFLICT") return { key: "admin.passkeyAddAlreadyRegistered" };
    return { key: errorKey(error) };
  }
  const key = ceremonyMessageKey(error);
  if (!key) return null;
  return { key: key === "admin.passkeyAlreadyRegistered" ? "admin.passkeyAddAlreadyRegistered" : key };
}

/** A nickname the server would refuse (1..max characters after trimming, no control characters); blank is allowed where it is optional. */
export function nicknameRefused(nickname: string, limits: StaffPasskeyLimits, optional: boolean): boolean {
  const trimmed = nickname.trim();
  if (!trimmed) return !optional;
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f-\u009f]/.test(trimmed)) return true;
  const count = characterCount(trimmed);
  return count < limits.nickname.min || count > limits.nickname.max;
}

const CARD = "stationery-card p-6";
const NOTE = "rounded-xl border border-amber-500/25 bg-amber-500/10 p-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300";

function PasskeyRow({
  passkey,
  limits,
  onlyOne,
  onRenamed,
  onRemoved
}: {
  passkey: StaffPasskeyDto;
  limits: StaffPasskeyLimits;
  onlyOne: boolean;
  onRenamed: () => void;
  onRemoved: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [mode, setMode] = useState<"rename" | "remove" | null>(null);
  const [name, setName] = useState(passkey.nickname);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<Message | null>(null);
  const nameRef = useRef<HTMLInputElement>(null);
  const promptRef = useRef<HTMLParagraphElement>(null);
  const firstActionRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef(false);

  useEffect(() => {
    if (mode === "rename") nameRef.current?.focus();
    else if (mode === "remove") promptRef.current?.focus();
    else if (returnFocus.current) {
      returnFocus.current = false;
      firstActionRef.current?.focus();
    }
  }, [mode]);

  function open(next: "rename" | "remove" | null) {
    setError(null);
    setName(passkey.nickname);
    returnFocus.current = true;
    setMode(next);
  }

  const invalidName: Message = { key: "admin.staffDisplayNameInvalid", values: boundValues(limits.nickname) };

  async function rename(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    if (nicknameRefused(name, limits, false)) {
      setError(invalidName);
      nameRef.current?.focus();
      return;
    }
    setError(null);
    setPending(true);
    try {
      await renameOwnStaffPasskey(passkey.id, { nickname: name.trim() });
      returnFocus.current = true;
      setMode(null);
      onRenamed();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(fieldErrorCode(failure, "nickname") ? invalidName : passkeyMessage(failure));
    } finally {
      setPending(false);
    }
  }

  async function remove() {
    if (pending) return;
    setError(null);
    setPending(true);
    try {
      await removeOwnStaffPasskey(passkey.id);
      onRemoved();
    } catch (failure) {
      if (handleAuthError(failure, "staff")) return;
      setError(passkeyMessage(failure));
    } finally {
      setPending(false);
    }
  }

  const titleId = `passkey-${passkey.id}-name`;
  const errorId = `passkey-${passkey.id}-error`;
  return (
    <li aria-labelledby={titleId} className="rounded-xl border border-border/70 bg-background/60 p-4">
      <div className="flex flex-wrap items-center gap-2">
        <KeyRound className="h-4 w-4 text-accent" aria-hidden="true" />
        <h3 id={titleId} className="text-sm font-bold text-foreground break-all">
          {passkey.nickname}
        </h3>
      </div>
      <PasskeyFacts passkey={passkey} />

      {mode === null ? (
        <div className="mt-3 flex flex-wrap gap-2">
          <button ref={firstActionRef} type="button" className={buttonVariants("secondary")} onClick={() => open("rename")}>
            {t("admin.staffRename")}
          </button>
          {onlyOne ? null : (
            <button type="button" className={buttonVariants("secondary")} onClick={() => open("remove")}>
              {t("admin.passkeyRemove")}
            </button>
          )}
        </div>
      ) : null}
      {onlyOne && mode === null ? <p className="mt-2 max-w-[60ch] text-xs leading-relaxed text-muted-foreground">{t("admin.passkeyLastNote")}</p> : null}

      {mode === "rename" ? (
        <form className="mt-3 flex flex-wrap items-end gap-2" onSubmit={rename}>
          <div className="min-w-[200px] flex-1">
            <label className={STAFF_LABEL} htmlFor={`passkey-${passkey.id}-rename`}>
              {t("admin.passkeyNicknameLabel")}
            </label>
            <input
              ref={nameRef}
              id={`passkey-${passkey.id}-rename`}
              name="nickname"
              type="text"
              required
              autoComplete="off"
              maxLength={limits.nickname.max}
              value={name}
              onChange={(event) => {
                setName(event.target.value);
                setError(null);
              }}
              aria-invalid={error ? true : undefined}
              aria-describedby={error ? errorId : undefined}
              className={STAFF_INPUT}
            />
          </div>
          <SubmitButton pending={pending}>{t("admin.staffRenameSave")}</SubmitButton>
          <button type="button" className={buttonVariants("ghost")} onClick={() => open(null)}>
            {t("common.cancel")}
          </button>
        </form>
      ) : null}

      {mode === "remove" ? (
        <div role="group" aria-describedby={`passkey-${passkey.id}-prompt`} className="mt-3 rounded-xl border border-amber-500/30 bg-amber-500/10 p-3">
          <p id={`passkey-${passkey.id}-prompt`} ref={promptRef} tabIndex={-1} className="text-xs leading-relaxed text-foreground outline-none">
            {t("admin.passkeyRemoveConfirm", { name: passkey.nickname })}
          </p>
          <div className="mt-2 flex flex-wrap gap-2">
            <button type="button" disabled={pending} aria-busy={pending} className={buttonVariants("danger")} onClick={() => void remove()}>
              {t("admin.passkeyRemove")}
            </button>
            <button type="button" className={buttonVariants("ghost")} onClick={() => open(null)}>
              {t("common.cancel")}
            </button>
          </div>
        </div>
      ) : null}

      {error ? (
        <p id={errorId} role="alert" className="mt-2 text-xs font-semibold text-danger">
          {t(error.key, error.values)}
        </p>
      ) : null}
    </li>
  );
}

type AddStage = "idle" | "check" | "create";

/**
 * Adding another passkey, in three clicks so each browser prompt follows its own user gesture: one call gets one
 * challenge for both steps; a passkey the holder already has confirms it is them (the fresh check); then the new one
 * is created, and both answers go to the server together. Adding ends no session.
 */
function AddPasskeyPanel({ limits, count, onAdded }: { limits: StaffPasskeyLimits; count: number; onAdded: () => void }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [support] = useState(() => passkeySupport());
  const [stage, setStage] = useState<AddStage>("idle");
  const [options, setOptions] = useState<AddPasskeyOptionsResponse | null>(null);
  const [stepUp, setStepUp] = useState<PasskeyAssertion | null>(null);
  const [nickname, setNickname] = useState("");
  const [pending, setPending] = useState(false);
  const [message, setMessage] = useState<Message | null>(null);
  const [nicknameError, setNicknameError] = useState<Message | null>(null);
  const stepRef = useRef<HTMLParagraphElement>(null);
  const ceremony = useRef<AbortController | null>(null);
  const full = count >= limits.max;

  useEffect(() => () => ceremony.current?.abort(), []);
  useEffect(() => {
    if (stage !== "idle") stepRef.current?.focus();
  }, [stage]);

  function begin(): AbortController {
    ceremony.current?.abort();
    const controller = new AbortController();
    ceremony.current = controller;
    setMessage(null);
    setNicknameError(null);
    setPending(true);
    return controller;
  }

  function reset() {
    ceremony.current?.abort();
    setStage("idle");
    setOptions(null);
    setStepUp(null);
    setPending(false);
  }

  /** A server refusal used the challenge up (or nothing can go on): start again from the button. */
  function refused(error: unknown, controller: AbortController) {
    if (controller.signal.aborted) return;
    if (handleAuthError(error, "staff")) return;
    setPending(false);
    if (error instanceof ApiError) {
      setStage("idle");
      setOptions(null);
      setStepUp(null);
      if (fieldErrorCode(error, "nickname")) {
        setNicknameError({ key: "admin.staffDisplayNameInvalid", values: boundValues(limits.nickname) });
        return;
      }
    }
    setMessage(passkeyMessage(error));
  }

  async function start() {
    if (pending) return;
    const controller = begin();
    try {
      const next = await addStaffPasskeyOptions({ signal: controller.signal });
      setOptions(next);
      setStepUp(null);
      setPending(false);
      setStage("check");
    } catch (error) {
      refused(error, controller);
    }
  }

  async function check(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || !options) return;
    const controller = begin();
    try {
      const assertion = await getPasskey(options.stepUp, controller.signal);
      setStepUp(assertion);
      setPending(false);
      setStage("create");
    } catch (error) {
      refused(error, controller);
    }
  }

  async function create(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || !options || !stepUp) return;
    if (nicknameRefused(nickname, limits, true)) {
      setNicknameError({ key: "admin.staffDisplayNameInvalid", values: boundValues(limits.nickname) });
      return;
    }
    const controller = begin();
    try {
      const credential = await createPasskey(options.creation, controller.signal);
      const trimmed = nickname.trim();
      await addStaffPasskey({ stepUp, credential, ...(trimmed ? { nickname: trimmed } : {}) }, { signal: controller.signal });
      reset();
      setNickname("");
      onAdded();
    } catch (error) {
      refused(error, controller);
    }
  }

  const messageLine = message ? (
    <p role="alert" className="text-xs font-medium text-danger">
      {t(message.key, message.values)}
    </p>
  ) : null;

  if (stage === "idle") {
    return (
      <div className="mt-5 space-y-3 border-t border-border/60 pt-4">
        <p className="max-w-[60ch] text-xs leading-relaxed text-muted-foreground">{t("admin.passkeyAddDesc")}</p>
        {support !== "supported" ? (
          <p className={NOTE}>{t(support === "insecure" ? "admin.passkeyInsecureContext" : "admin.passkeyUnsupported")}</p>
        ) : full ? (
          <p className={NOTE}>{t("error.PASSKEY_LIMIT_REACHED")}</p>
        ) : null}
        {messageLine}
        <FieldMessage id="passkey-add-nickname-error" message={nicknameError ? t(nicknameError.key, nicknameError.values) : null} />
        <button
          type="button"
          className={buttonVariants("primary")}
          disabled={pending || full || support !== "supported"}
          aria-busy={pending}
          onClick={() => void start()}
        >
          <Plus className="h-4 w-4" aria-hidden="true" />
          {t("admin.passkeyAdd")}
        </button>
      </div>
    );
  }

  return (
    <div className="animate-entry mt-5 space-y-3 rounded-2xl border border-accent/30 bg-accent/5 p-4">
      {stage === "check" ? (
        <form onSubmit={check} className="space-y-3">
          <p ref={stepRef} tabIndex={-1} id="passkey-add-step" className="text-sm font-semibold text-foreground outline-none">
            {t("admin.passkeyAddStepUp")}
          </p>
          {messageLine}
          <div className="flex flex-wrap gap-2.5">
            <SubmitButton pending={pending} aria-describedby="passkey-add-step">
              {t("admin.passkeyAddStepUpSubmit")}
            </SubmitButton>
            <button type="button" className={buttonVariants("ghost")} onClick={reset}>
              {t("common.cancel")}
            </button>
          </div>
        </form>
      ) : (
        <form onSubmit={create} className="space-y-3">
          <p ref={stepRef} tabIndex={-1} id="passkey-add-step" className="text-sm font-semibold text-foreground outline-none">
            {t("admin.passkeyAddCreateStep")}
          </p>
          <div>
            <label className={STAFF_LABEL} htmlFor="passkey-add-nickname">
              {t("admin.passkeyNewNicknameLabel")}
            </label>
            <input
              id="passkey-add-nickname"
              name="nickname"
              type="text"
              autoComplete="off"
              maxLength={limits.nickname.max}
              value={nickname}
              onChange={(event) => {
                setNickname(event.target.value);
                setNicknameError(null);
              }}
              aria-invalid={nicknameError ? true : undefined}
              aria-describedby={["passkey-add-nickname-hint", nicknameError ? "passkey-add-nickname-error" : null].filter(Boolean).join(" ")}
              className={STAFF_INPUT}
            />
            <p id="passkey-add-nickname-hint" className="mt-1.5 text-2xs leading-relaxed text-muted-foreground">
              {t("admin.passkeyNicknameHint", boundValues(limits.nickname))}
            </p>
            <FieldMessage id="passkey-add-nickname-error" message={nicknameError ? t(nicknameError.key, nicknameError.values) : null} />
          </div>
          {messageLine}
          <div className="flex flex-wrap gap-2.5">
            <SubmitButton pending={pending} aria-describedby="passkey-add-step">
              {t("admin.passkeyAddCreateSubmit")}
            </SubmitButton>
            <button type="button" className={buttonVariants("ghost")} onClick={reset}>
              {t("common.cancel")}
            </button>
          </div>
        </form>
      )}
    </div>
  );
}

function PasskeysSection({ onRemoved }: { onRemoved: () => void }) {
  const { t } = useI18n();
  const passkeys = useApiQuery("admin-account-passkeys", (signal) => listOwnStaffPasskeys({ signal }), { auth: "staff" });
  const [notice, setNotice] = useState("");

  function announce(key: string) {
    setNotice("");
    requestAnimationFrame(() => setNotice(t(key)));
  }

  const data = passkeys.data;
  return (
    <section className={CARD} aria-labelledby="account-passkeys-title">
      <div className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-3">
        <KeyRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2 id="account-passkeys-title" className="text-base font-bold text-foreground">
          {t("admin.accountPasskeysTitle")}
        </h2>
        {data ? (
          <StatusBadge tone="neutral">
            {t("admin.accountPasskeysUsage", { count: String(data.items.length), max: String(data.limits.max) })}
          </StatusBadge>
        ) : null}
      </div>
      {/* The card is as wide as every admin page; running text keeps a readable line (60ch: about 80 Latin letters
          or 36 Hangul or Han characters), whatever the card's width. */}
      <p className="mt-3 max-w-[60ch] text-xs leading-relaxed text-muted-foreground">{t("admin.accountPasskeysDesc")}</p>
      {passkeys.error && !data ? (
        <div className="mt-4 flex flex-wrap items-center gap-2">
          <p role="alert" className="text-xs font-medium text-danger">
            {t(errorKey(passkeys.error))}
          </p>
          <button type="button" className={buttonVariants("secondary")} onClick={() => void passkeys.refetch()}>
            {t("common.retry")}
          </button>
        </div>
      ) : !data ? (
        <p className="mt-4 text-xs text-muted-foreground">{t("common.loadingAria")}</p>
      ) : (
        <>
          <ul className="mt-4 space-y-3">
            {data.items.map((passkey) => (
              <PasskeyRow
                key={`${passkey.id}-${passkey.nickname}`}
                passkey={passkey}
                limits={data.limits}
                onlyOne={data.items.length <= 1}
                onRenamed={() => {
                  void passkeys.refetch();
                  announce("admin.staffSaved");
                }}
                onRemoved={() => {
                  void passkeys.refetch();
                  announce("admin.passkeyRemoved");
                  onRemoved();
                }}
              />
            ))}
          </ul>
          <AddPasskeyPanel
            limits={data.limits}
            count={data.items.length}
            onAdded={() => {
              void passkeys.refetch();
              announce("admin.passkeyAdded");
            }}
          />
        </>
      )}
      <div role="status" aria-live="polite" className={notice ? "mt-3 text-xs font-semibold text-accent" : "sr-only"}>
        {notice}
      </div>
    </section>
  );
}

function AccountSummary({ data }: { data: StaffOwnAccountResponse }) {
  const { t, locale } = useI18n();
  const { account } = data;
  const role = t(staffRoleKey(account.role));
  return (
    <section className={CARD} aria-labelledby="account-summary-title">
      <div className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-3">
        <ShieldCheck className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2 id="account-summary-title" className="text-base font-bold text-foreground">
          {account.displayName}
        </h2>
        <StatusBadge tone={account.role === "ADMIN" ? "good" : "neutral"}>{role}</StatusBadge>
      </div>
      <dl className="mt-4 grid gap-3 text-sm sm:grid-cols-3">
        <div>
          <dt className="text-xs font-semibold text-muted-foreground">{t("admin.loginIdLabel")}</dt>
          <dd className="mt-0.5 font-mono text-foreground">{account.loginId}</dd>
        </div>
        <div>
          <dt className="text-xs font-semibold text-muted-foreground">{t("admin.staffRoleLabel")}</dt>
          <dd className="mt-0.5 text-foreground">{role}</dd>
        </div>
        <div>
          <dt className="text-xs font-semibold text-muted-foreground">{t("admin.accountCreatedLabel")}</dt>
          <dd className="mt-0.5 text-foreground">
            <time dateTime={data.createdAt}>{formatDate(data.createdAt, locale)}</time>
          </dd>
        </div>
      </dl>
      <p className="mt-3 text-xs text-muted-foreground">
        {data.lastLoginAt ? t("admin.staffLastLogin", { time: formatDate(data.lastLoginAt, locale) }) : t("admin.staffNeverLoggedIn")}
      </p>
      <p className="mt-1 text-xs text-muted-foreground">
        {t("admin.accountSessionEnds", { time: formatDate(data.sessionExpiresAt, locale) })}
      </p>
    </section>
  );
}

/**
 * `/admin/account` ("My account", every staff role): the caller's own passkeys. Rename one, remove one (never the
 * last: an admin resets a lost account), or add another after a fresh check with one already held. Removing a passkey
 * ends the account's other sessions; this one continues with the fresh cookie the response sets. Adding ends none.
 * There are no sign-in words or authenticator codes any more: the enrollment words only ever create the first passkey.
 * Staff who moderate or counsel also find the browser's alert switch here (the console home's header has it too).
 */
export function AdminAccountView() {
  const guard = useRequireStaff();
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.accountTitle"));
  const { refresh } = useSession();
  const ready = guard.status === "ready";
  const account = useApiQuery(ready ? "admin-account" : null, (signal) => getStaffAccount({ signal }), { auth: "staff" });

  if (!ready) return <GuardFallback guard={guard} />;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="mb-6 flex items-center gap-3">
        <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
          <KeyRound className="h-5 w-5" aria-hidden="true" />
        </span>
        <div>
          <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
            {t("admin.accountTitle")}
          </h1>
          <p className="mt-1 text-xs text-muted-foreground">{t("admin.accountSubtitle")}</p>
        </div>
      </div>

      <AdminNav role={guard.role} />

      {account.error && !account.data ? (
        <ErrorPanel error={account.error} onRetry={() => void account.refetch()} headingLevel={2} />
      ) : !account.data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-6">
          <AccountSummary data={account.data} />
          <PasskeysSection
            onRemoved={() => {
              void account.refetch();
              void refresh();
            }}
          />
          <CrisisAlertToggle className={CARD} />
        </div>
      )}
    </section>
  );
}

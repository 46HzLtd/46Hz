"use client";

import { useEffect, useRef, useState } from "react";
import { KeyRound, ShieldCheck, Smartphone } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { RequestsConfirm } from "@/components/admin-requests-fields";
import { CrisisAlertToggle } from "@/components/crisis-alert-toggle";
import { CodeInput, EnrollmentSteps, codeFailure } from "@/components/staff-code";
import { PassphraseReveal, PasswordInput, fieldErrorCode } from "@/components/staff-form-fields";
import { consoleLocks } from "@/components/staff-lock";
import { Button, buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import {
  adminLogout,
  confirmStaffAuthenticator,
  getStaffAccount,
  lockStaffSession,
  replaceStaffAuthenticator,
  rotateOwnStaffPassphrase
} from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { StaffCodeStepResponse, StaffOwnAccountResponse } from "@/lib/api/types.gen";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { dropPendingBundle, hasUnconfirmedBundle, usePendingBundle } from "@/lib/pending-bundle";
import { usePageTitle } from "@/lib/use-page-title";
import { useSession } from "@/lib/session/provider";
import { leaveStaffPush } from "@/lib/staff-push";
import { staffRoleKey } from "@/lib/staff-roles";
import { formatDate } from "@/lib/utils";

/** What the passphrase rotation card shows for a refused attempt. */
export interface RotateFailure {
  key: string;
  field: "currentPassphrase" | null;
  clearSecrets: boolean;
}

/**
 * Maps a refused passphrase rotation to its message (`null`: the page aborted its own request).
 * Wrong current words return `401 INVALID_CREDENTIALS` (not a session expiry, so the caller stays signed in and
 * sees the error next to the field); the sign-in limiter protects this route too.
 */
export function rotateFailure(error: unknown): RotateFailure | null {
  if (error instanceof ApiError) {
    switch (error.code) {
      case "INVALID_CREDENTIALS":
        return { key: "error.INVALID_CREDENTIALS", field: "currentPassphrase", clearSecrets: true };
      case "RATE_LIMITED":
        return { key: "admin.rateLimited", field: null, clearSecrets: false };
      case "VALIDATION_FAILED":
        return {
          key: "error.VALIDATION_FAILED",
          field: fieldErrorCode(error, "currentPassphrase") ? "currentPassphrase" : null,
          clearSecrets: false
        };
      default:
        return { key: errorKey(error), field: null, clearSecrets: false };
    }
  }
  if (error instanceof DOMException && error.name === "AbortError") return null;
  return { key: errorKey(error), field: null, clearSecrets: false };
}

const CARD = "stationery-card p-6";

/**
 * Self-service passphrase rotation (`POST /admin/account/passphrase`): the caller proves they hold the current three
 * words, receives three new words shown this once, and stays signed in with a fresh cookie while other sessions end.
 */
function RotatePassphraseSection({ onRotated }: { onRotated: () => void }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [currentPassphrase, setCurrentPassphrase] = useState("");
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<RotateFailure | null>(null);
  const [rotated, setRotated] = useState<{ passphrase: string; seq: number } | null>(null);
  const seqRef = useRef(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const request = useRef<AbortController | null>(null);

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
      const response = await rotateOwnStaffPassphrase({ currentPassphrase }, { signal: controller.signal });
      setCurrentPassphrase("");
      setPending(false);
      seqRef.current += 1;
      setRotated({ passphrase: response.passphrase, seq: seqRef.current });
      onRotated();
    } catch (error) {
      if (controller.signal.aborted) return;
      // 401 INVALID_CREDENTIALS means the typed current words did not match, not that the staff session ended.
      if (!(error instanceof ApiError && error.code === "INVALID_CREDENTIALS") && handleAuthError(error, "staff")) {
        return;
      }
      const next = rotateFailure(error);
      setPending(false);
      if (next?.clearSecrets) setCurrentPassphrase("");
      setFailure(next);
      if (next?.field === "currentPassphrase") requestAnimationFrame(() => inputRef.current?.focus());
    }
  }

  const errorId = "account-passphrase-error";
  return (
    <section className={CARD} aria-labelledby="account-passphrase-title">
      <div className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-3">
        <KeyRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2 id="account-passphrase-title" className="text-base font-bold text-foreground">
          {t("admin.accountPassphraseTitle")}
        </h2>
      </div>
      {/* The card is as wide as every admin page; running text keeps a readable line (60ch: about 80 Latin letters
          or 36 Hangul or Han characters), whatever the card's width. */}
      <p className="mt-3 max-w-[60ch] text-xs leading-relaxed text-muted-foreground">{t("admin.accountPassphraseDesc")}</p>

      {rotated ? (
        <PassphraseReveal
          key={rotated.seq}
          id="account-passphrase-rotated-title"
          title={t("admin.accountPassphraseRotatedTitle")}
          body={t("admin.accountPassphraseRotatedBody")}
          passphrase={rotated.passphrase}
          warning={t("admin.accountPassphraseRotatedWarning")}
          dismissLabel={t("admin.accountPassphraseRotatedDismiss")}
          onDismiss={() => setRotated(null)}
          className="animate-entry mt-4 rounded-2xl border border-accent/30 bg-accent/5 p-5 shadow-soft"
        />
      ) : null}

      <form onSubmit={handleSubmit} aria-describedby={failure ? errorId : undefined} className="mt-4 max-w-md space-y-4">
        <div>
          <PasswordInput
            inputRef={inputRef}
            id="account-current-passphrase"
            name="currentPassphrase"
            label={t("admin.accountPassphraseCurrentLabel")}
            autoComplete="current-password"
            enterKeyHint="done"
            value={currentPassphrase}
            onChange={(value) => {
              setCurrentPassphrase(value);
              if (failure?.field === "currentPassphrase") setFailure(null);
            }}
            invalid={failure?.field === "currentPassphrase"}
            describedBy={[
              "account-current-passphrase-hint",
              failure?.field === "currentPassphrase" ? errorId : null
            ]
              .filter(Boolean)
              .join(" ")}
          />
          <p id="account-current-passphrase-hint" className="mt-1.5 text-xs leading-relaxed text-muted-foreground">
            {t("admin.accountPassphraseCurrentHint")}
          </p>
        </div>
        {failure ? (
          <p id={errorId} role="alert" className="text-xs font-medium text-danger">
            {t(failure.key)}
          </p>
        ) : null}
        <SubmitButton pending={pending}>{t("admin.accountPassphraseRotateSubmit")}</SubmitButton>
      </form>
    </section>
  );
}

/**
 * Moving to another authenticator app (a new phone): a code of the app the caller has earns another one to register
 * (`POST /admin/account/authenticator`), whose first code puts it in the old one's place (`.../confirm`). The caller
 * stays signed in with a fresh cookie; other sessions end. A lost phone needs a reset by another admin.
 */
function AuthenticatorSection({ since, onChanged }: { since: string; onChanged: () => void }) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [step, setStep] = useState<StaffCodeStepResponse | null>(null);
  const [code, setCode] = useState("");
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<{ key: string; invalid: boolean } | null>(null);
  const [changed, setChanged] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const newAppRef = useRef<HTMLParagraphElement>(null);

  useEffect(() => {
    if (step) newAppRef.current?.focus();
  }, [step]);

  function reset() {
    setStep(null);
    setCode("");
    setFailure(null);
  }

  async function handleSubmit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    setChanged(false);
    setPending(true);
    try {
      if (step) {
        await confirmStaffAuthenticator({ ticket: step.ticket, code });
        reset();
        setChanged(true);
        onChanged();
      } else {
        setStep(await replaceStaffAuthenticator({ code }));
        setCode("");
      }
    } catch (error) {
      const next = codeFailure(error);
      // 401 STAFF_CODE_INVALID / STAFF_SIGN_IN_EXPIRED are about this form, not the end of the staff session.
      if (!next?.invalid && !next?.startOver && handleAuthError(error, "staff")) return;
      if (next?.startOver) setStep(null);
      if (next?.invalid || next?.startOver) setCode("");
      setFailure(next);
      requestAnimationFrame(() => inputRef.current?.focus());
    } finally {
      setPending(false);
    }
  }

  return (
    <section className={CARD} aria-labelledby="account-authenticator-title">
      <div className="flex flex-wrap items-center gap-2 border-b border-border/60 pb-3">
        <Smartphone className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2 id="account-authenticator-title" className="text-base font-bold text-foreground">
          {t("admin.accountAuthenticatorTitle")}
        </h2>
      </div>
      <p className="mt-3 text-sm text-foreground">{t("admin.accountAuthenticatorSince", { time: formatDate(since, locale) })}</p>
      <p ref={newAppRef} tabIndex={-1} className="mt-1 max-w-[60ch] text-xs leading-relaxed text-muted-foreground outline-none">
        {t(step ? "admin.accountAuthenticatorNewBody" : "admin.accountAuthenticatorDesc")}
      </p>
      {changed ? (
        <p role="status" className="mt-3 text-sm font-medium text-foreground">
          {t("admin.accountAuthenticatorChanged")}
        </p>
      ) : null}
      <form onSubmit={handleSubmit} className="mt-4 max-w-md space-y-4">
        {step?.enrollment ? <EnrollmentSteps enrollment={step.enrollment} /> : null}
        <CodeInput
          key={step ? "new" : "current"}
          inputRef={inputRef}
          label={step ? undefined : t("admin.accountAuthenticatorCurrentLabel")}
          value={code}
          onChange={(value) => {
            setCode(value);
            if (failure?.invalid) setFailure(null);
          }}
          error={failure?.invalid ? t(failure.key) : null}
        />
        {failure && !failure.invalid ? (
          <p role="alert" className="text-xs font-medium text-danger">
            {t(failure.key)}
          </p>
        ) : null}
        <div className="flex flex-wrap gap-3">
          <SubmitButton pending={pending}>
            {t(step ? "admin.accountAuthenticatorConfirm" : "admin.accountAuthenticatorStart")}
          </SubmitButton>
          {step ? (
            <button type="button" onClick={reset} className={buttonVariants("secondary")}>
              {t("common.cancel")}
            </button>
          ) : null}
        </div>
      </form>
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
 * `/admin/account` ("My account", every staff role): the caller's account details, locking the console now, sign-out
 * (with the warning when a requests bundle is still unconfirmed in memory), self-service rotation of their three sign-in
 * words, moving to another authenticator app, and (for roles that moderate or counsel) the browser's crisis alert switch.
 */
export function AdminAccountView() {
  const guard = useRequireStaff();
  const { t } = useI18n();
  const headingRef = usePageTitle(t("admin.accountTitle"));
  const { clear, refresh, staffLock, setStaffLock } = useSession();
  const handleAuthError = useAuthErrorHandler();
  const [logoutError, setLogoutError] = useState<unknown>(null);
  const [confirmingLogout, setConfirmingLogout] = useState(false);
  const pendingBundle = usePendingBundle();
  const ready = guard.status === "ready";
  const account = useApiQuery(ready ? "admin-account" : null, (signal) => getStaffAccount({ signal }), { auth: "staff" });

  async function logout() {
    setLogoutError(null);
    try {
      // The alerts of this browser go with a sign-out on purpose; a session that merely ends leaves them on.
      await leaveStaffPush();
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

  async function lockNow() {
    setLogoutError(null);
    try {
      setStaffLock(await lockStaffSession());
    } catch (error) {
      if (!handleAuthError(error, "staff")) setLogoutError(error);
    }
  }

  async function handleLogout() {
    if (hasUnconfirmedBundle()) {
      setConfirmingLogout(true);
      return;
    }
    await logout();
  }

  if (!ready) return <GuardFallback guard={guard} />;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="mb-6 flex flex-wrap items-start justify-between gap-4">
        <div className="flex items-center gap-3">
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
        <div className="flex flex-wrap gap-3">
          {consoleLocks(staffLock) ? (
            <Button type="button" variant="secondary" onClick={() => void lockNow()}>
              {t("admin.accountLockNow")}
            </Button>
          ) : null}
          <form action={handleLogout}>
            <SubmitButton variant="secondary">{t("admin.logout")}</SubmitButton>
          </form>
        </div>
      </div>

      {logoutError ? (
        <p role="alert" className="mb-4 text-xs font-semibold text-danger">
          {t(errorKey(logoutError))}
        </p>
      ) : null}
      {confirmingLogout && pendingBundle && !pendingBundle.confirmed ? (
        <div className="mb-4">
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

      <AdminNav role={guard.role} />

      {account.error && !account.data ? (
        <ErrorPanel error={account.error} onRetry={() => void account.refetch()} headingLevel={2} />
      ) : !account.data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-6">
          <AccountSummary data={account.data} />
          <RotatePassphraseSection
            onRotated={() => {
              void account.refetch();
              void refresh();
            }}
          />
          {account.data.authenticatorSince ? (
            <AuthenticatorSection
              since={account.data.authenticatorSince}
              onChanged={() => {
                void account.refetch();
                void refresh();
              }}
            />
          ) : null}
          <CrisisAlertToggle className={CARD} />
        </div>
      )}
    </section>
  );
}

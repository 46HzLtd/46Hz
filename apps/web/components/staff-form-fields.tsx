"use client";

// Inputs, one-time reveal panel, and error mapping shared by staff sign-in, "My account", and account-management
// forms. Enrollment words and passkey credentials live only in component state: never in the URL, storage, or a log.
import { useEffect, useId, useRef, useState } from "react";
import { Eye, EyeOff, KeyRound } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import { StatusBadge } from "@/components/ui/status-badge";
import { ApiError } from "@/lib/api/client";
import type { Bounds, StaffPasskeyDto } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn, formatDate } from "@/lib/utils";

export const STAFF_INPUT =
  "mt-1.5 w-full min-h-[44px] rounded-xl border border-input bg-background px-3.5 py-2.5 text-sm text-foreground transition-colors focus:border-accent disabled:cursor-not-allowed disabled:opacity-60 validated-field";

export const STAFF_LABEL = "block text-sm font-semibold text-foreground";

/** The `code` of the server's 422 field error for `field` (`fields[]` of `VALIDATION_FAILED`), if any. */
export function fieldErrorCode(error: unknown, field: string): string | null {
  if (!(error instanceof ApiError) || error.code !== "VALIDATION_FAILED") return null;
  return error.fields?.find((entry) => entry.field === field)?.code ?? null;
}

/** `{min}`/`{max}` for copy that states a bound. */
export function boundValues(bounds: Bounds | null | undefined): Record<string, string> {
  return bounds ? { min: String(bounds.min), max: String(bounds.max) } : {};
}

/** Characters as the server counts them (Unicode scalar values, not UTF-16 units). */
export function characterCount(text: string): number {
  return Array.from(text).length;
}

/**
 * An enrollment words input with a show/hide toggle (44×44). Controlled: React 19 resets uncontrolled fields after a
 * form action, and the enrollment form keeps the words between checking them and creating the passkey. The words
 * work once, so `autoComplete="off"` keeps password managers from offering to save them.
 */
export function PasswordInput({
  id,
  name,
  label,
  value,
  onChange,
  autoComplete,
  invalid = false,
  describedBy,
  minLength,
  maxLength,
  required = true,
  disabled = false,
  inputRef
}: {
  id: string;
  name: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  autoComplete: "off" | "current-password";
  invalid?: boolean;
  describedBy?: string;
  minLength?: number;
  maxLength?: number;
  required?: boolean;
  disabled?: boolean;
  inputRef?: React.Ref<HTMLInputElement>;
}) {
  const { t } = useI18n();
  const [visible, setVisible] = useState(false);
  return (
    <div>
      <label className={STAFF_LABEL} htmlFor={id}>
        {label}
      </label>
      <div className="relative">
        <input
          ref={inputRef}
          id={id}
          name={name}
          type={visible ? "text" : "password"}
          required={required}
          disabled={disabled}
          autoComplete={autoComplete}
          spellCheck={false}
          autoCapitalize="none"
          autoCorrect="off"
          minLength={minLength}
          maxLength={maxLength}
          value={value}
          onChange={(event) => onChange(event.target.value)}
          aria-invalid={invalid ? true : undefined}
          aria-describedby={describedBy}
          className={cn(STAFF_INPUT, "pr-12")}
        />
        <button
          type="button"
          onClick={() => setVisible((previous) => !previous)}
          aria-pressed={visible}
          aria-label={visible ? t("admin.passphraseHide") : t("admin.passphraseShow")}
          title={visible ? t("admin.passphraseHide") : t("admin.passphraseShow")}
          disabled={disabled}
          className="absolute right-0 top-1.5 inline-flex min-h-[44px] min-w-[44px] items-center justify-center rounded-xl text-muted-foreground hover:text-foreground"
        >
          {visible ? <EyeOff className="h-4 w-4" aria-hidden="true" /> : <Eye className="h-4 w-4" aria-hidden="true" />}
        </button>
      </div>
    </div>
  );
}

/** An error line tied to its field through `id` (rendered only while there is an error). */
export function FieldMessage({ id, message }: { id: string; message: string | null }) {
  if (!message) return null;
  return (
    <p id={id} role="alert" className="mt-1.5 text-xs font-medium text-danger">
      {message}
    </p>
  );
}

/**
 * One-time panel revealing generated three-word enrollment words. Kept only in component state (never the URL or
 * storage) and focuses its heading on mount so screen readers and keyboard users land directly on the notice.
 */
export function PassphraseReveal({
  id,
  title,
  body,
  passphrase,
  note,
  warning,
  dismissLabel,
  onDismiss,
  className = "animate-entry mb-6 rounded-2xl border border-accent/30 bg-accent/5 p-6 shadow-soft"
}: {
  id: string;
  title: string;
  body: string;
  passphrase: string;
  /** A line under the words (until when they work). */
  note?: string | null;
  warning: string;
  dismissLabel: string;
  onDismiss: () => void;
  className?: string;
}) {
  const headingRef = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    headingRef.current?.focus();
  }, []);
  return (
    <section aria-labelledby={id} className={className}>
      <div className="mb-3 flex items-center gap-2 border-b border-border/60 pb-3">
        <KeyRound className="h-4.5 w-4.5 text-accent" aria-hidden="true" />
        <h2 id={id} ref={headingRef} tabIndex={-1} className="text-base font-semibold tracking-tight text-foreground outline-none">
          {title}
        </h2>
      </div>
      <p className="text-sm leading-relaxed text-muted-foreground">{body}</p>
      <div className="mt-4 flex flex-wrap items-center gap-3">
        <code
          data-passphrase=""
          className="rounded-xl border border-border bg-surface px-4 py-2.5 font-mono text-base font-bold tracking-wide text-foreground select-all break-words"
        >
          {passphrase}
        </code>
        <CopyButton text={passphrase} />
      </div>
      {note ? <p className="mt-3 text-xs font-semibold text-foreground">{note}</p> : null}
      <p className="mt-3 rounded-xl border border-amber-500/25 bg-amber-500/10 p-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300">
        {warning}
      </p>
      <div className="mt-5">
        <button type="button" onClick={onDismiss} className={buttonVariants("secondary")}>
          {dismissLabel}
        </button>
      </div>
    </section>
  );
}

/**
 * A passkey's dates and kind, as My account and account management list them: when it was added, when it was last
 * used, and whether it is synced (a password manager's or platform account's) or bound to one device. No device
 * model: the server keeps none.
 */
export function PasskeyFacts({ passkey }: { passkey: StaffPasskeyDto }) {
  const { t, locale } = useI18n();
  return (
    <p className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
      <span>{t("admin.passkeyCreated", { time: formatDate(passkey.createdAt, locale) })}</span>
      <span>
        {passkey.lastUsedAt ? t("admin.passkeyLastUsed", { time: formatDate(passkey.lastUsedAt, locale) }) : t("admin.passkeyNeverUsed")}
      </span>
      <StatusBadge tone="neutral">{passkey.backedUp ? t("admin.passkeySynced") : t("admin.passkeyDeviceBound")}</StatusBadge>
    </p>
  );
}

/** Stable per-instance ids for a form's fields. */
export function useFieldIds<const T extends readonly string[]>(names: T): Record<T[number], string> {
  const base = useId();
  return Object.fromEntries(names.map((name) => [name, `${base}-${name}`])) as Record<T[number], string>;
}

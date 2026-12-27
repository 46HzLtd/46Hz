"use client";

// The second step of a staff sign-in: the six digits of an authenticator app (Google Authenticator and every other
// one), and registering such an app. Used by the sign-in page, "My account" and the screen that covers a locked console.
// Codes and keys live only in component state: never in the URL, storage or a log.
import { useId } from "react";
import { Smartphone } from "lucide-react";
import { STAFF_INPUT, STAFF_LABEL } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { CopyButton } from "@/components/ui/copy-button";
import { ApiError, errorKey } from "@/lib/api/client";
import type { AuthenticatorEnrollment } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

/** What a refused code means for the form that sent it. */
export interface CodeFailure {
  /** Locale key of the message. */
  key: string;
  /** The code field is wrong: it is cleared, marked and focused. */
  invalid: boolean;
  /** The step is over (the ticket expired, the account changed, or the words are due first): go back to the first one. */
  startOver: boolean;
}

/** Maps a refused code to its message (`null`: say nothing, the page aborted its own request). */
export function codeFailure(error: unknown): CodeFailure | null {
  if (error instanceof DOMException && error.name === "AbortError") return null;
  if (error instanceof ApiError) {
    if (error.code === "STAFF_CODE_INVALID") return { key: "error.STAFF_CODE_INVALID", invalid: true, startOver: false };
    if (error.code === "STAFF_SIGN_IN_EXPIRED" || error.code === "STAFF_WORDS_REQUIRED") {
      return { key: `error.${error.code}`, invalid: false, startOver: true };
    }
    if (error.code === "RATE_LIMITED") return { key: "admin.rateLimited", invalid: false, startOver: false };
  }
  return { key: errorKey(error), invalid: false, startOver: false };
}

/** Digits only, as the field keeps them: apps show `123 456`, and a pasted code may bring its space along. */
export const codeDigits = (typed: string): string => typed.normalize("NFKC").replace(/\D/g, "").slice(0, 6);

/**
 * The six-digit field: one input (never six boxes), digits keyboard, `one-time-code` autofill. The hint stands above it,
 * where no keyboard or autofill list covers it.
 */
export function CodeInput({
  name = "code",
  label,
  value,
  onChange,
  error,
  inputRef,
  disabled = false,
  hint = true
}: {
  name?: string;
  label?: string;
  value: string;
  onChange: (value: string) => void;
  /** The message of a refused code (null: none, or it is not about this field). */
  error?: string | null;
  inputRef?: React.Ref<HTMLInputElement>;
  disabled?: boolean;
  hint?: boolean;
}) {
  const { t } = useI18n();
  const id = useId();
  const describedBy = [hint ? `${id}-hint` : null, error ? `${id}-error` : null].filter(Boolean).join(" ");
  return (
    <div>
      <label className={STAFF_LABEL} htmlFor={id}>
        {label ?? t("admin.codeLabel")}
      </label>
      {hint ? (
        <p id={`${id}-hint`} className="mt-1 text-xs leading-relaxed text-muted-foreground">
          {t("admin.codeHint")}
        </p>
      ) : null}
      <input
        ref={inputRef}
        id={id}
        name={name}
        type="text"
        inputMode="numeric"
        autoComplete="one-time-code"
        enterKeyHint="done"
        pattern="[0-9]{6}"
        // Room for the space a pasted "123 456" brings: the field keeps the digits only.
        maxLength={11}
        required
        disabled={disabled}
        spellCheck={false}
        autoCorrect="off"
        value={value}
        onChange={(event) => onChange(codeDigits(event.target.value))}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy || undefined}
        className={cn(STAFF_INPUT, "max-w-[12rem] font-mono text-xl tracking-[0.3em]")}
      />
      {error ? (
        <p id={`${id}-error`} role="alert" className="mt-1.5 text-xs font-medium text-danger">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** One `path` for every dark module of the server's rows (`1`), in module units, with the quiet zone readers need. */
export function qrPath(rows: readonly string[], quiet = 4): { size: number; d: string } {
  const parts: string[] = [];
  rows.forEach((row, y) => {
    for (let x = 0; x < row.length; x += 1) {
      if (row[x] !== "1") continue;
      let run = 1;
      while (row[x + run] === "1") run += 1;
      parts.push(`M${x + quiet} ${y + quiet}h${run}v1h-${run}z`);
      x += run;
    }
  });
  return { size: rows.length + quiet * 2, d: parts.join("") };
}

/** Always dark on white, whatever the theme: inverted codes are not read by every app. */
function QrCode({ rows, label }: { rows: readonly string[]; label: string }) {
  const { size, d } = qrPath(rows);
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className="qr-code h-auto w-full max-w-[14rem] rounded-xl"
    >
      <rect width={size} height={size} fill="#fff" />
      <path d={d} fill="#000" />
    </svg>
  );
}

/** The key in groups of four, the way authenticator apps show it back. */
const grouped = (secret: string): string => secret.match(/.{1,4}/g)?.join(" ") ?? secret;

/**
 * An app to register: the QR code, a way to open the app on this very phone (narrow screens only, where the code cannot
 * be scanned), and the key to type for everybody else.
 */
export function EnrollmentSteps({ enrollment }: { enrollment: AuthenticatorEnrollment }) {
  const { t } = useI18n();
  return (
    <div className="space-y-4">
      {enrollment.qrRows.length > 0 ? <QrCode rows={enrollment.qrRows} label={t("admin.authenticatorQrLabel")} /> : null}
      <a href={enrollment.otpauthUri} className={cn(buttonVariants("secondary"), "sm:hidden")}>
        <Smartphone className="h-4 w-4" aria-hidden="true" />
        {t("admin.authenticatorOpenApp")}
      </a>
      <details className="text-sm" open={enrollment.qrRows.length === 0}>
        {/* Taller by its padding, not by flex: that would take the marker away that says it opens. */}
        <summary className="min-h-[44px] cursor-pointer py-3 font-medium text-accent">{t("admin.authenticatorManualTitle")}</summary>
        <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.authenticatorManualBody")}</p>
        <dl className="mt-3 space-y-3">
          <div>
            <dt className="text-xs font-semibold text-muted-foreground">{t("admin.authenticatorManualAccount")}</dt>
            <dd className="mt-0.5 break-words text-foreground">
              {enrollment.issuer} ({enrollment.accountName})
            </dd>
          </div>
          <div>
            <dt className="text-xs font-semibold text-muted-foreground">{t("admin.authenticatorManualKey")}</dt>
            <dd className="mt-1 flex flex-wrap items-center gap-3">
              <code data-authenticator-key="" className="font-mono text-sm leading-relaxed break-words text-foreground select-all">
                {grouped(enrollment.secret)}
              </code>
              <CopyButton text={enrollment.secret} />
            </dd>
          </div>
        </dl>
      </details>
      <p className="text-xs leading-relaxed text-muted-foreground">{t("admin.authenticatorSecretNote")}</p>
    </div>
  );
}

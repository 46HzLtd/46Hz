"use client";

import { useId, useRef, useState, useTransition } from "react";
import { useRouter } from "next/navigation";
import { ClipboardPaste, AlertCircle, Loader2 } from "lucide-react";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { recoverSession } from "@/lib/api/endpoints";
import { useConfig } from "@/lib/config/provider";
import { isStandardLocale } from "@/lib/i18n/config";
import { useI18n } from "@/lib/i18n/context";
import { persistPreferences } from "@/lib/preferences-client";
import { useSession } from "@/lib/session/provider";
import { cn } from "@/lib/utils";

const LEGACY_PREFIX = "46HZ";

/**
 * Length limit of the code box. Not 9 (`XXXX-XXXX`): a browser cuts pasted text to `maxLength` before `onChange` runs,
 * so a full code (`46HZ-XXXX-XXXX`, what the copy button gives) became `46HZ-XXXX`. The formatter keeps `XXXX-XXXX`
 * from anything longer.
 */
const CODE_INPUT_MAX_LENGTH = 64;

/**
 * Normalizes typed/pasted input to `XXXX-XXXX`: upper-cases, strips the legacy `46HZ` prefix (with or without the
 * hyphen) and the configured prefix, drops non-alphanumerics, keeps 8 characters and inserts the hyphen.
 */
export function formatMigrationCodePart(raw: string, prefix: string = LEGACY_PREFIX): string {
  let cleaned = raw.trim().toUpperCase();
  const configured = prefix.trim().toUpperCase().replace(/-+$/, "");
  for (const candidate of [LEGACY_PREFIX, configured]) {
    if (!candidate) continue;
    if (cleaned.startsWith(`${candidate}-`)) {
      cleaned = cleaned.slice(candidate.length + 1);
      break;
    }
    if (cleaned.startsWith(candidate)) {
      cleaned = cleaned.slice(candidate.length);
      break;
    }
  }

  // Remove all non-alphanumeric characters
  const alphanumeric = cleaned.replace(/[^A-Z0-9]/g, "").slice(0, 8);

  if (alphanumeric.length <= 4) {
    return alphanumeric;
  }
  return `${alphanumeric.slice(0, 4)}-${alphanumeric.slice(4, 8)}`;
}

/**
 * The migration-code form. `labelledBy` names the code field with the visible heading above it (the fixed prefix is
 * added to its name), `describedBy` links the help text; a refused or malformed code marks the field invalid, links the
 * error to it and puts the focus back in it. A request that failed for another reason does the same without calling the
 * code invalid. `destination` is where the reopened letterbox leads (the inbox); null stays
 * on the page, which then shows what it has for a signed-in person.
 */
export function SessionRecoveryForm({
  onRestored,
  labelledBy,
  describedBy,
  destination = "/inbox?restored=1"
}: { onRestored?: () => void; labelledBy?: string; describedBy?: string; destination?: string | null } = {}) {
  const { t, setLocale } = useI18n();
  const id = useId();
  const prefixId = `${id}-prefix`;
  const errorId = `${id}-error`;
  const inputRef = useRef<HTMLInputElement>(null);
  // What the current error is about: the code (invalid or refused), the request (nothing said about the code) or the
  // paste button.
  const [errorSource, setErrorSource] = useState<"input" | "request" | "clipboard">("input");
  const { config } = useConfig();
  const { setUser, refresh } = useSession();
  const router = useRouter();
  const prefix = config.session.migrationCodePrefix;
  const [code, setCode] = useState("");
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [isVerifyingClipboard, setIsVerifyingClipboard] = useState(false);
  const [isSubmitting, startTransition] = useTransition();

  const placeholder = t("onboarding.restorePlaceholder").replace("46HZ-", "");
  const codeError = errorMessage !== null && errorSource === "input";
  const clipboardTooltip = t("onboarding.pasteFromClipboard");
  const invalidCodeMessage = t("onboarding.errorInvalidCode");
  const clipboardNoCodeMessage = t("onboarding.clipboardNoCode");

  function handleInputChange(e: React.ChangeEvent<HTMLInputElement>) {
    setErrorMessage(null);
    setCode(formatMigrationCodePart(e.target.value, prefix));
  }

  /** A code error: shown, linked to the field (aria-invalid, aria-describedby) and the field focused again. */
  function showCodeError(message: string, source: "input" | "request" = "input") {
    setErrorSource(source);
    setErrorMessage(message);
    inputRef.current?.focus();
  }

  function showClipboardError() {
    setErrorSource("clipboard");
    setErrorMessage(clipboardNoCodeMessage);
  }

  /** Recovers with `prefix + XXXX-XXXX`; never reveals whether a code exists or is suspended. */
  async function restore(formatted: string): Promise<void> {
    try {
      const result = await recoverSession({ migrationCode: `${prefix}${formatted}` });
      const language = result.user.language;
      if (isStandardLocale(language)) {
        setLocale(language);
        void persistPreferences({ locale: language });
      }
      onRestored?.();
      setUser(result.user);
      void refresh();
      if (destination) router.replace(destination);
    } catch (failure) {
      // Only the server's own word makes a code wrong: a bad connection or a server error says nothing about it.
      const refused = failure instanceof ApiError && (failure.code === "INVALID_CODE" || failure.code === "EMPTY_CODE");
      if (refused) showCodeError(invalidCodeMessage);
      else showCodeError(t(errorKey(failure)), "request");
    }
  }

  async function handlePasteFromClipboard() {
    setErrorMessage(null);
    setIsVerifyingClipboard(true);

    try {
      if (typeof navigator === "undefined" || !navigator.clipboard) {
        showClipboardError();
        setIsVerifyingClipboard(false);
        return;
      }

      const text = await navigator.clipboard.readText();
      const formatted = formatMigrationCodePart(text, prefix);

      // If clipboard doesn't contain a valid 8-character key, display notice banner
      if (formatted.replace(/-/g, "").length !== 8) {
        showClipboardError();
        setIsVerifyingClipboard(false);
        return;
      }

      // A valid code restores immediately without filling the textbox.
      startTransition(async () => {
        await restore(formatted);
        setIsVerifyingClipboard(false);
      });
    } catch {
      showClipboardError();
      setIsVerifyingClipboard(false);
    }
  }

  async function handleManualSubmit() {
    setErrorMessage(null);
    const trimmed = code.trim();
    if (!trimmed || trimmed.replace(/-/g, "").length !== 8) {
      showCodeError(invalidCodeMessage);
      return;
    }
    await restore(trimmed);
  }

  return (
    <div className="space-y-3">
      {errorMessage && (
        <div
          id={errorId}
          role="alert"
          className="animate-entry flex items-center gap-2.5 rounded-xl border border-rose-500/30 bg-rose-500/10 p-3 text-xs sm:text-sm font-semibold text-rose-800 dark:text-rose-300"
        >
          <AlertCircle className="h-4.5 w-4.5 shrink-0 text-rose-600 dark:text-rose-400" aria-hidden="true" />
          <span>{errorMessage}</span>
        </div>
      )}

      {/* Recover form with aligned toolbar layout */}
      <form action={handleManualSubmit} className="flex flex-wrap sm:flex-nowrap items-center gap-2 sm:gap-2.5">
        <input type="hidden" name="migrationCode" value={code.trim().length > 0 ? `${prefix}${code.trim()}` : ""} />

        {/* Input group with fixed prefix */}
        <div
          className={cn(
            "flex items-center rounded-xl border bg-background/60 shadow-2xs has-[:focus-visible]:focus-ring transition-all overflow-hidden flex-1 min-w-[200px] sm:max-w-xs",
            codeError
              ? "border-2 border-danger bg-danger/5 focus-within:border-danger"
              : "border-input focus-within:border-accent"
          )}
        >
          <span
            id={prefixId}
            className="px-3 py-2.5 bg-muted/60 border-r border-border/70 font-mono text-xs sm:text-sm font-bold text-accent select-none shrink-0 flex items-center"
            aria-hidden="true"
          >
            {prefix}
          </span>
          <input
            ref={inputRef}
            id="migrationCodeInput"
            type="text"
            value={code}
            onChange={handleInputChange}
            maxLength={CODE_INPUT_MAX_LENGTH}
            autoComplete="off"
            autoCapitalize="characters"
            autoCorrect="off"
            spellCheck={false}
            placeholder={placeholder}
            // Named by the visible heading plus the fixed prefix shown before the field; without a heading, by its own label.
            aria-labelledby={labelledBy ? `${labelledBy} ${prefixId}` : undefined}
            aria-label={labelledBy ? undefined : t("onboarding.restoreInputAriaLabel")}
            aria-describedby={
              [describedBy, errorMessage && errorSource !== "clipboard" ? errorId : null].filter(Boolean).join(" ") || undefined
            }
            aria-invalid={codeError}
            className="w-full min-h-[44px] bg-transparent px-3 py-2 text-xs sm:text-sm font-mono tracking-wider outline-none uppercase text-foreground placeholder:font-sans placeholder:tracking-normal"
          />
        </div>

        {/* Square clipboard icon button */}
        <button
          type="button"
          onClick={handlePasteFromClipboard}
          disabled={isVerifyingClipboard || isSubmitting}
          aria-describedby={errorMessage && errorSource === "clipboard" ? errorId : undefined}
          title={clipboardTooltip}
          aria-label={clipboardTooltip}
          className={cn(
            "min-h-[44px] min-w-[44px] h-11 w-11 rounded-xl border border-border/80 bg-surface flex items-center justify-center text-muted-foreground transition-all select-none hover:bg-muted/50 hover:text-foreground active:scale-95 shadow-2xs shrink-0",
            (isVerifyingClipboard || isSubmitting) && "opacity-60 cursor-not-allowed"
          )}
        >
          {isVerifyingClipboard ? (
            <Loader2 className="h-4.5 w-4.5 animate-spin text-accent" aria-hidden="true" />
          ) : (
            <ClipboardPaste className="h-4.5 w-4.5" aria-hidden="true" />
          )}
        </button>

        {/* Recover action button */}
        <div className="shrink-0">
          <SubmitButton variant="secondary" pending={isSubmitting || undefined}>
            {t("onboarding.restoreButton")}
          </SubmitButton>
        </div>
      </form>
    </div>
  );
}

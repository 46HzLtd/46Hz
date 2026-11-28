"use client";

// Inputs shared by the forms of the requests screen (`/admin/requests`): labelled text and time fields with their
// hint and error line, the target list editor, an inline confirmation and the form's own alert. Every message comes
// from `shared/locales`; every limit from the overview's `RequestsLimits`.
import { useEffect, useRef } from "react";
import { Plus, Trash2 } from "lucide-react";
import { STAFF_INPUT, STAFF_LABEL } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { TactileSelect } from "@/components/ui/tactile-select";
import type { RequestsLimits } from "@/lib/api/types.gen";
import { useI18n } from "@/lib/i18n/context";
import type { TranslateFn } from "@/lib/i18n/translator";
import { requestErrorKey, targetErrorFor, type RequestFieldError, type TargetRow } from "@/lib/requests";
import { cn } from "@/lib/utils";

/** After a refused submit: the first field marked invalid takes the focus (once React has rendered the marks). */
export function focusFirstInvalid(container: HTMLElement | null): void {
  requestAnimationFrame(() => {
    container?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
  });
}

/** The sentence of one field error (`too_many` states the served limit). */
export function requestErrorText(t: TranslateFn, error: RequestFieldError, limits: RequestsLimits): string {
  return t(requestErrorKey(error.code), { max: String(limits.maxTargets) });
}

/** A labelled one-line input (or a textarea with `rows`) with its hint and error line. */
export function RequestsField({
  id,
  name,
  label,
  value,
  onChange,
  hint,
  error,
  type = "text",
  required = false,
  maxLength,
  max,
  rows,
  mono = false,
  autoComplete = "off"
}: {
  id: string;
  name: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  hint?: string;
  error?: string | null;
  type?: "text" | "datetime-local";
  required?: boolean;
  maxLength?: number;
  /** `max` of a `datetime-local` input. */
  max?: string;
  rows?: number;
  mono?: boolean;
  autoComplete?: "off";
}) {
  const hintId = hint ? `${id}-hint` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const describedBy = [hintId, errorId].filter(Boolean).join(" ") || undefined;
  const className = cn(STAFF_INPUT, mono && "font-mono text-xs", error && "user-invalid-fallback");
  return (
    <div>
      <label className={STAFF_LABEL} htmlFor={id}>
        {label}
        {required ? (
          <span className="text-danger" aria-hidden="true">
            {" *"}
          </span>
        ) : null}
      </label>
      {rows ? (
        <textarea
          id={id}
          name={name}
          rows={rows}
          value={value}
          maxLength={maxLength}
          onChange={(event) => onChange(event.target.value)}
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          className={className}
        />
      ) : (
        <input
          id={id}
          name={name}
          type={type}
          value={value}
          required={required}
          maxLength={maxLength}
          max={max}
          spellCheck={false}
          autoComplete={autoComplete}
          onChange={(event) => onChange(event.target.value)}
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          className={className}
        />
      )}
      {hint ? (
        <p id={hintId} className="mt-1 text-2xs leading-relaxed text-muted-foreground">
          {hint}
        </p>
      ) : null}
      {error ? (
        <p id={errorId} role="alert" className="mt-1 text-xs font-medium text-danger">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/** A checkbox row of at least 44 px with an optional hint. */
export function RequestsCheckbox({
  id,
  name,
  label,
  checked,
  onChange,
  hint,
  disabled = false
}: {
  id: string;
  name: string;
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  hint?: string;
  disabled?: boolean;
}) {
  const hintId = hint ? `${id}-hint` : undefined;
  return (
    <div>
      <label
        htmlFor={id}
        className={cn(
          "flex min-h-[44px] cursor-pointer items-center gap-3 rounded-xl border border-border/70 bg-background/60 px-3.5 py-2 text-sm font-medium text-foreground",
          disabled && "cursor-not-allowed opacity-60"
        )}
      >
        <input
          id={id}
          name={name}
          type="checkbox"
          checked={checked}
          disabled={disabled}
          onChange={(event) => onChange(event.target.checked)}
          aria-describedby={hintId}
          className="h-5 w-5 shrink-0 rounded border-border text-accent"
        />
        <span>{label}</span>
      </label>
      {hint ? (
        <p id={hintId} className="mt-1 text-2xs leading-relaxed text-muted-foreground">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

/** The errors no single input shows (`targets`, `period`, `seal`, `bundle`, `hold`…), said once above the buttons. */
export function RequestsFormAlert({
  id,
  messages
}: {
  id: string;
  messages: readonly string[];
}) {
  if (messages.length === 0) return null;
  return (
    <div id={id} role="alert" className="rounded-xl border border-danger/40 bg-danger/10 px-4 py-3 text-xs font-semibold text-danger">
      {messages.length === 1 ? (
        <p>{messages[0]}</p>
      ) : (
        <ul className="list-disc space-y-1 pl-4">
          {messages.map((message, index) => (
            <li key={`${index}-${message}`}>{message}</li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** A success line, announced politely. */
export function RequestsDone({ message }: { message: string | null }) {
  return (
    <p role="status" aria-live="polite" className={message ? "text-xs font-semibold text-accent" : "sr-only"}>
      {message ?? ""}
    </p>
  );
}

/**
 * An inline confirmation (the staff console's pattern): the prompt takes the focus, the action button says what it
 * does, cancel leaves everything as it was.
 */
export function RequestsConfirm({
  id,
  prompt,
  actionLabel,
  onConfirm,
  onCancel,
  pending,
  danger = false
}: {
  id: string;
  prompt: string;
  actionLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  pending: boolean;
  danger?: boolean;
}) {
  const { t } = useI18n();
  const promptRef = useRef<HTMLParagraphElement>(null);
  useEffect(() => {
    promptRef.current?.focus();
  }, []);
  return (
    <div role="group" aria-describedby={id} className="rounded-xl border border-amber-500/30 bg-amber-500/10 p-3">
      <p id={id} ref={promptRef} tabIndex={-1} className="text-xs leading-relaxed text-foreground outline-none">
        {prompt}
      </p>
      <div className="mt-2 flex flex-wrap gap-2">
        <button
          type="button"
          disabled={pending}
          aria-busy={pending}
          className={buttonVariants(danger ? "danger" : "primary")}
          onClick={onConfirm}
        >
          {actionLabel}
        </button>
        <button type="button" disabled={pending} className={buttonVariants("ghost")} onClick={onCancel}>
          {t("common.cancel")}
        </button>
      </div>
    </div>
  );
}

/**
 * A sentence with one element in place of its `{slot}` placeholder (a digest set in code type inside the translated
 * sentence, wherever the locale puts it). A sentence without the placeholder is followed by the element.
 */
export function Slotted({ text, slot, children }: { text: string; slot: string; children: React.ReactNode }) {
  const at = text.indexOf(slot);
  if (at < 0) {
    return (
      <>
        {text} {children}
      </>
    );
  }
  return (
    <>
      {text.slice(0, at)}
      {children}
      {text.slice(at + slot.length)}
    </>
  );
}

/** A SHA-256 or fingerprint, whole and selectable (the representative compares it with the offline copy). */
export function Digest({ children }: { children: string }) {
  return <code className="break-all rounded bg-muted/60 px-1.5 py-0.5 font-mono text-2xs text-foreground select-all">{children}</code>;
}

/**
 * The list of what a paper names: kind and id per row, and for a provision whether its connection record and its
 * text are provided (text disabled for an emergency provision). Each row shows its own error.
 */
export function TargetsEditor({
  idPrefix,
  rows,
  onChange,
  types,
  typeLabel,
  newRow,
  errors,
  limits,
  provision
}: {
  idPrefix: string;
  rows: readonly TargetRow[];
  onChange: (rows: TargetRow[]) => void;
  types: readonly string[];
  typeLabel: (type: string) => string;
  newRow: () => TargetRow;
  errors: readonly RequestFieldError[];
  limits: RequestsLimits;
  /** Set for a provision: shows the connection record / text choices. */
  provision?: { emergency: boolean };
}) {
  const { t } = useI18n();
  const update = (index: number, change: Partial<TargetRow>) =>
    onChange(rows.map((row, i) => (i === index ? { ...row, ...change } : row)));
  const listError = errors.find((error) => error.field === "targets");
  const hintId = `${idPrefix}-targets-hint`;
  return (
    <fieldset className="space-y-3" aria-describedby={hintId}>
      <legend className={STAFF_LABEL}>
        {t("admin.requestsTargetsLabel")}
        <span className="text-danger" aria-hidden="true">
          {" *"}
        </span>
      </legend>
      <p id={hintId} className="text-2xs leading-relaxed text-muted-foreground">
        {t("admin.requestsTargetsHint", { max: String(limits.maxTargets) })}
      </p>
      <ul className="space-y-3">
        {rows.map((row, index) => {
          const rowError = targetErrorFor(errors, index);
          const errorId = rowError ? `${idPrefix}-target-${row.key}-error` : undefined;
          const typeId = `${idPrefix}-target-${row.key}-type`;
          const idId = `${idPrefix}-target-${row.key}-id`;
          return (
            <li
              key={row.key}
              className={cn(
                "rounded-xl border bg-background/50 p-3",
                rowError ? "border-danger/50" : "border-border/70"
              )}
            >
              <div className="grid gap-3 sm:grid-cols-[minmax(0,14rem)_minmax(0,1fr)_auto] sm:items-end">
                <div>
                  <label className={STAFF_LABEL} htmlFor={typeId}>
                    {t("admin.requestsTargetTypeLabel")}
                  </label>
                  <TactileSelect
                    id={typeId}
                    name={`targets[${index}].targetType`}
                    className="mt-1.5"
                    value={row.targetType}
                    onChange={(value) => update(index, { targetType: value })}
                    options={types.map((type) => ({ value: type, label: typeLabel(type) }))}
                  />
                </div>
                <div>
                  <label className={STAFF_LABEL} htmlFor={idId}>
                    {t("admin.requestsTargetIdLabel")}
                  </label>
                  <input
                    id={idId}
                    name={`targets[${index}].targetId`}
                    type="text"
                    value={row.targetId}
                    spellCheck={false}
                    autoComplete="off"
                    onChange={(event) => update(index, { targetId: event.target.value })}
                    aria-invalid={rowError ? true : undefined}
                    aria-describedby={errorId}
                    className={cn(STAFF_INPUT, "font-mono text-xs", rowError && "user-invalid-fallback")}
                  />
                </div>
                <button
                  type="button"
                  className={buttonVariants("ghost")}
                  onClick={() => onChange(rows.filter((_, i) => i !== index))}
                  aria-label={`${t("admin.requestsTargetRemove")} ${index + 1}`}
                >
                  <Trash2 className="h-4 w-4" aria-hidden="true" />
                  <span>{t("admin.requestsTargetRemove")}</span>
                </button>
              </div>
              {provision ? (
                <div className="mt-3 grid gap-2 sm:grid-cols-2">
                  <RequestsCheckbox
                    id={`${idPrefix}-target-${row.key}-origin`}
                    name={`targets[${index}].origin`}
                    label={t("admin.requestsTargetOrigin")}
                    checked={row.origin}
                    onChange={(checked) => update(index, { origin: checked })}
                  />
                  <RequestsCheckbox
                    id={`${idPrefix}-target-${row.key}-text`}
                    name={`targets[${index}].text`}
                    label={t("admin.requestsTargetText")}
                    checked={provision.emergency ? false : row.text}
                    disabled={provision.emergency}
                    onChange={(checked) => update(index, { text: checked })}
                  />
                </div>
              ) : null}
              {rowError ? (
                <p id={errorId} role="alert" className="mt-2 text-xs font-medium text-danger">
                  {requestErrorText(t, rowError, limits)}
                </p>
              ) : null}
            </li>
          );
        })}
      </ul>
      <button
        type="button"
        className={buttonVariants("secondary")}
        disabled={rows.length >= limits.maxTargets}
        onClick={() => onChange([...rows, newRow()])}
      >
        <Plus className="h-4 w-4" aria-hidden="true" />
        <span>{t("admin.requestsTargetAdd")}</span>
      </button>
      {listError ? (
        <p role="alert" className="text-xs font-medium text-danger">
          {requestErrorText(t, listError, limits)}
        </p>
      ) : null}
    </fieldset>
  );
}

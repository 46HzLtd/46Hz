"use client";

// A person asked for their own sealed records (Personal Information Protection Act, Art. 35): the form that makes the
// bundle for the answer. It names the records by the numbers "My records" shows, never by a letter or a user id; the
// server looks up whose they are and refuses a mix of two people. The representative opens the bundle on the key PC
// and answers the person from there.
import { useId, useRef, useState } from "react";
import { UserRoundCheck } from "lucide-react";
import {
  RequestsCheckbox,
  RequestsConfirm,
  RequestsField,
  RequestsFormAlert,
  focusFirstInvalid,
  requestErrorText
} from "@/components/admin-requests-fields";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { provideOwnRecords } from "@/lib/api/endpoints";
import type { ProvisionResponse, RequestsLimits } from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import {
  buildOwnRecordsRequest,
  errorFor,
  recordsError,
  requestFieldErrors,
  type OwnRecordsFormState,
  type RequestFieldError
} from "@/lib/requests";

const EMPTY: OwnRecordsFormState = { records: "", includeText: false, documentNumber: "", requestSha256: "", note: "" };
/** What an input of the form shows itself; anything else goes into the form's alert. */
const INPUTS = ["includeText", "documentNumber", "requestSha256", "note"];

export function OwnRecordsForm({
  limits,
  onMade,
  unsavedBundle = false,
  onDropBundle
}: {
  limits: RequestsLimits;
  onMade: (response: ProvisionResponse) => void;
  /** The bundle of the last provision is not confirmed saved: a new one would replace it, so that is asked first. */
  unsavedBundle?: boolean;
  onDropBundle?: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const id = useId();
  const titleId = `${id}-title`;
  const [form, setForm] = useState(EMPTY);
  const [errors, setErrors] = useState<RequestFieldError[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [pending, setPending] = useState(false);
  const formRef = useRef<HTMLFormElement>(null);

  function change(next: Partial<OwnRecordsFormState>) {
    setForm((previous) => ({ ...previous, ...next }));
    setAsking(false);
  }
  const fieldError = (field: string) => {
    const error = errorFor(errors, field);
    return error ? requestErrorText(t, error, limits) : null;
  };
  /** The first refused number is named, so that it can be found in the list. */
  const badRecord = recordsError(errors, form.records);
  const recordsMessage = badRecord
    ? [badRecord.number, requestErrorText(t, badRecord.error, limits)].filter(Boolean).join(": ")
    : null;

  function refuse(found: RequestFieldError[]) {
    setErrors(found);
    setAsking(false);
    focusFirstInvalid(formRef.current);
  }

  function review(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    const built = buildOwnRecordsRequest(form, limits);
    if (!built.ok) return refuse(built.errors);
    setErrors([]);
    setAsking(true);
  }

  async function make() {
    const built = buildOwnRecordsRequest(form, limits);
    if (pending || unsavedBundle) return;
    if (!built.ok) return refuse(built.errors);
    setPending(true);
    setFailure(null);
    try {
      const response = await provideOwnRecords(built.body);
      setForm(EMPTY);
      // Emptied, not refused: without this the required fields would turn red (:user-invalid).
      formRef.current?.reset();
      setAsking(false);
      onMade(response);
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      const fields = requestFieldErrors(error);
      if (fields.length > 0) return refuse(fields);
      setAsking(false);
      setFailure(t(errorKey(error)));
    } finally {
      setPending(false);
    }
  }

  const alerts = [
    ...errors
      .filter((error) => !INPUTS.includes(error.field) && !error.field.startsWith("records"))
      .map((error) => requestErrorText(t, error, limits)),
    ...(failure ? [failure] : [])
  ];

  return (
    <form
      ref={formRef}
      onSubmit={review}
      noValidate
      aria-labelledby={titleId}
      data-testid="own-records-form"
      className="space-y-4 border-t border-border/60 pt-5"
    >
      <div>
        <h3 id={titleId} className="flex items-center gap-2 text-sm font-bold text-foreground">
          <UserRoundCheck className="h-4 w-4 text-accent" aria-hidden="true" />
          {t("admin.requestsOwnTitle")}
        </h3>
        <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.requestsOwnDesc")}</p>
        <ul className="mt-3 list-disc space-y-1 rounded-xl border border-amber-500/30 bg-amber-500/10 py-2.5 pl-7 pr-3.5 text-xs leading-relaxed text-amber-800 dark:text-amber-300">
          <li>{t("admin.requestsOwnIdentity")}</li>
          <li>{t("admin.requestsOwnKit")}</li>
        </ul>
      </div>
      <RequestsField
        id={`${id}-records`}
        name="records"
        label={t("admin.requestsOwnRecordsLabel")}
        hint={t("admin.requestsOwnRecordsHint", { max: String(limits.maxTargets) })}
        value={form.records}
        onChange={(records) => change({ records })}
        error={recordsMessage}
        required
        rows={3}
        mono
      />
      <RequestsCheckbox
        id={`${id}-text`}
        name="includeText"
        label={t("admin.requestsOwnIncludeText")}
        hint={t("admin.requestsOwnIncludeTextHint")}
        checked={form.includeText}
        onChange={(includeText) => change({ includeText })}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <RequestsField
          id={`${id}-document`}
          name="documentNumber"
          label={t("admin.requestsOwnDocumentLabel")}
          hint={t("admin.requestsOwnDocumentHint")}
          value={form.documentNumber}
          onChange={(documentNumber) => change({ documentNumber })}
          error={fieldError("documentNumber")}
          required
        />
        <RequestsField
          id={`${id}-sha256`}
          name="requestSha256"
          label={t("admin.requestsOwnSha256Label")}
          hint={t("admin.requestsRequestSha256Hint")}
          value={form.requestSha256}
          onChange={(requestSha256) => change({ requestSha256 })}
          error={fieldError("requestSha256")}
          required
          mono
        />
      </div>
      <RequestsField
        id={`${id}-note`}
        name="note"
        label={t("admin.requestsNoteLabel")}
        hint={t("admin.requestsNoteHint", { max: String(limits.noteMax) })}
        value={form.note}
        onChange={(note) => change({ note })}
        error={fieldError("note")}
        rows={2}
      />
      <RequestsFormAlert id={`${id}-alert`} messages={alerts} />
      {asking && unsavedBundle ? (
        <RequestsConfirm
          key="bundle"
          id={`${id}-replace`}
          prompt={t("admin.requestsBundleReplaceConfirm")}
          actionLabel={t("admin.requestsBundleCloseAnyway")}
          onConfirm={() => onDropBundle?.()}
          onCancel={() => setAsking(false)}
          pending={pending}
          danger
        />
      ) : asking ? (
        <RequestsConfirm
          key="make"
          id={`${id}-confirm`}
          prompt={t("admin.requestsOwnConfirm")}
          actionLabel={t("admin.requestsOwnSubmit")}
          onConfirm={() => void make()}
          onCancel={() => setAsking(false)}
          pending={pending}
        />
      ) : (
        <SubmitButton pending={pending} variant="secondary">
          {t("admin.requestsOwnSubmit")}
        </SubmitButton>
      )}
    </form>
  );
}

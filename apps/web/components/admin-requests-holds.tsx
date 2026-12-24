"use client";

// Preservation requests on the requests screen: the form that records one and a card per request with its one
// extension and its release. A preservation request opens nothing; it only keeps what it names from the scheduled
// deletion. Nothing of it ever reaches a user.
import { useRef, useState } from "react";
import { Archive } from "lucide-react";
import {
  Digest,
  RequestsConfirm,
  RequestsDone,
  RequestsField,
  RequestsFormAlert,
  TargetsEditor,
  focusFirstInvalid,
  requestErrorText
} from "@/components/admin-requests-fields";
import { buttonVariants } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { createPreservationHold, extendPreservationHold, releasePreservationHold } from "@/lib/api/endpoints";
import type { PreservationHoldDto, RequestsLimits, RequestsSettings } from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import {
  HOLD_TARGET_TYPES,
  buildHoldRequest,
  errorFor,
  formLevelErrors,
  holdStatus,
  holdTargetKey,
  newTargetRow,
  requestFieldErrors,
  rfc3339ToLocalInput,
  type HoldFormState,
  type RequestFieldError
} from "@/lib/requests";
import { formatDateWithYear } from "@/lib/utils";

const HOLD_INPUTS = ["agency", "documentNumber", "requestSha256", "receivedAt", "note", "targets"] as const;

function emptyHoldForm(): HoldFormState {
  return { agency: "", documentNumber: "", requestSha256: "", receivedAt: "", note: "", targets: [newTargetRow("LETTER")] };
}

/** Records a preservation request (`POST /admin/requests/holds`): agency, document number, the scan's SHA-256, targets. */
export function HoldForm({ limits, onCreated }: { limits: RequestsLimits; onCreated: (hold: PreservationHoldDto) => void }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [form, setForm] = useState<HoldFormState>(emptyHoldForm);
  const [errors, setErrors] = useState<RequestFieldError[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [done, setDone] = useState<string | null>(null);
  const formRef = useRef<HTMLFormElement>(null);

  const set = <K extends keyof HoldFormState>(key: K, value: HoldFormState[K]) => {
    setForm((previous) => ({ ...previous, [key]: value }));
    setDone(null);
  };
  const fieldError = (field: string) => {
    const error = errorFor(errors, field);
    return error ? requestErrorText(t, error, limits) : null;
  };

  async function submit(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    setDone(null);
    const built = buildHoldRequest(form, limits);
    if (!built.ok) {
      setErrors(built.errors);
      focusFirstInvalid(formRef.current);
      return;
    }
    setErrors([]);
    setPending(true);
    try {
      const hold = await createPreservationHold(built.body);
      setForm(emptyHoldForm());
      // Emptied, not refused: without this the required fields would turn red (:user-invalid).
      formRef.current?.reset();
      setDone(t("admin.requestsHoldSaved"));
      onCreated(hold);
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      const fields = requestFieldErrors(error);
      if (fields.length > 0) {
        setErrors(fields);
        focusFirstInvalid(formRef.current);
      } else {
        setFailure(t(errorKey(error)));
      }
    } finally {
      setPending(false);
    }
  }

  const alerts = [
    ...formLevelErrors(errors, HOLD_INPUTS).map((error) => requestErrorText(t, error, limits)),
    ...(failure ? [failure] : [])
  ];
  const nowInput = rfc3339ToLocalInput(new Date().toISOString());

  return (
    <form ref={formRef} onSubmit={submit} noValidate aria-labelledby="requests-hold-new-title" className="space-y-4">
      <h3 id="requests-hold-new-title" className="text-sm font-bold text-foreground">
        {t("admin.requestsHoldNewTitle")}
      </h3>
      <div className="grid gap-4 sm:grid-cols-2">
        <RequestsField
          id="requests-hold-agency"
          name="agency"
          label={t("admin.requestsAgencyLabel")}
          hint={t("admin.requestsAgencyHint", { max: String(limits.textMax) })}
          value={form.agency}
          onChange={(value) => set("agency", value)}
          error={fieldError("agency")}
          required
        />
        <RequestsField
          id="requests-hold-document"
          name="documentNumber"
          label={t("admin.requestsDocumentNumberLabel")}
          value={form.documentNumber}
          onChange={(value) => set("documentNumber", value)}
          error={fieldError("documentNumber")}
          required
        />
        <RequestsField
          id="requests-hold-sha256"
          name="requestSha256"
          label={t("admin.requestsRequestSha256Label")}
          hint={t("admin.requestsRequestSha256Hint")}
          value={form.requestSha256}
          onChange={(value) => set("requestSha256", value)}
          error={fieldError("requestSha256")}
          required
          mono
        />
        <RequestsField
          id="requests-hold-received"
          name="receivedAt"
          type="datetime-local"
          label={t("admin.requestsReceivedAtLabel")}
          hint={t("admin.requestsReceivedAtHint")}
          value={form.receivedAt}
          max={nowInput}
          onChange={(value) => set("receivedAt", value)}
          error={fieldError("receivedAt")}
        />
      </div>
      <TargetsEditor
        idPrefix="requests-hold"
        rows={form.targets}
        onChange={(rows) => set("targets", rows)}
        types={HOLD_TARGET_TYPES}
        typeLabel={(type) => t(holdTargetKey(type))}
        newRow={() => newTargetRow("LETTER")}
        errors={errors}
        limits={limits}
      />
      <RequestsField
        id="requests-hold-note"
        name="note"
        label={t("admin.requestsNoteLabel")}
        hint={t("admin.requestsNoteHint", { max: String(limits.noteMax) })}
        value={form.note}
        onChange={(value) => set("note", value)}
        error={fieldError("note")}
        rows={2}
      />
      <RequestsFormAlert id="requests-hold-alert" messages={alerts} />
      <div className="flex flex-wrap items-center gap-3">
        <SubmitButton pending={pending}>{t("admin.requestsHoldSubmit")}</SubmitButton>
        <RequestsDone message={done} />
      </div>
    </form>
  );
}

/** One preservation request: where it stands, what it names, its one extension and its release. */
export function HoldCard({
  hold,
  settings,
  limits,
  onChanged
}: {
  hold: PreservationHoldDto;
  settings: RequestsSettings;
  limits: RequestsLimits;
  onChanged: (hold: PreservationHoldDto) => void;
}) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [mode, setMode] = useState<"extend" | "release" | null>(null);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const date = (value: string) => formatDateWithYear(value, locale);
  const status = holdStatus(hold);
  const headingId = `requests-hold-${hold.id}`;

  async function act(kind: "extend" | "release") {
    if (pending) return;
    setPending(true);
    setFailure(null);
    setDone(null);
    try {
      const next = kind === "extend" ? await extendPreservationHold(hold.id) : await releasePreservationHold(hold.id);
      setMode(null);
      setDone(t(kind === "extend" ? "admin.requestsHoldExtendDone" : "admin.requestsHoldReleaseDone"));
      onChanged(next);
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      const field = requestFieldErrors(error)[0];
      setMode(null);
      setFailure(field ? requestErrorText(t, field, limits) : t(errorKey(error)));
    } finally {
      setPending(false);
    }
  }

  return (
    <article aria-labelledby={headingId} className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft">
      <div className="flex flex-wrap items-center gap-2">
        <StatusBadge tone={status.tone}>{t(status.key)}</StatusBadge>
        <h3 id={headingId} className="break-words text-sm font-bold text-foreground">
          {t("admin.requestsDocumentLine", { agency: hold.agency, documentNumber: hold.documentNumber })}
        </h3>
      </div>
      <div className="mt-2 grid gap-1 text-xs text-muted-foreground sm:grid-cols-2">
        <p>
          <time dateTime={hold.receivedAt}>{t("admin.requestsHoldReceived", { date: date(hold.receivedAt) })}</time>
        </p>
        <p>
          {hold.active ? (
            <time dateTime={hold.expiresAt}>{t("admin.requestsHoldExpires", { date: date(hold.expiresAt) })}</time>
          ) : hold.releasedAt ? (
            <time dateTime={hold.releasedAt}>{t("admin.requestsHoldEndedAt", { date: date(hold.releasedAt) })}</time>
          ) : null}
        </p>
        {hold.extendedAt ? (
          <p>
            <time dateTime={hold.extendedAt}>{t("admin.requestsHoldExtendedAt", { date: date(hold.extendedAt) })}</time>
          </p>
        ) : null}
        <p>{t("admin.requestsRecordedBy", { login: hold.staffLogin })}</p>
      </div>
      {hold.requestSha256 ? (
        <p className="mt-2 text-2xs text-muted-foreground">
          {t("admin.requestsRequestSha256Label")}: <Digest>{hold.requestSha256}</Digest>
        </p>
      ) : null}
      <div className="mt-3">
        <p className="text-xs font-semibold text-foreground">{t("admin.requestsTargetsLabel")}</p>
        <ul className="mt-1.5 space-y-1 text-xs text-muted-foreground">
          {hold.targets.map((target) => (
            <li key={`${target.targetType}-${target.targetId}`} className="flex flex-wrap items-center gap-2">
              <span className="font-medium text-foreground">{t(holdTargetKey(target.targetType))}</span>
              <Digest>{target.targetId}</Digest>
            </li>
          ))}
        </ul>
      </div>
      {hold.note ? <p className="mt-2 whitespace-pre-wrap break-words text-xs text-muted-foreground">{hold.note}</p> : null}

      {hold.active && mode === null ? (
        <div className="mt-3 flex flex-wrap gap-2">
          {hold.canExtend ? (
            <button type="button" className={buttonVariants("secondary")} onClick={() => setMode("extend")}>
              {t("admin.requestsHoldExtend")}
            </button>
          ) : null}
          <button type="button" className={buttonVariants("secondary")} onClick={() => setMode("release")}>
            {t("admin.requestsHoldRelease")}
          </button>
        </div>
      ) : null}
      {mode === "extend" ? (
        <div className="mt-3">
          <RequestsConfirm
            id={`${headingId}-extend`}
            prompt={t("admin.requestsHoldExtendConfirm", { days: String(settings.preservationExtensionDays) })}
            actionLabel={t("admin.requestsHoldExtend")}
            onConfirm={() => void act("extend")}
            onCancel={() => setMode(null)}
            pending={pending}
          />
        </div>
      ) : null}
      {mode === "release" ? (
        <div className="mt-3">
          <RequestsConfirm
            id={`${headingId}-release`}
            prompt={t("admin.requestsHoldReleaseConfirm")}
            actionLabel={t("admin.requestsHoldRelease")}
            onConfirm={() => void act("release")}
            onCancel={() => setMode(null)}
            pending={pending}
            danger
          />
        </div>
      ) : null}
      {failure ? (
        <p role="alert" className="mt-2 text-xs font-semibold text-danger">
          {failure}
        </p>
      ) : null}
      <div className="mt-2">
        <RequestsDone message={done} />
      </div>
    </article>
  );
}

/** The preservation requests section: what a request does (live days), the form, and every request newest first. */
export function HoldsSection({
  holds,
  settings,
  limits,
  onChanged
}: {
  holds: readonly PreservationHoldDto[];
  settings: RequestsSettings;
  limits: RequestsLimits;
  onChanged: () => void;
}) {
  const { t } = useI18n();
  return (
    <section aria-labelledby="requests-holds-title" className="stationery-card p-6">
      <div className="flex items-start gap-3 border-b border-border/60 pb-4">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
          <Archive className="h-4.5 w-4.5" aria-hidden="true" />
        </span>
        <div>
          <h2 id="requests-holds-title" className="text-base font-bold text-foreground">
            {t("admin.requestsHoldsTitle")}
          </h2>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
            {t("admin.requestsHoldsDesc", {
              holdDays: String(settings.preservationHoldDays),
              extensionDays: String(settings.preservationExtensionDays)
            })}
          </p>
        </div>
      </div>
      <div className="mt-5">
        <HoldForm limits={limits} onCreated={() => onChanged()} />
      </div>
      <div className="mt-6 space-y-3">
        {holds.length === 0 ? (
          <p className="rounded-xl border border-dashed border-border/70 bg-muted/20 p-4 text-center text-xs text-muted-foreground">
            {t("admin.requestsHoldsEmpty")}
          </p>
        ) : (
          holds.map((hold) => (
            <HoldCard key={hold.id} hold={hold} settings={settings} limits={limits} onChanged={() => onChanged()} />
          ))
        )}
      </div>
    </section>
  );
}

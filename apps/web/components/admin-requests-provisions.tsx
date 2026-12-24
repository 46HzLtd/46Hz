"use client";

// Provisions on the requests screen: the form that makes one from a court-involved paper (or a written emergency
// request), the one-time bundle panel, and a card per provision with its items, its receipt and its notice state.
// The server exports sealed values with a signed manifest and opens nothing; the bundle file lives only in this
// page's memory (`lib/pending-bundle`) until the representative confirms it is saved.
import { useEffect, useRef, useState } from "react";
import { CheckCircle2, Download, FileLock2, ListChecks } from "lucide-react";
import {
  Digest,
  RequestsCheckbox,
  RequestsConfirm,
  RequestsDone,
  RequestsField,
  RequestsFormAlert,
  Slotted,
  TargetsEditor,
  focusFirstInvalid,
  requestErrorText
} from "@/components/admin-requests-fields";
import { OwnRecordsForm } from "@/components/admin-requests-own-records";
import { STAFF_LABEL } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { TactileSelect } from "@/components/ui/tactile-select";
import { errorKey } from "@/lib/api/client";
import { createProvision, getProvision, recordProvisionReceipt, updateProvisionNotice } from "@/lib/api/endpoints";
import type {
  DisclosureCaseDto,
  DisclosureItemDto,
  ProvisionResponse,
  RequestsLimits,
  RequestsSealKeys
} from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import {
  confirmPendingBundle,
  dropPendingBundle,
  releasePendingBundle,
  savePendingBundle,
  setPendingBundle,
  usePendingBundle,
  type PendingBundle
} from "@/lib/pending-bundle";
import {
  PROVISION_GROUNDS,
  PROVISION_TARGET_TYPES,
  buildNotice,
  buildProvisionRequest,
  errorFor,
  formLevelErrors,
  groundKey,
  isOwnRecords,
  itemKindKey,
  newTargetRow,
  noticeState,
  normalizeSha256,
  provisionTargetKey,
  receiverName,
  requestFieldErrors,
  rfc3339ToLocalInput,
  type ProvisionFormState,
  type ProvisionGround,
  type RequestFieldError
} from "@/lib/requests";
import { formatDateWithYear } from "@/lib/utils";

const PROVISION_INPUTS = [
  "agency",
  "documentNumber",
  "requestSha256",
  "periodFrom",
  "periodTo",
  "note",
  "noticeFrom",
  "noticeReason",
  "targets"
] as const;

function emptyProvisionForm(): ProvisionFormState {
  return {
    ground: "WARRANT",
    agency: "",
    documentNumber: "",
    requestSha256: "",
    periodFrom: "",
    periodTo: "",
    note: "",
    noticeFrom: "",
    secrecy: false,
    putOff: false,
    noticeReason: "",
    targets: [newTargetRow("LETTER")]
  };
}

/**
 * When the person learns of an emergency provision: at once, or, only while telling them would put a life or body in
 * clear danger, later. The reason goes into the register, which nobody can change.
 */
function EmergencyNotice({
  idPrefix,
  value,
  onChange,
  errorOf,
  limits
}: {
  idPrefix: string;
  value: { putOff: boolean; noticeFrom: string; noticeReason: string };
  onChange: (change: Partial<{ putOff: boolean; noticeFrom: string; noticeReason: string }>) => void;
  errorOf: (field: "noticeFrom" | "noticeReason") => string | null;
  limits: RequestsLimits;
}) {
  const { t } = useI18n();
  return (
    <div className="space-y-3">
      <p className="text-xs leading-relaxed text-foreground">{t("admin.requestsNoticeAtOnce")}</p>
      <RequestsCheckbox
        id={`${idPrefix}-put-off`}
        name="putOff"
        label={t("admin.requestsNoticePutOffLabel")}
        hint={t("admin.requestsNoticePutOffHint")}
        checked={value.putOff}
        onChange={(putOff) => onChange({ putOff })}
      />
      {value.putOff ? (
        <div className="grid gap-4 sm:grid-cols-2">
          <RequestsField
            id={`${idPrefix}-notice-reason`}
            name="noticeReason"
            label={t("admin.requestsNoticeReasonLabel")}
            hint={t("admin.requestsNoticeReasonHint", { max: String(limits.noteMax) })}
            value={value.noticeReason}
            onChange={(noticeReason) => onChange({ noticeReason })}
            error={errorOf("noticeReason")}
            required
            rows={2}
          />
          <RequestsField
            id={`${idPrefix}-notice-from`}
            name="noticeFrom"
            type="datetime-local"
            label={t("admin.requestsNoticeUntilLabel")}
            hint={t("admin.requestsNoticeUntilHint")}
            value={value.noticeFrom}
            onChange={(noticeFrom) => onChange({ noticeFrom })}
            error={errorOf("noticeFrom")}
          />
        </div>
      ) : null}
    </div>
  );
}

/**
 * Makes a provision (`POST /admin/requests/provisions`) after an explicit confirmation: only the letters, items and
 * period the paper names. An emergency provision may carry the text too, when the rescue needs it.
 * While the bundle of the last provision is open and not yet confirmed saved (`unsavedBundle`), a new one would replace
 * it: the form first asks to close that panel (like its Close button), and only then for the new provision.
 */
export function ProvisionForm({
  limits,
  onMade,
  unsavedBundle = false,
  onDropBundle
}: {
  limits: RequestsLimits;
  onMade: (response: ProvisionResponse) => void;
  unsavedBundle?: boolean;
  onDropBundle?: () => void;
}) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [form, setForm] = useState<ProvisionFormState>(emptyProvisionForm);
  const [errors, setErrors] = useState<RequestFieldError[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  const [asking, setAsking] = useState<"bundle" | "make" | null>(null);
  const [pending, setPending] = useState(false);
  const formRef = useRef<HTMLFormElement>(null);
  const emergency = form.ground === "EMERGENCY";
  // Ticking "I saved the bundle file" (or closing the panel) while the bundle question is open makes it moot: the
  // submit button comes back, and the question does not return if the box is unticked again.
  const confirming = asking === "bundle" && !unsavedBundle ? null : asking;
  const setConfirming = (value: boolean) => setAsking(value ? (unsavedBundle ? "bundle" : "make") : null);
  useEffect(() => {
    if (!unsavedBundle) setAsking((previous) => (previous === "bundle" ? null : previous));
  }, [unsavedBundle]);

  const set = <K extends keyof ProvisionFormState>(key: K, value: ProvisionFormState[K]) => {
    setForm((previous) => ({ ...previous, [key]: value }));
    setConfirming(false);
  };
  const fieldError = (field: string) => {
    const error = errorFor(errors, field);
    return error ? requestErrorText(t, error, limits) : null;
  };

  function chooseGround(value: string) {
    const ground = (PROVISION_GROUNDS as readonly string[]).includes(value) ? (value as ProvisionGround) : "WARRANT";
    setForm((previous) => ({ ...previous, ground }));
    setConfirming(false);
  }

  function review(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    const built = buildProvisionRequest(form, limits);
    if (!built.ok) {
      setErrors(built.errors);
      setConfirming(false);
      focusFirstInvalid(formRef.current);
      return;
    }
    setErrors([]);
    setConfirming(true);
  }

  function dropBundle() {
    onDropBundle?.();
    setAsking("make");
  }

  async function make() {
    if (pending) return;
    if (unsavedBundle) {
      // The confirmation was taken back after this question opened: never replace an unconfirmed bundle.
      setAsking("bundle");
      return;
    }
    const built = buildProvisionRequest(form, limits);
    if (!built.ok) {
      setErrors(built.errors);
      setConfirming(false);
      return;
    }
    setPending(true);
    setFailure(null);
    try {
      const response = await createProvision(built.body);
      setConfirming(false);
      setForm(emptyProvisionForm());
      // Emptied, not refused: without this the required fields would turn red (:user-invalid).
      formRef.current?.reset();
      onMade(response);
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      setConfirming(false);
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
    ...formLevelErrors(errors, PROVISION_INPUTS).map((error) => requestErrorText(t, error, limits)),
    ...(failure ? [failure] : [])
  ];

  return (
    <form ref={formRef} onSubmit={review} noValidate aria-labelledby="requests-provision-new-title" className="space-y-4">
      <h3 id="requests-provision-new-title" className="text-sm font-bold text-foreground">
        {t("admin.requestsProvisionNewTitle")}
      </h3>
      <div>
        <label className={STAFF_LABEL} htmlFor="requests-provision-ground">
          {t("admin.requestsGroundLabel")}
        </label>
        <TactileSelect
          id="requests-provision-ground"
          name="ground"
          className="mt-1.5"
          value={form.ground}
          onChange={chooseGround}
          options={PROVISION_GROUNDS.map((ground) => ({ value: ground, label: t(groundKey(ground)) }))}
        />
        {emergency ? (
          <p role="note" className="mt-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-3.5 py-2.5 text-xs leading-relaxed text-amber-800 dark:text-amber-300">
            {t("admin.requestsEmergencyNote")}
          </p>
        ) : null}
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <RequestsField
          id="requests-provision-agency"
          name="agency"
          label={t("admin.requestsAgencyLabel")}
          hint={t("admin.requestsAgencyHint", { max: String(limits.textMax) })}
          value={form.agency}
          onChange={(value) => set("agency", value)}
          error={fieldError("agency")}
          required
        />
        <RequestsField
          id="requests-provision-document"
          name="documentNumber"
          label={t("admin.requestsDocumentNumberLabel")}
          value={form.documentNumber}
          onChange={(value) => set("documentNumber", value)}
          error={fieldError("documentNumber")}
          required
        />
        <div className="sm:col-span-2">
          <RequestsField
            id="requests-provision-sha256"
            name="requestSha256"
            label={t("admin.requestsRequestSha256Label")}
            hint={emergency ? t("admin.requestsRequestSha256EmergencyHint") : t("admin.requestsRequestSha256Hint")}
            value={form.requestSha256}
            onChange={(value) => set("requestSha256", value)}
            error={fieldError("requestSha256")}
            required={!emergency}
            mono
          />
        </div>
        <RequestsField
          id="requests-provision-period-from"
          name="periodFrom"
          type="datetime-local"
          label={t("admin.requestsPeriodFromLabel")}
          hint={t("admin.requestsPeriodHint")}
          value={form.periodFrom}
          onChange={(value) => set("periodFrom", value)}
          error={fieldError("periodFrom")}
        />
        <RequestsField
          id="requests-provision-period-to"
          name="periodTo"
          type="datetime-local"
          label={t("admin.requestsPeriodToLabel")}
          value={form.periodTo}
          onChange={(value) => set("periodTo", value)}
          error={fieldError("periodTo")}
        />
      </div>
      <TargetsEditor
        idPrefix="requests-provision"
        rows={form.targets}
        onChange={(rows) => set("targets", rows)}
        types={PROVISION_TARGET_TYPES}
        typeLabel={(type) => t(provisionTargetKey(type))}
        newRow={() => newTargetRow("LETTER")}
        errors={errors}
        limits={limits}
        provision
      />
      {emergency ? (
        <EmergencyNotice
          idPrefix="requests-provision"
          value={form}
          onChange={(change) => {
            setForm((previous) => ({ ...previous, ...change }));
            setConfirming(false);
          }}
          errorOf={fieldError}
          limits={limits}
        />
      ) : (
        <div className="grid gap-4 sm:grid-cols-2">
          <RequestsField
            id="requests-provision-notice-from"
            name="noticeFrom"
            type="datetime-local"
            label={t("admin.requestsNoticeFromLabel")}
            hint={t("admin.requestsNoticeFromHint")}
            value={form.noticeFrom}
            onChange={(value) => set("noticeFrom", value)}
            error={fieldError("noticeFrom")}
          />
          <RequestsCheckbox
            id="requests-provision-secrecy"
            name="secrecy"
            label={t("admin.requestsSecrecyLabel")}
            hint={t("admin.requestsSecrecyHint")}
            checked={form.secrecy}
            onChange={(checked) => set("secrecy", checked)}
          />
        </div>
      )}
      <RequestsField
        id="requests-provision-note"
        name="note"
        label={t("admin.requestsNoteLabel")}
        hint={t("admin.requestsNoteHint", { max: String(limits.noteMax) })}
        value={form.note}
        onChange={(value) => set("note", value)}
        error={fieldError("note")}
        rows={2}
      />
      <RequestsFormAlert id="requests-provision-alert" messages={alerts} />
      {confirming === "bundle" ? (
        <RequestsConfirm
          key="bundle"
          id="requests-provision-replace-confirm"
          prompt={t("admin.requestsBundleReplaceConfirm")}
          actionLabel={t("admin.requestsBundleCloseAnyway")}
          onConfirm={dropBundle}
          onCancel={() => setConfirming(false)}
          pending={pending}
          danger
        />
      ) : confirming === "make" ? (
        <RequestsConfirm
          key="make"
          id="requests-provision-confirm"
          prompt={t("admin.requestsProvisionConfirm")}
          actionLabel={t("admin.requestsProvisionSubmit")}
          onConfirm={() => void make()}
          onCancel={() => setConfirming(false)}
          pending={pending}
        />
      ) : (
        <SubmitButton pending={pending}>{t("admin.requestsProvisionSubmit")}</SubmitButton>
      )}
    </form>
  );
}

/**
 * The bundle of a provision just made (`lib/pending-bundle`): its SHA-256, the button that saves the file (as often as
 * needed) and what to do with it offline. Clicking Save proves nothing (the browser's dialog may have been cancelled or
 * blocked), so the bundle stays guarded until the representative ticks "I saved the bundle file", which waits for the
 * first save: until then leaving the page makes the browser warn, Close asks before the file is dropped from memory,
 * and the panel comes back whenever the requests screen mounts again.
 */
export function BundlePanel({ bundle, onClose }: { bundle: PendingBundle; onClose: () => void }) {
  const { t } = useI18n();
  const { response, saveClicked, confirmed } = bundle;
  const [closing, setClosing] = useState(false);
  const headingRef = useRef<HTMLParagraphElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    headingRef.current?.focus();
  }, []);

  function requestClose() {
    if (confirmed) {
      onClose();
      return;
    }
    setClosing(true);
  }

  function confirmSaved(checked: boolean) {
    confirmPendingBundle(checked);
    if (checked) setClosing(false);
  }

  return (
    <section
      aria-labelledby="requests-bundle-title"
      className="animate-entry rounded-2xl border border-accent/30 bg-accent/5 p-5 shadow-soft"
    >
      <div className="flex items-start gap-3">
        <FileLock2 className="mt-0.5 h-5 w-5 shrink-0 text-accent" aria-hidden="true" />
        <div className="min-w-0 flex-1 space-y-2">
          <p id="requests-bundle-title" ref={headingRef} tabIndex={-1} className="text-sm font-bold text-foreground outline-none">
            {t("admin.requestsProvisionDone")}
          </p>
          <p className="text-xs text-muted-foreground">
            <Slotted text={t("admin.requestsBundleSha256")} slot="{sha256}">
              <Digest>{response.provision.bundleSha256}</Digest>
            </Slotted>
          </p>
          <p className="text-xs leading-relaxed text-muted-foreground">
            {t(isOwnRecords(response.provision) ? "admin.requestsOwnNextSteps" : "admin.requestsBundleNextSteps")}
          </p>
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <button type="button" className={buttonVariants("primary")} onClick={savePendingBundle}>
              {saveClicked ? <CheckCircle2 className="h-4 w-4" aria-hidden="true" /> : <Download className="h-4 w-4" aria-hidden="true" />}
              <span>{t("admin.requestsBundleSave")}</span>
            </button>
            <button ref={closeRef} type="button" className={buttonVariants("ghost")} onClick={requestClose}>
              {t("common.close")}
            </button>
          </div>
          <RequestsCheckbox
            id="requests-bundle-saved"
            name="bundleSaved"
            label={t("admin.requestsBundleSavedLabel")}
            hint={saveClicked ? t("admin.requestsBundleSavedHint") : t("admin.requestsBundleSavedDisabledHint")}
            checked={confirmed}
            disabled={!saveClicked}
            onChange={confirmSaved}
          />
          {closing && !confirmed ? (
            <RequestsConfirm
              id="requests-bundle-close-confirm"
              prompt={t("admin.requestsBundleCloseConfirm")}
              actionLabel={t("admin.requestsBundleCloseAnyway")}
              onConfirm={onClose}
              onCancel={() => {
                setClosing(false);
                closeRef.current?.focus();
              }}
              pending={false}
              danger
            />
          ) : null}
        </div>
      </div>
    </section>
  );
}

/**
 * The items of a provision, read on demand (`GET /admin/requests/provisions/{id}`): which sealed values left, and the
 * reason the present notice state was given with. `saves` counts the notice states saved here: the reason is read again.
 */
function ProvisionItems({ id, saves }: { id: string; saves: number }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [items, setItems] = useState<DisclosureItemDto[] | null>(null);
  const [reason, setReason] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    getProvision(id, { signal: controller.signal })
      .then((detail) => {
        setItems(detail.items);
        setReason(detail.noticeReason ?? null);
      })
      .catch((error: unknown) => {
        if (controller.signal.aborted) return;
        if (handleAuthError(error, "staff")) return;
        setFailure(t(errorKey(error)));
      });
    return () => controller.abort();
  }, [id, saves, handleAuthError, t]);

  if (failure) {
    return (
      <p role="alert" className="mt-2 text-xs font-semibold text-danger">
        {failure}
      </p>
    );
  }
  if (!items) {
    return (
      <p role="status" className="mt-2 text-xs text-muted-foreground">
        {t("common.loadingAria")}
      </p>
    );
  }
  const list = (
    <ol className="mt-2 space-y-2">
      {items.map((item) => (
        <li key={item.id} className="rounded-xl border border-border/70 bg-background/60 p-3 text-xs">
          <p className="break-words font-medium text-foreground">
            {t("admin.requestsItemLine", {
              kind: t(itemKindKey(item.kind)),
              target: t(provisionTargetKey(item.targetType)),
              targetId: item.targetId
            })}
          </p>
          <p className="mt-1">
            <Digest>{item.sealedSha256}</Digest>
          </p>
        </li>
      ))}
    </ol>
  );
  return (
    <>
      {reason ? (
        <p className="mt-2 whitespace-pre-wrap break-words text-xs text-muted-foreground">
          {t("admin.requestsNoticeReasonLine", { reason })}
        </p>
      ) : null}
      {list}
    </>
  );
}

/** What the notice form of a provision starts from. The reason of an earlier put-off is never carried over. */
function noticeForm(provision: DisclosureCaseDto) {
  return {
    noticeFrom: provision.visibleToPerson && provision.ground === "EMERGENCY" ? "" : rfc3339ToLocalInput(provision.noticeFrom),
    secrecy: provision.secrecy,
    putOff: provision.ground === "EMERGENCY" && !provision.visibleToPerson,
    noticeReason: ""
  };
}

/** One provision: its paper, its bundle's SHA-256, the receipt, the notice state and the items. */
export function ProvisionCard({
  provision,
  limits,
  onChanged
}: {
  provision: DisclosureCaseDto;
  limits: RequestsLimits;
  onChanged: () => void;
}) {
  const { t, locale } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [showItems, setShowItems] = useState(false);
  const [receipt, setReceipt] = useState("");
  const [receiptError, setReceiptError] = useState<string | null>(null);
  const emergency = provision.ground === "EMERGENCY";
  // A person's own records: no agency signs a receipt, and there is nothing to tell them later.
  const ownRecords = provision.ground === "SUBJECT_REQUEST";
  const [notice, setNotice] = useState(() => noticeForm(provision));
  const [noticeSaves, setNoticeSaves] = useState(0);
  const [noticeErrors, setNoticeErrors] = useState<RequestFieldError[]>([]);
  const [noticeFailure, setNoticeFailure] = useState<string | null>(null);
  const [pending, setPending] = useState<"receipt" | "notice" | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const date = (value: string) => formatDateWithYear(value, locale);
  const headingId = `requests-provision-${provision.id}`;
  const state = noticeState(provision);

  const latest = useRef(provision);
  latest.current = provision;
  useEffect(() => {
    // A new notice state (saved elsewhere, or a day that came) is what the form edits from now on. The overview is read
    // again after every save on the page: the same state in it leaves what is being written here alone.
    setNotice(noticeForm(latest.current));
  }, [provision.noticeFrom, provision.secrecy, provision.visibleToPerson]);

  function refusal(error: unknown): string {
    const field: RequestFieldError | undefined = requestFieldErrors(error)[0];
    return field ? requestErrorText(t, field, limits) : t(errorKey(error));
  }

  async function fileReceipt(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setDone(null);
    const digest = normalizeSha256(receipt);
    if (!digest) {
      setReceiptError(requestErrorText(t, { field: "receiptSha256", code: receipt.trim() ? "sha256" : "required" }, limits));
      return;
    }
    setReceiptError(null);
    setPending("receipt");
    try {
      await recordProvisionReceipt(provision.id, { receiptSha256: digest });
      setReceipt("");
      setDone(t("admin.requestsReceiptSaved"));
      onChanged();
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      setReceiptError(refusal(error));
    } finally {
      setPending(null);
    }
  }

  async function saveNotice(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setDone(null);
    setNoticeFailure(null);
    const errors: RequestFieldError[] = [];
    const body = buildNotice(errors, provision.ground, notice, limits.noteMax);
    setNoticeErrors(errors);
    if (errors.length > 0) {
      focusFirstInvalid(event.currentTarget);
      return;
    }
    setPending("notice");
    try {
      setNotice(noticeForm(await updateProvisionNotice(provision.id, body)));
      setNoticeSaves((saves) => saves + 1);
      setDone(t("admin.requestsNoticeSaved"));
      onChanged();
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      const fields = requestFieldErrors(error);
      if (fields.length > 0) setNoticeErrors(fields);
      else setNoticeFailure(t(errorKey(error)));
    } finally {
      setPending(null);
    }
  }

  const changeNotice = (change: Partial<ReturnType<typeof noticeForm>>) => {
    setNotice((previous) => ({ ...previous, ...change }));
    setNoticeErrors([]);
    setNoticeFailure(null);
  };
  const noticeError = (field: string) => {
    const error = errorFor(noticeErrors, field);
    return error ? requestErrorText(t, error, limits) : null;
  };
  const noticeAlerts = [
    ...formLevelErrors(noticeErrors, ["noticeFrom", "noticeReason"]).map((error) => requestErrorText(t, error, limits)),
    ...(noticeFailure ? [noticeFailure] : [])
  ];

  const noticeLine = ownRecords
    ? t("admin.requestsNoticeOwn")
    : state === "secret"
      ? t("admin.requestsNoticeSecret")
      : state === "visible"
        ? t("admin.requestsNoticeVisible")
        : state === "scheduled" && provision.noticeFrom
          ? t("admin.requestsNoticeFrom", { date: date(provision.noticeFrom) })
          : t("admin.requestsNoticeNone");
  const open = "…";

  return (
    <article aria-labelledby={headingId} className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft">
      <div className="flex flex-wrap items-center gap-2">
        <StatusBadge tone={provision.ground === "EMERGENCY" ? "warning" : "neutral"}>{t(groundKey(provision.ground))}</StatusBadge>
        <h3 id={headingId} className="break-words text-sm font-bold text-foreground">
          {t("admin.requestsDocumentLine", { agency: receiverName(t, provision), documentNumber: provision.documentNumber })}
        </h3>
      </div>
      <div className="mt-2 grid gap-1 text-xs text-muted-foreground sm:grid-cols-2">
        <p>
          <time dateTime={provision.createdAt}>{t("admin.requestsProvisionMadeAt", { date: date(provision.createdAt) })}</time>
        </p>
        <p>{t("admin.requestsProvisionItemCount", { count: String(provision.itemCount) })}</p>
        {provision.periodFrom || provision.periodTo ? (
          <p>
            {t("admin.requestsProvisionPeriod", {
              from: provision.periodFrom ? date(provision.periodFrom) : open,
              to: provision.periodTo ? date(provision.periodTo) : open
            })}
          </p>
        ) : null}
        <p>{t("admin.requestsRecordedBy", { login: provision.staffLogin })}</p>
      </div>
      <p className="mt-2 text-2xs text-muted-foreground">
        <Slotted text={t("admin.requestsBundleSha256")} slot="{sha256}">
          <Digest>{provision.bundleSha256}</Digest>
        </Slotted>
      </p>
      <p className={`mt-2 text-xs font-medium ${state === "visible" ? "text-foreground" : "text-muted-foreground"}`}>{noticeLine}</p>
      {provision.note ? <p className="mt-2 whitespace-pre-wrap break-words text-xs text-muted-foreground">{provision.note}</p> : null}

      {ownRecords ? null : (
      <div className="mt-4 grid gap-4 lg:grid-cols-2">
        <div className="rounded-xl border border-border/70 bg-background/50 p-3.5">
          {provision.receiptSha256 && provision.receiptAt ? (
            <div className="space-y-1 text-xs text-muted-foreground">
              <p className="font-medium text-foreground">
                <time dateTime={provision.receiptAt}>{t("admin.requestsReceiptFiledAt", { date: date(provision.receiptAt) })}</time>
              </p>
              <p>
                <Digest>{provision.receiptSha256}</Digest>
              </p>
            </div>
          ) : (
            <form onSubmit={fileReceipt} noValidate className="space-y-3">
              <p className="text-xs text-muted-foreground">{t("admin.requestsReceiptMissing")}</p>
              <RequestsField
                id={`${headingId}-receipt`}
                name="receiptSha256"
                label={t("admin.requestsReceiptLabel")}
                hint={t("admin.requestsReceiptHint")}
                value={receipt}
                onChange={(value) => {
                  setReceipt(value);
                  setReceiptError(null);
                }}
                error={receiptError}
                mono
              />
              <SubmitButton pending={pending === "receipt"} disabled={pending !== null} variant="secondary">
                {t("admin.requestsReceiptSubmit")}
              </SubmitButton>
            </form>
          )}
        </div>
        <form onSubmit={saveNotice} noValidate className="space-y-3 rounded-xl border border-border/70 bg-background/50 p-3.5">
          {emergency ? (
            <EmergencyNotice idPrefix={headingId} value={notice} onChange={changeNotice} errorOf={noticeError} limits={limits} />
          ) : (
            <>
              <RequestsField
                id={`${headingId}-notice-from`}
                name="noticeFrom"
                type="datetime-local"
                label={t("admin.requestsNoticeFromLabel")}
                value={notice.noticeFrom}
                onChange={(noticeFrom) => changeNotice({ noticeFrom })}
                error={noticeError("noticeFrom")}
              />
              <RequestsCheckbox
                id={`${headingId}-secrecy`}
                name="secrecy"
                label={t("admin.requestsSecrecyLabel")}
                hint={t("admin.requestsSecrecyHint")}
                checked={notice.secrecy}
                onChange={(secrecy) => changeNotice({ secrecy })}
              />
            </>
          )}
          <RequestsFormAlert id={`${headingId}-notice-alert`} messages={noticeAlerts} />
          <SubmitButton pending={pending === "notice"} disabled={pending !== null} variant="secondary">
            {t("admin.requestsNoticeSave")}
          </SubmitButton>
        </form>
      </div>
      )}

      <div className="mt-3 flex flex-wrap items-center gap-3">
        <button
          type="button"
          className={buttonVariants("ghost")}
          aria-expanded={showItems}
          aria-controls={`${headingId}-items`}
          onClick={() => setShowItems((value) => !value)}
        >
          <ListChecks className="h-4 w-4" aria-hidden="true" />
          <span>{showItems ? t("admin.requestsProvisionHideItems") : t("admin.requestsProvisionShowItems")}</span>
        </button>
        <RequestsDone message={done} />
      </div>
      <div id={`${headingId}-items`}>{showItems ? <ProvisionItems id={provision.id} saves={noticeSaves} /> : null}</div>
    </article>
  );
}

/** The provisions section: the rule (only what the paper names), the form or why none can be made, every provision. */
export function ProvisionsSection({
  provisions,
  limits,
  seal,
  onChanged
}: {
  provisions: readonly DisclosureCaseDto[];
  limits: RequestsLimits;
  seal: RequestsSealKeys | null;
  onChanged: () => void;
}) {
  const { t } = useI18n();
  const pending = usePendingBundle();
  // Leaving the screen keeps an unconfirmed bundle for its return; a confirmed one leaves memory.
  useEffect(() => releasePendingBundle, []);
  const unsavedBundle = pending !== null && !pending.confirmed;
  const keepBundle = (response: ProvisionResponse) => {
    setPendingBundle(response);
    onChanged();
  };
  return (
    <section aria-labelledby="requests-provisions-title" className="stationery-card p-6">
      <div className="flex items-start gap-3 border-b border-border/60 pb-4">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
          <FileLock2 className="h-4.5 w-4.5" aria-hidden="true" />
        </span>
        <div>
          <h2 id="requests-provisions-title" className="text-base font-bold text-foreground">
            {t("admin.requestsProvisionsTitle")}
          </h2>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.requestsProvisionsDesc")}</p>
        </div>
      </div>
      <div className="mt-5 space-y-5">
        {pending ? <BundlePanel key={pending.response.provision.id} bundle={pending} onClose={dropPendingBundle} /> : null}
        {seal ? (
          <>
            <ProvisionForm limits={limits} unsavedBundle={unsavedBundle} onDropBundle={dropPendingBundle} onMade={keepBundle} />
            <OwnRecordsForm limits={limits} unsavedBundle={unsavedBundle} onDropBundle={dropPendingBundle} onMade={keepBundle} />
          </>
        ) : (
          <p role="note" className="rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs leading-relaxed text-amber-800 dark:text-amber-300">
            {t("admin.requestsSealMissing")}
          </p>
        )}
      </div>
      <div className="mt-6 space-y-3">
        {provisions.length === 0 ? (
          <p className="rounded-xl border border-dashed border-border/70 bg-muted/20 p-4 text-center text-xs text-muted-foreground">
            {t("admin.requestsProvisionsEmpty")}
          </p>
        ) : (
          provisions.map((provision) => (
            <ProvisionCard key={provision.id} provision={provision} limits={limits} onChanged={onChanged} />
          ))
        )}
      </div>
    </section>
  );
}

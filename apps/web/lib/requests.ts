// Pure helpers of the requests screen (`/admin/requests`, compliance plan P9): labels for the wire codes, the field
// errors hz-server answers with, the request bodies the forms send, and saving the bundle file. hz-server stays the
// authority: every rule checked here is checked again by the server, and nothing here ever opens a sealed value.
import { ApiError } from "@/lib/api/client";
import type {
  CreatePreservationHoldRequest,
  CreateProvisionRequest,
  DisclosureCaseDto,
  DisclosureGround,
  HoldTargetType,
  OriginTargetType,
  PreservationHoldDto,
  ProvideOwnRecordsRequest,
  RegisterEntryKind,
  RequestsLimits,
  UpdateNoticeRequest
} from "@/lib/api/types.gen";
import type { StatusBadgeTone } from "@/components/ui/status-badge";
import type { TranslationKey } from "@/lib/i18n/keys.gen";

/**
 * The grounds a provision to an authority can rest on. `PRESERVATION` exports nothing: it is recorded as a preservation
 * request. `SUBJECT_REQUEST` (a person asked for their own records) has a form of its own.
 */
export const PROVISION_GROUNDS = [
  "WARRANT",
  "COURT_APPROVED_REQUEST",
  "COURT_ORDER",
  "EMERGENCY"
] as const satisfies readonly DisclosureGround[];
export type ProvisionGround = (typeof PROVISION_GROUNDS)[number];

/** What a preservation request can name (`SEALED_COPY`: a sealed copy kept of a deleted letter). */
export const HOLD_TARGET_TYPES = ["LETTER", "REPLY", "COMMENT", "USER", "SEALED_COPY"] as const satisfies readonly HoldTargetType[];

/** What a provision can name: one letter, reply or comment (never a whole person). */
export const PROVISION_TARGET_TYPES = ["LETTER", "REPLY", "COMMENT"] as const satisfies readonly OriginTargetType[];

// ───────────────────────────── labels ─────────────────────────────

function keyed<T extends string>(values: readonly T[], prefix: string): Map<string, TranslationKey> {
  return new Map(values.map((value) => [value, `${prefix}.${value}` as TranslationKey]));
}

const GROUND_KEYS = keyed(["WARRANT", "COURT_APPROVED_REQUEST", "COURT_ORDER", "EMERGENCY", "PRESERVATION", "SUBJECT_REQUEST"], "admin.requestsGround");
const HOLD_TARGET_KEYS = keyed(HOLD_TARGET_TYPES, "admin.requestsHoldTarget");
const PROVISION_TARGET_KEYS = keyed(PROVISION_TARGET_TYPES, "admin.requestsProvisionTarget");
const ITEM_KIND_KEYS = keyed(["ORIGIN", "TEXT", "SEALED_COPY"], "admin.requestsItemKind");
const REGISTER_KIND_KEYS = keyed<RegisterEntryKind>(
  [
    "PRESERVATION",
    "PRESERVATION_EXTENDED",
    "PRESERVATION_RELEASED",
    "PRESERVATION_EXPIRED",
    "PROVISION",
    "RECEIPT",
    "NOTICE_UPDATED"
  ],
  "admin.requestsRegisterKind"
);

/** A ground's label; a ground a newer server adds reads as the neutral "unknown". */
export function groundKey(ground: string | null | undefined): TranslationKey {
  return (ground && GROUND_KEYS.get(ground)) || "status.unrecognized";
}

/** A person's own records, sent to that person: no agency, no papers for one and no receipt. */
export const isOwnRecords = (provision: { ground?: string | null }): boolean => provision.ground === "SUBJECT_REQUEST";

/** Who received a provision: the agency, or the person themselves (the server writes `SELF` for them). */
export function receiverName(
  t: (key: TranslationKey) => string,
  provision: { ground?: string | null; agency: string }
): string {
  return isOwnRecords(provision) ? t("admin.requestsOwnReceiver") : provision.agency;
}

/** What a preservation request names (`HoldTargetType`), or "unknown". */
export function holdTargetKey(targetType: string | null | undefined): TranslationKey {
  return (targetType && HOLD_TARGET_KEYS.get(targetType)) || "status.unrecognized";
}

/** What a provision names (`OriginTargetType`), or "unknown". */
export function provisionTargetKey(targetType: string | null | undefined): TranslationKey {
  return (targetType && PROVISION_TARGET_KEYS.get(targetType)) || "status.unrecognized";
}

/** One provided item's kind (`DisclosureItemKind`), or "unknown". */
export function itemKindKey(kind: string | null | undefined): TranslationKey {
  return (kind && ITEM_KIND_KEYS.get(kind)) || "status.unrecognized";
}

/** A register entry's kind (`RegisterEntryKind`), or "unknown" (also an older server's retired `MANIFEST` / `DISC_SHREDDED`). */
export function registerKindKey(kind: string | null | undefined): TranslationKey {
  return (kind && REGISTER_KIND_KEYS.get(kind)) || "status.unrecognized";
}

/** Where a preservation request stands: preserving, released, its period ended (an end a newer server adds: unknown). */
export function holdStatus(hold: Pick<PreservationHoldDto, "active" | "end">): {
  key: TranslationKey;
  tone: StatusBadgeTone;
} {
  if (hold.active) return { key: "admin.requestsHoldStatus.ACTIVE", tone: "warning" };
  if (hold.end === "RELEASED") return { key: "admin.requestsHoldStatus.RELEASED", tone: "neutral" };
  if (hold.end === "EXPIRED") return { key: "admin.requestsHoldStatus.EXPIRED", tone: "neutral" };
  return { key: "status.unrecognized", tone: "neutral" };
}

/** What the person sees of a provision in "My records" right now, in the order the server decides it. */
export type NoticeState = "secret" | "visible" | "scheduled" | "none";

export function noticeState(provision: Pick<DisclosureCaseDto, "secrecy" | "visibleToPerson" | "noticeFrom">): NoticeState {
  if (provision.secrecy) return "secret";
  if (provision.visibleToPerson) return "visible";
  return provision.noticeFrom ? "scheduled" : "none";
}

// ───────────────────────────── sub-tabs and what needs attention ─────────────────────────────

/** The screen's sub-tabs, in their order. The selected one is `?tab=` in the URL; the overview has no parameter. */
export const REQUESTS_TABS = ["overview", "holds", "provisions", "register", "report"] as const;
export type RequestsTab = (typeof REQUESTS_TABS)[number];

const TAB_LABEL_KEYS: Record<RequestsTab, TranslationKey> = {
  overview: "admin.requestsTabOverview",
  holds: "admin.requestsTabHolds",
  provisions: "admin.requestsTabProvisions",
  register: "admin.requestsTabRegister",
  report: "admin.requestsTabReport"
};

/** A tab's label. */
export function requestsTabLabelKey(tab: RequestsTab): TranslationKey {
  return TAB_LABEL_KEYS[tab];
}

/** The tab a `?tab=` value names; a missing or unknown value is the overview. */
export function requestsTabParam(value: string | null | undefined): RequestsTab {
  const tab = value?.trim().toLowerCase() ?? "";
  return (REQUESTS_TABS as readonly string[]).includes(tab) ? (tab as RequestsTab) : "overview";
}

/** What the overview lists and the tab badges count, from the overview answer. */
export interface RequestsAttention {
  /** Preservation requests still in effect. */
  activeHolds: number;
  /** Provisions without a filed receipt. */
  awaitingReceipt: number;
  /** Provisions the person never sees: no date set and no secrecy (emergencies are counted below). */
  awaitingNotice: number;
  /** Emergency provisions the person cannot see now: telling them was put off, and must not be forgotten. */
  emergencyHidden: number;
  /** Provisions with any of the three above (each counted once): the provisions tab's badge. */
  provisionsNeedingAction: number;
  sealMissing: boolean;
  /** Where the register's chain breaks, or null while it holds. */
  registerBrokenAt: number | null;
}

/**
 * Counts what needs attention from the overview's lists. The server sends the newest 200 holds and provisions
 * (`OVERVIEW_LIMIT` in hz-server routes/admin/requests.rs), so past 200 these counts cover only those: ample for this
 * service, and the tabs list the same rows.
 */
export function requestsAttention(overview: {
  holds: readonly Pick<PreservationHoldDto, "active">[];
  provisions: readonly Pick<DisclosureCaseDto, "ground" | "receiptSha256" | "secrecy" | "visibleToPerson" | "noticeFrom">[];
  seal: unknown;
  register: { ok: boolean; faultSeq: number | null; headSeq: number };
}): RequestsAttention {
  // Nobody signs for a person's own records, and they see them at once.
  const noReceipt = (provision: (typeof overview.provisions)[number]) =>
    !isOwnRecords(provision) && !provision.receiptSha256;
  const hidden = (provision: (typeof overview.provisions)[number]) =>
    provision.ground === "EMERGENCY" && !provision.visibleToPerson;
  const noNotice = (provision: (typeof overview.provisions)[number]) =>
    provision.ground !== "EMERGENCY" && noticeState(provision) === "none";
  return {
    activeHolds: overview.holds.filter((hold) => hold.active).length,
    awaitingReceipt: overview.provisions.filter(noReceipt).length,
    awaitingNotice: overview.provisions.filter(noNotice).length,
    emergencyHidden: overview.provisions.filter(hidden).length,
    provisionsNeedingAction: overview.provisions.filter(
      (provision) => noReceipt(provision) || noNotice(provision) || hidden(provision)
    ).length,
    sealMissing: overview.seal === null,
    registerBrokenAt: overview.register.ok ? null : (overview.register.faultSeq ?? overview.register.headSeq + 1)
  };
}

/** One line of the overview's "needs attention" list, most urgent first. */
export interface AttentionItem {
  id: "bundle" | "register" | "seal" | "emergency" | "holds" | "receipts" | "notice";
  tone: "neutral" | "warning" | "danger";
  key: TranslationKey;
  values?: Record<string, string>;
  /** The tab that deals with it; none for what the overview itself shows (the seal keys). */
  tab?: RequestsTab;
}

/** The overview's list; `bundleUnsaved`: a provision's bundle waits for "I saved the bundle file". */
export function attentionItems(attention: RequestsAttention, bundleUnsaved: boolean): AttentionItem[] {
  const items: AttentionItem[] = [];
  if (bundleUnsaved) items.push({ id: "bundle", tone: "warning", key: "admin.requestsAttentionBundle", tab: "provisions" });
  if (attention.registerBrokenAt !== null) {
    items.push({
      id: "register",
      tone: "danger",
      key: "admin.requestsAttentionRegisterBroken",
      values: { seq: String(attention.registerBrokenAt) },
      tab: "register"
    });
  }
  if (attention.sealMissing) items.push({ id: "seal", tone: "warning", key: "admin.requestsAttentionSealMissing" });
  if (attention.emergencyHidden > 0) {
    items.push({
      id: "emergency",
      tone: "warning",
      key: "admin.requestsAttentionEmergencyHidden",
      values: { count: String(attention.emergencyHidden) },
      tab: "provisions"
    });
  }
  if (attention.activeHolds > 0) {
    items.push({
      id: "holds",
      tone: "neutral",
      key: "admin.requestsAttentionHolds",
      values: { count: String(attention.activeHolds) },
      tab: "holds"
    });
  }
  if (attention.awaitingReceipt > 0) {
    items.push({
      id: "receipts",
      tone: "warning",
      key: "admin.requestsAttentionReceipts",
      values: { count: String(attention.awaitingReceipt) },
      tab: "provisions"
    });
  }
  if (attention.awaitingNotice > 0) {
    items.push({
      id: "notice",
      tone: "warning",
      key: "admin.requestsAttentionNotice",
      values: { count: String(attention.awaitingNotice) },
      tab: "provisions"
    });
  }
  return items;
}

// ───────────────────────────── field errors ─────────────────────────────

const ERROR_CODES = new Set([
  "already_extended",
  "build_failed",
  "control_characters",
  "datetime",
  "duplicate",
  "ended",
  "exists",
  "future",
  "invalid",
  "invalid_id",
  "inverted",
  "no_export",
  "not_applicable",
  "not_configured",
  "not_found",
  "nothing_selected",
  "origin_unavailable",
  "other_person",
  "outside_period",
  "required",
  "sha256",
  "text_unavailable",
  "too_long",
  "too_many"
]);

/**
 * The locale key of a field code the requests routes answer with. `length_<min>_<max>` is a value over its limit (the
 * forms never send an empty required field); `type`, `enum`, `range…` and anything unknown read as "take another look".
 */
export function requestErrorKey(code: string): TranslationKey {
  if (ERROR_CODES.has(code)) return `admin.requestsError.${code}` as TranslationKey;
  if (code.startsWith("length_")) return "admin.requestsError.too_long";
  return "admin.requestsError.generic";
}

/** One field error: the field as the server names it (`agency`, `targets[2].targetId`, `hold`…) and its code. */
export interface RequestFieldError {
  field: string;
  code: string;
}

/**
 * The field errors of a refusal: `422 VALIDATION_FAILED` and the `409 CONFLICT` answers that say which rule refused
 * (`hold: already_extended | ended`, `receipt: exists`, `seal: not_configured`). Empty for any other error.
 */
export function requestFieldErrors(error: unknown): RequestFieldError[] {
  if (!(error instanceof ApiError)) return [];
  if (error.code !== "VALIDATION_FAILED" && error.code !== "CONFLICT") return [];
  return (error.fields ?? []).map(({ field, code }) => ({ field, code }));
}

/** The first error of `field` (exactly), if any. */
export function errorFor(errors: readonly RequestFieldError[], field: string): RequestFieldError | undefined {
  return errors.find((error) => error.field === field);
}

/** The first error of target row `index` (`targets[n]` or one of its members), if any. */
export function targetErrorFor(errors: readonly RequestFieldError[], index: number): RequestFieldError | undefined {
  const prefix = `targets[${index}]`;
  return errors.find((error) => error.field === prefix || error.field.startsWith(`${prefix}.`));
}

/** The errors no input of the form shows itself (the form's own alert says them). */
export function formLevelErrors(errors: readonly RequestFieldError[], inputFields: readonly string[]): RequestFieldError[] {
  return errors.filter((error) => !inputFields.includes(error.field) && !/^targets\[\d+\]/.test(error.field));
}

// ───────────────────────────── values ─────────────────────────────

/** Characters as hz-server counts them (Unicode scalar values, not UTF-16 units). */
export function characterLength(text: string): number {
  return Array.from(text).length;
}

/** A SHA-256 as 64 hexadecimal digits, lowercased; null when `value` is not one. */
export function normalizeSha256(value: string): string | null {
  const digest = value.trim().toLowerCase();
  return /^[0-9a-f]{64}$/.test(digest) ? digest : null;
}

/** A `<input type="datetime-local">` value (browser local time) as RFC 3339: `""` when empty, null when malformed. */
export function localInputToRfc3339(input: string): string | null {
  const trimmed = input.trim();
  if (!trimmed) return "";
  const date = new Date(trimmed);
  return Number.isNaN(date.getTime()) ? null : date.toISOString();
}

/** An RFC 3339 time as a `<input type="datetime-local">` value in browser local time (`""` when absent or malformed). */
export function rfc3339ToLocalInput(value: string | null | undefined): string {
  if (!value) return "";
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** The half-year around `now` in browser local time (January or July 1st to the next one): the report's default period. */
export function currentHalfYear(now: Date = new Date()): { from: string; to: string } {
  const startMonth = now.getMonth() < 6 ? 0 : 6;
  const from = new Date(now.getFullYear(), startMonth, 1, 0, 0, 0, 0);
  const to = new Date(now.getFullYear(), startMonth + 6, 1, 0, 0, 0, 0);
  return { from: rfc3339ToLocalInput(from.toISOString()), to: rfc3339ToLocalInput(to.toISOString()) };
}

// ───────────────────────────── targets ─────────────────────────────

/** One row of a form's target list. `origin` and `text` are used by the provision form only. */
export interface TargetRow {
  /** Stable React key of the row (never sent). */
  key: string;
  targetType: string;
  targetId: string;
  origin: boolean;
  text: boolean;
}

let rowCounter = 0;

export function newTargetRow(targetType: string, origin = true): TargetRow {
  rowCounter += 1;
  return { key: `target-${rowCounter}`, targetType, targetId: "", origin, text: false };
}

/**
 * Checks the target rows like the server does (`targets`: `required` | `too_many`; `targets[n].targetId`:
 * `required`; `targets[n]`: `duplicate`, and for a provision `nothing_selected`).
 */
function checkTargets(rows: readonly TargetRow[], limits: RequestsLimits, provision: boolean): RequestFieldError[] {
  if (rows.length === 0) return [{ field: "targets", code: "required" }];
  if (rows.length > limits.maxTargets) return [{ field: "targets", code: "too_many" }];
  const errors: RequestFieldError[] = [];
  const seen = new Set<string>();
  rows.forEach((row, index) => {
    const id = row.targetId.trim();
    if (!id) {
      errors.push({ field: `targets[${index}].targetId`, code: "required" });
      return;
    }
    const identity = `${row.targetType}\u0000${id}`;
    if (seen.has(identity)) errors.push({ field: `targets[${index}]`, code: "duplicate" });
    seen.add(identity);
    if (provision && !row.origin && !row.text) errors.push({ field: `targets[${index}]`, code: "nothing_selected" });
  });
  return errors;
}

function checkLine(errors: RequestFieldError[], field: string, value: string, max: number): string {
  const trimmed = value.trim();
  if (!trimmed) errors.push({ field, code: "required" });
  else if (characterLength(trimmed) > max) errors.push({ field, code: "too_long" });
  return trimmed;
}

function checkNote(errors: RequestFieldError[], value: string, max: number): string | null {
  const trimmed = value.trim();
  if (characterLength(trimmed) > max) errors.push({ field: "note", code: "too_long" });
  return trimmed || null;
}

function checkTime(errors: RequestFieldError[], field: string, value: string): string | null {
  const parsed = localInputToRfc3339(value);
  if (parsed === null) {
    errors.push({ field, code: "datetime" });
    return null;
  }
  return parsed || null;
}

export type Built<T> = { ok: true; body: T } | { ok: false; errors: RequestFieldError[] };

export interface HoldFormState {
  agency: string;
  documentNumber: string;
  requestSha256: string;
  /** `<input type="datetime-local">` value; empty means "now". */
  receivedAt: string;
  note: string;
  targets: TargetRow[];
}

/** `POST /admin/requests/holds` from the form, or the field errors the server would answer with. */
export function buildHoldRequest(form: HoldFormState, limits: RequestsLimits, now: Date = new Date()): Built<CreatePreservationHoldRequest> {
  const errors: RequestFieldError[] = [];
  const agency = checkLine(errors, "agency", form.agency, limits.textMax);
  const documentNumber = checkLine(errors, "documentNumber", form.documentNumber, limits.textMax);
  const requestSha256 = normalizeSha256(form.requestSha256);
  if (!form.requestSha256.trim()) errors.push({ field: "requestSha256", code: "required" });
  else if (!requestSha256) errors.push({ field: "requestSha256", code: "sha256" });
  const receivedAt = checkTime(errors, "receivedAt", form.receivedAt);
  if (receivedAt && new Date(receivedAt).getTime() > now.getTime()) errors.push({ field: "receivedAt", code: "future" });
  const note = checkNote(errors, form.note, limits.noteMax);
  errors.push(...checkTargets(form.targets, limits, false));
  if (errors.length > 0 || !requestSha256) return { ok: false, errors };
  return {
    ok: true,
    body: {
      agency,
      documentNumber,
      requestSha256,
      note,
      receivedAt,
      targets: form.targets.map((row) => ({ targetType: row.targetType as HoldTargetType, targetId: row.targetId.trim() }))
    }
  };
}

/**
 * The notice state as the server takes it. The person sees an emergency provision at once, unless it is put off with a
 * reason; on any other ground the date and the secrecy flag count.
 */
export function buildNotice(
  errors: RequestFieldError[],
  ground: string,
  form: { noticeFrom: string; secrecy: boolean; putOff: boolean; noticeReason: string },
  noteMax: number
): UpdateNoticeRequest {
  if (ground !== "EMERGENCY") {
    return { noticeFrom: checkTime(errors, "noticeFrom", form.noticeFrom), secrecy: form.secrecy, noticeReason: null };
  }
  if (!form.putOff) return { noticeFrom: null, secrecy: false, noticeReason: null };
  return {
    noticeFrom: checkTime(errors, "noticeFrom", form.noticeFrom),
    secrecy: false,
    noticeReason: checkLine(errors, "noticeReason", form.noticeReason, noteMax)
  };
}

export interface ProvisionFormState {
  ground: ProvisionGround;
  agency: string;
  documentNumber: string;
  requestSha256: string;
  periodFrom: string;
  periodTo: string;
  note: string;
  /** `<input type="datetime-local">` value; empty: hidden until a date is set. Of an emergency only while `putOff`. */
  noticeFrom: string;
  /** Not for an emergency, which is put off instead. */
  secrecy: boolean;
  /** An emergency provision is not shown to the person at once, for the reason written in `noticeReason`. */
  putOff: boolean;
  noticeReason: string;
  targets: TargetRow[];
}

/**
 * `POST /admin/requests/provisions` from the form, or the field errors the server would answer with. Every ground
 * may carry the text, an emergency too (a rescue may need what the letter says).
 */
export function buildProvisionRequest(form: ProvisionFormState, limits: RequestsLimits): Built<CreateProvisionRequest> {
  const errors: RequestFieldError[] = [];
  const emergency = form.ground === "EMERGENCY";
  const agency = checkLine(errors, "agency", form.agency, limits.textMax);
  const documentNumber = checkLine(errors, "documentNumber", form.documentNumber, limits.textMax);
  let requestSha256: string | null = null;
  if (form.requestSha256.trim()) {
    requestSha256 = normalizeSha256(form.requestSha256);
    if (!requestSha256) errors.push({ field: "requestSha256", code: "sha256" });
  } else if (!emergency) {
    // Every ground but an emergency is a paper, whose scan the representative files.
    errors.push({ field: "requestSha256", code: "required" });
  }
  const periodFrom = checkTime(errors, "periodFrom", form.periodFrom);
  const periodTo = checkTime(errors, "periodTo", form.periodTo);
  if (periodFrom && periodTo && new Date(periodTo).getTime() < new Date(periodFrom).getTime()) {
    errors.push({ field: "period", code: "inverted" });
  }
  const note = checkNote(errors, form.note, limits.noteMax);
  const notice = buildNotice(errors, form.ground, form, limits.noteMax);
  errors.push(...checkTargets(form.targets, limits, true));
  if (errors.length > 0) return { ok: false, errors };
  return {
    ok: true,
    body: {
      ground: form.ground,
      agency,
      documentNumber,
      requestSha256,
      periodFrom,
      periodTo,
      note,
      ...notice,
      targets: form.targets.map((row) => ({
        targetType: row.targetType as OriginTargetType,
        targetId: row.targetId.trim(),
        origin: row.origin,
        text: row.text
      }))
    }
  };
}

// ───────────────────────────── a person's own records ─────────────────────────────

export interface OwnRecordsFormState {
  /** The record numbers, one per line (commas and spaces separate them too). */
  records: string;
  includeText: boolean;
  documentNumber: string;
  requestSha256: string;
  note: string;
}

/** The record numbers in the text, in their order, each once. */
export function recordNumbers(text: string): string[] {
  return Array.from(new Set(text.split(/[\s,;]+/).filter(Boolean)));
}

/** `POST /admin/requests/own-records` from the form, or the field errors the server would answer with. */
export function buildOwnRecordsRequest(form: OwnRecordsFormState, limits: RequestsLimits): Built<ProvideOwnRecordsRequest> {
  const errors: RequestFieldError[] = [];
  const records = recordNumbers(form.records);
  if (records.length === 0) errors.push({ field: "records", code: "required" });
  else if (records.length > limits.maxTargets) errors.push({ field: "records", code: "too_many" });
  records.forEach((record, index) => {
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(record)) errors.push({ field: `records[${index}]`, code: "invalid_id" });
  });
  const documentNumber = checkLine(errors, "documentNumber", form.documentNumber, limits.textMax);
  const requestSha256 = normalizeSha256(form.requestSha256);
  if (!form.requestSha256.trim()) errors.push({ field: "requestSha256", code: "required" });
  else if (!requestSha256) errors.push({ field: "requestSha256", code: "sha256" });
  const note = checkNote(errors, form.note, limits.noteMax);
  if (errors.length > 0 || !requestSha256) return { ok: false, errors };
  return { ok: true, body: { records, includeText: form.includeText, documentNumber, requestSha256, note } };
}

/** The first error of the record numbers, with the number it is about (none for the list as a whole). */
export function recordsError(
  errors: readonly RequestFieldError[],
  text: string
): { number: string | null; error: RequestFieldError } | null {
  const error = errors.find(({ field }) => field === "records" || field.startsWith("records["));
  if (!error) return null;
  const index = /^records\[(\d+)\]/.exec(error.field)?.[1];
  return { number: index === undefined ? null : (recordNumbers(text)[Number(index)] ?? null), error };
}

// ───────────────────────────── the bundle file ─────────────────────────────

/** The bytes of a standard (padded) base64 text. */
export function decodeBase64(base64: string): Uint8Array<ArrayBuffer> {
  const binary = atob(base64.replace(/\s+/g, ""));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** A safe file name for the bundle (the server sends `46hz-bundle-<id>.json`): no folder, no odd characters. */
export function bundleDownloadName(name: string | null | undefined): string {
  const base = (name ?? "").split(/[\\/]/).pop() ?? "";
  const clean = base.replace(/[^A-Za-z0-9._-]/g, "");
  return clean && !clean.startsWith(".") ? clean : "46hz-bundle.json";
}

/**
 * Hands the bundle to the browser as a file download and returns the object URL behind it. The bytes stay in memory
 * only (no storage, nothing in the page's address). The caller revokes the URL on the next save or when the bundle
 * panel closes, not on a timer: a slow Save As dialog must still find the file.
 */
export function saveBundleFile(base64: string, name: string | null | undefined): string {
  const bytes = decodeBase64(base64);
  const blob = new Blob([bytes], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  try {
    link.href = url;
    link.download = bundleDownloadName(name);
    link.rel = "noopener";
    link.style.display = "none";
    document.body.appendChild(link);
    link.click();
  } catch (error) {
    URL.revokeObjectURL(url);
    throw error;
  } finally {
    link.remove();
  }
  return url;
}

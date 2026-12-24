"use client";

// The disclosure register and the half-yearly counts on the requests screen. The register is append-only and
// hash-chained, and only the server writes it (every entry comes from a request, a provision or a receipt): the page
// lists its entries (oldest first, a page at a time) and says whether the chain holds.
import { useEffect, useRef, useState } from "react";
import { BarChart3, BookLock, ShieldAlert, ShieldCheck } from "lucide-react";
import {
  Digest,
  RequestsField,
  RequestsFormAlert,
  Slotted,
  focusFirstInvalid,
  requestErrorText
} from "@/components/admin-requests-fields";
import { buttonVariants } from "@/components/ui/button";
import { StatusBadge } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { errorKey } from "@/lib/api/client";
import { getRequestsReport, listRegisterEntries } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import {
  DisclosureGroundValues,
  DisclosureItemKindValues,
  RegisterEntryKindValues,
  type RegisterEntryDto,
  type RegisterVerificationDto,
  type RequestsLimits,
  type RequestsReportResponse
} from "@/lib/api/types.gen";
import { useAuthErrorHandler } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import {
  currentHalfYear,
  errorFor,
  formLevelErrors,
  groundKey,
  itemKindKey,
  localInputToRfc3339,
  receiverName,
  registerKindKey,
  requestFieldErrors,
  type RequestFieldError
} from "@/lib/requests";
import { formatDateWithYear } from "@/lib/utils";

/** Register entries per page of the list. */
const REGISTER_PAGE = 50;

/** Whether the chain holds: the entry count and the last entry's hash, or where it breaks. */
export function RegisterStatus({ verification }: { verification: RegisterVerificationDto }) {
  const { t } = useI18n();
  if (!verification.ok) {
    return (
      <div role="alert" className="flex items-start gap-2.5 rounded-xl border border-danger/40 bg-danger/10 px-4 py-3 text-xs font-semibold text-danger">
        <ShieldAlert className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
        <p>{t("admin.requestsRegisterBroken", { seq: String(verification.faultSeq ?? verification.headSeq + 1) })}</p>
      </div>
    );
  }
  return (
    <div className="flex items-start gap-2.5 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-4 py-3 text-xs text-foreground">
      <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-600 dark:text-emerald-400" aria-hidden="true" />
      <div className="min-w-0 space-y-1">
        <p className="font-semibold">{t("admin.requestsRegisterOk", { count: String(verification.verified) })}</p>
        <p className="text-muted-foreground">
          <Slotted text={t("admin.requestsRegisterHead")} slot="{hash}">
            <Digest>{verification.headHash}</Digest>
          </Slotted>
        </p>
      </div>
    </div>
  );
}

/** One register entry: position and time, kind, who acted, what it records (no letter text, no address), its hash. */
function RegisterEntryItem({ entry }: { entry: RegisterEntryDto }) {
  const { t, locale } = useI18n();
  const payload = entry.payload;
  const items = payload.items ?? [];
  return (
    <li className="rounded-xl border border-border/70 bg-background/60 p-3.5 text-xs">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold text-foreground">
          <time dateTime={entry.createdAt}>
            {t("admin.requestsRegisterEntry", { seq: String(entry.seq), date: formatDateWithYear(entry.createdAt, locale) })}
          </time>
        </span>
        <StatusBadge>{t(registerKindKey(entry.kind))}</StatusBadge>
        <span className="text-muted-foreground">
          {entry.staffLogin ? t("admin.requestsRecordedBy", { login: entry.staffLogin }) : t("admin.requestsRegisterBySystem")}
        </span>
      </div>
      <div className="mt-1.5 space-y-1 text-muted-foreground">
        {payload.agency && payload.documentNumber ? (
          <p className="break-words">{t("admin.requestsDocumentLine", { agency: receiverName(t, { ground: payload.ground, agency: payload.agency }), documentNumber: payload.documentNumber })}</p>
        ) : null}
        {payload.ground ? <p>{t(groundKey(payload.ground))}</p> : null}
        {payload.noticeReason ? (
          <p className="whitespace-pre-wrap break-words">{t("admin.requestsNoticeReasonLine", { reason: payload.noticeReason })}</p>
        ) : null}
        {items.length > 0 ? <p>{t("admin.requestsProvisionItemCount", { count: String(items.length) })}</p> : null}
        {payload.bundleSha256 ? (
          <p>
            <Slotted text={t("admin.requestsBundleSha256")} slot="{sha256}">
              <Digest>{payload.bundleSha256}</Digest>
            </Slotted>
          </p>
        ) : null}
        <p>
          <Slotted text={t("admin.requestsRegisterEntryHash")} slot="{hash}">
            <Digest>{entry.entryHash}</Digest>
          </Slotted>
        </p>
      </div>
    </li>
  );
}

/**
 * The register section. `version` changes after every write on the page, which reloads the list from its first entry;
 * further pages are read with `afterSeq`.
 */
export function RegisterSection({ version }: { version: number }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const key = `admin-requests-register:${version}`;
  const first = useApiQuery(key, (signal) => listRegisterEntries({ limit: REGISTER_PAGE }, { signal }), { auth: "staff" });
  const [more, setMore] = useState<{ items: RegisterEntryDto[]; next: number | null } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreError, setMoreError] = useState<string | null>(null);

  useEffect(() => {
    setMore(null);
    setMoreError(null);
  }, [key]);

  const entries = [...(first.data?.items ?? []), ...(more?.items ?? [])];
  const next = more ? more.next : (first.data?.nextAfterSeq ?? null);

  async function loadMore() {
    if (loadingMore || next === null) return;
    setLoadingMore(true);
    setMoreError(null);
    try {
      const page = await listRegisterEntries({ afterSeq: next, limit: REGISTER_PAGE });
      setMore((previous) => ({ items: [...(previous?.items ?? []), ...page.items], next: page.nextAfterSeq }));
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      setMoreError(t(errorKey(error)));
    } finally {
      setLoadingMore(false);
    }
  }

  return (
    <section aria-labelledby="requests-register-title" className="stationery-card p-6">
      <div className="flex items-start gap-3 border-b border-border/60 pb-4">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
          <BookLock className="h-4.5 w-4.5" aria-hidden="true" />
        </span>
        <div>
          <h2 id="requests-register-title" className="text-base font-bold text-foreground">
            {t("admin.requestsRegisterTitle")}
          </h2>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.requestsRegisterDesc")}</p>
        </div>
      </div>
      <div className="mt-5 space-y-4">
        {first.error && !first.data ? (
          <div role="alert" className="space-y-3 rounded-xl border border-danger/40 bg-danger/10 px-4 py-3 text-xs font-semibold text-danger">
            <p>{t("admin.requestsLoadError")}</p>
            <button type="button" className={buttonVariants("secondary")} onClick={() => void first.refetch()}>
              {t("admin.requestsRetry")}
            </button>
          </div>
        ) : !first.data ? (
          <p role="status" className="text-xs text-muted-foreground">
            {t("admin.requestsLoading")}
          </p>
        ) : (
          <>
            <RegisterStatus verification={first.data.verification} />
            {entries.length === 0 ? (
              <p className="rounded-xl border border-dashed border-border/70 bg-muted/20 p-4 text-center text-xs text-muted-foreground">
                {t("admin.requestsRegisterEmpty")}
              </p>
            ) : (
              <ol className="space-y-2" aria-labelledby="requests-register-title">
                {entries.map((entry) => (
                  <RegisterEntryItem key={entry.id} entry={entry} />
                ))}
              </ol>
            )}
            {next !== null ? (
              <button type="button" className={buttonVariants("secondary")} disabled={loadingMore} aria-busy={loadingMore} onClick={() => void loadMore()}>
                {t("admin.requestsRegisterMore")}
              </button>
            ) : null}
            {moreError ? (
              <p role="alert" className="text-xs font-semibold text-danger">
                {moreError}
              </p>
            ) : null}
          </>
        )}
      </div>
    </section>
  );
}

/** One "label: count" line per code of a report table, in the order the contract lists the codes. */
function CountList({
  title,
  counts,
  codes,
  label
}: {
  title: string;
  counts: Record<string, number>;
  codes: readonly string[];
  label: (code: string) => string;
}) {
  const { t } = useI18n();
  // Codes a newer server adds are listed after the known ones, with the neutral label.
  const ordered = [...codes.filter((code) => code in counts), ...Object.keys(counts).filter((code) => !codes.includes(code))];
  return (
    <div>
      <h3 className="text-xs font-bold text-foreground">{title}</h3>
      <ul className="mt-1.5 space-y-1 text-xs text-muted-foreground">
        {ordered.map((code) => (
          <li key={code}>{t("admin.requestsReportCount", { label: label(code), count: String(counts[code] ?? 0) })}</li>
        ))}
      </ul>
    </div>
  );
}

/** Counts for the half-yearly report (`GET /admin/requests/report`): numbers over a period, no id, no content. */
export function ReportSection({ limits }: { limits: RequestsLimits }) {
  const { t } = useI18n();
  const handleAuthError = useAuthErrorHandler();
  const [period, setPeriod] = useState(() => currentHalfYear());
  const [errors, setErrors] = useState<RequestFieldError[]>([]);
  const [failure, setFailure] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [report, setReport] = useState<RequestsReportResponse | null>(null);
  const formRef = useRef<HTMLFormElement>(null);

  async function count(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
    setFailure(null);
    const local: RequestFieldError[] = [];
    const from = localInputToRfc3339(period.from);
    const to = localInputToRfc3339(period.to);
    if (!from) local.push({ field: "from", code: from === null ? "datetime" : "required" });
    if (!to) local.push({ field: "to", code: to === null ? "datetime" : "required" });
    if (from && to && new Date(to).getTime() <= new Date(from).getTime()) local.push({ field: "period", code: "inverted" });
    if (local.length > 0 || !from || !to) {
      setErrors(local);
      focusFirstInvalid(formRef.current);
      return;
    }
    setErrors([]);
    setPending(true);
    try {
      setReport(await getRequestsReport({ from, to }));
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      const fields = requestFieldErrors(error);
      if (fields.length > 0) setErrors(fields);
      else setFailure(t(errorKey(error)));
    } finally {
      setPending(false);
    }
  }

  const fieldError = (field: string) => {
    const error = errorFor(errors, field);
    return error ? requestErrorText(t, error, limits) : null;
  };
  const alerts = [
    ...formLevelErrors(errors, ["from", "to"]).map((error) => requestErrorText(t, error, limits)),
    ...(failure ? [failure] : [])
  ];
  const provisions = report ? Object.values(report.provisionsByGround).reduce((sum, value) => sum + value, 0) : 0;

  return (
    <section aria-labelledby="requests-report-title" className="stationery-card p-6">
      <div className="flex items-start gap-3 border-b border-border/60 pb-4">
        <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
          <BarChart3 className="h-4.5 w-4.5" aria-hidden="true" />
        </span>
        <div>
          <h2 id="requests-report-title" className="text-base font-bold text-foreground">
            {t("admin.requestsReportTitle")}
          </h2>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.requestsReportDesc")}</p>
        </div>
      </div>
      <form ref={formRef} onSubmit={count} noValidate className="mt-5 grid items-end gap-4 sm:grid-cols-[1fr_1fr_auto]">
        <RequestsField
          id="requests-report-from"
          name="from"
          type="datetime-local"
          label={t("admin.requestsReportFromLabel")}
          value={period.from}
          onChange={(value) => setPeriod((previous) => ({ ...previous, from: value }))}
          error={fieldError("from")}
          required
        />
        <RequestsField
          id="requests-report-to"
          name="to"
          type="datetime-local"
          label={t("admin.requestsReportToLabel")}
          value={period.to}
          onChange={(value) => setPeriod((previous) => ({ ...previous, to: value }))}
          error={fieldError("to")}
          required
        />
        <SubmitButton pending={pending}>{t("admin.requestsReportSubmit")}</SubmitButton>
        <div className="sm:col-span-3">
          <RequestsFormAlert id="requests-report-alert" messages={alerts} />
        </div>
      </form>
      {report ? (
        <div role="status" aria-live="polite" className="mt-5 space-y-4 rounded-xl border border-border/70 bg-background/50 p-4">
          <div className="space-y-1 text-sm font-semibold text-foreground">
            <p>{t("admin.requestsReportProvisions", { count: String(provisions) })}</p>
            <p>{t("admin.requestsReportHolds", { count: String(report.preservationRequests) })}</p>
            <p>{t("admin.requestsReportPeople", { count: String(report.people) })}</p>
          </div>
          <div className="grid gap-4 sm:grid-cols-3">
            <CountList
              title={t("admin.requestsReportByGround")}
              counts={report.provisionsByGround}
              codes={DisclosureGroundValues}
              label={(code) => t(groundKey(code))}
            />
            <CountList
              title={t("admin.requestsReportByItemKind")}
              counts={report.itemsByKind}
              codes={DisclosureItemKindValues}
              label={(code) => t(itemKindKey(code))}
            />
            <CountList
              title={t("admin.requestsReportByEntryKind")}
              counts={report.entriesByKind}
              codes={RegisterEntryKindValues}
              label={(code) => t(registerKindKey(code))}
            />
          </div>
        </div>
      ) : null}
    </section>
  );
}

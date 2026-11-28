"use client";

import { useEffect, useRef, useState } from "react";
import { useRouter, useSearchParams } from "next/navigation";
import { CheckCircle2, Clipboard, Eye, ShieldCheck } from "lucide-react";
import { AdminRequiredPanel } from "@/components/admin-list";
import { AdminNav } from "@/components/admin-nav";
import { fieldErrorCode } from "@/components/staff-form-fields";
import { buttonVariants } from "@/components/ui/button";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge, type StatusBadgeTone } from "@/components/ui/status-badge";
import { SubmitButton } from "@/components/ui/submit-button";
import { ApiError, errorKey } from "@/lib/api/client";
import { createAccessLogReview, listAccessLogs, type AccessLogQuery } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import type { AccessLogItem } from "@/lib/api/types.gen";
import { useConfig } from "@/lib/config/provider";
import { useAuthErrorHandler, useRequireStaff } from "@/lib/guards";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import type { TranslationKey } from "@/lib/i18n/types";
import { buildUrl } from "@/lib/routing";
import { cn, formatDate } from "@/lib/utils";

const BASE = "/admin/access-log";
const DEFAULT_PAGE_SIZE = 50;

const OUTCOME_KEYS = new Map<string, TranslationKey>([
  ["ALLOWED", "admin.accessLogOutcome.ALLOWED"],
  ["DENIED", "admin.accessLogOutcome.DENIED"],
  ["NOT_FOUND", "admin.accessLogOutcome.NOT_FOUND"],
  ["REJECTED", "admin.accessLogOutcome.REJECTED"],
  ["ERROR", "admin.accessLogOutcome.ERROR"]
]);

/** Maps an `AccessLogOutcome` wire string onto a locale key; unknown future values get `"status.unrecognized"`. */
export function accessLogOutcomeKey(outcome: string): TranslationKey {
  return OUTCOME_KEYS.get(outcome) ?? "status.unrecognized";
}

export function accessLogOutcomeTone(outcome: string): StatusBadgeTone {
  switch (outcome) {
    case "ALLOWED":
      return "good";
    case "DENIED":
    case "ERROR":
      return "danger";
    case "NOT_FOUND":
    case "REJECTED":
      return "warning";
    default:
      return "neutral";
  }
}

export interface AccessLogFilterState {
  loginId: string;
  staffId: string;
  from: string;
  to: string;
  page: number;
}

function parsePositivePage(raw: string | null): number {
  if (!raw) return 1;
  const parsed = Number.parseInt(raw, 10);
  return Number.isFinite(parsed) && parsed >= 1 ? parsed : 1;
}

export function parseAccessLogSearchParams(params: Pick<URLSearchParams, "get">): AccessLogFilterState {
  return {
    loginId: params.get("loginId")?.trim() ?? "",
    staffId: params.get("staffId")?.trim() ?? "",
    from: params.get("from")?.trim() ?? "",
    to: params.get("to")?.trim() ?? "",
    page: parsePositivePage(params.get("page"))
  };
}

/** Formats an RFC 3339 timestamp for `<input type="datetime-local">` in browser local time. */
export function rfc3339ToLocalInput(rfc3339: string): string {
  if (!rfc3339) return "";
  const date = new Date(rfc3339);
  if (Number.isNaN(date.getTime())) return "";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** Converts a `<input type="datetime-local">` or ISO timestamp string to RFC 3339, or returns `null` when malformed. */
export function toRfc3339Param(input: string): string | null {
  const trimmed = input.trim();
  if (!trimmed) return "";
  const date = new Date(trimmed);
  if (Number.isNaN(date.getTime())) return null;
  return date.toISOString();
}

export function buildAccessLogUrl(state: AccessLogFilterState): string {
  return buildUrl(BASE, {
    loginId: state.loginId || undefined,
    staffId: state.staffId || undefined,
    from: state.from || undefined,
    to: state.to || undefined,
    page: state.page > 1 ? state.page : undefined
  });
}

function formatTarget(item: AccessLogItem, fallback: string): string {
  if (!item.targetKind && !item.targetId) return fallback;
  if (item.targetKind && item.targetId) return `${item.targetKind} · ${item.targetId}`;
  return item.targetKind ?? item.targetId ?? fallback;
}

/** `/admin/access-log` (ADMIN): paged staff access log, filters, retention charter and append-only review marks. */
export function AdminAccessLogView() {
  const guard = useRequireStaff({ adminOnly: true });
  const handleAuthError = useAuthErrorHandler();
  const { t, locale } = useI18n();
  const headingRef = usePageTitle(t("admin.accessLogTitle"));
  const { config } = useConfig();
  const router = useRouter();
  const searchParams = useSearchParams();
  const searchSignature = searchParams.toString();

  const [committed, setCommitted] = useState<AccessLogFilterState>(() => parseAccessLogSearchParams(searchParams));
  const [loginIdInput, setLoginIdInput] = useState(() => parseAccessLogSearchParams(searchParams).loginId);
  const [fromInput, setFromInput] = useState(() => rfc3339ToLocalInput(parseAccessLogSearchParams(searchParams).from));
  const [toInput, setToInput] = useState(() => rfc3339ToLocalInput(parseAccessLogSearchParams(searchParams).to));
  const [filterErrorKey, setFilterErrorKey] = useState<TranslationKey | null>(null);

  const [noteInput, setNoteInput] = useState("");
  const [reviewPending, setReviewPending] = useState(false);
  const [reviewSaved, setReviewSaved] = useState(false);
  const [reviewErrorKey, setReviewErrorKey] = useState<TranslationKey | null>(null);
  const [reviewNoteInvalid, setReviewNoteInvalid] = useState(false);
  const fromRef = useRef<HTMLInputElement>(null);
  const noteRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const parsed = parseAccessLogSearchParams(searchParams);
    setCommitted(parsed);
    setLoginIdInput(parsed.loginId);
    setFromInput(rfc3339ToLocalInput(parsed.from));
    setToInput(rfc3339ToLocalInput(parsed.to));
    setFilterErrorKey(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- sync only when query string itself changes
  }, [searchSignature]);

  const ready = guard.status === "ready";
  const canLoad = ready && !guard.adminRequired;

  const queryParams: AccessLogQuery = {
    ...(committed.staffId ? { staffId: committed.staffId } : {}),
    ...(committed.loginId ? { loginId: committed.loginId } : {}),
    ...(committed.from ? { from: committed.from } : {}),
    ...(committed.to ? { to: committed.to } : {}),
    page: committed.page,
    pageSize: DEFAULT_PAGE_SIZE
  };

  const queryKey = canLoad ? `admin-access-log:${JSON.stringify(queryParams)}` : null;
  const log = useApiQuery(queryKey, (signal) => listAccessLogs(queryParams, { signal }), { auth: "staff" });

  if (!ready) return <GuardFallback guard={guard} />;

  const header = (
    <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
      <div className="flex items-center gap-3">
        <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
          <Eye className="h-5 w-5" aria-hidden="true" />
        </span>
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h1 ref={headingRef} tabIndex={-1} id="access-log-heading" className="text-3xl font-bold tracking-tight text-foreground">
              {t("admin.accessLogTitle")}
            </h1>
            {log.data ? (
              <StatusBadge tone="neutral">{t("admin.countUnit", { count: String(log.data.totalCount) })}</StatusBadge>
            ) : null}
          </div>
          <p className="mt-1 text-xs text-muted-foreground">{t("admin.accessLogSubtitle")}</p>
        </div>
      </div>
    </div>
  );

  if (guard.adminRequired) {
    return (
      <section className="mx-auto max-w-5xl py-2 sm:py-4">
        {header}
        <AdminNav role={guard.role} />
        <AdminRequiredPanel />
      </section>
    );
  }

  function applyFilters(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setFilterErrorKey(null);
    const parsedFrom = toRfc3339Param(fromInput);
    const parsedTo = toRfc3339Param(toInput);
    if (parsedFrom === null || parsedTo === null) {
      setFilterErrorKey("admin.accessLogFilterInvalidDate");
      requestAnimationFrame(() => fromRef.current?.focus());
      return;
    }
    if (parsedFrom && parsedTo && parsedFrom > parsedTo) {
      setFilterErrorKey("admin.accessLogFilterInvalidDate");
      requestAnimationFrame(() => fromRef.current?.focus());
      return;
    }
    const next: AccessLogFilterState = {
      loginId: loginIdInput.trim(),
      staffId: committed.staffId,
      from: parsedFrom,
      to: parsedTo,
      page: 1
    };
    setCommitted(next);
    router.replace(buildAccessLogUrl(next));
  }

  function resetFilters() {
    const empty: AccessLogFilterState = { loginId: "", staffId: "", from: "", to: "", page: 1 };
    setLoginIdInput("");
    setFromInput("");
    setToInput("");
    setFilterErrorKey(null);
    setCommitted(empty);
    router.replace(BASE);
  }

  function goToPage(nextPage: number) {
    const next: AccessLogFilterState = { ...committed, page: Math.max(1, nextPage) };
    setCommitted(next);
    router.replace(buildAccessLogUrl(next));
  }

  async function submitReview(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (reviewPending) return;
    setReviewPending(true);
    setReviewSaved(false);
    setReviewErrorKey(null);
    setReviewNoteInvalid(false);
    const trimmed = noteInput.trim();
    try {
      const created = await createAccessLogReview(trimmed ? { note: trimmed } : {});
      setNoteInput("");
      setReviewSaved(true);
      log.setData((prev) =>
        prev ? { ...prev, reviews: [created, ...prev.reviews.filter((r) => r.id !== created.id)] } : prev
      );
      void log.refetch();
    } catch (error) {
      if (handleAuthError(error, "staff")) return;
      if (error instanceof ApiError && fieldErrorCode(error, "note")) {
        setReviewNoteInvalid(true);
        setReviewErrorKey("error.VALIDATION_FAILED");
        requestAnimationFrame(() => noteRef.current?.focus());
      } else {
        setReviewErrorKey(errorKey(error) as TranslationKey);
      }
    } finally {
      setReviewPending(false);
    }
  }

  const data = log.data;
  const noteMax = config.validation.staffReasonMax;
  const hasFilters = Boolean(committed.loginId || committed.staffId || committed.from || committed.to);
  const start = data ? (data.page - 1) * data.pageSize + 1 : 0;
  const end = data ? Math.min(data.totalCount, data.page * data.pageSize) : 0;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      {header}

      <AdminNav role={guard.role} retentionMonths={data?.retentionMonths} />

      {data ? (
        <section
          aria-label={t("admin.accessLogRetentionTitle", { retentionMonths: String(data.retentionMonths) })}
          className="stationery-card mb-6 p-5 border-accent/25 bg-accent/5"
        >
          <div className="flex items-start gap-3">
            <span className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
              <ShieldCheck className="h-5 w-5" aria-hidden="true" />
            </span>
            <div>
              <h2 className="text-sm font-bold text-foreground">
                {t("admin.accessLogRetentionTitle", { retentionMonths: String(data.retentionMonths) })}
              </h2>
              <p className="mt-1 text-xs leading-relaxed text-muted-foreground">
                {t("admin.accessLogRetentionDesc", { retentionMonths: String(data.retentionMonths) })}
              </p>
            </div>
          </div>
        </section>
      ) : null}

      <search className="stationery-card mb-6 block p-5">
        <h2 className="text-sm font-bold text-foreground mb-4">{t("admin.accessLogFilterTitle")}</h2>
        <form onSubmit={applyFilters} className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4 items-end">
          <div>
            <label htmlFor="access-log-filter-account" className="block text-xs font-semibold text-foreground mb-1.5">
              {t("admin.accessLogFilterAccountLabel")}
            </label>
            <input
              id="access-log-filter-account"
              name="loginId"
              type="text"
              value={loginIdInput}
              onChange={(event) => setLoginIdInput(event.target.value)}
              placeholder={t("admin.accessLogFilterAccountPlaceholder")}
              className="w-full min-h-[44px] rounded-xl border border-input bg-background/80 px-3.5 py-2 text-sm text-foreground focus:border-accent focus:bg-surface"
            />
          </div>
          <div>
            <label htmlFor="access-log-filter-from" className="block text-xs font-semibold text-foreground mb-1.5">
              {t("admin.accessLogFilterFromLabel")}
            </label>
            <input
              ref={fromRef}
              id="access-log-filter-from"
              name="from"
              type="datetime-local"
              value={fromInput}
              onChange={(event) => {
                setFromInput(event.target.value);
                setFilterErrorKey(null);
              }}
              aria-invalid={filterErrorKey ? "true" : undefined}
              aria-describedby={filterErrorKey ? "access-log-filter-error" : undefined}
              className="w-full min-h-[44px] rounded-xl border border-input bg-background/80 px-3.5 py-2 text-sm text-foreground focus:border-accent focus:bg-surface"
            />
          </div>
          <div>
            <label htmlFor="access-log-filter-to" className="block text-xs font-semibold text-foreground mb-1.5">
              {t("admin.accessLogFilterToLabel")}
            </label>
            <input
              id="access-log-filter-to"
              name="to"
              type="datetime-local"
              value={toInput}
              onChange={(event) => {
                setToInput(event.target.value);
                setFilterErrorKey(null);
              }}
              aria-invalid={filterErrorKey ? "true" : undefined}
              aria-describedby={filterErrorKey ? "access-log-filter-error" : undefined}
              className="w-full min-h-[44px] rounded-xl border border-input bg-background/80 px-3.5 py-2 text-sm text-foreground focus:border-accent focus:bg-surface"
            />
          </div>
          <div className="flex flex-wrap gap-2">
            <SubmitButton pending={false}>{t("admin.accessLogFilterApply")}</SubmitButton>
            {hasFilters || fromInput || toInput || loginIdInput ? (
              <button type="button" onClick={resetFilters} className={buttonVariants("secondary")}>
                {t("admin.accessLogFilterReset")}
              </button>
            ) : null}
          </div>
          {filterErrorKey ? (
            <p id="access-log-filter-error" role="alert" className="sm:col-span-2 lg:col-span-4 text-xs font-semibold text-danger">
              {t(filterErrorKey)}
            </p>
          ) : null}
        </form>
      </search>

      {log.error && !data ? (
        <ErrorPanel error={log.error} onRetry={() => void log.refetch()} headingLevel={2} />
      ) : !data ? (
        <PageSkeleton />
      ) : (
        <div className="space-y-6">
          {data.items.length === 0 ? (
            <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm text-muted-foreground shadow-soft">
              {t("admin.accessLogEmpty")}
            </div>
          ) : (
            <div className="space-y-4">
              <div
                role="region"
                aria-labelledby="access-log-heading"
                tabIndex={0}
                className="overflow-x-auto rounded-2xl border border-border/80 bg-surface shadow-soft"
              >
                <table className="w-full border-collapse text-left text-xs">
                  <caption className="sr-only">{t("admin.accessLogTableCaption")}</caption>
                  <thead className="sticky top-0 bg-muted/60 text-muted-foreground border-b border-border/70">
                    <tr>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColTime")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColAccount")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColIp")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColTask")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColTarget")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColTargetUser")}
                      </th>
                      <th scope="col" className="px-4 py-3 font-semibold whitespace-nowrap">
                        {t("admin.accessLogColOutcome")}
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-border/50">
                    {data.items.map((item) => (
                      <tr key={item.id} className="hover:bg-muted/25 transition-colors align-top">
                        <th scope="row" className="px-4 py-3 font-normal whitespace-nowrap text-muted-foreground">
                          <time dateTime={item.accessedAt}>{formatDate(item.accessedAt, locale)}</time>
                        </th>
                        <td className="px-4 py-3 whitespace-nowrap">
                          <div className="font-semibold text-foreground">{item.loginId}</div>
                          {item.staffId !== item.loginId ? (
                            <div className="font-mono text-2xs text-muted-foreground">{item.staffId}</div>
                          ) : null}
                        </td>
                        <td className="px-4 py-3 whitespace-nowrap">
                          <code className="rounded bg-muted/60 px-1.5 py-0.5 font-mono text-2xs text-foreground">
                            {item.clientIp}
                          </code>
                        </td>
                        <td className="px-4 py-3 font-mono text-2xs text-foreground break-all min-w-[12rem]">
                          {item.task}
                        </td>
                        <td className="px-4 py-3 text-muted-foreground whitespace-nowrap">
                          {formatTarget(item, t("admin.accessLogTargetNone"))}
                        </td>
                        <td className="px-4 py-3 font-mono text-2xs text-muted-foreground whitespace-nowrap">
                          {item.targetUserId ?? t("admin.accessLogTargetNone")}
                        </td>
                        <td className="px-4 py-3 whitespace-nowrap">
                          <StatusBadge tone={accessLogOutcomeTone(item.outcome)}>
                            {t(accessLogOutcomeKey(item.outcome))}
                          </StatusBadge>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              {data.totalPages > 1 ? (
                <nav
                  aria-label={t("admin.paginationSummary", {
                    total: String(data.totalCount),
                    start: String(start),
                    end: String(end),
                    page: String(data.page),
                    totalPages: String(data.totalPages)
                  })}
                  className="flex flex-wrap items-center justify-between gap-3 border-t border-border/60 pt-4 text-xs"
                >
                  <span className="text-muted-foreground">
                    {t("admin.paginationSummary", {
                      total: String(data.totalCount),
                      start: String(start),
                      end: String(end),
                      page: String(data.page),
                      totalPages: String(data.totalPages)
                    })}
                  </span>
                  <div className="flex items-center gap-2">
                    {data.page > 1 ? (
                      <button type="button" onClick={() => goToPage(data.page - 1)} className={buttonVariants("secondary")}>
                        {t("admin.paginationPrev")}
                      </button>
                    ) : null}
                    {data.page < data.totalPages ? (
                      <button type="button" onClick={() => goToPage(data.page + 1)} className={buttonVariants("secondary")}>
                        {t("admin.paginationNext")}
                      </button>
                    ) : null}
                  </div>
                </nav>
              ) : null}
            </div>
          )}

          <section className="stationery-card p-6">
            <div className="flex items-start gap-3 mb-4">
              <span className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-accent/15 text-accent">
                <Clipboard className="h-4.5 w-4.5" aria-hidden="true" />
              </span>
              <div>
                <h2 className="text-base font-bold text-foreground">{t("admin.accessLogReviewsTitle")}</h2>
                <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.accessLogReviewsDesc")}</p>
              </div>
            </div>

            {reviewSaved ? (
              <div
                role="status"
                className="mb-4 flex items-center gap-2 rounded-xl border border-accent/35 bg-accent/10 px-4 py-3 text-xs font-semibold text-accent"
              >
                <CheckCircle2 className="h-4 w-4 shrink-0" aria-hidden="true" />
                <span>{t("admin.accessLogReviewSaved")}</span>
              </div>
            ) : null}

            <form onSubmit={submitReview} className="space-y-3 mb-6">
              <div>
                <label htmlFor="access-log-review-note" className="block text-xs font-semibold text-foreground mb-1.5">
                  {t("admin.accessLogReviewNoteLabel")}
                </label>
                <textarea
                  ref={noteRef}
                  id="access-log-review-note"
                  name="note"
                  rows={2}
                  maxLength={noteMax}
                  value={noteInput}
                  onChange={(event) => {
                    setNoteInput(event.target.value);
                    if (reviewNoteInvalid) {
                      setReviewNoteInvalid(false);
                      setReviewErrorKey(null);
                    }
                  }}
                  placeholder={t("admin.accessLogReviewNotePlaceholder")}
                  aria-invalid={reviewNoteInvalid ? "true" : undefined}
                  aria-describedby={cn(
                    "access-log-review-note-hint",
                    reviewErrorKey ? "access-log-review-error" : undefined
                  )}
                  className={cn(
                    "w-full rounded-xl border border-input bg-background/80 px-3.5 py-2.5 text-sm text-foreground focus:border-accent focus:bg-surface validated-field",
                    reviewNoteInvalid && "user-invalid-fallback"
                  )}
                />
                <p id="access-log-review-note-hint" className="mt-1 text-2xs text-muted-foreground">
                  {t("admin.accessLogReviewNoteHint", { max: String(noteMax) })}
                </p>
              </div>
              {reviewErrorKey ? (
                <p id="access-log-review-error" role="alert" className="text-xs font-semibold text-danger">
                  {t(reviewErrorKey)}
                </p>
              ) : null}
              <div>
                <SubmitButton pending={reviewPending}>{t("admin.accessLogReviewSubmit")}</SubmitButton>
              </div>
            </form>

            {data.reviews.length === 0 ? (
              <p className="rounded-xl border border-dashed border-border/70 bg-muted/20 p-4 text-center text-xs text-muted-foreground">
                {t("admin.accessLogReviewsEmpty")}
              </p>
            ) : (
              <ul className="space-y-2.5">
                {data.reviews.map((review) => (
                  <li
                    key={review.id}
                    className="rounded-xl border border-border/70 bg-surface/80 px-4 py-3 text-xs"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="font-semibold text-foreground">{review.loginId}</span>
                      <time dateTime={review.reviewedAt} className="font-mono text-muted-foreground">
                        {formatDate(review.reviewedAt, locale)}
                      </time>
                    </div>
                    {review.note ? <p className="mt-1.5 text-muted-foreground leading-relaxed">{review.note}</p> : null}
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
      )}
    </section>
  );
}

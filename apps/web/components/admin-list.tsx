"use client";

// Shared pieces of the staff list pages (`/admin/letters`, `/admin/replies`): URL state, header toggles, status chips,
// active-filter bar and pagination. The URL is the state (v0.2.2 parity); links are plain `next/link`s.
import Link from "next/link";
import { useId } from "react";
import { AlertTriangle, ArrowUpDown, Calendar as CalendarIcon, Filter, List, Shield, Sparkles, X } from "lucide-react";
import { StatusBadge } from "@/components/ui/status-badge";
import { useI18n } from "@/lib/i18n/context";
import { useHeadingFocus } from "@/lib/use-page-title";

export const ADMIN_PAGE_SIZE = 50;

export interface AdminListParams {
  status?: string;
  risk?: string;
  /** `today`, and for letters `unreviewed` (crisis letters nobody has decided on) or `withheld` (approved, unseen). */
  filter?: string;
  tag?: string;
  /** `attention` (the default): undecided crisis items, then the other waiting ones, the longest wait on top. */
  sort: "attention" | "asc" | "desc";
  view: "list" | "calendar";
  date?: string;
  month?: string;
  page: number;
  /** Letters only: `COUNSELOR` lists the letters of people aged 14 to 17 (the server's default is `PEER`). */
  pool?: "COUNSELOR";
}

type SearchParamsLike = { get(name: string): string | null };

const nonEmpty = (value: string | null): string | undefined => (value && value.trim() ? value.trim() : undefined);

const SORTS: readonly AdminListParams["sort"][] = ["attention", "desc", "asc"];

/** Reads the v0.2.2 list parameters (`status=ALL` means none, `tag` lower-cased, `page = max(1, Number(page) || 1)`). */
export function readAdminListParams(params: SearchParamsLike): AdminListParams {
  const status = nonEmpty(params.get("status"));
  const tag = nonEmpty(params.get("tag"));
  return {
    status: status && status !== "ALL" ? status : undefined,
    risk: nonEmpty(params.get("risk")),
    filter: nonEmpty(params.get("filter")),
    tag: tag ? tag.toLowerCase() : undefined,
    sort: SORTS.find((sort) => sort === params.get("sort")) ?? "attention",
    view: params.get("view") === "calendar" ? "calendar" : "list",
    date: nonEmpty(params.get("date")),
    month: nonEmpty(params.get("month")),
    page: Math.max(1, Math.floor(Number(params.get("page"))) || 1),
    pool: params.get("pool")?.trim().toUpperCase() === "COUNSELOR" ? "COUNSELOR" : undefined
  };
}

export type AdminUrlChanges = Partial<Record<keyof AdminListParams, string | undefined>>;

/** The current parameters as a record (defaults dropped: `sort=attention`, `view=list`, `page=1`). */
export function adminParamsRecord(current: AdminListParams): Record<string, string | undefined> {
  return {
    status: current.status,
    risk: current.risk,
    filter: current.filter,
    tag: current.tag,
    sort: current.sort !== "attention" ? current.sort : undefined,
    view: current.view !== "list" ? current.view : undefined,
    date: current.date,
    month: current.month,
    page: current.page > 1 ? String(current.page) : undefined,
    pool: current.pool
  };
}

/**
 * v0.2.2 `buildUrl`: merge `changes` into the current parameters in the fixed key order (status, risk, filter, tag,
 * sort, view, date, month, page, then pool), drop `undefined`/`""` and the defaults. Quirk kept: chip changes keep
 * `page`.
 */
export function buildAdminUrl(base: string, current: AdminListParams, changes: AdminUrlChanges = {}): string {
  const merged: Record<string, string | undefined> = { ...adminParamsRecord(current), ...changes };
  if (merged.sort === "attention") merged.sort = undefined;
  if (merged.view === "list") merged.view = undefined;
  if (merged.page === "1") merged.page = undefined;
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(merged)) {
    if (value !== undefined && value !== "") search.set(key, value);
  }
  const query = search.toString();
  return query ? `${base}?${query}` : base;
}

const TOGGLE = "flex min-h-[44px] items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs transition-colors";

export function AdminListHeader({
  icon: Icon,
  title,
  subtitle,
  count,
  current,
  href
}: {
  icon: typeof List;
  title: string;
  subtitle: string;
  count: number;
  current: AdminListParams;
  href: (changes: AdminUrlChanges) => string;
}) {
  const { t } = useI18n();
  // The view sets the page title (usePageTitle) before its guard; the heading only takes the focus after navigation.
  const headingRef = useHeadingFocus();
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
      <div className="flex items-center gap-3">
        <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
          <Icon className="h-5 w-5" aria-hidden="true" />
        </span>
        <div>
          <div className="flex items-center gap-2">
            <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
              {title}
            </h1>
            <StatusBadge tone={count > 0 ? "warning" : "good"}>{t("admin.countUnit", { count: String(count) })}</StatusBadge>
          </div>
          <p className="mt-1 text-xs text-muted-foreground">{subtitle}</p>
        </div>
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <div className="flex items-center rounded-xl border border-border/80 bg-surface p-1 shadow-2xs">
          {(
            [
              ["list", List, "admin.viewList"],
              ["calendar", CalendarIcon, "admin.viewCalendar"]
            ] as const
          ).map(([view, ViewIcon, key]) => (
            <Link
              key={view}
              href={href({ view })}
              aria-current={current.view === view ? "true" : undefined}
              className={`${TOGGLE} font-semibold ${
                current.view === view ? "bg-accent text-accent-foreground shadow-2xs" : "text-muted-foreground hover:text-foreground"
              }`}
            >
              <ViewIcon className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{t(key)}</span>
            </Link>
          ))}
        </div>

        <div className="flex flex-wrap items-center rounded-xl border border-border/80 bg-surface p-1 shadow-2xs">
          {(
            [
              ["attention", "admin.sortAttention"],
              ["desc", "admin.sortNewest"],
              ["asc", "admin.sortOldest"]
            ] as const
          ).map(([sort, key]) => (
            <Link
              key={sort}
              href={href({ sort })}
              aria-current={current.sort === sort ? "true" : undefined}
              className={`${TOGGLE} font-medium ${
                current.sort === sort ? "bg-muted font-bold text-foreground" : "text-muted-foreground hover:text-foreground"
              }`}
            >
              <ArrowUpDown className="h-3 w-3" aria-hidden="true" />
              <span>{t(key)}</span>
            </Link>
          ))}
        </div>
      </div>
    </div>
  );
}

export function StatusChips({
  chips,
  selected,
  href
}: {
  chips: ReadonlyArray<{ key: string; label: string; count: number }>;
  selected: string | undefined;
  href: (changes: AdminUrlChanges) => string;
}) {
  const { t } = useI18n();
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <span className="mr-1 text-xs font-semibold text-muted-foreground flex items-center gap-1">
        <Filter className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{t("admin.filterStatus")}:</span>
      </span>
      {chips.map((chip) => {
        const isSelected = (!selected && chip.key === "ALL") || selected === chip.key;
        return (
          <Link
            key={chip.key}
            href={href({ status: chip.key === "ALL" ? undefined : chip.key })}
            aria-current={isSelected ? "true" : undefined}
            className={`inline-flex min-h-[44px] items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium transition-all ${
              isSelected
                ? "border border-accent bg-accent text-accent-foreground shadow-2xs"
                : "border border-border/80 bg-surface text-muted-foreground hover:border-accent/40 hover:text-foreground"
            }`}
          >
            <span>{chip.label}</span>
            <span
              className={`rounded-full px-1.5 text-3xs font-mono ${
                isSelected ? "bg-accent-foreground/20 text-accent-foreground" : "bg-muted text-muted-foreground"
              }`}
            >
              {chip.count}
            </span>
          </Link>
        );
      })}
    </div>
  );
}

/** A row of link chips for one more filter (no counts), e.g. the reply risk level; `ALL` clears it. */
export function FilterChips({
  label,
  chips,
  selected,
  href
}: {
  label: string;
  chips: ReadonlyArray<{ key: string; label: string }>;
  selected: string | undefined;
  href: (key: string | undefined) => string;
}) {
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <span className="mr-1 text-xs font-semibold text-muted-foreground flex items-center gap-1">
        <AlertTriangle className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{label}:</span>
      </span>
      {chips.map((chip) => {
        const isSelected = (!selected && chip.key === "ALL") || selected === chip.key;
        return (
          <Link
            key={chip.key}
            href={href(chip.key === "ALL" ? undefined : chip.key)}
            aria-current={isSelected ? "true" : undefined}
            className={`inline-flex min-h-[44px] items-center rounded-full px-3 py-1 text-xs font-medium transition-all ${
              isSelected
                ? "border border-accent bg-accent text-accent-foreground shadow-2xs"
                : "border border-border/80 bg-surface text-muted-foreground hover:border-accent/40 hover:text-foreground"
            }`}
          >
            {chip.label}
          </Link>
        );
      })}
    </div>
  );
}

/**
 * One active filter: its label, then a link that removes it. The link is named by its action and the filter it removes
 * ("Remove this filter Status: Pending"), so every remove link on the bar has its own name.
 */
function FilterPill({ href, remove, className, children }: { href: string; remove: string; className: string; children: React.ReactNode }) {
  const id = useId();
  return (
    <span className={className}>
      <span id={`${id}-label`}>{children}</span>
      <Link
        href={href}
        aria-labelledby={`${id}-remove ${id}-label`}
        className="inline-flex min-h-[44px] min-w-[44px] items-center justify-center rounded-md hover:text-danger"
      >
        <X className="h-3 w-3" aria-hidden="true" />
        <span id={`${id}-remove`} className="sr-only">
          {remove}
        </span>
      </Link>
    </span>
  );
}

export function ActiveFilters({
  base,
  current,
  href
}: {
  base: string;
  current: AdminListParams;
  href: (changes: AdminUrlChanges) => string;
}) {
  const { t } = useI18n();
  const remove = t("admin.removeFilterAria");
  const pill = "inline-flex items-center gap-1 rounded-md bg-surface pl-2 border border-border/80 font-medium text-foreground";
  return (
    <div className="flex flex-wrap items-center gap-2 rounded-xl border border-border/60 bg-muted/30 px-3 py-2 text-xs">
      <span className="font-semibold text-muted-foreground">{t("admin.activeFiltersLabel")}</span>
      {current.status ? (
        <FilterPill className={pill} href={href({ status: undefined })} remove={remove}>
          {t("admin.filterStatusLabel")}: {t(`status.${current.status}`)}
        </FilterPill>
      ) : null}
      {current.filter === "today" ? (
        <FilterPill className={pill} href={href({ filter: undefined })} remove={remove}>
          {t("admin.filterToday")}
        </FilterPill>
      ) : null}
      {current.filter === "unreviewed" || current.filter === "withheld" ? (
        <FilterPill className={pill} href={href({ filter: undefined })} remove={remove}>
          {t(current.filter === "unreviewed" ? "admin.filterUnreviewed" : "admin.filterWithheld")}
        </FilterPill>
      ) : null}
      {current.risk ? (
        <FilterPill className={pill} href={href({ risk: undefined })} remove={remove}>
          <AlertTriangle className="mr-1 inline h-3 w-3 text-danger" aria-hidden="true" />
          {t("admin.filterRiskLabel")}: {t(`status.${current.risk}`)}
        </FilterPill>
      ) : null}
      {current.tag ? (
        <FilterPill className={pill} href={href({ tag: undefined })} remove={remove}>
          <Sparkles className="mr-1 inline h-3 w-3 text-accent" aria-hidden="true" />
          {t("admin.filterTagLabel")}: #{current.tag}
        </FilterPill>
      ) : null}
      {current.date ? (
        <FilterPill className={pill} href={href({ date: undefined })} remove={remove}>
          {t("admin.filterDateLabel")}: {current.date}
        </FilterPill>
      ) : null}
      {current.pool ? (
        <FilterPill className={pill} href={href({ pool: undefined })} remove={remove}>
          {t("admin.filterPoolLabel")}: {t(`admin.pool.${current.pool}`)}
        </FilterPill>
      ) : null}
      <Link href={base} className="ml-auto inline-flex min-h-[44px] items-center font-semibold text-accent hover:underline">
        {t("admin.clearFilters")}
      </Link>
    </div>
  );
}

export function Pagination({
  total,
  page,
  pageSize,
  totalPages,
  href
}: {
  total: number;
  page: number;
  pageSize: number;
  totalPages: number;
  href: (changes: AdminUrlChanges) => string;
}) {
  const { t } = useI18n();
  if (totalPages <= 1) return null;
  const link =
    "inline-flex min-h-[44px] items-center rounded-lg border border-border bg-surface px-3 py-1.5 font-medium hover:border-accent/40 hover:text-foreground transition-colors";
  return (
    <div className="flex items-center justify-between border-t border-border/60 pt-4 text-xs">
      <span className="text-muted-foreground">
        {t("admin.paginationSummary", {
          total: String(total),
          start: String((page - 1) * pageSize + 1),
          end: String(Math.min(total, page * pageSize)),
          page: String(page),
          totalPages: String(totalPages)
        })}
      </span>
      <div className="flex items-center gap-2">
        {page > 1 ? (
          <Link href={href({ page: String(page - 1) })} className={link}>
            {t("admin.paginationPrev")}
          </Link>
        ) : null}
        {page < totalPages ? (
          <Link href={href({ page: String(page + 1) })} className={link}>
            {t("admin.paginationNext")}
          </Link>
        ) : null}
      </div>
    </div>
  );
}

/** A page past the end of a list that is not empty: says how many items match and leads back to the first page. */
export function EmptyAdminPage({ total, href }: { total: number; href: (changes: AdminUrlChanges) => string }) {
  const { t } = useI18n();
  return (
    <div className="rounded-2xl border border-dashed border-border/80 bg-surface/60 p-10 text-center text-sm shadow-soft">
      <p className="font-medium text-foreground">{t("admin.emptyPageNotice", { count: String(total) })}</p>
      <Link
        href={href({ page: undefined })}
        className="mt-3 inline-flex min-h-[44px] items-center rounded-lg border border-border px-3 py-1.5 text-xs font-semibold text-accent hover:bg-surface"
      >
        {t("admin.goFirstPage")}
      </Link>
    </div>
  );
}

/** Amber panel for ADMIN-only pages opened by a MODERATOR. */
export function AdminRequiredPanel() {
  const { t } = useI18n();
  return (
    <div role="status" className="rounded-2xl border border-amber-500/30 bg-amber-500/10 p-6 text-sm shadow-soft">
      <div className="flex items-start gap-3">
        <Shield className="h-5 w-5 shrink-0 text-amber-600 dark:text-amber-400 mt-0.5" aria-hidden="true" />
        <div>
          <h2 className="font-bold text-foreground">{t("admin.adminRequiredTitle")}</h2>
          <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("admin.adminRequiredDesc")}</p>
        </div>
      </div>
    </div>
  );
}

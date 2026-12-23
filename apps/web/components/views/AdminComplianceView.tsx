"use client";

import Link from "next/link";
import { Info, Scale, ShieldAlert, ShieldCheck } from "lucide-react";
import { AdminNav } from "@/components/admin-nav";
import { OriginSummaryText } from "@/components/origin-summary";
import { ErrorPanel } from "@/components/ui/error-panel";
import { GuardFallback } from "@/components/ui/guard-fallback";
import { PageSkeleton } from "@/components/ui/page-skeleton";
import { StatusBadge } from "@/components/ui/status-badge";
import { replyStatusTone, riskLabelKey } from "@/components/views/AdminRepliesView";
import { getComplianceOverview } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useRequireStaff } from "@/lib/guards";
import { brandReplacements, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { riskTone } from "@/lib/routing";
import { usePageTitle } from "@/lib/use-page-title";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import { formatDate } from "@/lib/utils";

/** v0.2.2 listed 10 flagged letters and 10 rejected replies. */
const FLAGGED_LIMIT = 10;

const TARGET_TYPE_KEYS = new Map<string, TranslationKey>([
  ["LETTER", "admin.originTargetType.LETTER"],
  ["REPLY", "admin.originTargetType.REPLY"],
  ["COMMENT", "admin.originTargetType.COMMENT"]
]);

const ACTION =
  "inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border px-3.5 py-1.5 text-xs font-semibold border-border bg-surface text-foreground hover:border-accent/40 hover:bg-muted/70";

const CHARTER_CARD = "rounded-xl border border-border/60 bg-muted/20 p-4";

function CharterCard({ title, desc }: { title: string; desc: string }) {
  return (
    <div className={CHARTER_CARD}>
      <span className="font-bold text-foreground block text-sm mb-1">{title}</span>
      <p>{desc}</p>
    </div>
  );
}

/** Holds the retention card's place until the overview states the live values. */
function CharterCardSkeleton() {
  return (
    <div aria-hidden="true" className={`${CHARTER_CARD} animate-pulse motion-reduce:animate-none`}>
      <div className="mb-2 h-4 w-2/3 rounded-md bg-muted/80" />
      <div className="space-y-1.5">
        <div className="h-3 w-full rounded-md bg-muted/60" />
        <div className="h-3 w-5/6 rounded-md bg-muted/60" />
      </div>
    </div>
  );
}

/**
 * `/admin/compliance` — the safety review records: letters and replies under safety review and the troubling origin
 * records, read-only. It only reads the overview, whose rows carry an origin summary (when, client, OS family, seal
 * state) and never an address; no compliance packet is ever requested from this page (requests from authorities are
 * answered from the representative's requests screen with sealed bundles only). Each flagged row links to its admin
 * detail. The charter's retention card states the overview's live `originRetentionMonths`, so it appears once the
 * overview answers (a skeleton holds its place while it loads, and it is left out when the overview fails).
 */
export function AdminComplianceView() {
  const guard = useRequireStaff({ scope: "moderate" });
  const { t, locale } = useI18n();
  const { config } = useConfig();
  const headingRef = usePageTitle(t("admin.complianceTitle"));
  const ready = guard.status === "ready";
  const overview = useApiQuery(
    ready ? "admin-compliance" : null,
    (signal) => getComplianceOverview({ limit: FLAGGED_LIMIT }, { signal }),
    { auth: "staff" }
  );

  if (!ready) return <GuardFallback guard={guard} />;
  const anonymous = t("admin.anonymousFallback");
  const flaggedLetters = overview.data?.flaggedLetters ?? [];
  const flaggedReplies = overview.data?.flaggedReplies ?? [];
  const troublingRecords = overview.data?.troublingRecords ?? [];
  const troublingMonths = overview.data?.troublingRetentionMonths;
  const showTroublingSection = overview.data?.troublingRecords != null || troublingMonths != null;
  const retention = overview.data ? { originRetentionMonths: String(overview.data.originRetentionMonths) } : null;

  return (
    <section className="mx-auto max-w-5xl py-2 sm:py-4">
      <div className="flex flex-wrap items-center justify-between gap-3 mb-6">
        <div className="flex items-center gap-3">
          <span className="flex h-10 w-10 items-center justify-center rounded-2xl bg-accent/15 text-accent">
            <ShieldCheck className="h-5 w-5" aria-hidden="true" />
          </span>
          <div>
            <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-bold tracking-tight text-foreground">
              {t("admin.complianceTitle")}
            </h1>
            <p className="mt-1 text-xs text-muted-foreground">{t("admin.complianceSubtitle")}</p>
          </div>
        </div>
      </div>

      <AdminNav role={guard.role} />

      <div className="mb-6 rounded-2xl border border-border/80 bg-muted/40 p-5 shadow-soft flex items-start gap-3.5">
        <Info className="h-6 w-6 text-muted-foreground shrink-0 mt-0.5" aria-hidden="true" />
        <div>
          <h2 className="text-sm font-bold text-foreground">{t("admin.complianceRequestsNoteTitle")}</h2>
          <p className="mt-1 text-xs text-muted-foreground leading-relaxed">{t("admin.complianceRequestsNoteDesc")}</p>
        </div>
      </div>

      <div className="space-y-6">
        <div className="rounded-2xl border border-border/80 bg-surface p-6 shadow-soft">
          <div className="flex items-center gap-2 text-base font-bold text-foreground">
            <Scale className="h-5 w-5 text-accent" aria-hidden="true" />
            <span>{t("admin.complianceCharterTitle", brandReplacements(config))}</span>
          </div>
          <div className="mt-4 grid gap-3 text-xs leading-5 text-muted-foreground sm:grid-cols-3">
            <CharterCard title={t("admin.complianceZeroPiiTitle")} desc={t("admin.complianceZeroPiiDesc")} />
            {retention ? (
              <CharterCard
                title={t("admin.complianceRetentionTitle", retention)}
                desc={t("admin.complianceRetentionDesc", retention)}
              />
            ) : overview.error ? null : (
              <CharterCardSkeleton />
            )}
            <CharterCard title={t("admin.complianceHashTitle")} desc={t("admin.complianceHashDesc")} />
          </div>
        </div>

        {overview.error && !overview.data ? (
          <ErrorPanel error={overview.error} headingLevel={2} />
        ) : !overview.data ? (
          <PageSkeleton />
        ) : (
          <div className="mt-8 space-y-6">
            {/* Visible once per page: the OS family in each origin is self-reported. */}
            <p className="text-2xs text-muted-foreground">{t("admin.originDeviceHint")}</p>
            <div>
              <h2 className="text-base font-bold flex items-center gap-2 text-foreground">
                <ShieldAlert className="h-4 w-4 text-danger" aria-hidden="true" />
                <span>{t("admin.complianceHighRiskLettersTitle")}</span>
              </h2>
              <div className="mt-3 space-y-3">
                {flaggedLetters.map((letter) => (
                  <article
                    key={letter.id}
                    className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft flex flex-wrap items-center justify-between gap-3"
                  >
                    <div>
                      <div className="flex items-center gap-2">
                        <StatusBadge tone="danger">{t(`status.${letter.riskLevel}`)}</StatusBadge>
                        <StatusBadge>{t(`status.${letter.status}`)}</StatusBadge>
                        <span className="text-xs text-muted-foreground font-mono">{formatDate(letter.createdAt, locale)}</span>
                      </div>
                      <p className="mt-2 text-xs text-foreground line-clamp-1 max-w-xl font-mono">{letter.rawText}</p>
                      <div className="mt-1 text-2xs text-muted-foreground">
                        {t("admin.authorLabel")}: <span className="font-medium text-foreground">{letter.authorHandle || anonymous}</span> |{" "}
                        {t("admin.complianceOriginLabel")} <OriginSummaryText origin={letter.origin} />
                      </div>
                    </div>
                    <Link href={`/admin/letters/${encodeURIComponent(letter.id)}`} className={ACTION}>
                      {t("admin.complianceReview")}
                    </Link>
                  </article>
                ))}
                {flaggedLetters.length === 0 ? (
                  <p className="text-xs text-muted-foreground rounded-2xl border border-dashed border-border/80 bg-surface/50 p-6 text-center">
                    {t("admin.complianceNoHighRiskLetters")}
                  </p>
                ) : null}
              </div>
            </div>

            <div>
              <h2 className="text-base font-bold flex items-center gap-2 text-foreground">
                <ShieldAlert className="h-4 w-4 text-warning-text" aria-hidden="true" />
                <span>{t("admin.complianceModeratedRepliesTitle")}</span>
              </h2>
              <div className="mt-3 space-y-3">
                {flaggedReplies.map((reply) => (
                  <article
                    key={reply.id}
                    className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft flex flex-wrap items-center justify-between gap-3"
                  >
                    <div>
                      <div className="flex flex-wrap items-center gap-2">
                        <StatusBadge tone={replyStatusTone(reply.status)}>{t(`status.${reply.status}`)}</StatusBadge>
                        {reply.riskLevel ? (
                          <StatusBadge tone={riskTone(reply.riskLevel)}>
                            {t("admin.filterRiskLabel")}: {t(riskLabelKey(reply.riskLevel))}
                          </StatusBadge>
                        ) : null}
                        <span className="text-xs text-muted-foreground font-mono">{formatDate(reply.createdAt, locale)}</span>
                      </div>
                      <p className="mt-2 text-xs text-foreground line-clamp-1 max-w-xl font-mono">{reply.rawText}</p>
                      <div className="mt-1 text-2xs text-muted-foreground">
                        {t("admin.complianceResponderPrefix")}{" "}
                        <span className="font-medium text-foreground">{reply.responderHandle || anonymous}</span> |{" "}
                        {t("admin.complianceOriginLabel")} <OriginSummaryText origin={reply.origin} />
                      </div>
                    </div>
                    <Link href={`/admin/replies/${encodeURIComponent(reply.id)}`} className={ACTION}>
                      {t("admin.complianceReview")}
                    </Link>
                  </article>
                ))}
                {flaggedReplies.length === 0 ? (
                  <p className="text-xs text-muted-foreground rounded-2xl border border-dashed border-border/80 bg-surface/50 p-6 text-center">
                    {t("admin.complianceNoModeratedReplies")}
                  </p>
                ) : null}
              </div>
            </div>

            {showTroublingSection ? (
              <div>
                <h2 className="text-base font-bold flex items-center gap-2 text-foreground">
                  <ShieldAlert className="h-4 w-4 text-warning-text" aria-hidden="true" />
                  <span>{t("admin.complianceTroublingTitle")}</span>
                </h2>
                {troublingMonths != null ? (
                  <p className="mt-1 text-xs text-muted-foreground">
                    {t("admin.complianceTroublingDesc", { troublingRetentionMonths: String(troublingMonths) })}
                  </p>
                ) : null}
                <div className="mt-3 space-y-3">
                  {troublingRecords.map((item) => {
                    const shortTargetId = item.targetId.length > 10 ? `${item.targetId.slice(0, 10)}...` : item.targetId;
                    return (
                      <article
                        key={item.id}
                        className="rounded-2xl border border-border/80 bg-surface p-4.5 shadow-soft flex flex-wrap items-center justify-between gap-3"
                      >
                        <div>
                          <div className="flex flex-wrap items-center gap-2">
                            <StatusBadge>{t(TARGET_TYPE_KEYS.get(item.targetType) ?? "status.unrecognized")}</StatusBadge>
                            <span className="font-mono text-xs text-muted-foreground">
                              {t("admin.idPrefix", { id: shortTargetId })}
                            </span>
                            {item.origin.keepUntil ? (
                              <span className="text-xs text-muted-foreground">
                                {t("admin.complianceTroublingKeepLabel")}:{" "}
                                <time dateTime={item.origin.keepUntil}>{formatDate(item.origin.keepUntil, locale)}</time>
                              </span>
                            ) : null}
                          </div>
                          <div className="mt-2 text-2xs text-muted-foreground">
                            {t("admin.complianceOriginLabel")}{" "}
                            <OriginSummaryText origin={item.origin} showKeepUntil={false} />
                          </div>
                        </div>
                      </article>
                    );
                  })}
                  {troublingRecords.length === 0 ? (
                    <p className="text-xs text-muted-foreground rounded-2xl border border-dashed border-border/80 bg-surface/50 p-6 text-center">
                      {t("admin.complianceTroublingEmpty")}
                    </p>
                  ) : null}
                </div>
              </div>
            ) : null}
          </div>
        )}
      </div>
    </section>
  );
}

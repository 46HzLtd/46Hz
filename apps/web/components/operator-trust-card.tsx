"use client";

import Link from "next/link";
import { ArrowRight, ChevronDown, ClipboardList, HeartHandshake, Lock, ShieldCheck, UserCheck } from "lucide-react";
import { privacyFacts } from "@/components/views/PrivacyView";
import { brandReplacements, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { cn } from "@/lib/utils";

interface OperatorTrustCardProps {
  /**
   * `section`: full-width homepage trust section with headings and a 2x2 grid.
   * `compact`: on-demand `<details>` disclosure for write/review screens so the composer stays uncluttered.
   */
  variant?: "section" | "compact";
  className?: string;
}

/**
 * Explains who reads incoming letters first, what staff can and cannot see, and how staff access is audited.
 * Operator/officer/contact facts and log retention months come solely from live `GET /config/public` (`privacyFacts`)
 * so nothing deployment-specific or numeric is ever hard-coded in tracked source.
 */
export function OperatorTrustCard({ variant = "section", className }: OperatorTrustCardProps) {
  const { t } = useI18n();
  const { config, publicConfig } = useConfig();
  const facts = publicConfig ? privacyFacts(publicConfig) : null;
  const brand = brandReplacements(config);

  const publishedRows: Array<[string, string]> = [];
  if (facts?.operatorName) publishedRows.push([t("trust.operatorLabel"), facts.operatorName]);
  if (facts?.officerName) publishedRows.push([t("trust.officerLabel"), facts.officerName]);
  if (facts?.contact) publishedRows.push([t("trust.contactLabel"), facts.contact]);

  const showMinorsPoint = publicConfig?.counselorPool !== false;
  const auditBody = facts?.staffLogMonths
    ? t("trust.pointAuditBodyWithMonths", { months: facts.staffLogMonths })
    : t("trust.pointAuditBody");

  const points = [
    {
      key: "who",
      icon: UserCheck,
      title: t("trust.pointWhoTitle"),
      body: t("trust.pointWhoBody")
    },
    {
      key: "masked",
      icon: Lock,
      title: t("trust.pointMaskedTitle"),
      body: t("trust.pointMaskedBody")
    },
    {
      key: "audit",
      icon: ClipboardList,
      title: t("trust.pointAuditTitle"),
      body: auditBody
    },
    ...(showMinorsPoint
      ? [
          {
            key: "minors",
            icon: HeartHandshake,
            title: t("trust.pointMinorsTitle"),
            body: t("trust.pointMinorsBody")
          }
        ]
      : [])
  ];

  const operatorSummary =
    publishedRows.length > 0 ? (
      <dl
        data-testid="operator-trust-facts"
        className="grid gap-3 rounded-xl border border-accent/20 bg-accent/5 p-4 text-xs sm:grid-cols-3"
      >
        {publishedRows.map(([label, value]) => (
          <div key={label} className="min-w-0">
            <dt className="font-semibold text-muted-foreground">{label}</dt>
            <dd className="mt-1 break-words font-semibold text-foreground">{value}</dd>
          </div>
        ))}
      </dl>
    ) : (
      <p className="rounded-xl border border-accent/20 bg-accent/5 px-4 py-3 text-xs leading-relaxed text-foreground/90">
        {t("trust.operatorFallback", brand)}
      </p>
    );

  const policyLink = (
    <Link
      href="/privacy#privacy-operator"
      className="inline-flex min-h-[44px] items-center gap-1.5 text-xs font-semibold text-accent underline-offset-4 transition-colors hover:underline"
    >
      <span>{t("trust.privacyLink")}</span>
      <ArrowRight className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
    </Link>
  );

  if (variant === "compact") {
    return (
      <details
        data-testid="operator-trust-disclosure"
        className={cn(
          "group overflow-hidden rounded-2xl border border-border/80 bg-surface/85 shadow-2xs transition-colors",
          className
        )}
      >
        <summary className="flex min-h-[48px] cursor-pointer list-none items-center justify-between gap-3 px-4 py-3 text-xs font-semibold text-foreground transition-colors hover:bg-muted/35 sm:text-sm [&::-webkit-details-marker]:hidden">
          <span className="flex items-center gap-2">
            <ShieldCheck className="h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
            <span>{t("trust.compactSummary")}</span>
          </span>
          <ChevronDown
            className="h-4 w-4 shrink-0 text-muted-foreground transition-transform duration-200 group-open:rotate-180"
            aria-hidden="true"
          />
        </summary>
        <div className="space-y-4 border-t border-border/60 bg-background/60 p-4 sm:p-5">
          <p className="text-xs leading-relaxed text-muted-foreground">{t("trust.subtitle")}</p>
          {operatorSummary}
          <ul className="space-y-2.5 text-xs leading-relaxed">
            {points.map(({ key, icon: Icon, title, body }) => (
              <li key={key} className="flex items-start gap-2.5">
                <Icon className="mt-0.5 h-3.5 w-3.5 shrink-0 text-accent" aria-hidden="true" />
                <div>
                  <span className="font-semibold text-foreground">{title}</span>
                  <p className="mt-0.5 text-muted-foreground">{body}</p>
                </div>
              </li>
            ))}
          </ul>
          <div className="border-t border-border/50 pt-1">{policyLink}</div>
        </div>
      </details>
    );
  }

  return (
    <section
      aria-labelledby="operator-trust-title"
      data-testid="operator-trust-section"
      className={cn("stationery-paper animate-entry p-8 sm:p-10", className)}
    >
      <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border/60 pb-5">
        <div className="flex items-start gap-3">
          <div className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-accent/10 text-accent">
            <ShieldCheck className="h-5 w-5" aria-hidden="true" />
          </div>
          <div>
            <h2 id="operator-trust-title" className="text-xl font-bold tracking-tight text-foreground">
              {t("trust.title")}
            </h2>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground sm:text-sm">{t("trust.subtitle")}</p>
          </div>
        </div>
      </div>

      <div className="mt-6 space-y-5">
        {operatorSummary}

        <ul role="list" className="grid gap-4 sm:grid-cols-2">
          {points.map(({ key, icon: Icon, title, body }) => (
            <li key={key} className="stationery-card bg-background/55 p-5">
              <div className="mb-2.5 flex items-center gap-2">
                <span className="grid h-7 w-7 shrink-0 place-items-center rounded-lg bg-accent/10 text-accent">
                  <Icon className="h-4 w-4" aria-hidden="true" />
                </span>
                <h3 className="text-sm font-bold tracking-tight text-foreground">{title}</h3>
              </div>
              <p className="text-xs leading-relaxed text-muted-foreground">{body}</p>
            </li>
          ))}
        </ul>

        <div className="flex justify-end border-t border-border/60 pt-3">{policyLink}</div>
      </div>
    </section>
  );
}

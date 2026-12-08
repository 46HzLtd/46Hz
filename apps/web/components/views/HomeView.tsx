"use client";

import Link from "next/link";
import { ArrowRight, Clock, HeartHandshake, Inbox, PenLine, ShieldCheck, Waves } from "lucide-react";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import { OperatorTrustCard } from "@/components/operator-trust-card";
import { buttonVariants } from "@/components/ui/button";
import { brandBadge, brandReplacements, configReplacements, useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { useSession } from "@/lib/session/provider";
import { usePageTitle } from "@/lib/use-page-title";

const STEPS = [
  { titleKey: "home.step1", descKey: "home.step1Desc" },
  { titleKey: "home.step2", descKey: "home.step2Desc" },
  { titleKey: "home.step3", descKey: "home.step3Desc" },
  { titleKey: "home.step4", descKey: "home.step4Desc" }
] as const;

const PILLARS = [
  { icon: Waves, titleKey: "home.pillar1Title", descKey: "home.pillar1Desc" },
  { icon: Clock, titleKey: "home.pillar2Title", descKey: "home.pillar2Desc" },
  { icon: ShieldCheck, titleKey: "home.pillar3Title", descKey: "home.pillar3Desc" }
] as const;

/**
 * `/` — renders immediately with build defaults; caps/lease/origin retention follow `/config/public`, the CTA follows
 * the session (someone aged 14 to 17 gets no link into the peer pool). (The running version line at the very bottom of
 * `/` is in AppShell's footer.)
 */
export function HomeView() {
  const { t, locale } = useI18n();
  // The home page keeps the brand title.
  const headingRef = usePageTitle(null);
  const { config } = useConfig();
  const { user } = useSession();
  const { defaultMaxReplies, expandedMaxReplies } = config.resonance;
  // The pillar and step copy states the caps, the lease and the origin retention.
  const values = configReplacements(config);

  return (
    <div className="space-y-16 py-4">
      <section className="stationery-paper animate-entry relative overflow-hidden p-8 sm:p-12">
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -top-24 -right-24 h-96 w-96 rounded-full bg-accent/12 blur-3xl"
        />
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -bottom-28 -left-28 h-72 w-72 rounded-full bg-accent/6 blur-3xl"
        />

        <div className="relative max-w-2xl">
          <div className="inline-flex flex-wrap items-center gap-2 rounded-3xl border border-accent/25 bg-accent/10 px-3.5 py-1 text-xs font-semibold text-accent mb-6 select-none">
            <Waves className="pulse-brief h-3.5 w-3.5" aria-hidden="true" />
            <span>{brandBadge(t, locale, config)}</span>
            <span className="text-accent/50" aria-hidden="true">
              ·
            </span>
            <span className="text-2xs font-semibold">
              {defaultMaxReplies}→{expandedMaxReplies} {t("home.resonanceCapSuffix")}
            </span>
          </div>

          <h1
            ref={headingRef}
            tabIndex={-1}
            className="text-3xl font-extrabold tracking-tight text-foreground sm:text-5xl sm:leading-[1.18]"
          >
            {t("home.title")}
          </h1>

          <p className="mt-5 text-base sm:text-lg leading-relaxed text-muted-foreground font-normal">{t("home.body")}</p>

          <div className="mt-8 flex flex-wrap items-center gap-3">
            <Link
              href={user ? "/write" : "/onboarding"}
              className={buttonVariants("primary") + " shadow-sm text-base px-5 py-3"}
            >
              <PenLine className="h-4.5 w-4.5" aria-hidden="true" />
              <span>{t("home.write")}</span>
            </Link>

            <Link href="/inbox" className={buttonVariants("secondary") + " text-base px-5 py-3"}>
              <Inbox className="h-4.5 w-4.5" aria-hidden="true" />
              <span>{t("home.openInbox")}</span>
            </Link>

            {user?.counselorOnly ? null : (
              <Link
                href="/reply"
                className={buttonVariants("ghost") + " text-sm text-muted-foreground hover:text-foreground"}
              >
                <HeartHandshake className="h-4 w-4 mr-1 text-accent" aria-hidden="true" />
                <span>{t("home.browseLetters")}</span>
              </Link>
            )}
          </div>
        </div>
      </section>

      <section aria-label={t("home.philosophyAriaLabel")} className="grid gap-5 md:grid-cols-3">
        {PILLARS.map(({ icon: Icon, titleKey, descKey }) => (
          <div key={titleKey} className="stationery-card animate-entry p-6">
            <div className="grid h-10 w-10 place-items-center rounded-xl bg-accent/10 text-accent mb-4">
              <Icon className="h-5 w-5" aria-hidden="true" />
            </div>
            <h2 className="text-base font-bold tracking-tight text-foreground">{t(titleKey, values)}</h2>
            <p className="mt-2 text-xs leading-relaxed text-muted-foreground">{t(descKey, values)}</p>
          </div>
        ))}
      </section>

      <section className="stationery-paper animate-entry p-8 sm:p-10">
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/60 pb-5">
          <div>
            <h2 className="text-xl font-bold tracking-tight text-foreground">{t("home.stepsTitle")}</h2>
            <p className="mt-1 text-xs text-muted-foreground">{t("home.stepsSubtitle")}</p>
          </div>
          <span className="rounded-full border border-accent/20 bg-accent/10 px-3 py-1 text-xs font-semibold text-accent">
            {t("home.slowLoopBadge", { minutes: String(config.claiming.leaseDurationMinutes) })}
          </span>
        </div>

        {/* Ordered steps; role="list" keeps the list semantics Safari drops from a styled grid list. */}
        <ol role="list" className="mt-8 grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          {STEPS.map((item, index) => (
            <li key={item.titleKey} className="stationery-card relative bg-background/55 p-5 hover:bg-surface">
              <div className="flex items-center justify-between mb-3">
                <span
                  aria-hidden="true"
                  className="grid h-7 w-7 place-items-center rounded-xl bg-accent text-xs font-bold text-accent-foreground"
                >
                  {index + 1}
                </span>
                <span className="text-3xs font-semibold text-muted-foreground tracking-wider uppercase">
                  {t("home.stepBadge", { step: `0${index + 1}` })}
                </span>
              </div>
              <h3 className="text-sm font-bold text-foreground tracking-tight">{t(item.titleKey, values)}</h3>
              <p className="mt-2 text-xs leading-relaxed text-muted-foreground">{t(item.descKey, values)}</p>
            </li>
          ))}
        </ol>
      </section>

      <OperatorTrustCard variant="section" />

      <section className="stationery-card animate-entry border-emerald-600/25 bg-emerald-500/6 dark:border-emerald-400/25 dark:bg-emerald-500/10 p-6 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4">
        <div className="flex items-start gap-3.5">
          <div className="grid h-10 w-10 shrink-0 place-items-center rounded-xl bg-exit/15 p-1.5 shadow-2xs">
            <ExitIsoIcon className="h-7 w-7" />
          </div>
          <div>
            <h2 className="text-sm font-bold text-foreground">{t("home.crisisTitle")}</h2>
            <p className="mt-1 text-xs leading-relaxed text-muted-foreground">{t("home.crisisDesc", brandReplacements(config))}</p>
          </div>
        </div>

        <Link
          href="/support-resources"
          className="shrink-0 inline-flex min-h-[44px] items-center gap-2 rounded-xl bg-exit px-4 py-2.5 text-xs font-bold text-exit-foreground shadow-soft hover:brightness-90 transition-all active:scale-98"
        >
          <ExitIsoIcon className="h-4 w-4 shrink-0" />
          <span className="text-box-trim">{t("home.crisisButton")}</span>
          <ArrowRight className="h-3.5 w-3.5" aria-hidden="true" />
        </Link>
      </section>
    </div>
  );
}

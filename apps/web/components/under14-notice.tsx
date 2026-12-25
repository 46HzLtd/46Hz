"use client";

import { useEffect, useRef } from "react";
import Link from "next/link";
import { ArrowRight, Phone } from "lucide-react";
import { buttonVariants } from "@/components/ui/button";
import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { showsChinaLines, visibleHotlines, type CrisisHotline } from "@/lib/resources/hotlines";
import { cn, formatDate } from "@/lib/utils";

/**
 * The lines shown to a person who answered "under 14", in this order: the youth line first, then the primary line
 * of the region. All of them come from the bundled EXIT list (Republic of Korea, and Mainland China on a Chinese screen
 * whose operator offers those lines); no other line is ever added here.
 */
const UNDER14_HOTLINE_IDS = ["kr-1388", "kr-109", "cn-12355", "cn-400"] as const;

export function under14Hotlines(chinaLines: boolean): CrisisHotline[] {
  const visible = visibleHotlines(chinaLines);
  return UNDER14_HOTLINE_IDS.flatMap((id) => visible.filter((hotline) => hotline.id === id));
}

/**
 * What onboarding shows instead of the sign-up form once "under 14" was answered: a letterbox cannot be made, the
 * youth line and the EXIT page are one step away, nothing was stored, and when the age question opens again. It
 * renders from the bundled hotline list, so it works without a server. `focusOnMount` moves focus to the heading
 * when the person's own answer brought the notice up (not when a remembered answer shows it on page load).
 */
export function Under14Notice({
  until,
  focusOnMount = false,
  className
}: {
  /** When the age question can be answered again (epoch milliseconds). */
  until: number;
  focusOnMount?: boolean;
  className?: string;
}) {
  const { t, locale } = useI18n();
  const { config } = useConfig();
  const headingRef = useRef<HTMLHeadingElement>(null);
  const hotlines = under14Hotlines(showsChinaLines(config.support.enableChinaSupportInfo, locale));

  useEffect(() => {
    if (focusOnMount) headingRef.current?.focus();
  }, [focusOnMount]);

  return (
    <section
      aria-labelledby="under14-notice-title"
      className={cn(
        "animate-entry rounded-2xl border border-emerald-600/30 bg-surface p-6 sm:p-8 shadow-soft dark:border-emerald-500/30",
        className
      )}
    >
      <h1
        id="under14-notice-title"
        ref={headingRef}
        tabIndex={-1}
        className="text-2xl font-bold tracking-tight text-foreground outline-none"
      >
        {t("onboarding.under14Title")}
      </h1>
      <p className="mt-3 text-sm leading-relaxed text-muted-foreground">{t("onboarding.under14Body")}</p>
      <p className="mt-2 text-sm font-medium leading-relaxed text-foreground">{t("onboarding.under14Youth")}</p>

      <ul className="mt-5 grid gap-3 sm:grid-cols-2">
        {hotlines.map((hotline) => {
          const title = t(hotline.titleKey);
          return (
            <li key={hotline.id} className="flex flex-col justify-between rounded-2xl border border-border/85 bg-background/60 p-4">
              <div>
                <p className="text-sm font-bold text-foreground">{title}</p>
                <p className="mt-0.5 text-xs text-muted-foreground">{t(hotline.hoursKey)}</p>
              </div>
              <a
                href={`tel:${hotline.tel}`}
                className="mt-3 inline-flex min-h-[48px] w-full items-center justify-center gap-2 rounded-xl bg-exit px-4 py-3 text-sm font-extrabold text-exit-foreground shadow-soft transition-all hover:brightness-90 active:scale-[0.98]"
                aria-label={`${title} ${hotline.number} ${t("resources.callDirectly")}`}
              >
                <Phone className="h-4 w-4 shrink-0" aria-hidden="true" />
                <span>{hotline.number}</span>
              </a>
            </li>
          );
        })}
      </ul>

      <div className="mt-5">
        <Link href="/support-resources" className={buttonVariants("secondary")}>
          <span>{t("onboarding.under14Support")}</span>
          <ArrowRight className="h-4 w-4" aria-hidden="true" />
        </Link>
      </div>

      <div className="mt-6 space-y-1 border-t border-border/60 pt-4 text-xs leading-relaxed text-muted-foreground">
        <p>{t("onboarding.under14NoAccount")}</p>
        <p>{t("onboarding.under14RetryAt", { time: formatDate(until, locale) })}</p>
      </div>
    </section>
  );
}

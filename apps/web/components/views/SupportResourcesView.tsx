"use client";

import { Suspense } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import { ArrowRight, Phone } from "lucide-react";
import { ExitHeroEmblem } from "@/components/exit-sign-emblem";
import { SupportResourcesClient } from "@/components/support-resources-client";
import { getSupportResources } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { useConfig } from "@/lib/config/provider";
import { useI18n } from "@/lib/i18n/context";
import { usePageTitle } from "@/lib/use-page-title";
import { CRISIS_HOTLINES } from "@/lib/resources/hotlines";
import { useSession } from "@/lib/session/provider";

/**
 * Why the person was sent here: `?routed=blocked` (a reply rejected as a threat), `?routed=reply` (the screen held back a
 * reply), any other `?routed` or `?suspended` (a crisis letter, or a closed letterbox), else nothing. Read in Suspense
 * so the rest of the crisis page prerenders into the static HTML.
 */
export function routedKind(params: { get(name: string): string | null }): "blocked" | "reply" | "letter" | null {
  const routed = params.get("routed");
  if (routed === "blocked") return "blocked";
  if (routed === "reply") return "reply";
  return routed || params.get("suspended") ? "letter" : null;
}

function useIsRouted(): boolean {
  return routedKind(useSearchParams()) !== null;
}

function IntroText() {
  const { t } = useI18n();
  const kind = routedKind(useSearchParams());
  return (
    <p className="mt-3.5 text-xs leading-relaxed text-emerald-50/85 sm:text-sm">
      {kind === "blocked"
        ? t("resources.blockedNotice")
        : kind === "reply"
          ? t("resources.highRiskReplyNotice")
          : kind === "letter"
            ? t("resources.highRiskNotice")
            : t("resources.intro")}
    </p>
  );
}

function RoutedNotice() {
  const { t } = useI18n();
  if (!useIsRouted()) return null;
  return (
    <div
      role="status"
      className="mt-5 rounded-2xl border border-amber-400/40 bg-amber-500/15 p-4 text-xs sm:text-sm font-medium text-amber-100"
    >
      {t("resources.supportCounselorAvailableNotice")}
    </div>
  );
}

/**
 * `?suspended` for a signed-in, suspended user: the letterbox is closed to them, but hz-server still answers
 * `GET /session/records`, so the way to "My records" stays open from here.
 */
function SuspendedRecordsLink() {
  const { t } = useI18n();
  const params = useSearchParams();
  const { user } = useSession();
  if (!params.get("suspended") || !user?.suspended) return null;
  return (
    <div className="mt-3">
      <Link
        href="/settings/records"
        className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-emerald-400/40 bg-white/10 px-4 py-2 text-xs sm:text-sm font-semibold text-white transition-all hover:bg-white/20 active:scale-[0.98]"
      >
        <span>{t("records.settingsLink")}</span>
        <ArrowRight className="h-4 w-4" aria-hidden="true" />
      </Link>
    </div>
  );
}

/**
 * `/support-resources` (EXIT) — public and crisis-safe: the bundled hotlines render immediately and offline; the
 * curated directory loads best-effort (a failure leaves it empty, never an error wall).
 */
export function SupportResourcesView() {
  const { t } = useI18n();
  const headingRef = usePageTitle(t("resources.title"));
  const { config } = useConfig();
  const directory = useApiQuery("support-resources", (signal) => getSupportResources({}, { signal }));
  const enableChinaSupportInfo = directory.data?.enableChinaSupportInfo ?? config.support.enableChinaSupportInfo;
  const resources = directory.data?.resources ?? [];

  return (
    <section className="mx-auto max-w-4xl py-3 sm:py-6">
      <header className="animate-entry relative mb-8 overflow-hidden rounded-3xl border border-emerald-500/40 bg-gradient-to-br from-[#0A2619] via-[#113C28] to-[#081F15] p-6 sm:p-9 text-emerald-50 shadow-paper">
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -right-20 -top-20 h-80 w-80 rounded-full bg-emerald-400/20 blur-3xl"
        />
        <div
          aria-hidden="true"
          className="pointer-events-none absolute -bottom-24 -left-20 h-72 w-72 rounded-full bg-teal-400/10 blur-3xl"
        />

        <div className="relative grid gap-7 lg:grid-cols-[1.25fr_0.95fr] lg:items-center">
          <div>
            <h1 ref={headingRef} tabIndex={-1} className="text-3xl font-black tracking-tight text-white sm:text-5xl">
              {t("resources.title")}
            </h1>
            <p className="mt-1.5 text-xs font-medium tracking-wide text-emerald-300/90">{t("resources.exitSlogan")}</p>
            <Suspense
              fallback={<p className="mt-3.5 text-xs leading-relaxed text-emerald-50/85 sm:text-sm">{t("resources.intro")}</p>}
            >
              <IntroText />
            </Suspense>

            <div className="mt-5 flex flex-wrap items-center gap-3">
              <a
                href="tel:109"
                className="exit-beacon-pulse inline-flex min-h-[48px] items-center gap-2.5 rounded-2xl bg-emerald-500 px-5 py-3 text-sm font-extrabold text-slate-950 shadow-lg transition-all hover:bg-emerald-400 active:scale-[0.98]"
                aria-label={`${t("resources.regionKR")} 109 ${t("resources.callDirectly")}`}
              >
                <Phone className="h-4 w-4 fill-current" aria-hidden="true" />
                <span className="text-box-trim">109 · {t("resources.callDirectly")}</span>
              </a>

              {enableChinaSupportInfo ? (
                <a
                  href="tel:4001619995"
                  className="inline-flex min-h-[48px] items-center gap-2 rounded-2xl border border-emerald-400/40 bg-white/10 px-4 py-3 text-sm font-bold text-white transition-all hover:bg-white/20 active:scale-[0.98]"
                  aria-label={`${t("resources.regionCN")} 400-161-9995 ${t("resources.callDirectly")}`}
                >
                  <Phone className="h-4 w-4 text-emerald-300" aria-hidden="true" />
                  <span className="text-box-trim">{t("resources.quickCallCN")}</span>
                </a>
              ) : (
                <a
                  href="tel:1393"
                  className="inline-flex min-h-[48px] items-center gap-2 rounded-2xl border border-emerald-400/40 bg-white/10 px-4 py-3 text-sm font-bold text-white transition-all hover:bg-white/20 active:scale-[0.98]"
                  aria-label={`${t("resources.regionKR")} 1393 ${t("resources.callDirectly")}`}
                >
                  <Phone className="h-4 w-4 text-emerald-300" aria-hidden="true" />
                  <span className="text-box-trim">{t("resources.quickCall1393")}</span>
                </a>
              )}
            </div>

            <Suspense fallback={null}>
              <RoutedNotice />
              <SuspendedRecordsLink />
            </Suspense>
          </div>

          <div className="flex flex-col items-center justify-center rounded-2xl border border-emerald-400/25 bg-black/20 p-4 sm:p-6 backdrop-blur-xs">
            <ExitHeroEmblem className="w-full max-w-[310px]" />
          </div>
        </div>
      </header>

      <SupportResourcesClient
        resources={resources}
        hotlines={[...CRISIS_HOTLINES]}
        enableChinaSupportInfo={enableChinaSupportInfo}
      />
    </section>
  );
}

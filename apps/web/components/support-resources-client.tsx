"use client";

import { useEffect, useId, useMemo, useRef, useState } from "react";
import {
  Check,
  Phone,
  Globe,
  ExternalLink,
  Clock,
  Heart,
  Search,
  Filter,
  Wind,
  Radio,
  Sparkles
} from "lucide-react";
import { StatusBadge } from "@/components/ui/status-badge";
import { BreathingGuide } from "@/components/breathing-guide";
import { ExitIsoIcon } from "@/components/exit-sign-emblem";
import type { CrisisHotline, SupportResourceDto as SupportResource } from "@/lib/api/types.gen";
import { useI18n, createTranslator, type Locale } from "@/lib/i18n";
import { showsRegions } from "@/lib/resources/hotlines";

/** How long the result count waits after the last keystroke or filter change before it is announced. */
const COUNT_ANNOUNCE_DELAY_MS = 500;

const REGION_FILTERS = [
  ["ALL", "resources.filterAll"],
  ["KR", "resources.filterKR"],
  ["CN", "resources.filterCN"]
] as const;

type SupportResourcesClientProps = {
  resources: SupportResource[];
  hotlines: CrisisHotline[];
  locale?: Locale;
  t?: (key: string, replacements?: Record<string, string>) => string;
  /** Name the lines of Mainland China too, with the region filter (`showsChinaLines`). */
  chinaLines?: boolean;
};

export function SupportResourcesClient({
  resources,
  hotlines,
  locale: propLocale,
  t: customT,
  chinaLines = false
}: SupportResourcesClientProps) {
  const { t: contextT, locale: contextLocale } = useI18n();
  const t = customT || (propLocale ? createTranslator(propLocale) : contextT);
  const locale = propLocale ?? contextLocale;
  const withRegion = showsRegions(locale);

  const [chosenRegion, setSelectedRegion] = useState<string>("ALL");
  // The filter goes with the lines of Mainland China: what was chosen in it does not outlive a change of language.
  const selectedRegion = chinaLines ? chosenRegion : "ALL";
  const [searchQuery, setSearchQuery] = useState<string>("");
  const [breathingOpen, setBreathingOpen] = useState<boolean>(false);
  const [countAnnouncement, setCountAnnouncement] = useState("");
  const settled = useRef(false);
  const fieldId = useId();
  const breathingPanelId = `${fieldId}-breathing-guide`;
  const searchId = `${fieldId}-search`;
  const searchHintId = `${fieldId}-search-hint`;
  const regionName = `${fieldId}-region`;

  const filteredHotlines = useMemo(() => {
    const base = chinaLines ? hotlines : hotlines.filter((h) => h.region !== "CN");

    if (selectedRegion === "ALL") return base;
    return base.filter((h) => h.region === selectedRegion);
  }, [hotlines, selectedRegion, chinaLines]);

  const filteredResources = useMemo(() => {
    return resources.filter((res) => {
      const isChinaResource =
        res.region.toUpperCase().includes("CN") ||
        res.region.includes("중국") ||
        res.region.includes("中国");

      if (!chinaLines && isChinaResource) {
        return false;
      }

      // The operator writes each entry in one language. In another one than the reader's it repeats a line that is
      // named above in the reader's own.
      const digits = res.phone?.replace(/\D/g, "");
      if (res.language !== locale.slice(0, 2) && filteredHotlines.some((h) => h.tel === digits)) return false;

      // Region filter: Strictly Korea and Mainland China
      if (selectedRegion === "KR") {
        if (!res.region.toUpperCase().includes("KR") && !res.region.includes("대한민국")) return false;
      } else if (selectedRegion === "CN") {
        if (!isChinaResource) return false;
      }

      // Search query
      if (searchQuery.trim()) {
        const query = searchQuery.toLowerCase();
        const matchTitle = res.title.toLowerCase().includes(query);
        const matchDesc = res.description.toLowerCase().includes(query);
        const matchPhone = res.phone?.toLowerCase().includes(query);
        const matchRegion = res.region.toLowerCase().includes(query);
        if (!matchTitle && !matchDesc && !matchPhone && !matchRegion) return false;
      }

      return true;
    });
  }, [resources, filteredHotlines, selectedRegion, searchQuery, chinaLines, locale]);

  // The visible count changes on every keystroke; screen readers hear it once the search or filter settles.
  const resultCount = filteredResources.length;
  useEffect(() => {
    if (!settled.current) {
      settled.current = true;
      return;
    }
    setCountAnnouncement("");
    const timer = setTimeout(
      () => setCountAnnouncement(t("resources.showingCount", { count: String(resultCount) })),
      COUNT_ANNOUNCE_DELAY_MS
    );
    return () => clearTimeout(timer);
    // `t` changes identity with the locale only; a locale change is not a search.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [resultCount, searchQuery, selectedRegion]);

  const exitSteps = [
    {
      step: t("resources.exitStepBadge", { n: "1" }),
      title: t("resources.exitStep1Title"),
      desc: t("resources.exitStep1Desc"),
      icon: Wind
    },
    {
      step: t("resources.exitStepBadge", { n: "2" }),
      title: t("resources.exitStep2Title"),
      desc: t("resources.exitStep2Desc"),
      icon: Radio
    },
    {
      step: t("resources.exitStepBadge", { n: "3" }),
      title: t("resources.exitStep3Title"),
      desc: t("resources.exitStep3Desc"),
      icon: Sparkles
    }
  ];

  return (
    <div className="space-y-7 sm:space-y-9">
      {/* 3-Step <EXIT> Action Guide & Calming 4-5-4 Breathing Grounding Box */}
      <section
        aria-label={t("resources.exitGuideAria")}
        className="stationery-paper animate-entry p-5 sm:p-7"
      >
        <div className="grid gap-3.5 sm:grid-cols-3">
          {exitSteps.map(({ step, title, desc, icon: Icon }) => (
            <div
              key={step}
              className="stationery-card flex flex-col justify-between bg-background/60 p-4 sm:p-5"
            >
              <div>
                <div className="flex items-center justify-between gap-2 mb-2.5">
                  <span className="inline-flex items-center gap-1.5 rounded-lg bg-success/12 px-2.5 py-1 text-2xs font-extrabold tracking-wider text-success">
                    <span className="text-box-trim">{step}</span>
                  </span>
                  <Icon className="h-4 w-4 text-success" aria-hidden="true" />
                </div>
                <h2 className="text-sm sm:text-base font-bold tracking-tight text-foreground">
                  {title}
                </h2>
                <p className="mt-1.5 text-xs leading-relaxed text-muted-foreground">
                  {desc}
                </p>
              </div>
            </div>
          ))}
        </div>

        {/* Interactive 4-5-4 Breathing Stabilizer Toggle */}
        <div className="mt-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3 rounded-2xl border border-emerald-600/25 bg-emerald-500/6 px-4 py-3 dark:border-emerald-400/25 dark:bg-emerald-500/10">
          <div className="flex items-center gap-2.5 text-xs sm:text-sm font-medium text-foreground">
            <ExitIsoIcon className="h-5 w-5 shrink-0" />
            <span>{t("resources.exitBreathPrompt")}</span>
          </div>
          <button
            type="button"
            onClick={() => setBreathingOpen((prev) => !prev)}
            aria-expanded={breathingOpen}
            aria-controls={breathingPanelId}
            className="inline-flex min-h-[44px] shrink-0 items-center justify-center gap-2 rounded-xl border border-success/35 bg-surface px-4 py-2 text-xs font-bold text-success transition-all hover:bg-success/10 active:scale-[0.98]"
          >
            <Wind className="h-3.5 w-3.5" aria-hidden="true" />
            <span className="text-box-trim">
              {breathingOpen ? t("resources.exitBreathStop") : t("resources.exitBreathStart")}
            </span>
          </button>
        </div>

        {breathingOpen ? <BreathingGuide id={breathingPanelId} t={t} /> : null}
      </section>

      {/* Immediate Emergency EXIT Hotlines Section */}
      <section
        aria-labelledby="emergency-hotlines-title"
        className="animate-entry rounded-3xl border border-emerald-600/30 bg-gradient-to-b from-emerald-500/10 via-surface to-surface p-5 sm:p-8 shadow-tactile dark:border-emerald-500/30"
      >
        <div className="flex flex-wrap items-center justify-between gap-3 border-b border-border/60 pb-4">
          <div className="flex items-center gap-3">
            <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-2xl bg-exit/15 p-1.5 shadow-2xs">
              <ExitIsoIcon className="h-8 w-8" />
            </span>
            <h2
              id="emergency-hotlines-title"
              className="text-lg sm:text-xl font-extrabold leading-none tracking-tight text-foreground"
            >
              <span className="text-box-trim">{t("resources.emergencyBannerTitle")}</span>
            </h2>
          </div>
          <div className="inline-flex items-center gap-1.5 rounded-full border border-emerald-600/30 bg-emerald-500/12 px-3.5 py-1.5 text-xs font-bold text-success dark:border-emerald-400/30">
            <Heart className="h-3.5 w-3.5 fill-current" aria-hidden="true" />
            <span className="text-box-trim">{t("resources.privacyFreeBadge")}</span>
          </div>
        </div>

        <p className="mt-4 text-xs sm:text-sm leading-relaxed text-muted-foreground">
          {t("resources.emergencyBannerSubtitle")}
        </p>

        {/* Rapid Call Hotlines Grid */}
        <div className="mt-6 grid gap-3.5 sm:grid-cols-2 lg:grid-cols-3">
          {filteredHotlines.map((hotline) => {
            const hotlineTitle = t(hotline.titleKey);
            const hotlineRegionLabel = t(hotline.regionLabelKey);
            const hotlineHours = t(hotline.hoursKey);
            const hotlineDesc = t(hotline.descriptionKey);

            return (
              <article
                key={hotline.id}
                className={`relative flex flex-col justify-between rounded-2xl border p-4 sm:p-5 transition-all ${
                  hotline.primary
                    ? "border-success/60 bg-surface shadow-soft ring-2 ring-success/20"
                    : "border-border/85 bg-surface/90 hover:border-success/45 hover:shadow-tactile"
                }`}
              >
                <div>
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    {withRegion ? (
                      <span className="inline-flex items-center gap-1.5 rounded-full bg-success/10 px-2.5 py-0.5 text-xs font-bold text-success">
                        <span className="text-box-trim">{hotlineRegionLabel}</span>
                      </span>
                    ) : null}
                    <span className="text-2xs font-medium text-muted-foreground flex items-center gap-1">
                      <Clock className="h-3 w-3" aria-hidden="true" />
                      {hotlineHours}
                    </span>
                  </div>
                  <div className="mt-2.5 flex flex-wrap items-start justify-between gap-2">
                    <h3 className="text-base font-bold text-foreground">{hotlineTitle}</h3>
                    {hotline.primary ? (
                      <span className="inline-flex shrink-0 items-center gap-1 rounded-md bg-exit px-2 py-0.5 text-3xs font-extrabold uppercase tracking-wider text-exit-foreground">
                        {t("resources.exitPrimaryBadge")}
                      </span>
                    ) : null}
                  </div>
                  {/* Never clipped: the card grows with the description (and with enlarged text). */}
                  <p className="mt-1 text-xs leading-5 text-muted-foreground">
                    {hotlineDesc}
                  </p>
                </div>

                <div className="mt-4 pt-3 border-t border-border/50">
                  <a
                    href={`tel:${hotline.tel}`}
                    className={`inline-flex min-h-[48px] w-full flex-wrap items-center justify-center gap-x-1.5 gap-y-1 rounded-xl px-3.5 py-3 text-sm font-extrabold shadow-soft transition-all active:scale-[0.98] ${
                      hotline.primary
                        ? "bg-exit text-exit-foreground hover:brightness-90"
                        : "bg-accent text-accent-foreground hover:opacity-95"
                    }`}
                    aria-label={`${hotlineTitle} ${hotline.number} ${t("resources.callAction")}`}
                  >
                    <Phone className="h-4 w-4 shrink-0" aria-hidden="true" />
                    <span className="text-box-trim tabular-nums">{hotline.number}</span>
                    <span className="text-xs font-medium opacity-85" aria-hidden="true">
                      ·
                    </span>
                    <span className="text-xs font-semibold text-box-trim">
                      {t("resources.callAction")}
                    </span>
                  </a>
                </div>
              </article>
            );
          })}
        </div>
      </section>

      {/* Filter and Search Bar */}
      <section aria-labelledby="all-resources-title" className="space-y-4">
        <div>
          <h2 id="all-resources-title" className="text-lg sm:text-xl font-bold tracking-tight text-foreground">
            {t("resources.directoryTitle")}
          </h2>
          {/* Passive: the debounced line below announces it. */}
          <p className="text-xs text-muted-foreground mt-0.5">
            {t("resources.showingCount", { count: String(resultCount) })}
          </p>
          <p role="status" className="sr-only">
            {countAnnouncement}
          </p>
        </div>

        <search className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          {/* Region filter: three exclusive choices, as radio buttons drawn as chips. */}
          {chinaLines ? (
            <fieldset className="min-w-0">
              <legend className="mb-1.5 flex items-center gap-1 text-xs font-semibold text-muted-foreground">
                <Filter className="h-3.5 w-3.5" aria-hidden="true" />
                {t("resources.filterRegionLabel")}
              </legend>
              <div className="flex flex-wrap items-center gap-2">
                {REGION_FILTERS.map(([value, key]) => (
                  <label
                    key={value}
                    className="inline-flex min-h-[44px] cursor-pointer items-center gap-1.5 rounded-full border border-input bg-surface px-4 py-2 text-xs font-semibold text-muted-foreground transition-all hover:bg-muted has-[:checked]:border-exit has-[:checked]:bg-exit has-[:checked]:text-exit-foreground has-[:checked]:shadow-soft has-[:focus-visible]:focus-ring"
                  >
                    <input
                      type="radio"
                      name={regionName}
                      value={value}
                      checked={selectedRegion === value}
                      onChange={() => setSelectedRegion(value)}
                      className="peer sr-only"
                    />
                    {/* The chosen chip carries a check as well as its fill. */}
                    <Check className="hidden h-3.5 w-3.5 shrink-0 peer-checked:inline" aria-hidden="true" />
                    <span className="text-box-trim">{t(key)}</span>
                  </label>
                ))}
              </div>
            </fieldset>
          ) : null}

          {/* Search Box */}
          <div className="w-full sm:w-72">
            <label htmlFor={searchId} className="mb-1.5 block text-xs font-semibold text-muted-foreground">
              {t("resources.searchLabel")}
            </label>
            <div className="relative">
              <Search className="absolute left-3 top-1/2 -translate-y-1/2 h-4 w-4 text-muted-foreground pointer-events-none" aria-hidden="true" />
              <input
                id={searchId}
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder={t("resources.searchPlaceholder")}
                aria-describedby={searchHintId}
                autoCapitalize="none"
                autoCorrect="off"
                spellCheck={false}
                enterKeyHint="search"
                className="w-full min-h-[44px] rounded-xl border border-input bg-surface pl-9 pr-3 py-2 text-base sm:text-sm transition-colors focus:border-accent"
              />
            </div>
            {/* The placeholder, kept as a hint that stays readable while typing. */}
            <span id={searchHintId} className="sr-only">
              {t("resources.searchPlaceholder")}
            </span>
          </div>
        </search>
        {/* Resources Cards Stream */}
        <div className="grid gap-3 sm:gap-4 sm:grid-cols-2">
          {filteredResources.map((resource) => (
            <article
              key={resource.id}
              className="flex flex-col justify-between rounded-2xl border border-border/80 bg-surface p-4 sm:p-5 shadow-soft transition-all hover:border-success/45 hover:shadow-tactile"
            >
              <div>
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border/50 pb-2.5">
                  <h3 className="text-sm sm:text-base font-bold tracking-tight text-foreground">{resource.title}</h3>
                  {withRegion ? (
                    <StatusBadge tone="neutral">
                      {t(resource.region === "CN" ? "resources.regionCN" : "resources.regionKR")}
                    </StatusBadge>
                  ) : null}
                </div>

                <p className="mt-3 text-xs sm:text-sm leading-relaxed text-muted-foreground">
                  {resource.description}
                </p>
              </div>

              <div className="mt-4 pt-3 flex flex-wrap items-center gap-2 sm:gap-3 border-t border-border/50 text-xs">
                {resource.phone ? (
                  <a
                    href={`tel:${resource.phone.replace(/[^0-9+]/g, "")}`}
                    className="inline-flex min-h-[44px] items-center gap-2 rounded-xl bg-success/12 px-3.5 py-2 font-bold text-success transition-colors hover:bg-success/20 active:scale-98"
                    aria-label={`${resource.title} ${t("resources.callAction")} ${resource.phone}`}
                  >
                    <Phone className="h-3.5 w-3.5" aria-hidden="true" />
                    <span className="text-box-trim">{resource.phone}</span>
                  </a>
                ) : null}

                {resource.url ? (
                  <a
                    href={resource.url}
                    rel="noreferrer"
                    target="_blank"
                    className="inline-flex min-h-[44px] items-center gap-1.5 rounded-xl border border-border bg-surface px-3.5 py-2 font-semibold text-muted-foreground transition-colors hover:border-accent/30 hover:text-foreground active:scale-98"
                    aria-label={`${resource.title} ${t("resources.visitWebsiteAction")}`}
                  >
                    <Globe className="h-3.5 w-3.5" aria-hidden="true" />
                    <span className="text-box-trim">{t("resources.website")}</span>
                    <ExternalLink className="h-3 w-3 opacity-60" aria-hidden="true" />
                  </a>
                ) : null}
              </div>
            </article>
          ))}

          {filteredResources.length === 0 ? (
            <div className="col-span-full rounded-2xl border border-dashed border-border/80 bg-surface/50 p-8 sm:p-10 text-center text-sm text-muted-foreground">
              <p>{t("resources.empty")}</p>
              <button
                type="button"
                onClick={() => {
                  setSelectedRegion("ALL");
                  setSearchQuery("");
                }}
                className="mt-3 inline-flex min-h-[44px] items-center rounded-xl border border-border bg-surface px-4 py-2 text-xs font-semibold hover:bg-muted"
              >
                <span className="text-box-trim">{t("resources.resetFilter")}</span>
              </button>
            </div>
          ) : null}
        </div>
      </section>
    </div>
  );
}

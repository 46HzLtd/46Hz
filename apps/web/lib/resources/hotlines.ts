// Crisis hotlines bundled into the web client so the EXIT page works offline and when the API is down.
// Mirrors hz-core `resources::CRISIS_HOTLINES` (same ids, numbers and locale keys). Geographic boundary: Republic of
// Korea (109, 1393, 1577-0199, 1388, 1588-9191, 1588-5644) and Mainland China (400-161-9995, 12355, 010-82951332)
// only. Copy lives in the locale catalogs (`resources.hotline*` keys).
import type { CrisisHotline, CrisisRegion } from "@/lib/api/types.gen";
import type { Locale } from "@/lib/i18n";

export type { CrisisHotline, CrisisRegion };

function hotline(
  id: string,
  number: string,
  tel: string,
  region: CrisisRegion,
  suffix: { title: string; subtitle: string; hours: string; description: string },
  primary = false
): CrisisHotline {
  return {
    id,
    number,
    tel,
    region,
    primary,
    titleKey: `resources.hotlineTitle${suffix.title}`,
    subtitleKey: `resources.hotlineSubtitle${suffix.subtitle}`,
    hoursKey: `resources.hotlineHours${suffix.hours}`,
    descriptionKey: `resources.hotlineDesc${suffix.description}`,
    regionLabelKey: region === "KR" ? "resources.regionKR" : "resources.regionCN"
  };
}

const same = (key: string) => ({ title: key, subtitle: key, hours: key, description: key });

export const CRISIS_HOTLINES: readonly CrisisHotline[] = [
  // Republic of Korea
  hotline("kr-109", "109", "109", "KR", same("109"), true),
  hotline("kr-1393", "1393", "1393", "KR", same("1393")),
  hotline("kr-1577-0199", "1577-0199", "15770199", "KR", same("1577")),
  hotline("kr-1388", "1388", "1388", "KR", same("1388")),
  hotline("kr-1588-9191", "1588-9191", "15889191", "KR", same("9191")),
  hotline("kr-1588-5644", "1588-5644", "15885644", "KR", same("Bbb")),
  // Mainland China
  hotline("cn-400", "400-161-9995", "4001619995", "CN", { ...same("CN400"), description: "CN" }, true),
  hotline("cn-12355", "12355", "12355", "CN", same("CN12355")),
  hotline("cn-010", "010-82951332", "01082951332", "CN", same("CN800"))
];

/**
 * Whether a screen names the lines of Mainland China: the operator offers them (`enableChinaSupportInfo`) and the
 * screen is in Chinese. On a Korean or English one they could be taken for Korean numbers (010-82951332 reads like a
 * Korean mobile phone), so they never show there (the representative, 2026-12-25).
 */
export function showsChinaLines(enableChinaSupportInfo: boolean, locale: Locale): boolean {
  return enableChinaSupportInfo && locale === "zh_CN";
}

/** Whether each line says which region it is in: a Korean screen names Korean lines only, so there it goes without saying. */
export function showsRegions(locale: Locale): boolean {
  return locale !== "ko_KR";
}

/** The bundled hotlines a screen names (`chinaLines`: see `showsChinaLines`). */
export function visibleHotlines(chinaLines: boolean, region: "ALL" | CrisisRegion = "ALL"): CrisisHotline[] {
  return CRISIS_HOTLINES.filter(
    (entry) => (chinaLines || entry.region === "KR") && (region === "ALL" || entry.region === region)
  );
}

/** The primary quick-call hotline per region (KR 109, CN 400-161-9995). */
export function primaryHotline(region: CrisisRegion): CrisisHotline {
  return CRISIS_HOTLINES.find((entry) => entry.region === region && entry.primary) as CrisisHotline;
}

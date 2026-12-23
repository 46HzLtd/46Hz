"use client";

import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import { getPublicConfig } from "@/lib/api/endpoints";
import { ConfigValidationDefaults, type ConfigValidation, type PublicConfig } from "@/lib/api/types.gen";
import { BUILD_BRAND_READING, BUILD_DEFAULTS, type BuildLocale, type BuildTheme } from "@/lib/config/defaults";
import { isStandardLocale } from "@/lib/i18n/config";
import { THEME_COOKIE } from "@/lib/i18n/resolve";
import { getClientLocale, getLocaleSource, setClientLocale } from "@/lib/i18n/store";
import { applyTheme, readCookie } from "@/lib/preferences-client";
import { normalizeThemePreference } from "@/lib/theme";

/**
 * The values every view may rely on: BUILD_DEFAULTS (and the generated `ConfigValidationDefaults`) until
 * `/config/public` answers, then the live settings.
 */
export interface EffectiveConfig {
  /** `reading`: how the name is read in Korean, `""` when none is stated. */
  brand: { name: string; title: string; tagline: string; reading: string };
  i18n: { defaultLocale: BuildLocale; supportedLocales: readonly BuildLocale[] };
  theme: { defaultTheme: BuildTheme };
  resonance: { defaultMaxReplies: number; expandedMaxReplies: number };
  claiming: { leaseDurationMinutes: number };
  session: { migrationCodePrefix: string };
  /**
   * `originRetentionMonths`: months an ordinary origin record is kept before the server deletes it.
   * `draftRetentionDays`: days a letter never sent is kept; null until the server says so (an older one never does, and
   * its staff can still see such a letter), so nothing is promised without it.
   */
  privacy: { originRetentionMonths: number; draftRetentionDays: number | null };
  support: { enableChinaSupportInfo: boolean };
  /** Text length rules (UTF-16 code units after trimming); the server validates every request again. */
  validation: Readonly<ConfigValidation>;
}

export interface ConfigContextValue {
  config: EffectiveConfig;
  /** Raw `GET /config/public` (AI flags, harmonic labels, delivery delay…); null until loaded. */
  publicConfig: PublicConfig | null;
  status: "loading" | "ready" | "error";
  refresh: () => Promise<void>;
}

export const BUILD_CONFIG: EffectiveConfig = {
  brand: { ...BUILD_DEFAULTS.brand, reading: BUILD_BRAND_READING },
  i18n: { ...BUILD_DEFAULTS.i18n },
  theme: { defaultTheme: BUILD_DEFAULTS.theme.defaultTheme },
  resonance: { ...BUILD_DEFAULTS.resonance },
  claiming: { ...BUILD_DEFAULTS.claiming },
  session: { ...BUILD_DEFAULTS.session },
  privacy: { ...BUILD_DEFAULTS.privacy, draftRetentionDays: null },
  support: { ...BUILD_DEFAULTS.support },
  validation: { ...ConfigValidationDefaults }
};

/** Maps the live public config onto the build-default shape (invalid values fall back to the build defaults). */
export function toEffectiveConfig(config: PublicConfig): EffectiveConfig {
  const positive = <T extends number | null>(value: unknown, fallback: T): number | T =>
    typeof value === "number" && Number.isFinite(value) && value > 0 ? value : fallback;
  const supported = (config.i18n?.supportedLocales ?? []).filter(isStandardLocale);
  const validation: ConfigValidation = { ...ConfigValidationDefaults };
  for (const key of Object.keys(validation) as Array<keyof ConfigValidation>) {
    validation[key] = positive(config.validation?.[key], validation[key]);
  }
  const name = config.brand?.name || BUILD_CONFIG.brand.name;
  const liveReading = typeof config.brand?.reading === "string" ? config.brand.reading.trim() : "";
  return {
    brand: {
      name,
      title: config.brand?.title || BUILD_CONFIG.brand.title,
      tagline: config.brand?.tagline || BUILD_CONFIG.brand.tagline,
      // The build's reading belongs to the build's name: it never follows another name.
      reading: liveReading || (name === BUILD_CONFIG.brand.name ? BUILD_CONFIG.brand.reading : "")
    },
    i18n: {
      defaultLocale: isStandardLocale(config.i18n?.defaultLocale) ? config.i18n.defaultLocale : BUILD_CONFIG.i18n.defaultLocale,
      supportedLocales: supported.length > 0 ? supported : BUILD_CONFIG.i18n.supportedLocales
    },
    theme: { defaultTheme: normalizeThemePreference(config.theme?.defaultTheme, BUILD_CONFIG.theme.defaultTheme) },
    resonance: {
      defaultMaxReplies: positive(config.resonance?.defaultMaxReplies, BUILD_CONFIG.resonance.defaultMaxReplies),
      expandedMaxReplies: positive(config.resonance?.expandedMaxReplies, BUILD_CONFIG.resonance.expandedMaxReplies)
    },
    claiming: {
      leaseDurationMinutes: positive(config.claiming?.leaseDurationMinutes, BUILD_CONFIG.claiming.leaseDurationMinutes)
    },
    session: { migrationCodePrefix: config.session?.migrationCodePrefix || BUILD_CONFIG.session.migrationCodePrefix },
    privacy: {
      originRetentionMonths: positive(config.privacy?.originRetentionMonths, BUILD_CONFIG.privacy.originRetentionMonths),
      draftRetentionDays: positive(config.privacy?.draftRetentionDays, null)
    },
    support: { enableChinaSupportInfo: config.support?.enableChinaSupportInfo === true },
    validation
  };
}

/** A commit hash as hz-server builds it in: seven lowercase hex digits. */
const BUILD_COMMIT = /^[0-9a-f]{7}$/;
/** A 4-part monotonic build version emitted by hz-server (`<major>.<minor>.<patch>.<build>`, optional pre-release). */
const FOUR_PART_VERSION = /^\d+\.\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;

/**
 * The commit the server runs (`brand.commit`, embedded when it was built), or null until `/config/public` answers,
 * when the server states none (older servers) or when the value is not a well-formed commit.
 */
export function runningCommit(config: PublicConfig | null): string | null {
  const commit: unknown = config?.brand?.commit;
  return typeof commit === "string" && BUILD_COMMIT.test(commit) ? commit : null;
}

/**
 * The running version label for the home page footer: `v<brand.version>` when the server publishes a 4-part build
 * version (e.g. `1.2.0.3` -> `v1.2.0.3`), falling back to `runningCommit` for older 3-part servers.
 */
export function runningVersionLabel(config: PublicConfig | null): string | null {
  const version: unknown = config?.brand?.version;
  if (typeof version === "string" && FOUR_PART_VERSION.test(version)) {
    return `v${version}`;
  }
  return runningCommit(config);
}

/**
 * Where the source code of the running build is published (`brand.sourceUrl`), or null: until `/config/public`
 * answers, when the server states none (older servers) and for anything but an https address.
 */
export function sourceUrl(config: PublicConfig | null): string | null {
  const stated: unknown = config?.brand?.sourceUrl;
  if (typeof stated !== "string") return null;
  try {
    const url = new URL(stated);
    return url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}

/** `{brand}` for copy that names the service: the live `brandName`, never a name written into the text. */
export function brandReplacements(config: EffectiveConfig): Record<string, string> {
  return { brand: config.brand.name };
}

/**
 * The service's name as the home page shows it: with its Korean reading beside it where one is stated and the page is
 * in Korean, the name alone otherwise.
 */
export function brandBadge(
  t: (key: string, values?: Record<string, string>) => string,
  locale: string,
  config: EffectiveConfig
): string {
  const { name, reading } = config.brand;
  return locale === "ko_KR" && reading
    ? t("home.schumannBadgeReading", { brand: name, reading })
    : t("home.schumannBadge", { brand: name });
}

/**
 * `{defaultMaxReplies}`, `{expandedMaxReplies}`, `{leaseDurationMinutes}` and `{originRetentionMonths}` for copy that
 * states the reply caps, the claim lease or the origin retention, e.g. `t("home.pillar2Desc", configReplacements(config))`.
 */
export function configReplacements(config: EffectiveConfig): Record<string, string> {
  return {
    defaultMaxReplies: String(config.resonance.defaultMaxReplies),
    expandedMaxReplies: String(config.resonance.expandedMaxReplies),
    leaseDurationMinutes: String(config.claiming.leaseDurationMinutes),
    originRetentionMonths: String(config.privacy.originRetentionMonths)
  };
}

const ConfigContext = createContext<ConfigContextValue>({
  config: BUILD_CONFIG,
  publicConfig: null,
  status: "loading",
  refresh: async () => undefined
});

// In-memory stale-while-revalidate cache shared by every provider instance in this tab.
let cachedConfig: PublicConfig | null = null;

/** Applies live defaults that only matter when the visitor expressed no preference. */
function applyLiveDefaults(effective: EffectiveConfig): void {
  if (typeof document === "undefined") return;
  // Only the home page carries the brand title; every other view names itself (lib/use-page-title.ts).
  const onHome = window.location.pathname === "/";
  if (onHome && document.title === BUILD_DEFAULTS.brand.title && effective.brand.title !== BUILD_DEFAULTS.brand.title) {
    document.title = effective.brand.title;
  }
  if (getLocaleSource() === "default" && getClientLocale() !== effective.i18n.defaultLocale) {
    setClientLocale(effective.i18n.defaultLocale);
  }
  if (!readCookie(THEME_COOKIE)) applyTheme(effective.theme.defaultTheme);
}

export function ConfigProvider({ children }: { children: React.ReactNode }) {
  const [publicConfig, setPublicConfig] = useState<PublicConfig | null>(cachedConfig);
  const [status, setStatus] = useState<ConfigContextValue["status"]>(cachedConfig ? "ready" : "loading");

  const load = useCallback(async (signal?: AbortSignal) => {
    try {
      const next = await getPublicConfig({ signal });
      if (signal?.aborted) return;
      cachedConfig = next;
      setPublicConfig(next);
      setStatus("ready");
    } catch {
      if (signal?.aborted) return;
      setStatus((previous) => (previous === "ready" ? previous : "error"));
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    void load(controller.signal);
    return () => controller.abort();
  }, [load]);

  const config = useMemo(() => (publicConfig ? toEffectiveConfig(publicConfig) : BUILD_CONFIG), [publicConfig]);

  useEffect(() => {
    if (publicConfig) applyLiveDefaults(config);
  }, [config, publicConfig]);

  const value = useMemo<ConfigContextValue>(
    () => ({ config, publicConfig, status, refresh: () => load() }),
    [config, publicConfig, status, load]
  );

  return <ConfigContext.Provider value={value}>{children}</ConfigContext.Provider>;
}

/** Live config (build defaults until loaded; also outside a provider, e.g. in component tests). */
export function useConfig(): ConfigContextValue {
  return useContext(ConfigContext);
}

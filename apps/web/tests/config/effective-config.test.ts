import { describe, expect, it } from "vitest";
import { ConfigValidationDefaults, type PublicConfig } from "@/lib/api/types.gen";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { BUILD_CONFIG, configReplacements, toEffectiveConfig } from "@/lib/config/provider";

const live: PublicConfig = {
  ai: { enabled: true, replyCoach: true, resonanceMatch: true, writingSparks: false },
  brand: { name: "Brand", title: "Brand Title", tagline: "Tagline", version: "1.0.0" },
  claiming: { leaseDurationMinutes: 11 },
  delivery: { deliveryDelaySeconds: 0 },
  i18n: { defaultLocale: "en_US", localeOptions: [], supportedLocales: ["ko_KR", "en_US", "zh_CN"] },
  resonance: { defaultMaxReplies: 5, expandedMaxReplies: 9, harmonicLabels: [] },
  session: { cookieMaxAgeDays: 180, migrationCodePrefix: "HZ-" },
  privacy: { originRetentionMonths: 6 },
  support: { enableChinaSupportInfo: true },
  theme: { defaultTheme: "dark", supportedThemes: ["system", "light", "dark"] },
  // Deliberately unlike the server's limits, so the mapping is visible.
  validation: {
    commentMax: 900,
    letterMax: 3500,
    letterMin: 30,
    replyMax: 2500,
    replyMin: 10,
    reportReasonMax: 600,
    reviewMax: 3600,
    reviewMin: 15,
    selectedTextMax: 400,
    staffReasonMax: 700
  }
};

describe("effective config", () => {
  it("starts from the build defaults generated from settings.toml", () => {
    expect(BUILD_CONFIG.brand).toEqual(BUILD_DEFAULTS.brand);
    expect(BUILD_CONFIG.resonance).toEqual(BUILD_DEFAULTS.resonance);
    expect(BUILD_CONFIG.claiming.leaseDurationMinutes).toBe(BUILD_DEFAULTS.claiming.leaseDurationMinutes);
    expect(BUILD_CONFIG.session.migrationCodePrefix).toBe(BUILD_DEFAULTS.session.migrationCodePrefix);
    expect(BUILD_CONFIG.privacy.originRetentionMonths).toBe(BUILD_DEFAULTS.privacy.originRetentionMonths);
  });

  it("starts from the length rules generated from the server's OpenAPI document", () => {
    expect(BUILD_CONFIG.validation).toEqual(ConfigValidationDefaults);
    expect(Object.keys(ConfigValidationDefaults).sort()).toEqual(Object.keys(live.validation).sort());
  });

  it("maps the live public config", () => {
    expect(toEffectiveConfig(live)).toEqual({
      brand: { name: "Brand", title: "Brand Title", tagline: "Tagline" },
      i18n: { defaultLocale: "en_US", supportedLocales: ["ko_KR", "en_US", "zh_CN"] },
      theme: { defaultTheme: "dark" },
      resonance: { defaultMaxReplies: 5, expandedMaxReplies: 9 },
      claiming: { leaseDurationMinutes: 11 },
      session: { migrationCodePrefix: "HZ-" },
      privacy: { originRetentionMonths: 6 },
      support: { enableChinaSupportInfo: true },
      validation: live.validation
    });
  });

  it("offers the caps, the lease and the origin retention as copy replacements", () => {
    expect(configReplacements(toEffectiveConfig(live))).toEqual({
      defaultMaxReplies: "5",
      expandedMaxReplies: "9",
      leaseDurationMinutes: "11",
      originRetentionMonths: "6"
    });
    expect(configReplacements(BUILD_CONFIG)).toEqual({
      defaultMaxReplies: String(BUILD_DEFAULTS.resonance.defaultMaxReplies),
      expandedMaxReplies: String(BUILD_DEFAULTS.resonance.expandedMaxReplies),
      leaseDurationMinutes: String(BUILD_DEFAULTS.claiming.leaseDurationMinutes),
      originRetentionMonths: String(BUILD_DEFAULTS.privacy.originRetentionMonths)
    });
  });

  it("keeps the build-default origin retention for a server that does not publish it", () => {
    const older = toEffectiveConfig({ ...live, privacy: undefined } as unknown as PublicConfig);
    expect(older.privacy.originRetentionMonths).toBe(BUILD_DEFAULTS.privacy.originRetentionMonths);
  });

  it("falls back to the generated length rules per invalid or missing value", () => {
    const partial = toEffectiveConfig({
      ...live,
      validation: { ...live.validation, letterMin: 0, commentMax: Number.NaN }
    });
    expect(partial.validation).toEqual({
      ...live.validation,
      letterMin: ConfigValidationDefaults.letterMin,
      commentMax: ConfigValidationDefaults.commentMax
    });
    const missing = toEffectiveConfig({ ...live, validation: undefined } as unknown as PublicConfig);
    expect(missing.validation).toEqual(ConfigValidationDefaults);
  });

  it("falls back to build defaults for invalid live values", () => {
    const broken = {
      ...live,
      brand: { ...live.brand, name: "" },
      i18n: { ...live.i18n, defaultLocale: "fr_FR", supportedLocales: ["xx"] },
      theme: { ...live.theme, defaultTheme: "dim" },
      claiming: { leaseDurationMinutes: 0 },
      privacy: { originRetentionMonths: 0 }
    } as PublicConfig;
    const effective = toEffectiveConfig(broken);
    expect(effective.brand.name).toBe(BUILD_DEFAULTS.brand.name);
    expect(effective.i18n.defaultLocale).toBe(BUILD_DEFAULTS.i18n.defaultLocale);
    expect(effective.i18n.supportedLocales).toEqual(BUILD_DEFAULTS.i18n.supportedLocales);
    expect(effective.theme.defaultTheme).toBe(BUILD_DEFAULTS.theme.defaultTheme);
    expect(effective.claiming.leaseDurationMinutes).toBe(BUILD_DEFAULTS.claiming.leaseDurationMinutes);
    expect(effective.privacy.originRetentionMonths).toBe(BUILD_DEFAULTS.privacy.originRetentionMonths);
  });
});

import { describe, expect, it } from "vitest";
import { ConfigValidationDefaults, type PublicConfig } from "@/lib/api/types.gen";
import { BUILD_BRAND_READING, BUILD_DEFAULTS } from "@/lib/config/defaults";
import { BUILD_CONFIG, brandBadge, brandReplacements, configReplacements, sourceUrl, toEffectiveConfig } from "@/lib/config/provider";
import { translate } from "@/lib/i18n";

const live: PublicConfig = {
  ai: { enabled: true, replyCoach: true, resonanceMatch: true, writingSparks: false },
  brand: { name: "Brand", title: "Brand Title", tagline: "Tagline", version: "1.0.0" },
  claiming: { leaseDurationMinutes: 11 },
  delivery: { deliveryDelaySeconds: 0 },
  i18n: { defaultLocale: "en_US", localeOptions: [], supportedLocales: ["ko_KR", "en_US", "zh_CN"] },
  resonance: { defaultMaxReplies: 5, expandedMaxReplies: 9, harmonicLabels: [] },
  session: { cookieMaxAgeDays: 180, migrationCodePrefix: "HZ-" },
  privacy: { originRetentionMonths: 6, draftRetentionDays: 9 },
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
    // The brand is the software's own name, with no Korean reading, unless the build states another.
    expect(BUILD_DEFAULTS.brand.name).toBe("46Hz");
    expect(BUILD_BRAND_READING).toBe("");
    expect(BUILD_CONFIG.brand).toEqual({ ...BUILD_DEFAULTS.brand, reading: "" });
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
      brand: { name: "Brand", title: "Brand Title", tagline: "Tagline", reading: "" },
      i18n: { defaultLocale: "en_US", supportedLocales: ["ko_KR", "en_US", "zh_CN"] },
      theme: { defaultTheme: "dark" },
      resonance: { defaultMaxReplies: 5, expandedMaxReplies: 9 },
      claiming: { leaseDurationMinutes: 11 },
      session: { migrationCodePrefix: "HZ-" },
      privacy: { originRetentionMonths: 6, draftRetentionDays: 9 },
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

  it("names the service by its live name in copy, with the Korean reading only on a Korean page", () => {
    const t = (locale: "ko_KR" | "en_US" | "zh_CN") => (key: string, values?: Record<string, string>) => translate(locale, key, values);
    const zetin = toEffectiveConfig({ ...live, brand: { ...live.brand, name: "Zetin", reading: "  제틴 " } });
    expect(zetin.brand.reading).toBe("제틴");
    expect(brandReplacements(zetin)).toEqual({ brand: "Zetin" });
    expect(brandBadge(t("ko_KR"), "ko_KR", zetin)).toBe("Zetin(제틴)");
    expect(brandBadge(t("en_US"), "en_US", zetin)).toBe("Zetin");
    expect(brandBadge(t("zh_CN"), "zh_CN", zetin)).toBe("Zetin");
    // No reading stated (and an older server that states none): the name alone, in every language.
    const plain = toEffectiveConfig(live);
    expect(plain.brand.reading).toBe("");
    expect(brandBadge(t("ko_KR"), "ko_KR", plain)).toBe("Brand");
    expect(translate("ko_KR", "home.crisisDesc", brandReplacements(plain))).toContain("Brand에서 주고받는 편지는");
    expect(translate("ko_KR", "privacy.subtitle", brandReplacements(plain))).toBe("Brand에서 어떤 정보를 어떤 목적으로, 얼마 동안 처리하는지 안내해 드립니다.");
  });

  it("links the source of the running build only when the server states an https address", () => {
    const withSource = (value: unknown) => ({ ...live, brand: { ...live.brand, sourceUrl: value } }) as unknown as PublicConfig;
    expect(sourceUrl(withSource("https://github.com/46HzLtd/46Hz/tree/abc1234"))).toBe("https://github.com/46HzLtd/46Hz/tree/abc1234");
    for (const unusable of [undefined, null, "", "http://example.org/x", "javascript:alert(1)", "not a url", 7]) {
      expect(sourceUrl(withSource(unusable)), String(unusable)).toBeNull();
    }
    expect(sourceUrl(live)).toBeNull();
    expect(sourceUrl(null)).toBeNull();
  });

  it("keeps the build-default origin retention for a server that does not publish it", () => {
    const older = toEffectiveConfig({ ...live, privacy: undefined } as unknown as PublicConfig);
    expect(older.privacy.originRetentionMonths).toBe(BUILD_DEFAULTS.privacy.originRetentionMonths);
    // How long an unsent letter is kept is never assumed.
    expect(older.privacy.draftRetentionDays).toBeNull();
    expect(BUILD_CONFIG.privacy.draftRetentionDays).toBeNull();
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

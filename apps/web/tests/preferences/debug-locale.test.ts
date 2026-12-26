import { describe, it, expect } from "vitest";
import {
  translate,
  createTranslator,
  normalizeLocale,
  getAvailableLocaleOptions,
  debugLocaleOption,
  locales,
  resolveClientLocale
} from "@/lib/i18n";

describe("Debug Locale Mode", () => {
  describe("Translation and normalization", () => {
    it("returns raw translation key when locale is debug", () => {
      const key = "onboarding.errorInvalidCode";
      expect(translate("debug", key)).toBe(key);

      const t = createTranslator("debug");
      expect(t("common.save")).toBe("common.save");
      expect(t("arbitrary.key.test")).toBe("arbitrary.key.test");
    });

    it("normalizes debug to debug", () => {
      expect(normalizeLocale("debug")).toBe("debug");
    });

    it("preserves standard locales in default locales constant", () => {
      expect(locales).toEqual(["ko_KR", "en_US", "zh_CN"]);
    });
  });

  describe("getAvailableLocaleOptions", () => {
    it("excludes debug option when isSysAdmin is false or omitted", () => {
      const defaultOptions = getAvailableLocaleOptions();
      expect(defaultOptions.map((o) => o.value)).toEqual(["ko_KR", "en_US", "zh_CN"]);
      expect(defaultOptions).not.toContainEqual(debugLocaleOption);

      const nonAdminOptions = getAvailableLocaleOptions(false);
      expect(nonAdminOptions.map((o) => o.value)).toEqual(["ko_KR", "en_US", "zh_CN"]);
    });

    it("includes debug option when isSysAdmin is true", () => {
      const adminOptions = getAvailableLocaleOptions(true);
      expect(adminOptions).toHaveLength(4);
      expect(adminOptions.map((o) => o.value)).toEqual(["ko_KR", "en_US", "zh_CN", "debug"]);
      expect(adminOptions).toContainEqual(debugLocaleOption);
      expect(debugLocaleOption).toEqual({ value: "debug", label: "debug" });
    });
  });

  describe("resolveClientLocale with debug mode (debug needs a server-confirmed ADMIN role)", () => {
    it("resolves to debug when the locale cookie is debug and the staff role is ADMIN", () => {
      expect(resolveClientLocale({ cookieLocale: "debug", staffRole: "ADMIN", languages: ["en-US"] })).toBe("debug");
    });

    it("rejects debug and falls back when the staff member is NOT an admin (e.g. MODERATOR)", () => {
      expect(resolveClientLocale({ cookieLocale: "debug", staffRole: "MODERATOR", languages: [] })).toBe("ko_KR");
    });

    it("rejects debug and falls back to the browser languages or the default when unauthenticated", () => {
      expect(resolveClientLocale({ cookieLocale: "debug", staffRole: null, languages: ["en-US", "en"] })).toBe("en_US");
      expect(resolveClientLocale({ cookieLocale: "debug", languages: [] })).toBe("ko_KR");
    });
  });
  describe("bbb Korea Interpretation Helpline & Dynamic i18n Keys", () => {
    it("translates bbb Korea hotline keys across all supported locales", () => {
      expect(translate("ko_KR", "resources.hotlineTitleBbb")).toContain("bbb Korea");
      expect(translate("en_US", "resources.hotlineTitleBbb")).toContain("bbb Korea Interpretation Helpline");
      expect(translate("zh_CN", "resources.hotlineTitleBbb")).toContain("bbb Korea");
      expect(translate("debug", "resources.hotlineTitleBbb")).toBe("resources.hotlineTitleBbb");
    });

    it("translates newly extracted aria and placeholder keys across locales", () => {
      expect(translate("ko_KR", "onboarding.restoreInputAriaLabel")).toBe("편지함 열쇠 뒷자리");
      expect(translate("en_US", "onboarding.restoreInputAriaLabel")).toBe("Last part of the letterbox key");
      expect(translate("zh_CN", "onboarding.restoreInputAriaLabel")).toBe("信箱钥匙后半部分");

      expect(translate("ko_KR", "admin.settingsAiBedrockModelPlaceholder")).toContain("추론 프로필 ID");
      expect(translate("en_US", "admin.settingsAiBedrockModelPlaceholder")).toContain("inference profile ID");
      expect(translate("zh_CN", "admin.settingsAiBedrockModelPlaceholder")).toContain("推理配置文件 ID");
    });
  });
});

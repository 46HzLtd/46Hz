// The separate consent to the processing of sensitive information (compliance P10): its version, the live retention
// months it states, and the copy the three locales carry for it.
import { describe, expect, it } from "vitest";
import type { PublicConfig } from "@/lib/api/types.gen";
import { OnboardAgeRangeValues } from "@/lib/api/types.gen";
import { CONSENT_VERSION_KEY, consentRetention, consentVersion } from "@/lib/consent";
import { locales, translate } from "@/lib/i18n";

const config = (privacy: unknown): PublicConfig => ({ privacy }) as unknown as PublicConfig;

/** The `{placeholders}` of a template, sorted. */
function placeholders(template: string): string[] {
  return [...new Set([...template.matchAll(/\{(\w+)\}/g)].map((match) => match[1]))].sort();
}

describe("consent version", () => {
  it("is the same wording version in every locale, in the shape hz-server accepts", () => {
    const versions = locales.map((locale) => consentVersion(locale));
    expect(new Set(versions).size).toBe(1);
    expect(versions[0]).not.toBe(CONSENT_VERSION_KEY);
    // 1 to 32 ASCII letters, digits, `.`, `-` or `_` (`hz_core::is_valid_consent_version`).
    expect(versions[0]).toMatch(/^[A-Za-z0-9._-]{1,32}$/);
  });

  it("is never the key itself in the debug locale", () => {
    expect(translate("debug", CONSENT_VERSION_KEY)).toBe(CONSENT_VERSION_KEY);
    expect(consentVersion("debug")).toBe(consentVersion("ko_KR"));
  });
});

describe("consent retention", () => {
  it("is unknown until /config/public answered with both months", () => {
    expect(consentRetention(null)).toBeNull();
    expect(consentRetention(undefined)).toBeNull();
    expect(consentRetention(config(undefined))).toBeNull();
    // A server from before the retention tiers publishes no troubling months.
    expect(consentRetention(config({ originRetentionMonths: 3 }))).toBeNull();
    expect(consentRetention(config({ originRetentionMonths: 3, troublingRetentionMonths: null }))).toBeNull();
    expect(consentRetention(config({ troublingRetentionMonths: 12 }))).toBeNull();
    expect(consentRetention(config({ originRetentionMonths: 0, troublingRetentionMonths: 12 }))).toBeNull();
    expect(consentRetention(config({ originRetentionMonths: 3, troublingRetentionMonths: Number.NaN }))).toBeNull();
    expect(consentRetention(config({ originRetentionMonths: "3", troublingRetentionMonths: "12" }))).toBeNull();
  });

  it("states the server's live months", () => {
    expect(consentRetention(config({ originRetentionMonths: 6, troublingRetentionMonths: 24 }))).toEqual({
      originMonths: "6",
      troublingMonths: "24"
    });
  });
});

describe("consent and under-14 copy", () => {
  it("states the retention months only through placeholders", () => {
    for (const locale of locales) {
      for (const key of ["onboarding.consentRetention", "records.retentionNote"]) {
        const template = translate(locale, key);
        expect(placeholders(template), `${locale} ${key}`).toEqual(["originMonths", "troublingMonths"]);
        expect(template.replace(/\{\w+\}/g, ""), `${locale} ${key}`).not.toMatch(/\d/);
      }
    }
    const filled = translate("en_US", "onboarding.consentRetention", { originMonths: "6", troublingMonths: "24" });
    expect(filled).toContain("6 months");
    expect(filled).toContain("24 months");
    expect(filled).not.toMatch(/\{\w+\}/);
  });

  it("has every part of the consent in every locale: purpose, items, retention, the right to refuse", () => {
    const keys = [
      "onboarding.consentTitle",
      "onboarding.consentIntro",
      "onboarding.consentPurposeLabel",
      "onboarding.consentPurpose",
      "onboarding.consentItemsLabel",
      "onboarding.consentItems",
      "onboarding.consentRetentionLabel",
      "onboarding.consentRetention",
      "onboarding.consentProvideLabel",
      "onboarding.consentProvide",
      "onboarding.consentRefuseLabel",
      "onboarding.consentRefuse",
      "onboarding.consentCheckbox",
      "onboarding.consentRequired",
      "onboarding.consentLoading",
      "onboarding.consentUnavailable",
      "onboarding.under14Title",
      "onboarding.under14Body",
      "onboarding.under14Youth",
      "onboarding.under14Support",
      "onboarding.under14NoAccount",
      "onboarding.under14RetryAt",
      "error.UNDER_14"
    ];
    for (const locale of locales) {
      for (const key of keys) {
        const text = translate(locale, key);
        expect(text, `${locale} ${key}`).not.toBe(key);
        expect(text.trim().length, `${locale} ${key}`).toBeGreaterThan(0);
      }
      expect(placeholders(translate(locale, "onboarding.under14RetryAt")), locale).toEqual(["time"]);
    }
  });

  it("labels the three age choices, the Korean ones in the same style", () => {
    expect(OnboardAgeRangeValues).toEqual(["UNDER_14", "UNDER_18", "ADULT"]);
    expect(translate("ko_KR", "age.under14")).toBe("14세 미만");
    expect(translate("ko_KR", "age.under18")).toBe("18세 미만");
    expect(translate("ko_KR", "age.adult")).toBe("18세 이상");
    expect(translate("en_US", "age.under14")).toBe("Under 14");
    expect(translate("zh_CN", "age.under14")).toBe("未满 14 岁");
  });
});

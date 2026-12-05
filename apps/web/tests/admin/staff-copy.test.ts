import { describe, expect, it } from "vitest";
import { characterCount, fieldErrorCode } from "@/components/staff-form-fields";
import { ApiError } from "@/lib/api/client";
import { locales, translate } from "@/lib/i18n";

describe("staff account copy", () => {
  it("states bounds, names and times only through placeholders", () => {
    const expected: Record<string, string[]> = {
      "admin.staffLoginIdHint": ["max", "min"],
      "admin.staffDisplayNameHint": ["max", "min"],
      "admin.staffDisplayNameInvalid": ["max", "min"],
      "admin.accountSessionEnds": ["time"],
      "admin.signedInAs": ["displayName", "loginId"],
      "admin.staffPassphraseTitle": ["loginId"],
      "admin.staffEnrollmentExpires": ["time"]
    };
    for (const locale of locales) {
      for (const [key, names] of Object.entries(expected)) {
        const template = translate(locale, key);
        const placeholders = [...new Set([...template.matchAll(/\{(\w+)\}/g)].map((match) => match[1]))].sort();
        expect(placeholders, `${locale} ${key}`).toEqual(names);
        expect(template.replace(/\{\w+\}/g, ""), `${locale} ${key}: a number by hand`).not.toMatch(/\d/);
      }
      // Credential and passphrase copy states no configurable number (days, counts) by hand.
      for (const key of [
        "error.INVALID_CREDENTIALS",
        "error.ENROLLMENT_EXPIRED",
        "admin.loginPassphraseHint",
        "admin.staffPassphraseBody",
        "admin.accountPassphraseDesc",
        "admin.accountPassphraseCurrentHint",
        "admin.accountPassphraseRotatedBody",
        "admin.accountPassphraseRotatedWarning"
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/\d/);
      }
      // Staff copy uses 운영진 / 工作人员 rather than 직원 / 员工 / employee.
      for (const key of [
        "admin.loginSubtitle",
        "admin.accountSubtitle",
        "admin.accountPassphraseDesc",
        "admin.settingsStaffEnrollmentDaysLabel",
        "admin.settingsStaffEnrollmentDaysDesc",
        "privacy.securityStaff"
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/직원|员工|employee/i);
      }
      // Nothing speaks of passkeys or authenticator codes any more: staff sign in with three words.
      for (const key of [
        "admin.loginSubtitle",
        "admin.accountSubtitle",
        "admin.staffSelfNote",
        "admin.staffResetConfirm",
        "license.libEffWordlistDesc",
        "privacy.securityStaff"
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/passkey|authenticator|패스키|인증 앱|通行密钥|验证器/i);
      }
    }
  });

  it("maps the server's field codes", () => {
    const refused = new ApiError(422, "VALIDATION_FAILED", [{ field: "currentPassphrase", code: "type" }]);
    expect(fieldErrorCode(refused, "currentPassphrase")).toBe("type");
    expect(fieldErrorCode(refused, "passphrase")).toBeNull();
    expect(fieldErrorCode(new ApiError(401, "UNAUTHENTICATED"), "currentPassphrase")).toBeNull();
  });

  it("counts characters as the server does, not UTF-16 units", () => {
    expect(characterCount("단어")).toBe(2);
    expect(characterCount("🔑🔑")).toBe(2);
  });
});

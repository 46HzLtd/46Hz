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
      "admin.enrollReadyFor": ["displayName", "loginId"],
      "admin.accountPasskeysUsage": ["count", "max"],
      "admin.passkeyNicknameHint": ["max", "min"],
      "admin.passkeyCreated": ["time"],
      "admin.passkeyLastUsed": ["time"],
      "admin.passkeyRemoveConfirm": ["name"],
      "admin.passkeyDefaultNickname": ["number"],
      "admin.staffEnrollmentExpires": ["time"],
      "admin.staffPasskeysBadge": ["count"],
      "admin.staffPasskeysTitle": ["name"],
      "admin.staffPasskeyRemoveAria": ["passkey"],
      "admin.staffPasskeyRemoveConfirm": ["name", "passkey"]
    };
    for (const locale of locales) {
      for (const [key, names] of Object.entries(expected)) {
        const template = translate(locale, key);
        const placeholders = [...new Set([...template.matchAll(/\{(\w+)\}/g)].map((match) => match[1]))].sort();
        expect(placeholders, `${locale} ${key}`).toEqual(names);
        expect(template.replace(/\{\w+\}/g, ""), `${locale} ${key}: a number by hand`).not.toMatch(/\d/);
      }
      // Credential, passkey and enrollment copy states no configurable number (days, counts) by hand.
      for (const key of [
        "error.INVALID_CREDENTIALS",
        "error.ENROLLMENT_EXPIRED",
        "error.PASSKEY_LIMIT_REACHED",
        "error.LAST_PASSKEY",
        "admin.loginPassphraseHint",
        "admin.passkeySignInHint",
        "admin.enrollDesc",
        "admin.passkeyAddDesc",
        "admin.passkeyAddStepUp",
        "admin.passkeyAddCreateStep",
        "admin.passkeyLastNote",
        "admin.staffPassphraseBody",
        "admin.accountPasskeysDesc"
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/\d/);
      }
      // Staff copy uses 운영진 / 工作人员 rather than 직원 / 员工 / employee.
      for (const key of [
        "admin.loginSubtitle",
        "admin.enrollDesc",
        "admin.passkeyUnsupported",
        "admin.settingsStaffEnrollmentDaysLabel",
        "admin.settingsStaffEnrollmentDaysDesc",
        "admin.settingsStaffPasskeysMaxDesc",
        "privacy.securityStaff"
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/직원|员工|employee/i);
      }
      // Nothing speaks of sign-in words or authenticator codes any more: the words only enroll a passkey.
      for (const key of ["admin.loginSubtitle", "admin.accountSubtitle", "admin.staffSelfNote", "admin.staffResetConfirm", "license.libEffWordlistDesc"]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/sign-in words|authenticator|로그인 단어|인증 앱|登录词语|验证器/i);
      }
    }
  });

  it("maps the server's field codes", () => {
    const refused = new ApiError(422, "VALIDATION_FAILED", [{ field: "nickname", code: "length_1_40" }]);
    expect(fieldErrorCode(refused, "nickname")).toBe("length_1_40");
    expect(fieldErrorCode(refused, "passphrase")).toBeNull();
    expect(fieldErrorCode(new ApiError(401, "UNAUTHENTICATED"), "nickname")).toBeNull();
  });

  it("counts characters as the server does, not UTF-16 units", () => {
    expect(characterCount("단어")).toBe(2);
    expect(characterCount("🔑🔑")).toBe(2);
  });
});

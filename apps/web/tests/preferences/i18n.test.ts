import { describe, expect, it } from "vitest";
import {
  createTranslator,
  defaultLocale,
  formatTag,
  formatToneFlag,
  localeOptions,
  normalizeLocale,
  resolveLocaleFromAcceptLanguage,
  translate
} from "@/lib/i18n";
import { dictionaries } from "@/locales";

describe("i18n preferences", () => {
  it("defaults to ko_KR and normalizes supported app locales with fallback", () => {
    expect(defaultLocale).toBe("ko_KR");
    expect(normalizeLocale("ko_KR")).toBe("ko_KR");
    expect(normalizeLocale("zh_CN")).toBe("zh_CN");
    expect(normalizeLocale("en_US")).toBe("en_US");
    expect(normalizeLocale("es")).toBe("ko_KR");
  });

  it("exposes supported locale options with Korean first", () => {
    expect(localeOptions.map((option) => option.value)).toEqual([
      "ko_KR",
      "en_US",
      "zh_CN"
    ]);
  });

  it("translates known keys across languages", () => {
    expect(translate("ko_KR", "nav.write")).toBe("쓰기");
    expect(translate("zh_CN", "theme.dark")).toBe("纯深色");
    expect(translate("zh_CN", "unknown.key")).toBe("unknown.key");
    expect(translate("ko_KR", "age.adult")).toBe("18세 이상");
    expect(translate("ko_KR", "age.under18")).toBe("18세 미만");
    expect(translate("en_US", "age.adult")).toBe("18+");
    expect(translate("en_US", "age.under18")).toBe("Under 18");
  });

  it("localizes emotion tags, situation tags, and AI tone flags across ko_KR, en_US, and zh_CN", () => {
    const tKo = createTranslator("ko_KR");
    const tEn = createTranslator("en_US");
    const tZh = createTranslator("zh_CN");

    expect(formatTag("lonely", tKo)).toBe("외로움");
    expect(formatTag("overwhelmed", tKo)).toBe("버거움·번아웃");
    expect(formatTag("work", tKo)).toBe("직장·일");
    expect(formatTag("seeking-comfort", tKo)).toBe("위로가필요한");

    expect(formatTag("lonely", tEn)).toBe("lonely");
    expect(formatTag("life", tEn)).toBe("daily life");
    expect(formatTag("lonely", tZh)).toBe("孤独");
    expect(formatTag("work", tZh)).toBe("工作");

    expect(formatToneFlag("judgmental", tKo)).toBe("단정적·지시적 표현");
    expect(formatToneFlag("too_advice_heavy", tKo)).toBe("과도한 조언 위주");
    expect(formatToneFlag("judgmental", tEn)).toBe("judgmental tone");
    expect(formatToneFlag("judgmental", tZh)).toBe("评判性表达");
  });

  it("verifies Zetin branding and clear warm claiming keys across locales without shadowban ambiguity", () => {
    // The hero names the service once, in the badge above the h1: the live brand name, and in Korean its reading
    // beside it when the operator states one. No name is written into the text itself.
    const brand = { brand: "Zetin" };
    expect(translate("en_US", "home.schumannBadge", brand)).toBe("Zetin");
    expect(translate("zh_CN", "home.schumannBadge", brand)).toBe("Zetin");
    expect(translate("ko_KR", "home.schumannBadge", brand)).toBe("Zetin");
    expect(translate("ko_KR", "home.schumannBadgeReading", { ...brand, reading: "제틴" })).toBe("Zetin(제틴)");
    for (const dictionary of Object.values(dictionaries)) {
      for (const [key, value] of Object.entries(dictionary)) {
        expect(value, key).not.toMatch(/Zetin|제틴/);
      }
    }
    // Korean copy never puts a particle that depends on the name's last sound right after the name.
    for (const [key, value] of Object.entries(dictionaries.ko_KR)) {
      expect(value, key).not.toMatch(/\{brand\}(은|는|이|가|을|를|과|와|로|으로)(?![가-힣])/);
    }

    // Warm, non-shadowban copy
    expect(translate("zh_CN", "reply.alreadyRepliedTitle")).toBe("您已经送出过温暖的回信了");
    expect(translate("ko_KR", "reply.alreadyRepliedTitle")).toBe("이미 따뜻한 답장을 보내셨어요");
    expect(translate("en_US", "reply.alreadyRepliedTitle")).toBe("You have already replied to this letter");

    expect(translate("ko_KR", "reply.reservedByOtherTitle")).toBe("다른 사람이 이 편지에 답장을 쓰고 있어요");
    expect(translate("zh_CN", "reply.reservedByOtherTitle")).toBe("另一个人正在给这封信写回信");
    expect(translate("en_US", "reply.reservedByOtherTitle")).toBe("Someone else is replying to this letter");
  });

  it("ensures zero untranslated keys across all 3 supported languages", () => {
    const keysToCheck = [
      "write.counter",
      "write.sparks",
      "write.privacyAssurance",
      "write.peacePacing",
      "reply.counter",
      "reply.draftEncouragement",
      "reply.aiHint",
      "reply.coachEditableNote",
      "resonance.expandNote",
      "review.supportNoticeTitle",
      "review.directlyEditable",
      "review.supportConnected",
      "review.moderationNotice",
      "letter.backToInbox",
      "letter.peerReplyTitle",
      "letter.replyFeedbackTitle",
      "settings.profileTitle",
      "settings.subtitle",
      "onboarding.startSession",
      "reply.poolTitle",
      "home.schumannBadge",
      "home.browseLetters",
      "home.pillar1Title",
      "home.pillar1Desc",
      "home.pillar2Title",
      "home.pillar2Desc",
      "home.pillar3Title",
      "home.pillar3Desc",
      "home.stepsSubtitle",
      "home.step1Desc",
      "home.step2Desc",
      "home.step3Desc",
      "home.step4Desc",
      "home.crisisTitle",
      "home.crisisDesc",
      "home.crisisButton",
      "shell.skipToContent",
      "shell.tagline",
      "shell.footerDesc",
      "shell.crisisLink",
      "write.prompt1",
      "write.prompt2",
      "write.prompt3",
      "write.prompt4",
      "reply.writingPaceNote",
      "review.aiDraftNotice",
      "resources.helplineBadge",
      "resources.title",
      "resources.intro",
      "resources.highRiskNotice",
      "resources.website",
      "resources.empty",
      "resonance.capBadge",
      "resonance.frequencySubtitle",
      "resonance.progressAria",
      "resonance.seventhBadge",
      "common.copy",
      "common.copied",
      "common.errorTitle",
      "common.returnHome",
      "admin.navMetrics",
      "admin.navLetters",
      "admin.navReplies",
      "admin.navReports",
      "admin.navUsers",
      "admin.navResources",
      "admin.navCompliance",
      "admin.navLog",
      "admin.adminOnlyBadge",
      "admin.staffAccessTitle",
      "admin.loginSubtitle",
      "admin.loginIdLabel",
      "admin.loginPassphraseLabel",
      "admin.loginPassphraseHint",
      "admin.passkeySignIn",
      "admin.passkeySignInHint",
      "admin.passkeyUnsupported",
      "admin.passkeyInsecureContext",
      "admin.passkeyCancelled",
      "admin.enrollTitle",
      "admin.enrollCreate",
      "admin.rateLimited",
      "admin.signedInAs",
      "admin.navStaff",
      "admin.navAccount",
      "admin.accountCreatedLabel",
      "admin.accountTitle",
      "admin.accountPasskeysTitle",
      "admin.passkeyAdd",
      "admin.passkeyLastNote",
      "admin.staffTitle",
      "admin.staffNeedsResetBadge",
      "admin.staffPassphraseBody",
      "admin.staffPassphraseWarning",
      "error.INVALID_CREDENTIALS",
      "error.ENROLLMENT_EXPIRED",
      "error.PASSKEY_REFUSED",
      "error.LAST_PASSKEY",
      "admin.staffEnrollmentPendingBadge",
      "admin.dashboardTitle",
      "admin.dashboardSubtitle",
      "admin.roleBadge",
      "admin.logout",
      "letter.delete",
      "letter.deleteConfirmTitle",
      "letter.deleteConfirmDesc",
      "letter.deleteConfirmButton",
      "letter.deleteSuccess",
      "letter.submitSuccess",
      "letter.viewModeAria",
      "letter.viewProcessed",
      "letter.viewRaw",
      "letter.viewComparison",
      "letter.rawDraftBadge",
      "letter.processedBadge",
      "letter.copyRaw",
      "letter.restoreRaw",
      "letter.restoredNotice",
      "review.comparisonTitle",
      "review.tabProcessed",
      "review.tabRaw",
      "review.tabComparison",
      "review.rawNotice",
      "review.comparisonHint",
      "review.editInEditor",
      "write.privacyAssuranceBadge",
      "comment.title",
      "comment.subtitle",
      "comment.badge",
      "comment.add",
      "comment.commentOnSelection",
      "comment.selectedQuote",
      "comment.quotePlaceholder",
      "comment.contentLabel",
      "comment.placeholder",
      "comment.submit",
      "comment.emptyTitle",
      "comment.emptyBody",
      "comment.delete",
      "resources.exitSlogan",
      "letter.changeDesiredReplyType",
      "settings.regenerateMigrationCode",
      "resources.exitStep1Title",
      "resources.exitStep1Desc",
      "resources.exitStep2Title",
      "resources.exitStep2Desc",
      "resources.exitStep3Title",
      "resources.exitStep3Desc",
      "resources.exitBreathStart",
      "resources.exitBreathStop",
      "resources.exitBreathPrompt",
      "resources.directoryTitle",
      "nav.home",
      "nav.mainAriaLabel",
      "nav.mobileAriaLabel",
      "nav.actionsAriaLabel",
      "shell.footerComplianceBadge",
      "home.resonanceCapSuffix",
      "home.philosophyAriaLabel",
      "home.slowLoopBadge",
      "home.stepBadge",
      "common.errorFallback",
      "common.globalErrorTitle",
      "common.globalErrorDesc",
      "common.loadingAria",
      "common.loadingLettersSrOnly",
      "common.processingSrOnly",
      "notfound.badge",
      "resonance.harmonicNodeTitle",
      "reply.errorTooShort",
      "reply.errorTooLong",
      "reply.errorNotAvailable",
      "reply.errorAlreadyReplied",
      "reply.errorResonanceFull",
      "reply.errorLockedByOther",
      "resources.exitBreathPattern",
      "resources.exitGuideAria",
      "resources.exitPrimaryBadge",
      "resources.quickCallCN",
      "resources.quickCall1393",
      "resources.regionKR",
      "resources.regionCN",
      "resources.hotlineTitle109",
      "resources.hotlineTitle1393",
      "resources.hotlineTitle1577",
      "resources.hotlineTitle1388",
      "resources.hotlineTitleCN400",
      "resources.hotlineTitleCN12355",
      "resources.hotlineTitleCN800",
      "admin.settingsValidationError",
      "admin.settingsSecBrandTitle",
      "admin.settingsSecResonanceTitle",
      "admin.settingsSecI18nTitle",
      "admin.settingsChinaSupportTitle",
      "admin.settingsSecSecurityTitle",
      "admin.settingsSecAiTitle",
      "admin.settingsSyncNote"
    ];

    for (const key of keysToCheck) {
      const ko = translate("ko_KR", key);
      const en = translate("en_US", key);
      const zh = translate("zh_CN", key);

      expect(ko).not.toBe(key);
      expect(en).not.toBe(key);
      expect(zh).not.toBe(key);

      expect(ko.length).toBeGreaterThan(0);
      expect(en.length).toBeGreaterThan(0);
      expect(zh.length).toBeGreaterThan(0);
    }

    expect(translate("ko_KR", "resources.title")).toBe("EXIT: 지원 정보");
    expect(translate("en_US", "resources.title")).toBe("EXIT: Support Resources");
    expect(translate("zh_CN", "resources.title")).toBe("EXIT：援助信息");

    // Dynamic interpolation check
    expect(translate("ko_KR", "write.counter", { current: "25", min: "40" })).toBe("25 / 40자 이상");
    expect(translate("en_US", "write.counter", { current: "25", min: "40" })).toBe("25 / min 40 chars");
    expect(translate("zh_CN", "write.counter", { current: "25", min: "40" })).toBe("25 / 最少40字");

    expect(
      translate("ko_KR", "resonance.progressAria", { current: "3", max: "7" })
    ).toBe("답장 7통 중 3통이 도착했어요.");
    expect(
      translate("en_US", "resonance.progressAria", { current: "3", max: "7" })
    ).toBe("3 of 7 replies received");
    expect(
      translate("zh_CN", "resonance.progressAria", { current: "3", max: "7" })
    ).toBe("已收到 3 / 7 封回信");
  });

  it("states the reply caps, the claim lease and the reply length bounds only through placeholders", () => {
    // Filled from /config/public ({defaultMaxReplies}, {expandedMaxReplies}, {leaseDurationMinutes}, and replyMin and
    // replyMax as {min} and {max} in the reply errors) or from the letter's own cap ({max}, as in resonance.meterLabel).
    const expected: Record<string, string[]> = {
      "home.pillar1Desc": ["defaultMaxReplies"],
      "home.pillar2Desc": ["leaseDurationMinutes"],
      "home.pillar2Title": ["leaseDurationMinutes"],
      "home.step4Desc": ["leaseDurationMinutes"],
      "reply.errorTooLong": ["max"],
      "reply.errorTooShort": ["min"],
      "resonance.capBadge": ["max"],
      "resonance.defaultDesc": ["expandedMaxReplies", "max"],
      "resonance.expandButton": ["expandedMaxReplies"],
      "resonance.expandNote": ["expandedMaxReplies", "max"],
      "resonance.expandedBadge": ["max"],
      "resonance.expandedDesc": ["max"],
      "resonance.schumannNote": ["defaultMaxReplies"],
      "resonance.seventhBadge": ["max"],
      "shell.footerDesc": ["defaultMaxReplies"]
    };
    // No factory cap, lease or length bound is written into the text.
    for (const locale of ["ko_KR", "en_US", "zh_CN"] as const) {
      for (const [key, names] of Object.entries(expected)) {
        const template = translate(locale, key);
        const placeholders = [...new Set([...template.matchAll(/\{(\w+)\}/g)].map((match) => match[1]))].sort();
        expect(placeholders, `${locale} ${key}`).toEqual(names);
        expect(template.replace(/\{\w+\}/g, ""), `${locale} ${key}`).not.toMatch(
          /(?<![\d.])(7|15|20|3000)(?![\d.])/
        );
      }
    }
    // The home pillar title says what the cap does, whatever the configured cap.
    expect(translate("ko_KR", "home.pillar1Title")).toBe("답장이 넘치지 않게");
    expect(translate("en_US", "home.pillar1Title")).toBe("No flood of replies");
    expect(translate("zh_CN", "home.pillar1Title")).toBe("不会被回信淹没");
    expect(translate("ko_KR", "shell.footerDesc")).toContain("편지와 답장은 운영진이 먼저 읽어요");
    expect(translate("en_US", "shell.footerDesc")).toContain("staff read every letter and every reply first");
    expect(translate("zh_CN", "shell.footerDesc")).toContain("每封信和每封回信都先由工作人员读过");
    expect(translate("en_US", "resonance.schumannNote", { defaultMaxReplies: "5" })).toContain(
      "each letter receives up to 5 by default"
    );
  });

  it("states configurable numbers in English without '1 days' or 'a 8-minute'", () => {
    // Admins can set caps and leases to 1 (the origin retention to 3 months at least), and the delivery note rounds up to
    // at least 1 minute.
    const keys = [
      "home.pillar1Desc",
      "home.pillar2Desc",
      "home.pillar3Desc",
      "home.step4Desc",
      "reply.reservedByOtherDesc",
      "resonance.defaultDesc",
      "resonance.schumannNote",
      "review.deliveryDelayNote",
      "shell.footerDesc"
    ];
    for (const n of ["1", "8", "11"]) {
      const values = { defaultMaxReplies: n, leaseDurationMinutes: n, originRetentionMonths: n, minutes: n, max: n, expandedMaxReplies: "15" };
      for (const key of keys) {
        const text = translate("en_US", key, values);
        expect(text, `${key} with ${n}`).not.toMatch(/\b1 (days|minutes|replies|harmonic replies|resonant replies|resonance replies)\b/);
        expect(text, `${key} with ${n}`).not.toMatch(/\ba (8|11)\b/);
      }
    }
  });

  it("never presents 46Hz or the Schumann resonance as a feature, nor Zetin as a slow letterbox", () => {
    // 46Hz is only the software's name (its name story lives on 46hz.kr); the home page, the shell and the reply meter
    // say what the service does in plain words.
    const forbidden = /46Hz|슈만|Schumann|舒曼|谐波|共振|harmonic|느린 (마음 )?편지함|slow letterbox|慢速/i;
    for (const [locale, dictionary] of Object.entries(dictionaries)) {
      for (const [key, value] of Object.entries(dictionary)) {
        if (!/^(home|shell|resonance)\./.test(key)) continue;
        expect(value, `${locale} ${key}`).not.toMatch(forbidden);
      }
    }
  });

  it("localizes license info link, NAVER font copyright notices, AGPLv3 summary, and open-source library descriptions across all locales", () => {
    expect(translate("ko_KR", "shell.licenseLink")).toBe("라이선스 정보");
    expect(translate("en_US", "shell.licenseLink")).toBe("License Info");
    expect(translate("zh_CN", "shell.licenseLink")).toBe("许可证信息");

    expect(translate("ko_KR", "license.fontSectionTitle")).toBe("네이버 글꼴 저작권 안내");
    expect(translate("ko_KR", "license.fontNoticeP1")).toContain("네이버와 네이버 문화재단");
    expect(translate("en_US", "license.fontNoticeP1")).toContain("NAVER Cultural Foundation");
    expect(translate("zh_CN", "license.fontNoticeP1")).toContain("NAVER 文化财团");

    expect(translate("ko_KR", "license.agplSectionTitle")).toContain("GNU AGPLv3");
    expect(translate("en_US", "license.agplSectionTitle")).toContain("GNU AGPLv3");
    expect(translate("zh_CN", "license.agplSectionTitle")).toContain("GNU AGPLv3");
  });
  it("resolves browser Accept-Language with Korean, English (any region), and Chinese priority", () => {
    // 1. Korean 1st priority
    expect(resolveLocaleFromAcceptLanguage("ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7")).toBe("ko_KR");
    expect(resolveLocaleFromAcceptLanguage("ko")).toBe("ko_KR");
    expect(resolveLocaleFromAcceptLanguage("ko-KP")).toBe("ko_KR");

    // 2. English 1st priority (region-agnostic)
    expect(resolveLocaleFromAcceptLanguage("en-US,en;q=0.9,ko-KR;q=0.8")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("en-GB,en;q=0.8")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("en-CA")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("en-AU,en;q=0.9")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("en")).toBe("en_US");

    // 3. Chinese 1st priority
    expect(resolveLocaleFromAcceptLanguage("zh-CN,zh;q=0.9,en;q=0.8")).toBe("zh_CN");
    expect(resolveLocaleFromAcceptLanguage("zh-TW,zh;q=0.9")).toBe("zh_CN");
    expect(resolveLocaleFromAcceptLanguage("zh-HK")).toBe("zh_CN");
    expect(resolveLocaleFromAcceptLanguage("zh")).toBe("zh_CN");

    // 4. Weighted q-values where non-Korean has highest q
    expect(resolveLocaleFromAcceptLanguage("ko-KR;q=0.6, en-US;q=0.9")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("ko-KR;q=0.5, zh-CN;q=0.8, en-US;q=0.7")).toBe("zh_CN");

    // 5. Unsupported 1st priority falls back in user preference order
    expect(resolveLocaleFromAcceptLanguage("ja-JP, ja;q=0.9, en-US;q=0.8, ko-KR;q=0.5")).toBe("en_US");
    expect(resolveLocaleFromAcceptLanguage("ja-JP, ja;q=0.9, zh-CN;q=0.8, en-US;q=0.5")).toBe("zh_CN");
    expect(resolveLocaleFromAcceptLanguage("fr-FR, de;q=0.8")).toBe("ko_KR");

    // 6. Null, undefined, empty fallbacks
    expect(resolveLocaleFromAcceptLanguage("")).toBe("ko_KR");
    expect(resolveLocaleFromAcceptLanguage(null)).toBe("ko_KR");
    expect(resolveLocaleFromAcceptLanguage(undefined)).toBe("ko_KR");
    expect(resolveLocaleFromAcceptLanguage("*;q=0.1")).toBe("ko_KR");
  });
});

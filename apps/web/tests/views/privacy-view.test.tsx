// @vitest-environment jsdom
// The 24-article privacy policy: every sentence from shared/locales, every number and company fact from the
// server's live settings (`GET /config/public`), and nothing stated before the server said it.
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/privacy"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));

import { PrivacyView, formatPolicyDate, missingLiveNumbers, privacyFacts } from "@/components/views/PrivacyView";
import { ApiError } from "@/lib/api/client";
import { getPublicConfig } from "@/lib/api/endpoints";
import type { PublicConfig } from "@/lib/api/types.gen";
import { BUILD_DEFAULTS } from "@/lib/config/defaults";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { PREFERENCE_COOKIE_MAX_AGE } from "@/lib/preferences-client";
import { UNDER14_HOLD_HOURS } from "@/lib/under14";

/** Numbers unlike every factory value, so each one visibly comes from `/config/public`. */
const PRIVACY = {
  originRetentionMonths: 5,
  troublingRetentionMonths: 18,
  staffAccessLogRetentionMonths: 30,
  draftRetentionDays: 9,
  expiredMailboxLetterDays: 222,
  mailboxRetentionMonths: 17,
  moderationLogRetentionMonths: 41,
  backupRetentionDays: 21,
  preservationHoldDays: 45,
  preservationExtensionDays: 25,
  staffCodeAlone: true,
  staffCodeBanDays: 33,
  retentionAppealContact: "appeal@46hz.example",
  operatorName: "46Hz LLC",
  officerName: "The representative",
  contact: "privacy@46hz.example",
  aiProcessorName: "Example AI Co. (ai@example.com)",
  aiProcessingRegion: "DOMESTIC",
  policyEffectiveDate: "2026-12-01"
};

function config(privacy: Record<string, unknown> = PRIVACY, ai: Record<string, unknown> = { enabled: true }): PublicConfig {
  return {
    session: { cookieMaxAgeDays: 97, migrationCodePrefix: "46HZ-" },
    ai: { replyCoach: true, resonanceMatch: true, writingSparks: true, ...ai },
    privacy
  } as unknown as PublicConfig;
}

const LIVE = config();
const NUMBERS = {
  cookieDays: "97",
  originMonths: "5",
  troublingMonths: "18",
  staffLogMonths: "30",
  staffCodeDays: "33",
  draftDays: "9",
  expiredMailboxDays: "222",
  mailboxMonths: "17",
  reviewLogMonths: "41",
  backupDays: "21",
  holdDays: "45",
  extensionDays: "25"
};
const UNFILLED = /\{[A-Za-z0-9_]+\}/;

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

/** Renders the policy; `live` chooses what `/config/public` does (`none`: no provider, so it never answers). */
async function render({ live = LIVE, locale = "en_US" }: { live?: PublicConfig | "none" | "failing"; locale?: StandardLocale } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (live === "failing") vi.mocked(getPublicConfig).mockRejectedValue(new ApiError(0, "INTERNAL"));
  else if (live !== "none") vi.mocked(getPublicConfig).mockResolvedValue(live);
  const tree = (
    <I18nProvider locale={locale}>
      <PrivacyView />
    </I18nProvider>
  );
  await act(async () => {
    root?.render(live === "none" ? tree : <ConfigProvider>{tree}</ConfigProvider>);
  });
  await settle();
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

const text = () => container.textContent ?? "";
// `{brand}` reads the build's brand name: the fixtures below state no other.
const en = (key: string, values?: Record<string, string>) => translate("en_US", key, { brand: BUILD_DEFAULTS.brand.name, ...values });
const alerts = () => Array.from(container.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");
const sectionIds = () => Array.from(container.querySelectorAll("section[id]")).map((section) => section.id);

afterEach(() => {
  unmount();
  vi.clearAllMocks();
});

// These run first: the ConfigProvider keeps the last `/config/public` answer for the whole test file, so "no answer
// yet" can only be shown before another test has loaded one.
describe("privacy policy before /config/public answered", () => {
  it("shows all 24 static articles, states no live number and says the details are loading", async () => {
    await render({ live: "none" });
    const page = text();
    expect(sectionIds()).toHaveLength(24);
    for (const key of [
      "privacy.title",
      "privacy.subtitle",
      "privacy.aim",
      "privacy.loading",
      "privacy.purposeLead",
      "privacy.purposeService",
      "privacy.purposeNoTraining",
      "privacy.collectOriginWhen",
      "privacy.collectOriginSealed",
      "privacy.collectOriginClear",
      "privacy.collectSelfReported",
      "privacy.collectAddressNote",
      "privacy.collectDiagnosis",
      "privacy.collectContentCaution",
      "privacy.basisOrigin",
      "privacy.basisNoConsentNote",
      "privacy.childrenBody",
      "privacy.childrenTeens",
      "privacy.retentionContent",
      "privacy.retentionRegister",
      "privacy.destroyMethod",
      "privacy.provideCourt",
      "privacy.provideEmergency",
      "privacy.provideServer",
      "privacy.additionalBody",
      "privacy.aiLocalBody",
      "privacy.aiFailsafe",
      "privacy.aiSupervision",
      "privacy.overseasLoadingNote",
      "privacy.securitySeal",
      "privacy.provideNotice",
      "privacy.securityBreach",
      "privacy.sensitiveBody",
      "privacy.sensitiveVisibility",
      "privacy.pseudonymBody",
      "privacy.cookiesPurpose",
      "privacy.behavioralBody",
      "privacy.rightsList",
      "privacy.rightsSealed",
      "privacy.rightsProcess",
      "privacy.reviewAutomatedIntro",
      "privacy.reviewAll",
      "privacy.reviewMinors",
      "privacy.reviewFailsafe",
      "privacy.reviewTroubling",
      "privacy.officerDesc",
      "privacy.domesticRepBody",
      "privacy.remedyKopico",
      "privacy.fixedVideoBody",
      "privacy.mobileVideoBody",
      "privacy.voluntaryReceiptSeal",
      "privacy.changesBody"
    ]) {
      expect(page, key).toContain(en(key));
    }
    // Nothing that needs the server's settings: no retention numbers, no company facts, no AI region, no date.
    for (const key of ["privacy.retentionOrigin", "privacy.retentionTroubling", "privacy.collectDevice"]) {
      expect(page, key).not.toContain(en(key).split("{")[0]);
    }
    expect(page).not.toContain(en("privacy.notPublished"));
    expect(page).not.toContain(en("privacy.aiDomestic"));
    expect(page).not.toContain(en("privacy.aiWhat"));
    expect(page).not.toContain(en("privacy.overseasItems"));
    expect(page).not.toContain(en("privacy.overseasNoneDomestic"));
    expect(container.querySelector("time")).toBeNull();
    expect(page).not.toMatch(UNFILLED);
    // Loading is plain text, not announced; there is no failure to announce.
    expect(alerts()).toEqual([]);
  });

  it("says when the details could not be loaded and offers to try again", async () => {
    await render({ live: "failing" });
    expect(alerts()).toHaveLength(1);
    expect(alerts()[0]).toContain(en("privacy.loadError"));
    expect(text()).not.toContain(en("privacy.loading"));
    const retry = Array.from(container.querySelectorAll('button[type="button"]')).find(
      (button) => button.textContent === en("common.retry")
    ) as HTMLButtonElement | undefined;
    expect(retry).toBeDefined();

    vi.mocked(getPublicConfig).mockResolvedValue(LIVE);
    await act(async () => retry?.click());
    await settle();
    expect(alerts()).toEqual([]);
    expect(text()).toContain(en("privacy.retentionOrigin", { originMonths: "5" }));
  });
});

describe("privacy policy", () => {
  it("states every live number and company fact from /config/public, in every locale", async () => {
    for (const locale of locales) {
      await render({ locale });
      const page = text();
      const t = (key: string, values?: Record<string, string>) =>
        translate(locale, key, { brand: BUILD_DEFAULTS.brand.name, ...values });
      expect(sectionIds(), locale).toHaveLength(24);
      for (const [key, values] of [
        ["privacy.collectDevice", { cookieDays: NUMBERS.cookieDays }],
        ["privacy.retentionAccount", { cookieDays: NUMBERS.cookieDays, mailboxMonths: NUMBERS.mailboxMonths }],
        ["privacy.retentionOrigin", { originMonths: NUMBERS.originMonths }],
        ["privacy.retentionTroubling", { troublingMonths: NUMBERS.troublingMonths }],
        ["privacy.retentionSealedCopy", { troublingMonths: NUMBERS.troublingMonths }],
        ["privacy.retentionStaffLog", { staffLogMonths: NUMBERS.staffLogMonths }],
        ["privacy.collectAddressStaff", { staffCodeDays: NUMBERS.staffCodeDays }],
        ["privacy.securityStaffCode", {}],
        ["privacy.retentionReviewLog", { reviewLogMonths: NUMBERS.reviewLogMonths }],
        ["privacy.retentionDraft", { draftDays: NUMBERS.draftDays }],
        ["privacy.retentionExpiredMailbox", { expiredMailboxDays: NUMBERS.expiredMailboxDays }],
        ["privacy.retentionBackup", { backupDays: NUMBERS.backupDays }],
        ["privacy.retentionHold", { holdDays: NUMBERS.holdDays, extensionDays: NUMBERS.extensionDays }],
        ["privacy.provideNotice", {}],
        ["privacy.rightsObjection", { contact: "appeal@46hz.example" }],
        ["privacy.effectiveDate", { date: formatPolicyDate("2026-12-01", locale) }]
      ] as Array<[string, Record<string, string>]>) {
        expect(page, `${locale} ${key}`).toContain(t(key, values));
      }
      for (const value of ["46Hz LLC", "The representative", "privacy@46hz.example", "Example AI Co. (ai@example.com)"]) {
        expect(page, `${locale} ${value}`).toContain(value);
      }
      expect(page, locale).toContain(t("privacy.aiLocalBody"));
      expect(page, locale).toContain(t("privacy.aiWhat"));
      expect(page, locale).toContain(t("privacy.aiDomestic"));
      expect(page, locale).toContain(t("privacy.overseasNoneDomestic"));
      expect(page, locale).not.toContain(t("privacy.aiDisabled"));
      expect(page, locale).not.toContain(t("privacy.overseasItems"));
      expect(page, locale).not.toContain(t("privacy.rightsObjectionFallback"));
      expect(page, locale).not.toContain(t("privacy.notPublished"));
      expect(page, locale).not.toContain(t("privacy.loading"));
      // Never claim staff can read raw originals or raw unmasked letters are sent to external AI.
      expect(page, locale).not.toMatch(/staff can see the original|운영진은 안전 검토를 위해 원문을 볼 수|工作人员为了安全审核可以看到原文/);
      expect(page, locale).not.toMatch(/the original letter \(exactly as written\)|편지 원문\(쓴 그대로의 글\)/);
      expect(page, locale).not.toMatch(UNFILLED);
      expect(alerts(), locale).toEqual([]);
      unmount();
    }
  });

  it("dates the policy with a machine-readable effective date, in the header and under the changes", async () => {
    await render();
    const times = Array.from(container.querySelectorAll('time[datetime="2026-12-01"]'));
    expect(times).toHaveLength(2);
    expect(times[0].textContent).toBe(en("privacy.effectiveDate", { date: "December 1, 2026" }));
  });

  it("marks the four items processed without consent", async () => {
    await render();
    const badges = Array.from(container.querySelectorAll("#privacy-basis li span")).filter(
      (node) => node.textContent === en("privacy.noConsentBadge")
    );
    expect(badges).toHaveLength(4);
    const marked = badges.map((badge) => badge.closest("li")?.textContent?.replace(en("privacy.noConsentBadge"), ""));
    expect(marked).toEqual(["privacy.basisOrigin", "privacy.basisTroubling", "privacy.basisStaffLog", "privacy.basisProvide"].map((key) => en(key)));
  });

  it("publishes statutory cross-border transfer details in Article 10 when external AI runs abroad", async () => {
    await render({ live: config({ ...PRIVACY, aiProcessingRegion: "OVERSEAS", aiProcessingCountry: "United States" }) });
    const page = text();
    expect(page).toContain(en("privacy.aiOverseas", { country: "United States" }));
    expect(page).not.toContain(en("privacy.aiDomestic"));
    expect(page).not.toContain(en("privacy.overseasNoneDomestic"));
    const overseasSection = container.querySelector("#privacy-overseas");
    expect(overseasSection).not.toBeNull();
    const overseasText = overseasSection?.textContent ?? "";
    for (const [key, values] of [
      ["privacy.overseasTitle", {}],
      ["privacy.overseasRecipient", { processor: "Example AI Co. (ai@example.com)" }],
      ["privacy.overseasCountry", { country: "United States" }],
      ["privacy.overseasItems", {}],
      ["privacy.overseasWhen", {}],
      ["privacy.overseasPurpose", {}],
      ["privacy.overseasRefuse", {}],
      ["privacy.overseasBasis", {}]
    ] as Array<[string, Record<string, string>]>) {
      expect(overseasText, key).toContain(en(key, values));
    }
    expect(container.querySelector('nav a[href="#privacy-overseas"]')?.textContent).toBe(en("privacy.overseasTitle"));
    expect(page).not.toMatch(UNFILLED);
  });

  it("tells of no processing abroad while the AI is off, whatever region is set", async () => {
    await render({ live: config({ ...PRIVACY, aiProcessingRegion: "OVERSEAS", aiProcessingCountry: "United States" }, { enabled: false }) });
    const page = text();
    expect(page).toContain(en("privacy.aiDisabled"));
    expect(page).toContain(en("privacy.overseasNoneDisabled"));
    expect(page).not.toContain("United States");
  });

  it("lists what is decided automatically, apart from what a person decides", async () => {
    await render();
    const section = container.querySelector("#privacy-review");
    const heading = Array.from(section?.querySelectorAll("h3") ?? []).find((node) => node.textContent === en("privacy.reviewAutomaticTitle"));
    const automatic = Array.from(heading?.nextElementSibling?.querySelectorAll("li") ?? []).map((item) => item.textContent);
    expect(automatic).toEqual(
      ["privacy.reviewBlocked", "privacy.reviewTrust", "privacy.reviewSpam", "privacy.reviewComments"].map((key) => en(key))
    );
    // The introduction sends the reader to that list by its name.
    for (const locale of locales) {
      expect(translate(locale, "privacy.reviewAutomatedIntro"), locale).toContain(translate(locale, "privacy.reviewAutomaticTitle"));
    }
  });

  it("says what was corrected, and where the earlier wording is when the source is published", async () => {
    await render();
    const changes = () => container.querySelector("#privacy-changes")?.textContent ?? "";
    for (const key of ["Cookies", "Ai", "Refuse", "Automatic", "Trust", "Report", "Minors", "SealedCopy", "Queue"]) {
      expect(changes(), key).toContain(en(`privacy.changes${key}`));
    }
    // What came with the staff's authenticator app stands before the corrections of December.
    for (const key of ["Title", "Lead", "SignIn", "WrongCode", "Cookie"]) {
      expect(changes(), key).toContain(en(`privacy.changesStaff${key}`));
    }
    expect(changes().indexOf(en("privacy.changesStaffTitle"))).toBeLessThan(changes().indexOf(en("privacy.changesListTitle")));
    expect(changes()).not.toContain(en("privacy.changesOlder"));
    // The country is the operator's own fact: it counts as checked again only with the date they then state.
    for (const [policyEffectiveDate, aiProcessingRegion, told] of [
      ["2026-12-25", "OVERSEAS", false],
      ["2026-12-26", "OVERSEAS", true],
      ["2027-01-02", "OVERSEAS", true],
      ["2026-12-26", "DOMESTIC", false],
      ["soon", "OVERSEAS", false]
    ] as const) {
      unmount();
      await render({ live: config({ ...PRIVACY, policyEffectiveDate, aiProcessingRegion, aiProcessingCountry: "Iceland" }) });
      expect(changes().includes(en("privacy.changesCountry")), `${policyEffectiveDate} ${aiProcessingRegion}`).toBe(told);
    }
    unmount();
    await render({ live: { ...LIVE, brand: { sourceUrl: "https://code.example/tree/abc" } } as unknown as PublicConfig });
    expect(changes()).toContain(en("privacy.changesOlder"));
    expect(container.querySelector("#privacy-changes a")?.getAttribute("href")).toBe("https://code.example/tree/abc");
  });

  it("says a blank fact is not published yet, and states no region it was not told", async () => {
    const blank = {
      originRetentionMonths: 5,
      troublingRetentionMonths: 18,
      staffAccessLogRetentionMonths: 30,
      draftRetentionDays: 7,
      expiredMailboxLetterDays: 180,
      mailboxRetentionMonths: 12,
      moderationLogRetentionMonths: 24,
      backupRetentionDays: 30,
      preservationHoldDays: 45,
      preservationExtensionDays: 25
    };
    await render({ live: config(blank, { enabled: false }) });
    const page = text();
    const notPublished = en("privacy.notPublished");
    for (const label of ["privacy.operatorLabel", "privacy.officerLabel", "privacy.contactLabel", "privacy.aiProcessorLabel"]) {
      const row = Array.from(container.querySelectorAll("dt")).find((dt) => dt.textContent === en(label));
      expect(row?.nextElementSibling?.textContent, label).toBe(notPublished);
    }
    expect(page).toContain(en("privacy.effectiveDate", { date: notPublished }));
    expect(container.querySelector("time")).toBeNull();
    expect(page).toContain(en("privacy.aiRegionUnpublished"));
    expect(page).toContain(en("privacy.aiDisabled"));
    expect(page).toContain(en("privacy.overseasNoneDisabled"));
    expect(page).not.toContain(en("privacy.aiWhat"));
    expect(page).not.toContain(en("privacy.overseasItems"));
    expect(page).toContain(en("privacy.rightsObjectionFallback"));
    expect(alerts()).toEqual([]);
    expect(page).not.toMatch(UNFILLED);
  });

  it("says nothing of a UDP origin probe, even when an older server still reports one", async () => {
    for (const locale of locales) {
      await render({ live: config({ ...PRIVACY, udpProbeEnabled: true }), locale });
      const page = text();
      expect(page, locale).not.toMatch(/UDP|WebRTC/);
      // The policy says the server's own retention and nothing about a monthly disc.
      expect(page, locale).toContain(translate(locale, "privacy.retentionRegister"));
      expect(page, locale).toContain(translate(locale, "privacy.destroyMethod"));
      expect(page, locale).not.toMatch(UNFILLED);
      unmount();
    }
  });

  it("reads a region this build does not know as not published", async () => {
    await render({ live: config({ ...PRIVACY, aiProcessingRegion: "ORBIT" }) });
    expect(text()).toContain(en("privacy.aiRegionUnpublished"));
    expect(text()).toContain(en("privacy.overseasNoneUnpublished"));
    expect(text()).not.toContain(en("privacy.overseasItems"));
  });

  it("leaves out a sentence whose number an older server does not send, and says so", async () => {
    await render({ live: config({ originRetentionMonths: 5, troublingRetentionMonths: 18 }) });
    const page = text();
    expect(page).toContain(en("privacy.retentionOrigin", { originMonths: "5" }));
    expect(page).toContain(en("privacy.retentionTroubling", { troublingMonths: "18" }));
    expect(page).not.toContain(en("privacy.retentionStaffLog").split("{")[0]);
    expect(alerts().join(" ")).toContain(en("privacy.loadError"));
    expect(page).not.toMatch(UNFILLED);
  });

  it("links all 24 contents entries to their sections in page order, with accessible tables", async () => {
    await render({ live: config({ ...PRIVACY, aiProcessingRegion: "OVERSEAS" }) });
    const links = Array.from(container.querySelectorAll('nav a[href^="#"]')).map((a) => a.getAttribute("href")?.slice(1));
    expect(links).toEqual(sectionIds());
    expect(links).toHaveLength(24);
    const nav = container.querySelector("nav");
    expect(nav?.getAttribute("aria-label")).toBe(en("privacy.tocLabel"));
    for (const id of links) {
      const heading = container.querySelector(`#${id} h2`);
      expect(heading?.textContent, id).toBe(container.querySelector(`nav a[href="#${id}"]`)?.textContent);
    }
    // One page heading; the sections are not extra landmarks.
    expect(container.querySelectorAll("h1")).toHaveLength(1);
    expect(container.querySelectorAll("section[aria-labelledby], section[aria-label]")).toHaveLength(0);

    // Responsive semantic tables carry keyboard-focusable region wrappers, captions and scoped headers.
    const tableRegions = Array.from(container.querySelectorAll('.privacy-table-wrapper[role="region"][tabindex="0"]'));
    expect(tableRegions).toHaveLength(2);
    for (const region of tableRegions) {
      const labelledBy = region.getAttribute("aria-labelledby");
      expect(labelledBy).toBeTruthy();
      expect(region.querySelector(`caption#${labelledBy}`)?.textContent).toBeTruthy();
      expect(region.querySelectorAll('thead th[scope="col"]').length).toBe(4);
      expect(region.querySelectorAll('tbody th[scope="row"]').length).toBeGreaterThanOrEqual(2);
    }
  });

  it("says how staff sign in on this server, and leaves out what an older one does not keep", async () => {
    await render({ live: config({ ...PRIVACY, staffCodeAlone: false }) });
    expect(text()).toContain(en("privacy.securityStaff"));
    expect(text()).not.toContain(en("privacy.securityStaffCode"));
    // The browsers staff signed in on are remembered either way.
    expect(text()).toContain(en("privacy.collectAddressStaff", { staffCodeDays: NUMBERS.staffCodeDays }));
    unmount();

    const { staffCodeBanDays: _, ...older } = PRIVACY;
    await render({ live: config(older) });
    expect(text()).not.toContain(en("privacy.collectAddressStaff").split("{")[0]);
    expect(text()).not.toMatch(UNFILLED);
    expect(alerts()).toEqual([]);
  });

  it("leads to My records, connection diagnosis and back home", async () => {
    await render();
    const hrefs = Array.from(container.querySelectorAll("a[href]")).map((a) => a.getAttribute("href"));
    expect(hrefs).toContain("/settings/records");
    expect(hrefs).toContain("/diagnosis");
    expect(hrefs).toContain("/");
  });
});

describe("what the policy says about this app", () => {
  // The text states these two times itself: whoever changes a constant changes the sentences too.
  it("names the cookies the web app writes and how long they last", () => {
    expect(PREFERENCE_COOKIE_MAX_AGE).toBe(365 * 24 * 60 * 60);
    expect(UNDER14_HOLD_HOURS).toBe(24);
    const lasts: Record<StandardLocale, [string, string]> = {
      ko_KR: ["1년", "24시간"],
      en_US: ["one year", "24 hours"],
      zh_CN: ["一年", "24小时"]
    };
    for (const locale of locales) {
      for (const key of ["privacy.collectDeviceChoices", "privacy.cookiesPurpose"]) {
        for (const time of lasts[locale]) expect(translate(locale, key), `${locale} ${key}`).toContain(time);
      }
      // The server writes this one: DEVICE_MAX_AGE_SECONDS in crates/hz-server/src/staff/code_alone.rs.
      expect(translate(locale, "privacy.cookiesPurpose"), locale).toContain("400");
      // Nothing is kept in the browser's storage (static-export-guard.test.ts): only the note on the old text names it.
      for (const key of ["privacy.collectDevice", "privacy.collectDeviceChoices", "privacy.collectRowDeviceItems", "privacy.cookiesPurpose"]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toMatch(/로컬 저장소|local (browser )?storage|本地存储/i);
      }
    }
  });

  it("never says again what turned out to be wrong", () => {
    for (const locale of locales) {
      const t = (key: string) => translate(locale, key);
      // Translation goes to the external AI as well.
      for (const key of ["privacy.purposeSafety", "privacy.aiWhat", "privacy.overseasItems", "privacy.overseasWhen"]) {
        expect(t(key), `${locale} ${key}`).toMatch(/번역|translat|翻译/i);
      }
      // The trust score is one of the items processed, and it is kept with the letterbox.
      for (const key of ["privacy.collectTrustScore", "privacy.collectRowAccountItems", "privacy.retentionAccount", "privacy.purposeSafety"]) {
        expect(t(key), `${locale} ${key}`).toMatch(/신뢰 점수|trust score|信任分/i);
      }
      // Processing abroad ends only with the letterbox: the text names the way there as the settings page does.
      expect(t("privacy.overseasRefuse"), locale).toContain(t("mailbox.delete"));
      // Whoever reads that a letter's sealed original goes with it is sent to the exception by its name.
      const [exception] = t("privacy.retentionSealedCopy").split(/[:：]/);
      for (const key of ["privacy.retentionContent", "privacy.retentionExpiredMailbox", "privacy.rightsErase"]) {
        expect(t(key), `${locale} ${key}`).toContain(exception);
      }
    }
  });
});

describe("privacy facts", () => {
  it("takes numbers and trimmed facts from /config/public", () => {
    const facts = privacyFacts(config({ ...PRIVACY, operatorName: "  46Hz LLC  ", officerName: "   " }));
    expect(facts).toEqual({
      cookieDays: "97",
      originMonths: "5",
      troublingMonths: "18",
      staffLogMonths: "30",
      staffCodeDays: "33",
      staffCodeAlone: true,
      draftDays: "9",
      expiredMailboxDays: "222",
      mailboxMonths: "17",
      reviewLogMonths: "41",
      backupDays: "21",
      holdDays: "45",
      extensionDays: "25",
      operatorName: "46Hz LLC",
      officerName: null,
      contact: "privacy@46hz.example",
      appealContact: "appeal@46hz.example",
      aiProcessorName: "Example AI Co. (ai@example.com)",
      aiRegion: "DOMESTIC",
      aiCountry: null,
      effectiveDate: "2026-12-01",
      aiEnabled: true
    });
    expect(missingLiveNumbers(facts)).toBe(false);
  });

  it("reads what it cannot trust as unknown", () => {
    const odd = privacyFacts({
      session: { cookieMaxAgeDays: -1 },
      privacy: { originRetentionMonths: 2.5, aiProcessingRegion: "ORBIT", udpProbeEnabled: "yes" }
    } as unknown as PublicConfig);
    expect(odd.cookieDays).toBeNull();
    expect(odd.originMonths).toBeNull();
    expect(odd.aiRegion).toBeNull();
    // An older server's probe flag is not a fact of this policy.
    expect(odd).not.toHaveProperty("udpProbe");
    // No `ai` block: the policy assumes letter text may go to the provider (it never under-states what is shared).
    expect(odd.aiEnabled).toBe(true);
    expect(missingLiveNumbers(odd)).toBe(true);
    expect(privacyFacts(config(PRIVACY, { enabled: false })).aiEnabled).toBe(false);
  });

  it("formats the effective date as a calendar day in every time zone, and shows anything else as it is", () => {
    expect(formatPolicyDate("2026-12-01", "en_US")).toBe("December 1, 2026");
    expect(formatPolicyDate("2026-01-01", "en_US")).toBe("January 1, 2026");
    expect(formatPolicyDate("2026-12-01", "ko_KR")).toContain("2026");
    expect(formatPolicyDate("2026-02-30", "en_US")).toBe("2026-02-30");
    expect(formatPolicyDate("next month", "en_US")).toBe("next month");
  });
});

// @vitest-environment jsdom
// "My records" (compliance P11): what hz-server keeps about the caller, with what is sealed shown only as "sealed,
// kept until …". Also open to a suspended user.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/settings/records"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getMyRecords: vi.fn(),
  getPublicConfig: vi.fn(),
  getSupportResources: vi.fn(),
  logout: vi.fn(),
  rotateMigrationCode: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
const USER = {
  ageRange: "ADULT",
  anonymousHandle: "Letter ABCDE",
  createdAt: "2026-11-01T00:00:00Z",
  hasMigrationCode: true,
  id: "u1",
  language: "en_US",
  preferredReplyType: "COMFORT",
  suspended: false,
  suspendedAt: null as string | null,
  themePreference: "system",
  trustScore: 50
};
const session = {
  status: "ready",
  me: null,
  user: USER as typeof USER | null,
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [{ value: "en_US", label: "English" }],
  error: null as unknown,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import {
  MyRecordsView,
  provisionBasisKey,
  provisionItemKindKey,
  recordClientKey,
  recordOsFamilyKey,
  recordTargetTypeKey,
  recordTierKey
} from "@/components/views/MyRecordsView";
import { SettingsView } from "@/components/views/SettingsView";
import { SupportResourcesView } from "@/components/views/SupportResourcesView";
import { ApiError } from "@/lib/api/client";
import { getMyRecords, getSupportResources, logout } from "@/lib/api/endpoints";
import {
  OriginTargetTypeValues,
  OriginTierValues,
  OsFamilyValues,
  type MyOriginRecord,
  type MyRecordsResponse
} from "@/lib/api/types.gen";
import { ONBOARDING_PATH } from "@/lib/guards";
import { I18nProvider, createTranslator, locales, translate, type StandardLocale } from "@/lib/i18n";
import { formatDateWithYear } from "@/lib/utils";
import { clickDialogButton, installDialogPolyfill } from "../ui/dialog-polyfill";

installDialogPolyfill();

const LETTER_RECORD: MyOriginRecord = {
  client: "web",
  collectedAt: "2026-11-10T03:00:00Z",
  id: "or-letter-1",
  keepUntil: "2027-02-10T03:00:00Z",
  letterId: "l1",
  osFamily: "android",
  sealed: true,
  targetType: "LETTER",
  tier: "ORDINARY"
};
const REPLY_RECORD: MyOriginRecord = {
  client: "winui",
  collectedAt: "2026-11-11T04:00:00Z",
  id: "or-reply-1",
  keepUntil: "2027-11-12T00:00:00Z",
  letterId: "l2",
  osFamily: "windows",
  sealed: true,
  targetType: "REPLY",
  tier: "TROUBLING"
};
/** The comment was deleted, nothing could be sealed (a development server without seal keys), nothing else is known. */
const COMMENT_RECORD: MyOriginRecord = {
  client: "maui",
  collectedAt: "2026-11-12T05:00:00Z",
  id: "or-comment-1",
  keepUntil: null,
  letterId: null,
  osFamily: null,
  sealed: false,
  targetType: "COMMENT",
  tier: "ORDINARY"
};

function recordsResponse(overrides: Partial<MyRecordsResponse> = {}): MyRecordsResponse {
  return {
    consentVersion: "2026-11-draft",
    contact: "privacy@46hz.example",
    originRetentionMonths: 3,
    origins: [COMMENT_RECORD, REPLY_RECORD, LETTER_RECORD],
    originsTruncated: false,
    provisions: [],
    sealedCopies: [{ deletedAt: "2026-11-13T06:00:00Z", id: "sc-1", keepUntil: "2027-11-13T06:00:00Z", letterId: "l9" }],
    sensitiveConsentAt: "2026-11-09T02:00:00Z",
    troublingRetentionMonths: 12,
    ...overrides
  };
}

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function render(node: React.ReactNode = <MyRecordsView />, locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(<I18nProvider locale={locale}>{node}</I18nProvider>);
  });
  await settle();
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

const text = () => container.textContent ?? "";
const hrefs = () => Array.from(container.querySelectorAll("a[href]")).map((a) => a.getAttribute("href"));
const en = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const date = (value: string, locale: StandardLocale = "en_US") => formatDateWithYear(value, locale);
const UNFILLED = /\{[A-Za-z0-9_]+\}/;

beforeEach(() => {
  session.status = "ready";
  session.user = { ...USER };
  session.error = null;
});

afterEach(() => {
  unmount();
  vi.clearAllMocks();
  search = new URLSearchParams();
});

describe("MyRecordsView", () => {
  it("shows the consent, each record's clear columns and keep-until date, and what is sealed only as sealed", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await render();
    expect(getMyRecords).toHaveBeenCalledTimes(1);
    const page = text();

    expect(page).toContain(en("records.title"));
    expect(page).toContain(en("records.retentionNote", { originMonths: "3", troublingMonths: "12" }));
    expect(page).toContain(en("records.consentAt", { date: date("2026-11-09T02:00:00Z") }));
    expect(page).toContain(en("records.consentVersion", { version: "2026-11-draft" }));

    // The letter: when, client kind, OS family, tier, keep-until, and "sealed, kept until".
    expect(page).toContain(en("records.collectedAt", { date: date(LETTER_RECORD.collectedAt) }));
    expect(page).toContain(en("records.clientLabel", { client: en("records.client.web") }));
    expect(page).toContain(en("records.osFamilyLabel", { os: en("records.osFamily.android") }));
    expect(page).toContain(en("records.tierLabel", { tier: en("records.tier.ORDINARY") }));
    expect(page).toContain(en("records.keepUntil", { date: date("2027-02-10T03:00:00Z") }));
    expect(page).toContain(en("records.sealed", { date: date("2027-02-10T03:00:00Z") }));
    expect(page).toContain(en("records.recordId", { id: "or-letter-1" }));

    // The reply: a troubling record, another client and OS.
    expect(page).toContain(en("records.clientLabel", { client: en("records.client.winui") }));
    expect(page).toContain(en("records.tierLabel", { tier: en("records.tier.TROUBLING") }));
    expect(page).toContain(en("records.sealed", { date: date("2027-11-12T00:00:00Z") }));

    // The comment: deleted, nothing sealed, nothing else known.
    expect(page).toContain(en("records.targetDeleted"));
    expect(page).toContain(en("records.osFamilyLabel", { os: en("records.osFamilyUnknown") }));
    expect(page).toContain(en("records.keepUntilUnknown"));
    expect(page).toContain(en("records.sealedNone"));

    // What is sealed is named and explained, never shown.
    expect(page).toContain(en("records.sealedItems"));
    expect(page).toContain(en("records.sealedExplain"));

    // The sealed copy of a deleted letter, the contact and the way to delete.
    expect(page).toContain(
      en("records.sealedCopyItem", { deletedAt: date("2026-11-13T06:00:00Z"), date: date("2027-11-13T06:00:00Z") })
    );
    expect(page).toContain(en("records.recordId", { id: "sc-1" }));
    expect(page).toContain(en("records.contact", { contact: "privacy@46hz.example" }));
    expect(page).toContain(en("records.eraseDesc"));
    expect(hrefs()).toContain("/inbox");
    expect(hrefs()).toContain("/settings");
    expect(hrefs()).toContain("/diagnosis");
    expect(page).not.toMatch(UNFILLED);

    // Records keep the server's order (newest first), and the years of the keep-until dates are visible.
    const ids = Array.from(container.querySelectorAll("li p.font-mono")).map((node) => node.textContent);
    expect(ids.slice(0, 3)).toEqual(
      ["or-comment-1", "or-reply-1", "or-letter-1"].map((id) => en("records.recordId", { id }))
    );
    expect(page).toContain("2027");
  });

  it("links a record to its letter only while that letter exists", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await render();
    const letterLinks = hrefs().filter((href) => href?.startsWith("/letters/"));
    // The letter's own record and the reply's (the letter it was written on); the deleted comment has none.
    expect(letterLinks).toEqual(["/letters/l2", "/letters/l1"]);
    for (const link of Array.from(container.querySelectorAll('a[href^="/letters/"]'))) {
      expect(link.textContent).toContain(en("records.openLetter"));
    }
  });

  it("says the same sentence about provisions whether or not one is listed", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await render();
    expect(text()).toContain(en("records.provisionsNote"));
    expect(text()).toContain(en("records.provisionsEmpty"));
    unmount();

    vi.mocked(getMyRecords).mockResolvedValue(
      recordsResponse({
        provisions: [
          { authority: "Seoul Central District Court", basis: "WARRANT", items: ["ORIGIN", "TEXT"], providedAt: "2026-12-01T00:00:00Z" }
        ]
      })
    );
    await render();
    expect(text()).toContain(en("records.provisionsNote"));
    expect(text()).not.toContain(en("records.provisionsEmpty"));
    // Every code is labelled from the locale files (the provision ledger, P9).
    expect(text()).toContain(
      en("records.provisionItem", {
        date: date("2026-12-01T00:00:00Z"),
        authority: "Seoul Central District Court",
        basis: en("records.provisionBasis.WARRANT")
      })
    );
    expect(text()).toContain(
      en("records.provisionItems", { items: `${en("records.provisionItemKind.ORIGIN")}, ${en("records.provisionItemKind.TEXT")}` })
    );
    expect(text()).not.toContain("WARRANT");
  });

  it("labels the provision codes, and gives codes a newer server adds a neutral label", () => {
    for (const basis of ["WARRANT", "COURT_APPROVED_REQUEST", "COURT_ORDER", "EMERGENCY", "SUBJECT_REQUEST"]) {
      expect(provisionBasisKey(basis)).toBe(`records.provisionBasis.${basis}`);
    }
    expect(provisionBasisKey("TREATY_REQUEST")).toBe("records.provisionBasisUnknown");
    expect(provisionBasisKey(null)).toBe("records.provisionBasisUnknown");
    for (const kind of ["ORIGIN", "TEXT", "SEALED_COPY"]) {
      expect(provisionItemKindKey(kind)).toBe(`records.provisionItemKind.${kind}`);
    }
    expect(provisionItemKindKey("PHOTO")).toBe("records.provisionItemKindUnknown");
    // A preservation request is never a provision: it has no label here at all.
    expect(provisionBasisKey("PRESERVATION")).toBe("records.provisionBasisUnknown");
  });

  it("shows an unknown provision code with its neutral label, once", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(
      recordsResponse({
        provisions: [{ authority: "Busan Police", basis: "TREATY_REQUEST", items: ["PHOTO", "VOICE", "ORIGIN"], providedAt: "2026-12-02T00:00:00Z" }]
      })
    );
    await render();
    expect(text()).toContain(
      en("records.provisionItem", { date: date("2026-12-02T00:00:00Z"), authority: "Busan Police", basis: en("records.provisionBasisUnknown") })
    );
    expect(text()).toContain(
      en("records.provisionItems", { items: `${en("records.provisionItemKindUnknown")}, ${en("records.provisionItemKind.ORIGIN")}` })
    );
    expect(text()).not.toMatch(/TREATY_REQUEST|PHOTO|VOICE/);
  });

  it("renders an account from before the consent, with no records, in every locale", async () => {
    for (const locale of locales) {
      vi.mocked(getMyRecords).mockResolvedValue(
        recordsResponse({ consentVersion: null, contact: null, origins: [], sealedCopies: [], sensitiveConsentAt: null })
      );
      await render(<MyRecordsView />, locale);
      const page = text();
      for (const key of [
        "records.title",
        "records.subtitle",
        "records.consentNone",
        "records.originsEmpty",
        "records.sealedCopiesEmpty",
        "records.provisionsEmpty",
        "records.contactFallback",
        "records.eraseTitle"
      ]) {
        expect(page, `${locale} ${key}`).toContain(translate(locale, key));
      }
      expect(page, locale).not.toMatch(UNFILLED);
      unmount();
    }
  });

  it("says when only the newest records are listed", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse({ originsTruncated: true }));
    await render();
    expect(text()).toContain(en("records.originsTruncated", { count: "3" }));
  });

  it("gives values a newer server adds a neutral label", async () => {
    const newer = {
      ...LETTER_RECORD,
      id: "or-new-1",
      client: "tv",
      osFamily: "harmonyos",
      targetType: "NOTE",
      tier: "FROZEN"
    } as unknown as MyOriginRecord;
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse({ origins: [newer] }));
    await render();
    const page = text();
    expect(page).toContain(en("records.targetTypeUnknown"));
    expect(page).toContain(en("records.clientLabel", { client: en("records.clientUnknown") }));
    expect(page).toContain(en("records.osFamilyLabel", { os: en("records.osFamily.other") }));
    expect(page).toContain(en("records.tierLabel", { tier: en("records.tierUnknown") }));
    expect(page).not.toContain("FROZEN");
    expect(page).not.toContain("harmonyos");
  });

  it("is open to a suspended user, without the links into the letterbox", async () => {
    session.user = { ...USER, suspended: true, suspendedAt: "2026-11-14T00:00:00Z" };
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await render();
    expect(router.replace).not.toHaveBeenCalled();
    expect(getMyRecords).toHaveBeenCalledTimes(1);
    expect(text()).toContain(en("records.consentAt", { date: date("2026-11-09T02:00:00Z") }));
    expect(hrefs().filter((href) => href?.startsWith("/letters/"))).toEqual([]);
    expect(hrefs()).not.toContain("/inbox");
    expect(hrefs()).not.toContain("/settings");
    expect(hrefs()).toContain("/support-resources?suspended=1");
  });

  it("sends a visitor without a session to onboarding and asks the server nothing", async () => {
    session.user = null;
    await render();
    expect(router.replace).toHaveBeenCalledWith(ONBOARDING_PATH);
    expect(getMyRecords).not.toHaveBeenCalled();
  });

  it("offers a retry when the records could not be loaded", async () => {
    vi.mocked(getMyRecords).mockRejectedValueOnce(new ApiError(500, "INTERNAL"));
    await render();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(en("records.loadError"));
    const retry = Array.from(container.querySelectorAll("button")).find((button) => button.textContent === en("records.retry"));
    expect(retry).toBeDefined();

    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await act(async () => retry?.click());
    await settle();
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(text()).toContain(en("records.originsTitle"));
  });

  it("says so when the limit on requests was reached", async () => {
    vi.mocked(getMyRecords).mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED", undefined, 30));
    await render();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain(en("error.RATE_LIMITED"));
  });
});

describe("record labels", () => {
  const t = createTranslator("en_US");

  it("label every value the server sends, in every locale", () => {
    for (const locale of locales) {
      for (const key of [
        ...OriginTargetTypeValues.map(recordTargetTypeKey),
        ...OriginTierValues.map(recordTierKey),
        ...OsFamilyValues.map(recordOsFamilyKey),
        ...["web", "maui", "winui", "other"].map(recordClientKey),
        recordTargetTypeKey(null),
        recordTierKey(undefined),
        recordOsFamilyKey(null),
        recordClientKey("")
      ]) {
        expect(translate(locale, key), `${locale} ${key}`).not.toBe(key);
      }
    }
    expect(OriginTargetTypeValues.map(recordTargetTypeKey)).toEqual([
      "records.targetType.LETTER",
      "records.targetType.REPLY",
      "records.targetType.COMMENT"
    ]);
    expect(OriginTierValues.map(recordTierKey)).toEqual(["records.tier.ORDINARY", "records.tier.TROUBLING"]);
    expect(new Set(OsFamilyValues.map(recordOsFamilyKey)).size).toBe(OsFamilyValues.length);
  });

  it("has no network label any more: records keep no network operator", () => {
    expect(t("records.networkLabel", { network: "x" })).toBe("records.networkLabel");
  });
});

describe("records from an older server", () => {
  it("never show the network operator an older server still sends", async () => {
    // Before schema 15 a record carried the network operator (ASN); it is no longer recorded or shown.
    const older = { ...LETTER_RECORD, asn: 4766, asnName: "Korea Telecom" } as unknown as MyOriginRecord;
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse({ origins: [older] }));
    await render();
    const page = text();
    expect(page).toContain(en("records.clientLabel", { client: en("records.client.web") }));
    expect(page).not.toContain("4766");
    expect(page).not.toContain("Korea Telecom");
    expect(page).not.toContain(en("diagnosis.asnLabel"));
  });
});

describe("ways to the privacy policy", () => {
  it("is linked from the settings page", async () => {
    await render(<SettingsView />);
    const link = container.querySelector('a[href="/privacy"]');
    expect(link?.textContent).toContain(en("privacy.link"));
    expect(text()).toContain(en("privacy.settingsDesc"));
  });

  it("is linked from My records when no objection contact is set, where the page points to its contact", async () => {
    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse({ contact: null }));
    await render();
    expect(text()).toContain(en("records.contactFallback"));
    expect(container.querySelector('a[href="/privacy"]')?.textContent).toContain(en("privacy.link"));
    unmount();

    vi.mocked(getMyRecords).mockResolvedValue(recordsResponse());
    await render();
    expect(container.querySelector('a[href="/privacy"]')).toBeNull();
  });
});

describe("ways to My records", () => {
  it("is linked from the settings page", async () => {
    await render(<SettingsView />);
    const link = container.querySelector('a[href="/settings/records"]');
    expect(link?.textContent).toContain(en("records.settingsLink"));
    expect(text()).toContain(en("records.settingsDesc"));
    const diagnosisLink = container.querySelector('a[href="/diagnosis"]');
    expect(diagnosisLink?.textContent).toContain(en("diagnosis.settingsCardAction"));
    expect(text()).toContain(en("diagnosis.settingsCardDesc"));
  });

  it("is linked from the EXIT page for a suspended user only", async () => {
    vi.mocked(getSupportResources).mockRejectedValue(new ApiError(0, "INTERNAL"));
    search = new URLSearchParams("suspended=1");
    await render(<SupportResourcesView />);
    expect(container.querySelector('a[href="/settings/records"]')).toBeNull();
    unmount();

    session.user = { ...USER, suspended: true, suspendedAt: "2026-11-14T00:00:00Z" };
    await render(<SupportResourcesView />);
    expect(container.querySelector('a[href="/settings/records"]')?.textContent).toContain(en("records.settingsLink"));
    unmount();

    // A suspended user who opened the EXIT page themselves gets the plain page.
    search = new URLSearchParams();
    await render(<SupportResourcesView />);
    expect(container.querySelector('a[href="/settings/records"]')).toBeNull();
  });
});

describe("leaving the session on the settings page", () => {
  it("asks first, reminding the person to keep the migration code, and leaves only once confirmed", async () => {
    vi.mocked(logout).mockResolvedValue(undefined);
    await render(<SettingsView />);
    const leave = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === en("settings.leave")
    ) as HTMLButtonElement;
    expect(leave.getAttribute("aria-haspopup")).toBe("dialog");

    leave.focus();
    await act(async () => leave.click());
    const dialog = container.querySelector("dialog") as HTMLDialogElement;
    expect(dialog.open).toBe(true);
    expect(dialog.textContent).toContain(en("settings.leaveConfirmTitle"));
    expect(dialog.textContent).toContain(en("settings.leaveConfirmDesc"));
    expect(document.activeElement).toBe(dialog.querySelector('button[value="cancel"]'));

    await act(async () => clickDialogButton(dialog, "cancel"));
    expect(logout).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(leave);

    await act(async () => leave.click());
    await act(async () => clickDialogButton(container.querySelector("dialog") as HTMLDialogElement, "confirm"));
    await act(async () => {
      await Promise.resolve();
    });
    expect(logout).toHaveBeenCalledTimes(1);
    expect(session.clear).toHaveBeenCalledWith("user");
    expect(router.replace).toHaveBeenCalledWith("/");
  });

  it("names the reply preference control by its visible label", async () => {
    await render(<SettingsView />);
    const combobox = container.querySelector("button[role='combobox']") as HTMLButtonElement;
    const label = document.getElementById(combobox.getAttribute("aria-labelledby") ?? "");
    expect(label?.textContent).toBe(en("settings.replyPreference"));
    expect(combobox.textContent).toContain(en("replyType.COMFORT"));
  });
});

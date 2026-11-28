// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/compliance"
}));
vi.mock("@/lib/api/endpoints", () => ({ getComplianceOverview: vi.fn() }));
// A moderator: the overview is a staff route, unlike the ADMIN-only settings.
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "MODERATOR",
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminComplianceView } from "@/components/views/AdminComplianceView";
import { ApiError } from "@/lib/api/client";
import { getComplianceOverview } from "@/lib/api/endpoints";
import {
  OriginTierValues,
  OsFamilyValues,
  type ComplianceOverviewResponse,
  type FlaggedLetter,
  type OriginSummary,
  type OriginTargetType,
  type OriginTier,
  type OsFamily
} from "@/lib/api/types.gen";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import type { TranslationKey } from "@/lib/i18n/keys.gen";
import { formatDate } from "@/lib/utils";

/** Unlike the factory 3 months, so the retention card's number visibly comes from the response. */
const OVERVIEW: ComplianceOverviewResponse = {
  disabled: true,
  flaggedLetters: [],
  flaggedReplies: [],
  originRetentionMonths: 7
};
const SERVED = { originRetentionMonths: String(OVERVIEW.originRetentionMonths) };
const RETENTION = ["admin.complianceRetentionTitle", "admin.complianceRetentionDesc"] as const;
const PLACEHOLDER = /\{\w+\}/g;

let root: Root;
let container: HTMLDivElement;

async function render(locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale={locale}>
        <AdminComplianceView />
      </I18nProvider>
    );
  });
  await act(async () => {
    await Promise.resolve();
  });
}

function unmount() {
  act(() => root?.unmount());
  container?.remove();
}

afterEach(() => {
  unmount();
  vi.clearAllMocks();
});

/** The retention copy between its placeholders: none of it may show while the values are unknown. */
function retentionPieces(locale: StandardLocale): string[] {
  return RETENTION.flatMap((key) =>
    translate(locale, key)
      .split(PLACEHOLDER)
      .map((piece) => piece.trim())
      .filter((piece) => piece.length > 1)
  );
}

describe("AdminComplianceView", () => {
  it("writes no retention number into the copy", () => {
    for (const locale of locales) {
      const [title, desc] = RETENTION.map((key) => translate(locale, key));
      expect(title, locale).toContain("{originRetentionMonths}");
      expect(desc, locale).toContain("{originRetentionMonths}");
      for (const template of [title, desc]) {
        expect(template.replace(PLACEHOLDER, ""), `${locale}: a number by hand`).not.toMatch(/\d/);
      }
    }
  });

  it("states the retention of GET /admin/compliance in the charter", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue(OVERVIEW);
    for (const locale of locales) {
      await render(locale);
      for (const key of RETENTION) {
        expect(container.textContent, `${locale} ${key}`).toContain(translate(locale, key, SERVED));
      }
      unmount();
    }
  });

  it("states no retention until the overview answers", async () => {
    vi.mocked(getComplianceOverview).mockReturnValue(new Promise(() => undefined));
    await render();
    expect(container.textContent).toContain(translate("en_US", "admin.complianceZeroPiiTitle"));
    expect(container.textContent).toContain(translate("en_US", "admin.complianceHashTitle"));
    for (const piece of retentionPieces("en_US")) expect(container.textContent, piece).not.toContain(piece);
  });

  it("shows each row's origin summary and never an address", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      flaggedLetters: [
        {
          id: "letter-sealed",
          rawText: "flagged letter",
          riskLevel: "HIGH",
          status: "ROUTED_TO_SUPPORT",
          createdAt: "2026-11-13T09:00:00.000Z",
          authorHandle: "Letter ABCDE",
          origin: {
            collectedAt: "2026-11-13T09:00:00.000Z",
            client: "winui",
            osFamily: "windows",
            sealState: "SEALED"
          }
        },
        {
          id: "letter-no-os",
          rawText: "a letter whose client reported no OS",
          riskLevel: "HIGH",
          status: "ROUTED_TO_SUPPORT",
          createdAt: "2026-11-13T08:30:00.000Z",
          authorHandle: "Letter PQRST",
          origin: {
            collectedAt: "2026-11-13T08:30:00.000Z",
            client: "web",
            osFamily: null,
            sealState: "NO_KEY"
          }
        },
        {
          id: "letter-newer-server",
          rawText: "another letter",
          riskLevel: "BLOCKED",
          status: "REJECTED",
          createdAt: "2026-11-13T08:00:00.000Z",
          authorHandle: "Letter FGHIJ",
          origin: {
            collectedAt: "2026-11-13T08:00:00.000Z",
            client: "kiosk",
            osFamily: "harmonyos" as OsFamily,
            sealState: "PENDING"
          }
        }
      ],
      flaggedReplies: [
        {
          id: "reply-older-server",
          rawText: "a reply read from an older server",
          status: "REJECTED",
          createdAt: "2026-11-13T07:30:00.000Z",
          letterId: "letter-sealed",
          responderHandle: "Letter UVWXY",
          // Before origin records v2 the summary carried the reported model and OS text and no OS family; before
          // schema 15 it also carried the network operator (ASN).
          origin: {
            collectedAt: "2026-11-13T07:30:00.000Z",
            client: "maui",
            deviceModel: "LENOVO 21AH",
            os: "Windows 11",
            asn: 4766,
            asnName: "KIXS-AS-KR",
            sealState: "SEALED"
          } as unknown as OriginSummary
        },
        {
          id: "reply-1",
          rawText: "rejected reply",
          status: "REJECTED",
          createdAt: "2026-11-13T07:00:00.000Z",
          letterId: "letter-sealed",
          responderHandle: "Letter KLMNO",
          origin: null
        }
      ]
    });
    await render();
    const text = container.textContent ?? "";
    const label = (key: string) => translate("en_US", key);
    const hint = label("admin.originDeviceHint");
    const families = [...container.querySelectorAll(`span[title="${hint}"]`)].map((span) => span.textContent);
    expect(text).toContain(label("admin.complianceOriginLabel"));
    expect(text).toContain(label("admin.originClient.winui"));
    // Only the OS family, marked as self-reported: unknown when none came or an older server sent none, and the
    // neutral "other" for a family a newer server adds.
    expect(families).toEqual([
      label("admin.originOsFamily.windows"),
      label("admin.originOsFamilyUnknown"),
      label("admin.originOsFamily.other"),
      label("admin.originOsFamilyUnknown")
    ]);
    // The exact model and OS are sealed: even what an older server still sends is not shown.
    expect(text).not.toContain("LENOVO");
    expect(text).not.toContain("Windows 11");
    expect(text).not.toContain("harmonyos");
    // The hint is also visible text once on the page (touch and keyboard users never see a title).
    expect(text.split(hint).length - 1).toBe(1);
    expect(text).toContain(label("admin.originSeal.SEALED"));
    expect(text).toContain(label("admin.originSeal.NO_KEY"));
    // Values a newer server adds get neutral labels.
    expect(text).toContain(label("admin.originClient.other"));
    expect(text).toContain(label("admin.originSealUnknown"));
    expect(text).not.toContain("kiosk");
    expect(text).not.toContain("PENDING");
    // The network operator is no longer recorded: not even what an older server still sends is shown.
    expect(text).not.toContain("4766");
    expect(text).not.toContain("KIXS");
    expect(text).toContain(label("admin.noOrigin"));
    expect(container.querySelectorAll('time[datetime="2026-11-13T09:00:00.000Z"]').length).toBeGreaterThan(0);
  });

  it("labels every OS family of the contract in every language", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      flaggedLetters: OsFamilyValues.map((osFamily, index): FlaggedLetter => ({
        id: `letter-${osFamily}`,
        rawText: "flagged letter",
        riskLevel: "HIGH",
        status: "ROUTED_TO_SUPPORT",
        createdAt: "2026-11-13T09:00:00.000Z",
        authorHandle: `Letter ${index}`,
        origin: { collectedAt: "2026-11-13T09:00:00.000Z", client: "web", osFamily, sealState: "SEALED" }
      }))
    });
    for (const locale of locales) {
      await render(locale);
      const hint = translate(locale, "admin.originDeviceHint");
      const shown = [...container.querySelectorAll(`span[title="${hint}"]`)].map((span) => span.textContent);
      const expected = OsFamilyValues.map((osFamily) => {
        const key: TranslationKey = `admin.originOsFamily.${osFamily}`;
        // A key without a translation would read as the key itself.
        expect(translate(locale, key), `${locale} ${key}`).not.toBe(key);
        return translate(locale, key);
      });
      expect(shown, locale).toEqual(expected);
      unmount();
    }
  });

  it("leaves the retention card out when the overview fails", async () => {
    vi.mocked(getComplianceOverview).mockRejectedValue(new ApiError(500, "INTERNAL"));
    await render();
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    for (const piece of retentionPieces("en_US")) expect(container.textContent, piece).not.toContain(piece);
  });

  it("shows the automatic screening result of flagged replies and the reply escalation reasons", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      flaggedReplies: [
        {
          id: "reply-high",
          rawText: "a reply screened high",
          riskLevel: "HIGH",
          status: "PENDING",
          createdAt: "2026-11-13T09:00:00.000Z",
          letterId: "letter-1",
          responderHandle: "Letter HIGH1",
          origin: {
            collectedAt: "2026-11-13T09:00:00.000Z",
            client: "web",
            osFamily: "linux",
            sealState: "SEALED",
            tier: "TROUBLING",
            troublingReason: "REPLY_SUBMITTED_HIGH_RISK"
          }
        },
        {
          id: "reply-blocked",
          rawText: "a reply screened blocked",
          riskLevel: "BLOCKED",
          status: "REJECTED",
          createdAt: "2026-11-13T08:00:00.000Z",
          letterId: "letter-1",
          responderHandle: "Letter BLOCK",
          origin: {
            collectedAt: "2026-11-13T08:00:00.000Z",
            client: "web",
            osFamily: "linux",
            sealState: "SEALED",
            tier: "TROUBLING",
            troublingReason: "REPLY_SUBMITTED_BLOCKED"
          }
        },
        {
          id: "reply-before-screening",
          rawText: "a reply rejected before screening",
          status: "REJECTED",
          createdAt: "2026-11-13T07:00:00.000Z",
          letterId: "letter-1",
          responderHandle: "Letter OLD01",
          origin: null
        }
      ]
    });
    await render("en_US");
    const text = container.textContent ?? "";
    const risk = translate("en_US", "admin.filterRiskLabel");
    expect(text).toContain(`${risk}: ${translate("en_US", "status.HIGH")}`);
    expect(text).toContain(`${risk}: ${translate("en_US", "status.BLOCKED")}`);
    // A reply from before screening has no risk badge.
    expect(text.split(`${risk}:`).length - 1).toBe(2);
    expect(text).toContain(translate("en_US", "status.PENDING"));
    expect(text).toContain(translate("en_US", "admin.originTroublingReason.REPLY_SUBMITTED_HIGH_RISK"));
    expect(text).toContain(translate("en_US", "admin.originTroublingReason.REPLY_SUBMITTED_BLOCKED"));
    expect(text).not.toContain(translate("en_US", "admin.originTroublingReasonUnknown"));
    expect(container.querySelector('a[href="/admin/replies/reply-high"]')).not.toBeNull();
  });

  it("renders troubling retention records, tier badges, keepUntil and escalation reasons across locales", async () => {
    const keepUntil = "2027-11-15T09:00:00.000Z";
    const troublingSince = "2026-11-15T09:00:00.000Z";
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      troublingRetentionMonths: 24,
      flaggedLetters: [
        {
          id: "letter-ordinary",
          rawText: "ordinary record summary",
          riskLevel: "HIGH",
          status: "ROUTED_TO_SUPPORT",
          createdAt: "2026-11-13T09:00:00.000Z",
          authorHandle: "Letter ORD01",
          origin: {
            collectedAt: "2026-11-13T09:00:00.000Z",
            client: "web",
            osFamily: "windows",
            sealState: "SEALED",
            tier: "ORDINARY",
            keepUntil: "2027-06-13T09:00:00.000Z"
          }
        },
        {
          id: "letter-future-tier",
          rawText: "future server tier summary",
          riskLevel: "HIGH",
          status: "ROUTED_TO_SUPPORT",
          createdAt: "2026-11-13T08:00:00.000Z",
          authorHandle: "Letter FUT01",
          origin: {
            collectedAt: "2026-11-13T08:00:00.000Z",
            client: "web",
            osFamily: "linux",
            sealState: "SEALED",
            tier: "LEGAL_HOLD_V2" as OriginTier,
            troublingReason: "FUTURE_REASON_CODE"
          }
        }
      ],
      troublingRecords: [
        {
          id: "tr-1",
          targetType: "REPLY",
          targetId: "reply-troubling-uuid-1234",
          origin: {
            collectedAt: "2026-11-14T09:00:00.000Z",
            client: "maui",
            osFamily: "android",
            sealState: "SEALED",
            tier: "TROUBLING",
            troublingSince,
            keepUntil,
            troublingReason: "REPLY_REPORTED"
          }
        },
        {
          id: "tr-2",
          targetType: "APPEAL_NOTE" as OriginTargetType,
          targetId: "short-id",
          origin: {
            collectedAt: "2026-11-14T08:00:00.000Z",
            client: "winui",
            osFamily: "windows",
            sealState: "SEALED",
            tier: "TROUBLING",
            troublingSince,
            keepUntil,
            troublingReason: "LETTER_CONFIRMED_HIGH_RISK"
          }
        }
      ]
    });

    for (const locale of locales) {
      await render(locale);
      const text = container.textContent ?? "";
      for (const tier of OriginTierValues) {
        expect(text, `${locale} ${tier}`).toContain(translate(locale, `admin.originTier.${tier}`));
      }
      expect(text, `${locale} troubling title`).toContain(translate(locale, "admin.complianceTroublingTitle"));
      expect(text, `${locale} troubling desc`).toContain(
        translate(locale, "admin.complianceTroublingDesc", { troublingRetentionMonths: "24" })
      );
      expect(text, `${locale} keep label`).toContain(translate(locale, "admin.complianceTroublingKeepLabel"));
      expect(text, `${locale} reason 1`).toContain(translate(locale, "admin.originTroublingReason.REPLY_REPORTED"));
      expect(text, `${locale} reason 2`).toContain(translate(locale, "admin.originTroublingReason.LETTER_CONFIRMED_HIGH_RISK"));
      expect(text, `${locale} unknown reason fallback`).toContain(translate(locale, "admin.originTroublingReasonUnknown"));
      expect(text, `${locale} unknown enum fallback`).toContain(translate(locale, "status.unrecognized"));
      expect(text, `${locale} target reply`).toContain(translate(locale, "admin.originTargetType.REPLY"));
      expect(text, `${locale} keep date`).toContain(formatDate(keepUntil, locale));
      expect(text, `${locale} no raw tier`).not.toContain("LEGAL_HOLD_V2");
      expect(text, `${locale} no raw reason`).not.toContain("FUTURE_REASON_CODE");
      expect(text, `${locale} no raw targetType`).not.toContain("APPEAL_NOTE");
      unmount();
    }
  });

  it("is a working page whose flagged rows link to their admin detail", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      flaggedLetters: [
        {
          id: "letter/needs encoding",
          rawText: "flagged letter",
          riskLevel: "HIGH",
          status: "ROUTED_TO_SUPPORT",
          createdAt: "2026-11-13T09:00:00.000Z",
          authorHandle: "Letter LINK1",
          origin: null
        }
      ],
      flaggedReplies: [
        {
          id: "reply-1",
          rawText: "rejected reply",
          status: "REJECTED",
          createdAt: "2026-11-13T07:00:00.000Z",
          letterId: "letter/needs encoding",
          responderHandle: "Letter LINK2",
          origin: null
        }
      ]
    });
    await render("en_US");
    const hrefs = [...container.querySelectorAll("a[href]")].map((a) => a.getAttribute("href"));
    expect(hrefs).toContain("/admin/letters/letter%2Fneeds%20encoding");
    expect(hrefs).toContain("/admin/replies/reply-1");
    expect(container.querySelector("[inert], [aria-disabled='true']")).toBeNull();
    expect(container.textContent).toContain(translate("en_US", "admin.complianceRequestsNoteTitle"));
  });

  it("shows empty state for troublingRecords when server sends [] and hides section on older server", async () => {
    vi.mocked(getComplianceOverview).mockResolvedValue({
      ...OVERVIEW,
      troublingRetentionMonths: 12,
      troublingRecords: []
    });
    await render("en_US");
    expect(container.textContent).toContain(translate("en_US", "admin.complianceTroublingEmpty"));
    unmount();

    vi.mocked(getComplianceOverview).mockResolvedValue(OVERVIEW);
    await render("en_US");
    expect(container.textContent).not.toContain(translate("en_US", "admin.complianceTroublingTitle"));
  });
});

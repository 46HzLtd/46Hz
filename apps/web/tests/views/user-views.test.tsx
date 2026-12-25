// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn(),
  onboard: vi.fn(),
  recoverSession: vi.fn(),
  getSupportResources: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: null,
  isSysAdmin: false,
  localeOptions: [
    { value: "ko_KR", label: "한국어" },
    { value: "en_US", label: "English" },
    { value: "zh_CN", label: "简体中文" }
  ],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { OnboardingView } from "@/components/views/OnboardingView";
import { SupportResourcesView, routedKind } from "@/components/views/SupportResourcesView";
import { ApiError } from "@/lib/api/client";
import { getPublicConfig, getSupportResources, onboard } from "@/lib/api/endpoints";
import type { PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, translate, type Locale } from "@/lib/i18n";

/** What `/config/public` answers: the consent at onboarding states these retention months. */
const LIVE = { privacy: { originRetentionMonths: 3, troublingRetentionMonths: 12 } } as unknown as PublicConfig;

let root: Root;
let container: HTMLDivElement;

/** `live` renders under a ConfigProvider whose `/config/public` answers LIVE (onboarding needs it for the consent). */
async function render(node: React.ReactNode, { live = false, locale = "en_US" as Locale } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (live) vi.mocked(getPublicConfig).mockResolvedValue(LIVE);
  const tree = <I18nProvider locale={locale}>{node}</I18nProvider>;
  await act(async () => {
    root.render(live ? <ConfigProvider>{tree}</ConfigProvider> : tree);
  });
  // A few turns: `/config/public` (mocked) settles and the provider re-renders with it.
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  search = new URLSearchParams();
});

describe("OnboardingView", () => {
  it("reveals the migration code once, keeps it out of storage and the URL, then continues to /write", async () => {
    vi.mocked(onboard).mockResolvedValueOnce({
      migrationCode: "46HZ-ABCD-EFGH",
      sessionExpiresAt: "2027-05-01T00:00:00Z",
      user: {
        ageRange: "ADULT",
        anonymousHandle: "Letter ABCDE",
        createdAt: "2026-11-04T00:00:00Z",
        hasMigrationCode: true,
        id: "u1",
        language: "en_US",
        preferredReplyType: "COMFORT",
        suspended: false,
        suspendedAt: null,
        themePreference: "system",
        trustScore: 50
      }
    });
    await render(<OnboardingView />, { live: true });
    const form = container.querySelector("form") as HTMLFormElement;
    // A letterbox is made only with an age range the person chose and the separate consent to the processing of
    // sensitive information.
    await act(async () => (container.querySelector('input[name="ageRange"][value="ADULT"]') as HTMLInputElement).click());
    const consent = container.querySelector('input[name="sensitiveConsent"]') as HTMLInputElement;
    await act(async () => consent.click());
    await act(async () => form.requestSubmit());
    for (let turn = 0; turn < 3; turn++) {
      await act(async () => Promise.resolve());
    }

    expect(onboard).toHaveBeenCalledWith({
      language: "en_US",
      ageRange: "ADULT",
      preferredReplyType: "COMFORT",
      sensitiveConsent: true,
      consentVersion: translate("en_US", "onboarding.consentVersion")
    });
    expect(container.textContent).toContain("46HZ-ABCD-EFGH");
    expect(JSON.stringify({ ...localStorage })).not.toContain("ABCD-EFGH");
    expect(JSON.stringify({ ...sessionStorage })).not.toContain("ABCD-EFGH");
    expect(window.location.href).not.toContain("ABCD");
    // The profile is held back until "continue" so the signed-in redirect cannot skip the reveal.
    expect(session.setUser).not.toHaveBeenCalled();

    // The reveal renders [copy, continue]; continue is the last button.
    const continueButton = Array.from(container.querySelectorAll("button")).pop() as HTMLButtonElement;
    await act(async () => continueButton.click());
    expect(session.setUser).toHaveBeenCalledTimes(1);
    expect(router.replace).toHaveBeenCalledWith("/write");
  });

  it("shows the invalid-code banner from ?error=invalid_code", async () => {
    search = new URLSearchParams("error=invalid_code");
    await render(<OnboardingView />);
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
  });
});

describe("SupportResourcesView", () => {
  it("renders the bundled Korean hotlines (incl. 1588-9191) even when the API is down", async () => {
    vi.mocked(getSupportResources).mockRejectedValueOnce(new ApiError(0, "INTERNAL"));
    await render(<SupportResourcesView />);
    await act(async () => Promise.resolve());
    const tels = Array.from(container.querySelectorAll('a[href^="tel:"]')).map((a) => a.getAttribute("href"));
    for (const tel of ["tel:109", "tel:1393", "tel:15770199", "tel:1388", "tel:15889191", "tel:15885644"]) {
      expect(tels).toContain(tel);
    }
    expect(tels).not.toContain("tel:12355");
    expect(container.querySelector('[role="alert"]')).toBeNull();
  });

  // On a Korean or English screen 010-82951332 reads like a Korean mobile phone.
  it.each([
    ["zh_CN", true],
    ["ko_KR", false],
    ["en_US", false]
  ] as const)("names the lines of Mainland China on a Chinese screen only, where the server offers them (%s)", async (locale, shown) => {
    vi.mocked(getSupportResources).mockResolvedValueOnce({
      degraded: false,
      enableChinaSupportInfo: true,
      hotlines: [],
      region: null,
      resources: [
        { id: "r1", title: "Seoul line", description: "Night counseling", region: "KR", language: "ko", phone: "1393", url: null },
        { id: "r2", title: "Beijing line", description: "Hotline", region: "CN", language: "zh", phone: "400-161-9995", url: null }
      ]
    });
    search = new URLSearchParams("routed=1");
    await render(<SupportResourcesView />, { locale });
    await act(async () => Promise.resolve());
    const tels = Array.from(container.querySelectorAll('a[href^="tel:"]')).map((a) => a.getAttribute("href"));
    expect(tels).toContain("tel:109");
    for (const tel of ["tel:4001619995", "tel:12355", "tel:01082951332"]) expect(tels.includes(tel), tel).toBe(shown);
    const text = container.textContent ?? "";
    for (const word of ["400-161-9995", "Beijing line", translate(locale, "resources.regionCN")]) {
      expect(text.includes(word), word).toBe(shown);
    }
    expect(container.querySelector("fieldset") !== null).toBe(shown);
    // On a Korean screen every line is Korean: no card says so.
    const regions = Array.from(container.querySelectorAll("article span")).filter(
      (span) => span.textContent === translate(locale, "resources.regionKR")
    );
    expect(regions.length > 0).toBe(locale !== "ko_KR");
    expect(container.querySelector('[role="status"]')).not.toBeNull();
  });

  it.each([
    ["routed=blocked", "resources.blockedNotice", true],
    ["routed=reply", "resources.highRiskReplyNotice", true],
    ["routed=1", "resources.highRiskNotice", true],
    ["suspended=1", "resources.highRiskNotice", true],
    ["", "resources.intro", false]
  ] as const)("says why the person is here for ?%s", async (query, key, routed) => {
    vi.mocked(getSupportResources).mockRejectedValueOnce(new ApiError(0, "INTERNAL"));
    search = new URLSearchParams(query);
    await render(<SupportResourcesView />);
    await act(async () => Promise.resolve());
    const text = container.textContent ?? "";
    expect(text).toContain(translate("en_US", key));
    for (const other of [
      "resources.blockedNotice",
      "resources.highRiskReplyNotice",
      "resources.highRiskNotice",
      "resources.intro"
    ].filter((k) => k !== key)) {
      expect(text, other).not.toContain(translate("en_US", other));
    }
    expect(text.includes(translate("en_US", "resources.supportCounselorAvailableNotice"))).toBe(routed);
    // The bundled hotlines render whatever the reason.
    expect(container.querySelector('a[href="tel:109"]')).not.toBeNull();
  });

  it("reads the reason from the query", () => {
    expect(routedKind(new URLSearchParams("routed=blocked"))).toBe("blocked");
    expect(routedKind(new URLSearchParams("routed=reply"))).toBe("reply");
    expect(routedKind(new URLSearchParams("routed=1"))).toBe("letter");
    expect(routedKind(new URLSearchParams("suspended=1"))).toBe("letter");
    expect(routedKind(new URLSearchParams(""))).toBeNull();
  });
});

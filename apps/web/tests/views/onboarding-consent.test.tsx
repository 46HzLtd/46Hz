// @vitest-environment jsdom
// Onboarding (compliance P10): a letterbox is made only with the separate consent to the processing of sensitive
// information, and answering "under 14" makes no account, calls no API and shows the youth line instead.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/onboarding"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn(),
  onboard: vi.fn(),
  recoverSession: vi.fn(),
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
import { under14Hotlines } from "@/components/under14-notice";
import { ApiError } from "@/lib/api/client";
import { getPublicConfig, onboard } from "@/lib/api/endpoints";
import type { OnboardResponse, PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { UNDER14_COOKIE, UNDER14_COOKIE_PATH, readUnder14Hold } from "@/lib/under14";

/** Unlike the factory months, so the numbers in the consent visibly come from `/config/public`. */
const LIVE = { privacy: { originRetentionMonths: 6, troublingRetentionMonths: 24 } } as unknown as PublicConfig;
const MONTHS = { originMonths: "6", troublingMonths: "24" };

const CREATED: OnboardResponse = {
  migrationCode: "46HZ-ABCD-EFGH",
  sessionExpiresAt: "2027-05-01T00:00:00Z",
  user: {
    ageRange: "ADULT",
    anonymousHandle: "Letter ABCDE",
    createdAt: "2026-11-16T00:00:00Z",
    hasMigrationCode: true,
    id: "u1",
    language: "en_US",
    preferredReplyType: "COMFORT",
    suspended: false,
    suspendedAt: null,
    themePreference: "system",
    trustScore: 50
  }
};

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let turn = 0; turn < 3; turn++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

/** Renders the view; `config` chooses what `/config/public` does (`none`: no provider, so it never answers). */
async function render({
  config = "live",
  locale = "en_US"
}: { config?: "live" | "none" | "failing"; locale?: StandardLocale } = {}) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  if (config === "live") vi.mocked(getPublicConfig).mockResolvedValue(LIVE);
  if (config === "failing") vi.mocked(getPublicConfig).mockRejectedValue(new ApiError(0, "INTERNAL"));
  const tree = (
    <I18nProvider locale={locale}>
      <OnboardingView />
    </I18nProvider>
  );
  await act(async () => {
    root?.render(config === "none" ? tree : <ConfigProvider>{tree}</ConfigProvider>);
  });
  await settle();
}

function unmount() {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
}

const createForm = () => (container.querySelector('input[name="ageRange"]')?.closest("form") ?? null) as HTMLFormElement | null;
const consentBox = () => container.querySelector('input[name="sensitiveConsent"]') as HTMLInputElement | null;
const ageRadio = (value: string) => container.querySelector(`input[name="ageRange"][value="${value}"]`) as HTMLInputElement | null;
const chooseAge = (value: string) => act(async () => ageRadio(value)?.click());
const telLinks = () => Array.from(container.querySelectorAll('a[href^="tel:"]')).map((a) => a.getAttribute("href"));
const alerts = () => Array.from(container.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");

async function submit() {
  const target = createForm();
  expect(target).not.toBeNull();
  await act(async () => target?.requestSubmit());
  await settle();
}

beforeEach(() => {
  // The under-14 cookie is limited to the onboarding page.
  window.history.replaceState(null, "", "/onboarding");
});

afterEach(() => {
  unmount();
  document.cookie = `${UNDER14_COOKIE}=; Path=${UNDER14_COOKIE_PATH}; Max-Age=0`;
  window.history.replaceState(null, "", "/");
  search = new URLSearchParams();
  vi.clearAllMocks();
});

// These two run first: the ConfigProvider keeps the last `/config/public` answer for the whole tab (here: the test
// file), so "no answer yet" can only be shown before any other test has loaded one.
describe("onboarding consent before /config/public answered", () => {
  it("offers a retry when the retention months could not be loaded, then takes the consent", async () => {
    await render({ config: "failing" });
    expect(consentBox()?.disabled).toBe(true);
    expect(container.textContent).toContain(translate("en_US", "onboarding.consentUnavailable"));
    expect(container.textContent).not.toContain("{originMonths}");
    const retry = Array.from(container.querySelectorAll('button[type="button"]')).find(
      (button) => button.textContent === translate("en_US", "common.retry")
    ) as HTMLButtonElement | undefined;
    expect(retry).toBeDefined();

    vi.mocked(getPublicConfig).mockResolvedValue(LIVE);
    await act(async () => retry?.click());
    await settle();
    expect(consentBox()?.disabled).toBe(false);
    expect(container.textContent).toContain(translate("en_US", "onboarding.consentRetention", MONTHS));
  });

  it("takes no consent while the retention months are unknown", async () => {
    // No provider: `/config/public` never answers. The box is disabled and the retention line says it is loading.
    await render({ config: "none" });
    expect(consentBox()?.disabled).toBe(true);
    const statuses = Array.from(container.querySelectorAll('[role="status"]')).map((node) => node.textContent);
    expect(statuses).toContain(translate("en_US", "onboarding.consentLoading"));
    expect(container.textContent).not.toContain("{originMonths}");
    await chooseAge("ADULT");
    await submit();
    expect(onboard).not.toHaveBeenCalled();
    expect(alerts()).toContain(translate("en_US", "onboarding.consentUnavailable"));
  });
});

describe("onboarding consent", () => {
  it("shows the consent with its purpose, items, the server's live retention months and the right to refuse", async () => {
    for (const locale of locales) {
      await render({ locale });
      const text = container.textContent ?? "";
      for (const key of [
        "onboarding.consentTitle",
        "onboarding.consentIntro",
        "onboarding.consentPurposeLabel",
        "onboarding.consentPurpose",
        "onboarding.consentItemsLabel",
        "onboarding.consentItems",
        "onboarding.consentRetentionLabel",
        "onboarding.consentProvideLabel",
        "onboarding.consentProvide",
        "onboarding.consentRefuseLabel",
        "onboarding.consentRefuse",
        "onboarding.consentCheckbox"
      ]) {
        expect(text, `${locale} ${key}`).toContain(translate(locale, key));
      }
      expect(text, locale).toContain(translate(locale, "onboarding.consentRetention", MONTHS));
      expect(text, locale).not.toMatch(/\{[A-Za-z0-9_]+\}/);
      const box = consentBox();
      expect(box?.checked, locale).toBe(false);
      expect(box?.disabled, locale).toBe(false);
      expect(box?.getAttribute("aria-required"), locale).toBe("true");
      unmount();
    }
  });

  it("offers under 14 beside the two stored age ranges", async () => {
    await render();
    const values = Array.from(container.querySelectorAll('input[name="ageRange"]')).map((input) => (input as HTMLInputElement).value);
    expect(values).toEqual(["UNDER_14", "UNDER_18", "ADULT"]);
    expect(container.textContent).toContain(translate("en_US", "age.under14"));
  });

  // The age decides whether counselors or peers read the letters and cannot be changed later. A choice made beforehand
  // would turn a 15-year-old who skips the question into an adult.
  it("chooses no age beforehand and asks for one before anything else", async () => {
    await render();
    for (const value of ["UNDER_14", "UNDER_18", "ADULT"]) expect(ageRadio(value)?.checked, value).toBe(false);
    const group = ageRadio("ADULT")?.closest('[role="radiogroup"]');
    expect(group?.getAttribute("aria-required")).toBe("true");
    expect(group?.getAttribute("aria-invalid")).toBe("false");
    expect(group?.textContent).toContain(translate("en_US", "onboarding.ageHint"));

    // Consenting is not enough.
    await act(async () => consentBox()?.click());
    await submit();
    expect(onboard).not.toHaveBeenCalled();
    expect(alerts()).toEqual([translate("en_US", "onboarding.ageRequired")]);
    expect(group?.getAttribute("aria-invalid")).toBe("true");
    expect(group?.getAttribute("aria-describedby")).toContain("onboarding-age-error");
    expect(document.activeElement).toBe(ageRadio("UNDER_14"));

    // Choosing one clears the message and keeps the consent.
    await chooseAge("ADULT");
    expect(alerts()).toEqual([]);
    expect(group?.getAttribute("aria-invalid")).toBe("false");
    expect(consentBox()?.checked).toBe(true);
    vi.mocked(onboard).mockResolvedValueOnce(CREATED);
    await submit();
    expect(vi.mocked(onboard).mock.calls[0][0]).toMatchObject({ ageRange: "ADULT", sensitiveConsent: true });
  });

  it("creates no session without the consent: no API call, an announced message, focus on the box", async () => {
    await render();
    await chooseAge("ADULT");
    await submit();
    expect(onboard).not.toHaveBeenCalled();
    expect(alerts()).toContain(translate("en_US", "onboarding.consentRequired"));
    const box = consentBox();
    expect(box?.getAttribute("aria-invalid")).toBe("true");
    expect(box?.getAttribute("aria-describedby")).toBe("onboarding-consent-error");
    expect(document.activeElement).toBe(box);

    // Checking the box clears the message.
    const consentLabel = box?.closest("label");
    expect(consentLabel?.getAttribute("data-invalid")).toBe("true");
    expect(container.querySelector('[data-testid="onboarding-submit-blocker"]')?.textContent).toContain(
      translate("en_US", "onboarding.consentSubmitHint")
    );

    await act(async () => box?.click());
    expect(alerts()).toEqual([]);
    expect(consentBox()?.getAttribute("aria-invalid")).toBe("false");
    expect(consentLabel?.getAttribute("data-invalid")).toBe("false");
    expect(container.querySelector('[data-testid="onboarding-submit-blocker"]')).toBeNull();
  });

  it("keeps the returning-user recovery section collapsed and optional by default, opening it on invalid_code", async () => {
    await render();
    const disclosure = container.querySelector('[data-testid="onboarding-restore-disclosure"]') as HTMLDetailsElement | null;
    expect(disclosure).not.toBeNull();
    expect(disclosure?.open).toBe(false);
    expect(disclosure?.querySelector("summary")?.textContent).toContain(translate("en_US", "onboarding.restoreOptionalBadge"));
    expect(container.textContent).toContain(translate("en_US", "onboarding.restoreFirstTimeHint"));
    unmount();

    search = new URLSearchParams("error=invalid_code");
    await render();
    const opened = container.querySelector('[data-testid="onboarding-restore-disclosure"]') as HTMLDetailsElement | null;
    expect(opened?.open).toBe(true);
  });

  it("sends the consent and the version of the wording that was shown", async () => {
    vi.mocked(onboard).mockResolvedValueOnce(CREATED);
    await render();
    await act(async () => ageRadio("UNDER_18")?.click());
    await act(async () => consentBox()?.click());
    await submit();
    expect(onboard).toHaveBeenCalledTimes(1);
    expect(onboard).toHaveBeenCalledWith({
      language: "en_US",
      ageRange: "UNDER_18",
      preferredReplyType: "COMFORT",
      sensitiveConsent: true,
      consentVersion: translate("en_US", "onboarding.consentVersion")
    });
    expect(container.textContent).toContain("46HZ-ABCD-EFGH");
  });

  it("points to the full privacy policy beside the consent, in every locale", async () => {
    for (const locale of locales) {
      await render({ locale });
      const fieldset = consentBox()?.closest("fieldset");
      expect(fieldset?.textContent, locale).toContain(translate(locale, "privacy.onboardingNote"));
      const link = fieldset?.querySelector('a[href="/privacy"]');
      expect(link?.textContent, locale).toBe(translate(locale, "privacy.link"));
      unmount();
    }
  });
});

describe("onboarding under 14", () => {
  it("makes no account and calls no API: the youth line, the EXIT link and what happens next are shown", async () => {
    await render();
    await act(async () => ageRadio("UNDER_14")?.click());
    // Choosing alone changes nothing on the page; the answer is given with the button.
    expect(createForm()).not.toBeNull();
    await submit();

    expect(onboard).not.toHaveBeenCalled();
    expect(createForm()).toBeNull();
    expect(consentBox()).toBeNull();
    const text = container.textContent ?? "";
    for (const key of ["onboarding.under14Title", "onboarding.under14Body", "onboarding.under14Youth", "onboarding.under14NoAccount"]) {
      expect(text, key).toContain(translate("en_US", key));
    }
    expect(text).not.toMatch(/\{[A-Za-z0-9_]+\}/);
    // The youth line first, then the primary line; Mainland China lines only when the operator shows them.
    expect(telLinks().slice(0, 2)).toEqual(["tel:1388", "tel:109"]);
    expect(telLinks()).not.toContain("tel:12355");
    const exit = container.querySelector('a[href="/support-resources"]');
    expect(exit?.textContent).toContain(translate("en_US", "onboarding.under14Support"));
    // Focus moves to the notice the answer brought up.
    expect(document.activeElement?.id).toBe("under14-notice-title");
    // Restoring an existing letterbox with its code is not a sign-up and stays possible (expanded immediately).
    expect(container.querySelector("#migrationCodeInput")).not.toBeNull();
    expect(
      (container.querySelector('[data-testid="onboarding-restore-disclosure"]') as HTMLDetailsElement | null)?.open
    ).toBe(true);
  });

  it("answers under 14 before the consent is looked at, and never sends it", async () => {
    await render();
    await act(async () => consentBox()?.click());
    await act(async () => ageRadio("UNDER_14")?.click());
    await submit();
    expect(onboard).not.toHaveBeenCalled();
    expect(container.textContent).toContain(translate("en_US", "onboarding.under14Title"));
  });

  it("works without a server: no public config, and still the notice", async () => {
    await render({ config: "none" });
    await act(async () => ageRadio("UNDER_14")?.click());
    await submit();
    expect(onboard).not.toHaveBeenCalled();
    expect(telLinks()).toContain("tel:1388");
  });

  it("remembers the answer on this device: the age question is not asked again on the next visit", async () => {
    await render();
    await act(async () => ageRadio("UNDER_14")?.click());
    await submit();
    const until = readUnder14Hold();
    expect(until).not.toBeNull();
    unmount();

    await render();
    expect(createForm()).toBeNull();
    expect(ageRadio("ADULT")).toBeNull();
    expect(container.textContent).toContain(translate("en_US", "onboarding.under14Title"));
    expect(telLinks()).toContain("tel:1388");
    // A remembered answer does not take the focus on page load.
    expect(document.activeElement?.id).not.toBe("under14-notice-title");
    expect(onboard).not.toHaveBeenCalled();
  });

  it("asks again once the remembered time has passed", async () => {
    document.cookie = `${UNDER14_COOKIE}=${Date.now() - 1000}; Path=${UNDER14_COOKIE_PATH}`;
    await render();
    expect(createForm()).not.toBeNull();
    expect(ageRadio("UNDER_14")?.checked).toBe(false);
    expect(container.textContent).not.toContain(translate("en_US", "onboarding.under14Title"));
  });

  it("shows the same notice when the server itself refuses the age", async () => {
    vi.mocked(onboard).mockRejectedValueOnce(new ApiError(403, "UNDER_14"));
    await render();
    await chooseAge("ADULT");
    await act(async () => consentBox()?.click());
    await submit();
    expect(onboard).toHaveBeenCalledTimes(1);
    expect(createForm()).toBeNull();
    expect(container.textContent).toContain(translate("en_US", "onboarding.under14Title"));
    expect(alerts()).toEqual([]);
  });

  it("lists only bundled lines: the youth line and the primary line of each shown region", () => {
    expect(under14Hotlines(false).map((hotline) => hotline.tel)).toEqual(["1388", "109"]);
    expect(under14Hotlines(true).map((hotline) => hotline.tel)).toEqual(["1388", "109", "12355", "4001619995"]);
  });
});

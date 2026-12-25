// @vitest-environment jsdom
// `/settings/consent`: the consent asked again after its wording changed (`consentRenewal`). It names the server's live
// months, sends the version it shows, never shows an older wording as the new one, and leads back to what was
// interrupted.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/settings/consent"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getPublicConfig: vi.fn(),
  renewConsent: vi.fn(),
  updatePreferences: vi.fn(() => Promise.resolve({}))
}));
type Person = { id: string; suspended: boolean; consentRenewal?: string };
const session = {
  status: "ready",
  user: null as Person | null,
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn((user: Person) => {
    session.user = user;
  })
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { ConsentView } from "@/components/views/ConsentView";
import { ApiError } from "@/lib/api/client";
import { getPublicConfig, renewConsent } from "@/lib/api/endpoints";
import type { PublicConfig, UserProfile } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { consentNextPath, consentVersion } from "@/lib/consent";
import { useConsentGiven, useRequireUser, withoutConsentError } from "@/lib/guards";
import { I18nProvider, translate } from "@/lib/i18n";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = (key: Parameters<typeof translate>[1], values?: Record<string, string>) => translate("en_US", key, values);
const VERSION = consentVersion("en_US");

let root: Root | undefined;
let container: HTMLDivElement;

async function settle() {
  for (let i = 0; i < 5; i++) await act(async () => void (await Promise.resolve()));
}

async function render(view: React.ReactNode = <ConsentView />) {
  const tree = () => (
    <I18nProvider locale="en_US">
      <ConfigProvider>{view}</ConfigProvider>
    </I18nProvider>
  );
  if (!root) {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  }
  await act(async () => root?.render(tree()));
  await settle();
}

const box = () => container.querySelector<HTMLInputElement>('input[name="sensitiveConsent"]')!;
async function submit() {
  await act(async () => {
    container.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  });
  await settle();
}

beforeEach(() => {
  search = new URLSearchParams();
  session.user = { id: "u1", suspended: false, consentRenewal: VERSION };
  vi.mocked(getPublicConfig).mockResolvedValue({
    privacy: { originRetentionMonths: 6, troublingRetentionMonths: 24 }
  } as unknown as PublicConfig);
  vi.mocked(renewConsent).mockResolvedValue({ id: "u1", suspended: false } as unknown as UserProfile);
});

afterEach(async () => {
  await act(async () => root?.unmount());
  root = undefined;
  container?.remove();
  vi.clearAllMocks();
});

describe("the consent asked again", () => {
  it("names the live months and what refusing means here, and sends the version it shows", async () => {
    search = new URLSearchParams({ next: "/write" });
    await render();
    expect(container.textContent).toContain(en("onboarding.consentRetention", { originMonths: "6", troublingMonths: "24" }));
    expect(container.textContent).toContain(en("consent.renewRefuse"));
    expect(container.textContent).not.toContain(en("onboarding.consentRefuse"));
    // What changed comes first, in short, and the whole wording after it.
    const changes = container.querySelector('[data-testid="consent-changes"]')!;
    expect(changes.querySelector("h2")?.textContent).toBe(en("consent.changesTitle"));
    expect([...changes.querySelectorAll("li")].map((li) => li.textContent)).toEqual(en("consent.changes").split("\n"));
    expect(changes.compareDocumentPosition(container.querySelector("dl")!)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);

    await submit();
    expect(renewConsent).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(box());
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(en("consent.renewRequired"));

    await act(async () => box().click());
    await submit();
    expect(renewConsent).toHaveBeenCalledWith({ sensitiveConsent: true, consentVersion: VERSION });
    expect(router.replace).toHaveBeenCalledWith("/write");
  });

  it("stays and says so when nothing was interrupted", async () => {
    await render();
    await act(async () => box().click());
    await submit();
    await render();
    expect(router.replace).not.toHaveBeenCalled();
    expect(container.querySelector("form")).toBeNull();
    expect(container.querySelector('[role="status"]')?.textContent).toContain(en("consent.renewDone"));
    expect(document.activeElement).toBe(container.querySelector("h1"));
    // Nothing is asked any more, and the heading says so too.
    expect(container.querySelector("h1")?.textContent).toBe(en("onboarding.consentTitle"));
  });

  it("asks an older page to load again instead of showing its wording", async () => {
    session.user = { id: "u1", suspended: false, consentRenewal: "2999-01-01" };
    await render();
    expect(container.querySelector("form")).toBeNull();
    expect(container.textContent).toContain(en("consent.renewUpdate"));

    // The wording changed while the page stood open.
    session.user = { id: "u1", suspended: false, consentRenewal: VERSION };
    vi.mocked(renewConsent).mockRejectedValue(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "consentVersion", code: "outdated" }])
    );
    await render();
    await act(async () => box().click());
    await submit();
    expect(container.querySelector("form")).toBeNull();
    expect(container.textContent).toContain(en("consent.renewUpdate"));
  });

  it("goes on only to a place it interrupts", () => {
    // The embedded export serves every page with a trailing slash.
    for (const path of ["/reply/abc_1", "/reply/abc_1/"]) expect(consentNextPath(path)).toBe("/reply/abc_1");
    expect(consentNextPath("/write/")).toBe("/write");
    for (const other of [null, "", "//example.com", "https://example.com", "/admin", "/write/../admin", "/reply/a/b"]) {
      expect(consentNextPath(other)).toBeNull();
    }
  });
});

describe("a page for writing", () => {
  it("hears once that the consent was given, and drops only the error that asked for it", async () => {
    const given = vi.fn();
    function Page() {
      useConsentGiven(given);
      return null;
    }
    await render(<Page />);
    expect(given).not.toHaveBeenCalled();
    session.user = { id: "u1", suspended: false };
    await render(<Page />);
    await render(<Page />);
    expect(given).toHaveBeenCalledTimes(1);
    // Leaving is no consent.
    session.user = { id: "u1", suspended: false, consentRenewal: VERSION };
    await render(<Page />);
    session.user = null;
    await render(<Page />);
    expect(given).toHaveBeenCalledTimes(1);
    const offline = new ApiError(0, "INTERNAL");
    expect(withoutConsentError(new ApiError(403, "CONSENT_REQUIRED"))).toBeNull();
    expect(withoutConsentError(offline)).toBe(offline);
  });

  function Writing() {
    return <p>{useRequireUser({ writes: true }).status}</p>;
  }

  it("asks first on the way in, and never takes an open page away", async () => {
    window.history.replaceState(null, "", "/write/");
    await render(<Writing />);
    expect(router.replace).toHaveBeenCalledWith("/settings/consent?next=%2Fwrite");

    // Entered while the consent was good; the profile says otherwise later.
    await act(async () => root?.unmount());
    root = undefined;
    router.replace.mockClear();
    session.user = { id: "u1", suspended: false };
    await render(<Writing />);
    session.user = { id: "u1", suspended: false, consentRenewal: VERSION };
    await render(<Writing />);
    await render(<Writing />);
    expect(container.textContent).toBe("ready");
    expect(router.replace).not.toHaveBeenCalled();
  });
});

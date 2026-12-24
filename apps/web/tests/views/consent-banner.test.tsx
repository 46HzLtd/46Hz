// @vitest-environment jsdom
// The way to the consent that is asked for again: on every page, beside typed text and not in its place, and also when
// the page was read before the server asked.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

let pathname = "/inbox";
vi.mock("next/navigation", () => ({ usePathname: () => pathname }));
vi.mock("@/lib/api/endpoints", () => ({ getMe: vi.fn(), updatePreferences: vi.fn(() => Promise.resolve({})) }));
type Person = { id: string; suspended: boolean; consentRenewal?: string };
const session = {
  user: null as Person | null,
  setUser: vi.fn((user: Person) => {
    session.user = user;
  })
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { ConsentBanner } from "@/components/consent-banner";
import { api } from "@/lib/api/client";
import { getMe } from "@/lib/api/endpoints";
import type { MeResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let container: HTMLDivElement;

async function render() {
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <ConsentBanner />
      </I18nProvider>
    );
  });
}

const link = () => container.querySelector("a");
const asked: Person = { id: "u1", suspended: false, consentRenewal: "2027-01-15" };
const answers = (user: Person) => vi.mocked(getMe).mockResolvedValue({ user } as unknown as MeResponse);

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  answers(asked);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("the consent banner", () => {
  it("shows for as long as the server asks, except on the consent page and to a suspended person", async () => {
    session.user = { id: "u1", suspended: false };
    await render();
    expect(link()).toBeNull();
    session.user = asked;
    for (const [path, shown] of [
      ["/inbox", true],
      ["/settings/consent", false],
      ["/settings/consent/", false],
      ["/admin/counsel", false]
    ] as const) {
      pathname = path;
      await render();
      expect(link() !== null, path).toBe(shown);
    }
    pathname = "/inbox";
    session.user = { ...asked, suspended: true };
    await render();
    expect(link()).toBeNull();
  });

  it("opens the consent beside a page that may hold typed text", async () => {
    session.user = asked;
    for (const path of ["/write", "/write/review/", "/reply/abc", "/letters/abc/"]) {
      pathname = path;
      await render();
      expect(link()?.target, path).toBe("_blank");
      expect(link()?.textContent).toBe(translate("en_US", "consent.bannerLinkNewTab"));
    }
    pathname = "/inbox";
    await render();
    expect(link()?.target).toBe("");
  });

  it("appears when a call is refused although the page was read before, and reads again on the way back", async () => {
    pathname = "/write";
    session.user = { id: "u1", suspended: false };
    await render();
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ error: { code: "CONSENT_REQUIRED" } }), { status: 403 }))
    );
    await act(async () => {
      await api("/letters/preview", { method: "POST", body: {} }).catch(() => undefined);
    });
    await render();
    expect(link()).not.toBeNull();

    answers({ id: "u1", suspended: false });
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await render();
    expect(link()).toBeNull();
    // Without anything asked, coming back to the tab asks the server nothing.
    vi.mocked(getMe).mockClear();
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(getMe).not.toHaveBeenCalled();
  });
});

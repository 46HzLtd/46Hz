// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const mockReplace = vi.fn();
let mockSearch = "";
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: mockReplace, refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(mockSearch),
  usePathname: () => "/admin/settings"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getAdminSettings: vi.fn(),
  getAiUsage: vi.fn(() => new Promise(() => {})),
  getPublicConfig: vi.fn(),
  resetAdminSettings: vi.fn(),
  // The AI settings ask when they are on screen; here the answer never comes.
  testAiConnection: vi.fn(() => new Promise(() => {})),
  updateAdminSettings: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "ADMIN",
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminSettingsView } from "@/components/views/AdminSettingsView";
import { ApiError } from "@/lib/api/client";
import { getAdminSettings, getPublicConfig, updateAdminSettings } from "@/lib/api/endpoints";
import type { PublicConfig } from "@/lib/api/types.gen";
import { ConfigProvider } from "@/lib/config/provider";
import { I18nProvider, locales, translate, type StandardLocale } from "@/lib/i18n";
import { RESPONSE, withoutServed } from "./settings-fixtures";

/** Unlike the build default and the fixture, so the subtitle's lease visibly comes from `/config/public`… */
const PUBLIC_LEASE = 33;
/** …or from the settings response. */
const RESPONSE_LEASE = 27;

let root: Root;
let container: HTMLDivElement;

async function render(locale: StandardLocale = "en_US") {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <ConfigProvider>
        <I18nProvider locale={locale}>
          <AdminSettingsView />
        </I18nProvider>
      </ConfigProvider>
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
  mockSearch = "";
  window.history.replaceState(null, "", "/admin/settings");
  vi.clearAllMocks();
});

const subtitle = (locale: StandardLocale, minutes: number) =>
  translate(locale, "admin.settingsSubtitle", { leaseDurationMinutes: String(minutes) });

describe("AdminSettingsView", () => {
  it("states the live lease of /config/public in the subtitle until the settings response answers", async () => {
    vi.mocked(getPublicConfig).mockResolvedValue({ claiming: { leaseDurationMinutes: PUBLIC_LEASE } } as unknown as PublicConfig);
    vi.mocked(getAdminSettings).mockReturnValue(new Promise(() => undefined));
    for (const locale of locales) {
      await render(locale);
      expect(container.textContent, locale).toContain(subtitle(locale, PUBLIC_LEASE));
      expect(withoutServed(subtitle(locale, PUBLIC_LEASE), String(PUBLIC_LEASE)), `${locale}: a number by hand`).not.toMatch(/\d/);
      unmount();
    }
  });

  it("states the lease of the settings response in the subtitle once it answers", async () => {
    vi.mocked(getPublicConfig).mockResolvedValue({ claiming: { leaseDurationMinutes: PUBLIC_LEASE } } as unknown as PublicConfig);
    vi.mocked(getAdminSettings).mockResolvedValue({
      ...RESPONSE,
      settings: { ...RESPONSE.settings, leaseDurationMinutes: RESPONSE_LEASE }
    });
    await render();
    expect(container.textContent).toContain(subtitle("en_US", RESPONSE_LEASE));
    expect((container.querySelector('input[name="leaseDurationMinutes"]') as HTMLInputElement).value).toBe(String(RESPONSE_LEASE));
  });

  it("opens the sub-tab requested by ?tab= and preserves the owning tab on 422 validation errors", async () => {
    mockSearch = "tab=ai";
    vi.mocked(getPublicConfig).mockResolvedValue({ claiming: { leaseDurationMinutes: PUBLIC_LEASE } } as unknown as PublicConfig);
    vi.mocked(getAdminSettings).mockResolvedValue(RESPONSE);
    vi.mocked(updateAdminSettings).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "privacyPolicyEffectiveDate", code: "pattern" }])
    );

    await render();
    expect(container.querySelector("#settings-tab-ai")?.getAttribute("aria-selected")).toBe("true");
    expect((container.querySelector("#settings-panel-ai") as HTMLElement).hidden).toBe(false);

    const form = container.querySelector("form") as HTMLFormElement;
    await act(async () => {
      form.requestSubmit();
    });
    await act(async () => {
      await Promise.resolve();
    });

    expect(mockReplace).toHaveBeenCalledWith("/admin/settings?tab=privacy&error=validation");
    expect(container.querySelector("#settings-tab-privacy")?.getAttribute("aria-selected")).toBe("true");
  });
});

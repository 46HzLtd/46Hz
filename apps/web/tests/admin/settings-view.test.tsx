// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/settings"
}));
vi.mock("@/lib/api/endpoints", () => ({
  getAdminSettings: vi.fn(),
  getPublicConfig: vi.fn(),
  resetAdminSettings: vi.fn(),
  testAiConnection: vi.fn(),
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
import { getAdminSettings, getPublicConfig } from "@/lib/api/endpoints";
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
});

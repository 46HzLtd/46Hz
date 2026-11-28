// @vitest-environment jsdom
// Logging out from the staff console while a provision's bundle waits in memory unconfirmed: the button asks first
// and drops the bundle only after that answer; without a pending bundle (or with a confirmed one) it logs out at once.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin"
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogin: vi.fn(),
  adminLoginOptions: vi.fn(async () => new Promise(() => undefined)),
  staffEnroll: vi.fn(),
  staffEnrollOptions: vi.fn(),
  adminLogout: vi.fn(),
  getAdminDashboard: vi.fn()
}));
vi.mock("@/lib/events/provider", () => ({
  useHzEvent: vi.fn()
}));

const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "ADMIN" as const,
  staff: { id: "acct-rep", loginId: "lead", displayName: "Lead", role: "ADMIN" as const },
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminView } from "@/components/views/AdminView";
import { ApiError } from "@/lib/api/client";
import { adminLogout, getAdminDashboard } from "@/lib/api/endpoints";
import type { ProvisionResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import {
  confirmPendingBundle,
  dropPendingBundle,
  getPendingBundle,
  savePendingBundle,
  setPendingBundle
} from "@/lib/pending-bundle";

const BUNDLE = {
  provision: { id: "case-9", bundleSha256: "ab".repeat(32) },
  bundleFileName: "46hz-bundle-case-9.json",
  bundleBase64: "e30="
} as unknown as ProvisionResponse;

const en = (key: string) => translate("en_US", key);

let root: Root | undefined;
let container: HTMLDivElement;

beforeEach(() => {
  // Never resolves: the header (with the logout button) is all these tests need.
  vi.mocked(getAdminDashboard).mockReturnValue(new Promise(() => undefined));
  Object.defineProperty(URL, "createObjectURL", { value: vi.fn(() => "blob:bundle"), configurable: true, writable: true });
  Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true, writable: true });
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
});

afterEach(() => {
  act(() => root?.unmount());
  root = undefined;
  container?.remove();
  dropPendingBundle();
  vi.clearAllMocks();
  vi.restoreAllMocks();
});

async function flush() {
  for (let i = 0; i < 4; i++) {
    await act(async () => {
      await Promise.resolve();
    });
  }
}

async function renderAdmin() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root?.render(
      <I18nProvider locale="en_US">
        <AdminView />
      </I18nProvider>
    );
  });
  await flush();
}

function logoutForm(): HTMLFormElement {
  const button = Array.from(container.querySelectorAll("button")).find((node) => node.textContent?.trim() === en("admin.logout"));
  return button?.closest("form") as HTMLFormElement;
}

async function submitLogout() {
  await act(async () => {
    logoutForm().requestSubmit();
  });
  await flush();
}

const question = () => container.querySelector('[aria-describedby="admin-logout-bundle-confirm"]') as HTMLElement | null;

async function clickIn(scope: HTMLElement, label: string) {
  const button = Array.from(scope.querySelectorAll("button")).find((node) => node.textContent?.trim() === label);
  if (!button) throw new Error(`no button ${label}`);
  await act(async () => button.click());
  await flush();
}

describe("logging out with a bundle in memory", () => {
  it("asks first while the bundle is unconfirmed, and drops it only after the answer", async () => {
    vi.mocked(adminLogout).mockResolvedValue(undefined as never);
    setPendingBundle(BUNDLE);
    await renderAdmin();

    await submitLogout();
    expect(adminLogout).not.toHaveBeenCalled();
    expect(question()?.textContent).toContain(en("admin.requestsBundleSignOutConfirm"));
    expect(document.activeElement?.id).toBe("admin-logout-bundle-confirm");

    await clickIn(question() as HTMLElement, en("common.cancel"));
    expect(question()).toBeNull();
    expect(adminLogout).not.toHaveBeenCalled();
    expect(getPendingBundle()).not.toBeNull();

    await submitLogout();
    await clickIn(question() as HTMLElement, en("admin.logout"));
    expect(adminLogout).toHaveBeenCalledTimes(1);
    expect(session.clear).toHaveBeenCalledWith("staff");
    expect(getPendingBundle()).toBeNull();
  });

  it("keeps the bundle when the logout itself fails", async () => {
    vi.mocked(adminLogout).mockRejectedValue(new ApiError(500, "INTERNAL"));
    setPendingBundle(BUNDLE);
    await renderAdmin();
    await submitLogout();
    await clickIn(question() as HTMLElement, en("admin.logout"));
    expect(adminLogout).toHaveBeenCalledTimes(1);
    expect(session.clear).not.toHaveBeenCalled();
    expect(getPendingBundle()).not.toBeNull();
  });

  it("logs out at once without a pending bundle, or with a confirmed one (which goes)", async () => {
    vi.mocked(adminLogout).mockResolvedValue(undefined as never);
    await renderAdmin();
    await submitLogout();
    expect(question()).toBeNull();
    expect(adminLogout).toHaveBeenCalledTimes(1);

    setPendingBundle(BUNDLE);
    savePendingBundle();
    confirmPendingBundle(true);
    await submitLogout();
    expect(question()).toBeNull();
    expect(adminLogout).toHaveBeenCalledTimes(2);
    expect(getPendingBundle()).toBeNull();
  });
});

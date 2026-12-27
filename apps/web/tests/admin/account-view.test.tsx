// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/account"
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogout: vi.fn(),
  confirmStaffAuthenticator: vi.fn(),
  getStaffAccount: vi.fn(),
  lockStaffSession: vi.fn(),
  replaceStaffAuthenticator: vi.fn(),
  rotateOwnStaffPassphrase: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "MODERATOR",
  staff: { id: "acc-mina", loginId: "mina", displayName: "Mina", role: "MODERATOR" },
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  staffLock: null as null | { locked: boolean; deadline: number | null },
  setStaffLock: vi.fn(),
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminAccountView, rotateFailure } from "@/components/views/AdminAccountView";
import { ApiError } from "@/lib/api/client";
import {
  confirmStaffAuthenticator,
  getStaffAccount,
  lockStaffSession,
  replaceStaffAuthenticator,
  rotateOwnStaffPassphrase
} from "@/lib/api/endpoints";
import type { StaffOwnAccountResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

const ACCOUNT: StaffOwnAccountResponse = {
  account: { id: "acc-mina", loginId: "mina", displayName: "Mina", role: "MODERATOR" },
  status: "ACTIVE",
  lastLoginAt: "2026-11-15T01:00:00Z",
  createdAt: "2026-11-01T00:00:00Z",
  authenticatorSince: "2026-11-02T00:00:00Z",
  sessionExpiresAt: "2026-11-15T13:00:00Z"
};

let root: Root;
let container: HTMLDivElement;

async function render(account: StaffOwnAccountResponse = ACCOUNT) {
  vi.mocked(getStaffAccount).mockResolvedValue(account);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <AdminAccountView />
      </I18nProvider>
    );
  });
  await settle();
}

async function settle() {
  await act(async () => {
    await new Promise((done) => setTimeout(done, 40));
  });
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  session.staffLock = null;
});

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const field = () => container.querySelector('input[name="currentPassphrase"]') as HTMLInputElement;
const button = (label: string) =>
  Array.from(container.querySelectorAll("button")).find((candidate) => candidate.textContent?.trim() === label) as HTMLButtonElement | undefined;
const alerts = () => Array.from(container.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");

async function click(target: HTMLElement | undefined) {
  expect(target).toBeDefined();
  await act(async () => target!.click());
  await settle();
}

async function submit(target: HTMLButtonElement | undefined) {
  expect(target).toBeDefined();
  await act(async () => target!.form!.requestSubmit(target));
  await settle();
}

async function type(target: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  await act(async () => {
    setter?.call(target, value);
    target.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("AdminAccountView", () => {
  it("shows the account details and the three-word passphrase rotation form", async () => {
    await render();
    expect(container.textContent).toContain("Mina");
    expect(container.textContent).toContain(tr("admin.accountCreatedLabel"));
    expect(container.textContent).toContain(tr("admin.roleModerator"));
    expect(container.textContent).toContain(tr("admin.accountPassphraseTitle"));
    expect(container.textContent).toContain(tr("admin.accountPassphraseDesc"));
    expect(button(tr("admin.logout"))).toBeDefined();
    const input = field();
    expect(input.type).toBe("password");
    expect(input.autocomplete).toBe("current-password");
    expect(input.required).toBe(true);
    expect(input.labels?.[0]?.textContent).toBe(tr("admin.accountPassphraseCurrentLabel"));
    expect(container.textContent).not.toMatch(/\{[A-Za-z]+\}/);
    for (const control of container.querySelectorAll("button")) expect(control.className).toContain("min-h-[44px]");
  });

  it("rotates the caller's words, shows the new words once, moves focus to the reveal heading, and refreshes", async () => {
    const NEW_WORDS = "amber cedar willow";
    vi.mocked(rotateOwnStaffPassphrase).mockResolvedValueOnce({
      passphrase: NEW_WORDS,
      session: {
        role: "MODERATOR",
        capabilities: {
          canModerateContent: true,
          canCounsel: false,
          canManageUsers: false,
          canManageResources: false,
          canManageSettings: false,
          canExportCompliancePacket: false
        },
        expiresAt: ACCOUNT.sessionExpiresAt,
        account: ACCOUNT.account
      }
    });
    await render();

    await type(field(), "velvet harbor lantern");
    await submit(button(tr("admin.accountPassphraseRotateSubmit")));

    expect(rotateOwnStaffPassphrase).toHaveBeenCalledWith({ currentPassphrase: "velvet harbor lantern" }, expect.anything());
    expect(field().value).toBe("");
    expect(container.querySelector("[data-passphrase]")?.textContent).toBe(NEW_WORDS);
    expect(container.textContent).toContain(tr("admin.accountPassphraseRotatedTitle"));
    expect(container.textContent).toContain(tr("admin.accountPassphraseRotatedBody"));
    expect(container.textContent).toContain(tr("admin.accountPassphraseRotatedWarning"));
    expect(document.activeElement?.id).toBe("account-passphrase-rotated-title");
    expect(getStaffAccount).toHaveBeenCalledTimes(2);
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain("amber");
    expect(window.location.href).not.toContain("amber");

    await click(button(tr("admin.accountPassphraseRotatedDismiss")));
    expect(container.innerHTML).not.toContain(NEW_WORDS);
  });

  it("keeps the caller signed in on wrong current words, clears the input and moves focus back to it", async () => {
    vi.mocked(rotateOwnStaffPassphrase)
      .mockRejectedValueOnce(new ApiError(401, "INVALID_CREDENTIALS"))
      .mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"));
    await render();

    await type(field(), "wrong current words");
    await submit(button(tr("admin.accountPassphraseRotateSubmit")));
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    expect(field().value).toBe("");
    expect(field().getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(field());
    expect(session.clear).not.toHaveBeenCalled();

    await type(field(), "velvet harbor lantern");
    await submit(button(tr("admin.accountPassphraseRotateSubmit")));
    expect(alerts()).toEqual([tr("admin.rateLimited")]);
    expect(field().value).toBe("velvet harbor lantern");
  });

  it("maps rotation refusals and aborts cleanly", () => {
    expect(rotateFailure(new ApiError(401, "INVALID_CREDENTIALS"))).toEqual({
      key: "error.INVALID_CREDENTIALS",
      field: "currentPassphrase",
      clearSecrets: true
    });
    expect(rotateFailure(new ApiError(429, "RATE_LIMITED"))).toEqual({
      key: "admin.rateLimited",
      field: null,
      clearSecrets: false
    });
    expect(rotateFailure(new ApiError(422, "VALIDATION_FAILED", [{ field: "currentPassphrase", code: "type" }]))?.field).toBe(
      "currentPassphrase"
    );
    expect(rotateFailure(new ApiError(500, "INTERNAL"))?.key).toBe("error.INTERNAL");
    expect(rotateFailure(new DOMException("aborted", "AbortError"))).toBeNull();
  });

  it("moves to another authenticator app: a code of the old one, then the new one's first code", async () => {
    const enrollment = {
      secret: "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
      otpauthUri: "otpauth://totp/46Hz:mina?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
      qrRows: ["101", "010", "101"],
      issuer: "46Hz",
      accountName: "mina"
    };
    vi.mocked(replaceStaffAuthenticator)
      .mockRejectedValueOnce(new ApiError(401, "STAFF_CODE_INVALID"))
      .mockResolvedValueOnce({ ticket: "ticket-1", expiresAt: "2026-11-15T01:15:00Z", enrollment });
    vi.mocked(confirmStaffAuthenticator).mockResolvedValueOnce({} as never);
    await render();
    const code = () => container.querySelector('input[name="code"]') as HTMLInputElement;
    expect(container.textContent).toContain(tr("admin.accountAuthenticatorDesc"));
    expect(code().labels?.[0]?.textContent).toBe(tr("admin.accountAuthenticatorCurrentLabel"));

    // A wrong code is about this form: the caller stays signed in.
    await type(code(), "000000");
    await submit(button(tr("admin.accountAuthenticatorStart")));
    expect(alerts()).toEqual([tr("error.STAFF_CODE_INVALID")]);
    expect(code().value).toBe("");
    expect(document.activeElement).toBe(code());
    expect(session.clear).not.toHaveBeenCalled();

    await type(code(), "123 456");
    await submit(button(tr("admin.accountAuthenticatorStart")));
    expect(replaceStaffAuthenticator).toHaveBeenLastCalledWith({ code: "123456" });
    expect(container.querySelector('svg[role="img"]')?.getAttribute("aria-label")).toBe(tr("admin.authenticatorQrLabel"));
    expect(container.textContent).toContain(tr("admin.accountAuthenticatorNewBody"));
    expect(code().labels?.[0]?.textContent).toBe(tr("admin.codeLabel"));

    await type(code(), "654321");
    await submit(button(tr("admin.accountAuthenticatorConfirm")));
    expect(confirmStaffAuthenticator).toHaveBeenCalledWith({ ticket: "ticket-1", code: "654321" });
    const said = Array.from(container.querySelectorAll('[role="status"]')).map((node) => node.textContent);
    expect(said).toContain(tr("admin.accountAuthenticatorChanged"));
    expect(container.innerHTML).not.toContain("JBSWY3DP");
    expect(session.refresh).toHaveBeenCalledTimes(1);
  });

  it("has no authenticator section and no lock button for a development account", async () => {
    await render({ ...ACCOUNT, authenticatorSince: null });
    expect(container.textContent).not.toContain(tr("admin.accountAuthenticatorTitle"));
    expect(button(tr("admin.accountLockNow"))).toBeUndefined();
  });

  it("locks the console at once", async () => {
    session.staffLock = { locked: false, deadline: Date.now() + 1_800_000 };
    vi.mocked(lockStaffSession).mockResolvedValueOnce({ locked: true, lockInSeconds: null });
    await render();
    await click(button(tr("admin.accountLockNow")));
    expect(session.setStaffLock).toHaveBeenCalledWith({ locked: true, lockInSeconds: null });
  });
});

// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/account"
}));
vi.mock("@/lib/api/endpoints", () => ({
  addStaffPasskey: vi.fn(),
  addStaffPasskeyOptions: vi.fn(),
  getStaffAccount: vi.fn(),
  listOwnStaffPasskeys: vi.fn(),
  removeOwnStaffPasskey: vi.fn(),
  renameOwnStaffPasskey: vi.fn()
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
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminAccountView, nicknameRefused, passkeyMessage } from "@/components/views/AdminAccountView";
import { ApiError } from "@/lib/api/client";
import {
  addStaffPasskey,
  addStaffPasskeyOptions,
  getStaffAccount,
  listOwnStaffPasskeys,
  removeOwnStaffPasskey,
  renameOwnStaffPasskey
} from "@/lib/api/endpoints";
import type { StaffOwnAccountResponse, StaffPasskeyListResponse } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";
import {
  ASSERTION_JSON,
  CREATION_OPTIONS,
  REGISTRATION_JSON,
  REQUEST_OPTIONS,
  b64u,
  ceremonyError,
  credentials,
  fakeAssertion,
  fakeRegistration,
  stubPasskeys,
  unstubPasskeys
} from "./passkey-fakes";

const ACCOUNT: StaffOwnAccountResponse = {
  account: { id: "acc-mina", loginId: "mina", displayName: "Mina", role: "MODERATOR" },
  status: "ACTIVE",
  passkeys: 2,
  lastLoginAt: "2026-11-15T01:00:00Z",
  createdAt: "2026-11-01T00:00:00Z",
  sessionExpiresAt: "2026-11-15T13:00:00Z"
};
/** Unlike the server's limits, so the bounds visibly come from the response. */
const PASSKEYS: StaffPasskeyListResponse = {
  items: [
    { id: "pk-1", nickname: "Laptop", createdAt: "2026-11-02T00:00:00Z", lastUsedAt: "2026-11-15T01:00:00Z", backedUp: false },
    { id: "pk-2", nickname: "Phone", createdAt: "2026-11-03T00:00:00Z", lastUsedAt: null, backedUp: true }
  ],
  limits: { nickname: { min: 2, max: 33 }, max: 4 }
};

let root: Root;
let container: HTMLDivElement;

async function render(passkeys: StaffPasskeyListResponse = PASSKEYS, account: StaffOwnAccountResponse = ACCOUNT) {
  vi.mocked(getStaffAccount).mockResolvedValue(account);
  vi.mocked(listOwnStaffPasskeys).mockResolvedValue(passkeys);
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

beforeEach(() => stubPasskeys());

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  unstubPasskeys();
});

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const row = (id: string) => container.querySelector(`li[aria-labelledby="passkey-${id}-name"]`) as HTMLElement;
const button = (scope: ParentNode, label: string) =>
  Array.from(scope.querySelectorAll("button")).find((candidate) => candidate.textContent?.trim() === label) as HTMLButtonElement | undefined;
const alerts = (scope: ParentNode = container) => Array.from(scope.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");
const status = () => container.querySelector('[role="status"]')?.textContent ?? "";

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
  it("shows the account and its passkeys (names, dates, synced or one device), and no words or codes", async () => {
    await render();
    expect(container.textContent).toContain("Mina");
    expect(container.textContent).toContain(tr("admin.accountCreatedLabel"));
    expect(container.textContent).toContain(tr("admin.roleModerator"));
    expect(container.textContent).toContain(tr("admin.accountPasskeysUsage", { count: "2", max: "4" }));
    expect(row("pk-1").textContent).toContain("Laptop");
    expect(row("pk-1").textContent).toContain(tr("admin.passkeyDeviceBound"));
    expect(row("pk-2").textContent).toContain(tr("admin.passkeySynced"));
    expect(row("pk-2").textContent).toContain(tr("admin.passkeyNeverUsed"));
    expect(container.querySelector('input[type="password"]')).toBeNull();
    expect(container.textContent).not.toMatch(/\{[A-Za-z]+\}/);
    for (const control of container.querySelectorAll("button")) expect(control.className).toContain("min-h-[44px]");
  });

  it("renames a passkey, checking the name in the page and taking the server's refusal", async () => {
    vi.mocked(renameOwnStaffPasskey)
      .mockRejectedValueOnce(new ApiError(422, "VALIDATION_FAILED", [{ field: "nickname", code: "control_chars" }]))
      .mockResolvedValueOnce({ ...PASSKEYS.items[0], nickname: "Work laptop" });
    await render();
    await click(button(row("pk-1"), tr("admin.staffRename")));
    const input = row("pk-1").querySelector('input[name="nickname"]') as HTMLInputElement;
    expect(document.activeElement).toBe(input);
    expect(input.value).toBe("Laptop");
    expect(input.maxLength).toBe(33);

    await type(input, " x ");
    await submit(button(row("pk-1"), tr("admin.staffRenameSave")));
    expect(renameOwnStaffPasskey).not.toHaveBeenCalled();
    expect(alerts(row("pk-1"))).toEqual([tr("admin.staffDisplayNameInvalid", { min: "2", max: "33" })]);

    await type(input, "Work laptop");
    await submit(button(row("pk-1"), tr("admin.staffRenameSave")));
    expect(alerts(row("pk-1"))).toEqual([tr("admin.staffDisplayNameInvalid", { min: "2", max: "33" })]);

    await submit(button(row("pk-1"), tr("admin.staffRenameSave")));
    expect(renameOwnStaffPasskey).toHaveBeenLastCalledWith("pk-1", { nickname: "Work laptop" });
    expect(listOwnStaffPasskeys).toHaveBeenCalledTimes(2);
    expect(status()).toBe(tr("admin.staffSaved"));
  });

  it("removes a passkey after a confirmation and refreshes the re-issued session", async () => {
    vi.mocked(removeOwnStaffPasskey).mockResolvedValueOnce({} as never);
    await render();
    await click(button(row("pk-2"), tr("admin.passkeyRemove")));
    const prompt = row("pk-2").querySelector("#passkey-pk-2-prompt");
    expect(prompt?.textContent).toBe(tr("admin.passkeyRemoveConfirm", { name: "Phone" }));
    expect(document.activeElement).toBe(prompt);
    expect(removeOwnStaffPasskey).not.toHaveBeenCalled();

    await click(button(row("pk-2"), tr("admin.passkeyRemove")));
    expect(removeOwnStaffPasskey).toHaveBeenCalledWith("pk-2");
    expect(listOwnStaffPasskeys).toHaveBeenCalledTimes(2);
    expect(getStaffAccount).toHaveBeenCalledTimes(2);
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(status()).toBe(tr("admin.passkeyRemoved"));
  });

  it("never offers to remove the only passkey, and says the server's LAST_PASSKEY refusal", async () => {
    await render({ ...PASSKEYS, items: [PASSKEYS.items[0]] });
    expect(button(row("pk-1"), tr("admin.passkeyRemove"))).toBeUndefined();
    expect(row("pk-1").textContent).toContain(tr("admin.passkeyLastNote"));
    act(() => root.unmount());
    container.remove();

    vi.mocked(removeOwnStaffPasskey).mockRejectedValueOnce(new ApiError(409, "LAST_PASSKEY"));
    await render();
    await click(button(row("pk-1"), tr("admin.passkeyRemove")));
    await click(button(row("pk-1"), tr("admin.passkeyRemove")));
    expect(alerts(row("pk-1"))).toEqual([tr("error.LAST_PASSKEY")]);
    expect(session.refresh).not.toHaveBeenCalled();
  });

  it("adds a passkey: one challenge, a fresh check with a held passkey, then the new one, each in its own click", async () => {
    const stepUp = { ...REQUEST_OPTIONS, allowCredentials: [{ type: "public-key", id: b64u("credential one") }] };
    vi.mocked(addStaffPasskeyOptions).mockResolvedValueOnce({ stepUp, creation: CREATION_OPTIONS });
    credentials.get.mockResolvedValueOnce(fakeAssertion());
    credentials.create.mockResolvedValueOnce(fakeRegistration());
    vi.mocked(addStaffPasskey).mockResolvedValueOnce({ id: "pk-3", nickname: "Tablet", createdAt: "2026-11-21T00:00:00Z", lastUsedAt: null, backedUp: false });
    await render();

    await click(button(container, tr("admin.passkeyAdd")));
    expect(addStaffPasskeyOptions).toHaveBeenCalledTimes(1);
    expect(document.activeElement?.textContent).toBe(tr("admin.passkeyAddStepUp"));
    expect(credentials.get).not.toHaveBeenCalled();

    await submit(button(container, tr("admin.passkeyAddStepUpSubmit")));
    const request = credentials.get.mock.calls[0][0] as { publicKey: PublicKeyCredentialRequestOptions };
    expect(request.publicKey.allowCredentials?.map((entry) => b64u(entry.id as Uint8Array))).toEqual([b64u("credential one")]);
    expect(document.activeElement?.textContent).toBe(tr("admin.passkeyAddCreateStep"));
    expect(credentials.create).not.toHaveBeenCalled();

    await type(container.querySelector("#passkey-add-nickname") as HTMLInputElement, " Tablet ");
    await submit(button(container, tr("admin.passkeyAddCreateSubmit")));
    expect(credentials.create).toHaveBeenCalledTimes(1);
    expect(addStaffPasskey).toHaveBeenCalledWith({ stepUp: ASSERTION_JSON, credential: REGISTRATION_JSON, nickname: "Tablet" }, expect.anything());
    expect(listOwnStaffPasskeys).toHaveBeenCalledTimes(2);
    expect(status()).toBe(tr("admin.passkeyAdded"));
    expect(button(container, tr("admin.passkeyAdd"))).toBeDefined();
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain(ASSERTION_JSON.response.signature);
  });

  it("keeps the step after a cancelled prompt and starts over after a server refusal", async () => {
    vi.mocked(addStaffPasskeyOptions).mockResolvedValue({ stepUp: REQUEST_OPTIONS, creation: CREATION_OPTIONS });
    credentials.get.mockRejectedValueOnce(ceremonyError("NotAllowedError")).mockResolvedValueOnce(fakeAssertion());
    credentials.create.mockResolvedValueOnce(fakeRegistration());
    vi.mocked(addStaffPasskey).mockRejectedValueOnce(new ApiError(400, "PASSKEY_REFUSED"));
    await render();
    await click(button(container, tr("admin.passkeyAdd")));
    await submit(button(container, tr("admin.passkeyAddStepUpSubmit")));
    expect(alerts()).toEqual([tr("admin.passkeyCancelled")]);
    expect(button(container, tr("admin.passkeyAddStepUpSubmit"))).toBeDefined();

    await submit(button(container, tr("admin.passkeyAddStepUpSubmit")));
    await submit(button(container, tr("admin.passkeyAddCreateSubmit")));
    expect(alerts()).toEqual([tr("error.PASSKEY_REFUSED")]);
    expect(button(container, tr("admin.passkeyAdd"))).toBeDefined();
  });

  it("reports a duplicate passkey with the add-flow message on both InvalidStateError and server CONFLICT", async () => {
    vi.mocked(addStaffPasskeyOptions).mockResolvedValue({ stepUp: REQUEST_OPTIONS, creation: CREATION_OPTIONS });
    credentials.get.mockResolvedValue(fakeAssertion());
    credentials.create.mockRejectedValueOnce(ceremonyError("InvalidStateError")).mockResolvedValueOnce(fakeRegistration());
    vi.mocked(addStaffPasskey).mockRejectedValueOnce(new ApiError(409, "CONFLICT"));
    await render();

    await click(button(container, tr("admin.passkeyAdd")));
    await submit(button(container, tr("admin.passkeyAddStepUpSubmit")));
    await submit(button(container, tr("admin.passkeyAddCreateSubmit")));
    expect(alerts()).toEqual([tr("admin.passkeyAddAlreadyRegistered")]);
    expect(addStaffPasskey).not.toHaveBeenCalled();
    expect(button(container, tr("admin.passkeyAddCreateSubmit"))).toBeDefined();

    await submit(button(container, tr("admin.passkeyAddCreateSubmit")));
    expect(alerts()).toEqual([tr("admin.passkeyAddAlreadyRegistered")]);
    expect(button(container, tr("admin.passkeyAdd"))).toBeDefined();
  });

  it("does not offer adding when the account is full or the page cannot use passkeys", async () => {
    await render({ ...PASSKEYS, limits: { ...PASSKEYS.limits, max: 2 } });
    expect(button(container, tr("admin.passkeyAdd"))?.disabled).toBe(true);
    expect(container.textContent).toContain(tr("error.PASSKEY_LIMIT_REACHED"));
    act(() => root.unmount());
    container.remove();

    stubPasskeys({ secure: false });
    await render();
    expect(button(container, tr("admin.passkeyAdd"))?.disabled).toBe(true);
    expect(container.textContent).toContain(tr("admin.passkeyInsecureContext"));
    // Renaming and removing still work: they need no passkey prompt.
    expect(button(row("pk-1"), tr("admin.staffRename"))).toBeDefined();
  });

  it("maps refusals and checks nicknames as the server does", () => {
    expect(passkeyMessage(new ApiError(429, "RATE_LIMITED"))).toEqual({ key: "admin.rateLimited" });
    expect(passkeyMessage(new ApiError(409, "CONFLICT"))).toEqual({ key: "admin.passkeyAddAlreadyRegistered" });
    expect(passkeyMessage(new ApiError(409, "PASSKEY_LIMIT_REACHED"))).toEqual({ key: "error.PASSKEY_LIMIT_REACHED" });
    expect(passkeyMessage(ceremonyError("InvalidStateError"))).toEqual({ key: "admin.passkeyAddAlreadyRegistered" });
    expect(passkeyMessage(ceremonyError("NotAllowedError"))).toEqual({ key: "admin.passkeyCancelled" });
    expect(passkeyMessage(ceremonyError("AbortError"))).toBeNull();
    const limits = PASSKEYS.limits;
    expect(nicknameRefused("", limits, true)).toBe(false);
    expect(nicknameRefused("", limits, false)).toBe(true);
    expect(nicknameRefused(" 🔑🔑 ", limits, false)).toBe(false);
    expect(nicknameRefused("a", limits, false)).toBe(true);
    expect(nicknameRefused("line\nbreak", limits, false)).toBe(true);
    expect(nicknameRefused("x".repeat(34), limits, false)).toBe(true);
  });
});

// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/admin/staff"
}));
vi.mock("@/lib/api/endpoints", () => ({
  createStaffAccount: vi.fn(),
  listStaffAccountEvents: vi.fn(),
  listStaffAccounts: vi.fn(),
  listStaffPasskeys: vi.fn(),
  removeStaffPasskey: vi.fn(),
  resetStaffAccount: vi.fn(),
  updateStaffAccount: vi.fn()
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: "ADMIN" as "ADMIN" | "MODERATOR",
  staff: { id: "acc-self", loginId: "admin", displayName: "Dev admin", role: "ADMIN" as const },
  isSysAdmin: true,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { AdminStaffView, eventDetail, staffEventKey, staffStatusKey } from "@/components/views/AdminStaffView";
import { ApiError } from "@/lib/api/client";
import {
  createStaffAccount,
  listStaffAccountEvents,
  listStaffAccounts,
  listStaffPasskeys,
  removeStaffPasskey,
  resetStaffAccount,
  updateStaffAccount
} from "@/lib/api/endpoints";
import type { StaffAccountSummary, StaffListResponse, StaffPasskeyListResponse } from "@/lib/api/types.gen";
import { I18nProvider, createTranslator, translate } from "@/lib/i18n";
import { formatDate } from "@/lib/utils";

const SELF: StaffAccountSummary = {
  id: "acc-self",
  loginId: "admin",
  displayName: "Dev admin",
  role: "ADMIN",
  status: "ACTIVE",
  passkeys: 2,
  enrollmentPending: false,
  enrollmentExpiresAt: null,
  needsReset: false,
  lastLoginAt: "2026-11-15T01:00:00Z",
  createdAt: "2026-11-01T00:00:00Z"
};
const MINA: StaffAccountSummary = {
  id: "acc-mina",
  loginId: "mina",
  displayName: "Mina",
  role: "MODERATOR",
  status: "ACTIVE",
  passkeys: 0,
  enrollmentPending: true,
  enrollmentExpiresAt: "2026-11-09T00:00:00Z",
  needsReset: false,
  lastLoginAt: null,
  createdAt: "2026-11-02T00:00:00Z"
};
/** Unlike the server's limits, so the hints visibly take their numbers from the response. */
const LIST: StaffListResponse = {
  items: [SELF, MINA],
  limits: { loginId: { min: 4, max: 24 }, displayName: { min: 2, max: 33 } }
};
const WORDS = "velvet harbor lantern";

let root: Root;
let container: HTMLDivElement;

async function render(list: StaffListResponse = LIST) {
  vi.mocked(listStaffAccounts).mockResolvedValue(list);
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <AdminStaffView />
      </I18nProvider>
    );
  });
  await act(async () => Promise.resolve());
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  session.staffRole = "ADMIN";
  session.isSysAdmin = true;
});

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const row = (id: string) => container.querySelector(`article[aria-labelledby="staff-${id}-name"]`) as HTMLElement;
const button = (scope: ParentNode, label: string) =>
  Array.from(scope.querySelectorAll("button")).find((candidate) => candidate.textContent?.trim() === label) as HTMLButtonElement | undefined;
const alerts = (scope: ParentNode) => Array.from(scope.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");

async function click(target: HTMLElement | undefined) {
  expect(target).toBeDefined();
  await act(async () => target!.click());
  await act(async () => Promise.resolve());
}

async function type(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  await act(async () => {
    setter?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

describe("AdminStaffView", () => {
  it("shows the admin-required panel to a moderator and loads nothing", async () => {
    session.staffRole = "MODERATOR";
    session.isSysAdmin = false;
    await render();
    expect(container.textContent).toContain(tr("admin.adminRequiredTitle"));
    expect(listStaffAccounts).not.toHaveBeenCalled();
  });

  it("lists every account with role, status, passkeys or the wait for the first one, and hints take served limits", async () => {
    await render();
    const mina = row("acc-mina");
    expect(mina.textContent).toContain("Mina");
    expect(mina.textContent).toContain(tr("admin.accountCreatedLabel"));
    expect(mina.textContent).toContain(tr("admin.roleModerator"));
    expect(mina.textContent).toContain(tr("admin.staffStatus.ACTIVE"));
    expect(mina.textContent).toContain(tr("admin.staffEnrollmentPendingBadge"));
    expect(mina.textContent).toContain(tr("admin.staffEnrollmentExpires", { time: formatDate(MINA.enrollmentExpiresAt!, "en_US") }));
    expect(mina.textContent).not.toContain(tr("admin.staffPasskeysBadge", { count: "0" }));
    expect(mina.textContent).toContain(tr("admin.staffNeverLoggedIn"));
    expect(row("acc-self").textContent).toContain(tr("admin.staffPasskeysBadge", { count: "2" }));
    expect(row("acc-self").textContent).not.toContain(tr("admin.staffEnrollmentPendingBadge"));
    expect(container.textContent).toContain(tr("admin.staffLoginIdHint", { min: "4", max: "24" }));
    expect(container.textContent).toContain(tr("admin.staffDisplayNameHint", { min: "2", max: "33" }));
    expect((container.querySelector('input[name="loginId"]') as HTMLInputElement).maxLength).toBe(24);
  });

  it("offers no role, status or reset change on your own account and points to My account", async () => {
    await render();
    const self = row("acc-self");
    expect(self.textContent).toContain(tr("admin.staffYouBadge"));
    expect(button(self, tr("admin.staffDisable"))).toBeUndefined();
    expect(button(self, tr("admin.staffReset"))).toBeUndefined();
    expect(button(self, tr("admin.staffRoleSave"))).toBeUndefined();
    expect(button(self, tr("admin.staffRename"))).toBeDefined();
    expect(self.textContent).toContain(tr("admin.staffSelfNote"));
    expect(self.querySelector('a[href="/admin/account"]')).not.toBeNull();
  });

  it("creates an account and shows its three enrollment words once with their expiry, never in storage or the URL", async () => {
    vi.mocked(createStaffAccount).mockResolvedValueOnce({
      account: { ...MINA, id: "acc-new", loginId: "jun", displayName: "Jun", status: "ACTIVE", enrollmentExpiresAt: "2026-11-28T00:00:00Z" },
      passphrase: WORDS
    });
    await render();
    await type(container.querySelector('input[name="loginId"]') as HTMLInputElement, "jun");
    await type(container.querySelector('input[name="displayName"]') as HTMLInputElement, " Jun ");
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => Promise.resolve());
    expect(createStaffAccount).toHaveBeenCalledWith({ loginId: "jun", displayName: "Jun", role: "MODERATOR" });
    const revealed = container.querySelector("[data-passphrase]");
    expect(revealed?.textContent).toBe(WORDS);
    expect(container.textContent).toContain(tr("admin.staffPassphraseTitle", { loginId: "jun" }));
    expect(container.textContent).toContain(tr("admin.staffPassphraseBody"));
    expect(container.textContent).toContain(tr("admin.staffEnrollmentExpires", { time: formatDate("2026-11-28T00:00:00Z", "en_US") }));
    expect(container.textContent).toContain(tr("admin.staffPassphraseWarning"));
    expect(document.activeElement?.id).toBe("staff-passphrase-title");
    expect(window.location.href).not.toContain("velvet");
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain("velvet");
    expect(listStaffAccounts).toHaveBeenCalledTimes(2);

    await click(button(container, tr("admin.staffPassphraseDismiss")));
    expect(container.innerHTML).not.toContain(WORDS);
  });

  it("says a taken login id next to the field with role=alert", async () => {
    vi.mocked(createStaffAccount).mockRejectedValueOnce(new ApiError(409, "LOGIN_ID_TAKEN"));
    await render();
    await type(container.querySelector('input[name="loginId"]') as HTMLInputElement, "mina");
    await type(container.querySelector('input[name="displayName"]') as HTMLInputElement, "Mina two");
    await act(async () => (container.querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => Promise.resolve());
    const loginId = container.querySelector('input[name="loginId"]') as HTMLInputElement;
    expect(loginId.getAttribute("aria-invalid")).toBe("true");
    expect(container.querySelector("#staff-create-login-id-error")?.getAttribute("role")).toBe("alert");
    expect(container.textContent).toContain(tr("error.LOGIN_ID_TAKEN"));
  });

  it("disables another account, returns focus to the row's first action button on confirm or cancel, and shows last-admin", async () => {
    vi.mocked(updateStaffAccount).mockResolvedValueOnce({ ...MINA, status: "DISABLED" });
    await render();
    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffDisable")));
    expect(mina.textContent).toContain(tr("admin.staffDisableConfirm", { name: "Mina" }));
    expect(updateStaffAccount).not.toHaveBeenCalled();

    // Cancel returns focus to the first action button (Rename).
    await click(button(mina, tr("common.cancel")));
    expect(document.activeElement).toBe(button(mina, tr("admin.staffRename")));

    // Confirm non-reset action returns focus to the first action button (Rename).
    await click(button(mina, tr("admin.staffDisable")));
    await click(button(mina, tr("admin.staffDisable")));
    expect(updateStaffAccount).toHaveBeenCalledWith("acc-mina", { status: "DISABLED" });
    expect(document.activeElement).toBe(button(mina, tr("admin.staffRename")));

    vi.mocked(updateStaffAccount).mockRejectedValueOnce(new ApiError(409, "LAST_ADMIN"));
    await click(button(row("acc-mina"), tr("admin.staffRoleSave")));
    const combobox = row("acc-mina").querySelector('[role="combobox"]') as HTMLButtonElement;
    await click(combobox);
    await click(Array.from(row("acc-mina").querySelectorAll('[role="option"]')).find((option) => option.textContent === tr("admin.roleAdmin")) as HTMLElement);
    await act(async () => (row("acc-mina").querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => Promise.resolve());
    expect(updateStaffAccount).toHaveBeenLastCalledWith("acc-mina", { role: "ADMIN" });
    expect(row("acc-mina").querySelector('[role="alert"]')?.textContent).toBe(tr("error.LAST_ADMIN"));
  });

  it("explains that a disabled account without words needs a reset when enabling", async () => {
    await render({ ...LIST, items: [SELF, { ...MINA, status: "DISABLED", needsReset: true }] });
    const mina = row("acc-mina");
    expect(mina.textContent).toContain(tr("admin.staffNeedsResetBadge"));
    await click(button(mina, tr("admin.staffEnable")));
    expect(mina.textContent).toContain(tr("admin.staffEnableNeedsReset"));
    expect(button(mina, tr("admin.staffEnable"))).toBeUndefined();
    await click(button(mina, tr("common.cancel")));
    expect(document.activeElement).toBe(button(mina, tr("admin.staffRename")));
  });

  it("maps 422 status:needs_reset from server when enabling", async () => {
    vi.mocked(updateStaffAccount).mockRejectedValueOnce(
      new ApiError(422, "VALIDATION_FAILED", [{ field: "status", code: "needs_reset" }])
    );
    await render({ ...LIST, items: [SELF, { ...MINA, status: "DISABLED", needsReset: false }] });
    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffEnable")));
    await click(button(mina, tr("admin.staffEnable")));
    expect(mina.querySelector('[role="alert"]')?.textContent).toBe(tr("admin.staffEnableNeedsReset"));
  });

  it("shows a self-change refusal inline when the server gives one", async () => {
    vi.mocked(resetStaffAccount).mockRejectedValueOnce(new ApiError(409, "SELF_CHANGE_REFUSED"));
    await render();
    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffReset")));
    await click(button(mina, tr("admin.staffReset")));
    expect(resetStaffAccount).toHaveBeenCalledWith("acc-mina");
    expect(mina.querySelector('[role="alert"]')?.textContent).toBe(tr("error.SELF_CHANGE_REFUSED"));
  });

  it("resets an account (every passkey goes), reveals new enrollment words, and moves focus to the reveal heading", async () => {
    vi.mocked(resetStaffAccount).mockResolvedValueOnce({
      account: { ...MINA, status: "ACTIVE", enrollmentExpiresAt: "2026-11-28T00:00:00Z" },
      passphrase: WORDS
    });
    await render();
    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffReset")));
    expect(mina.textContent).toContain(tr("admin.staffResetConfirm", { name: "Mina" }));
    await click(button(mina, tr("admin.staffReset")));
    expect(container.querySelector("[data-passphrase]")?.textContent).toBe(WORDS);
    expect(document.activeElement?.id).toBe("staff-passphrase-title");
  });

  it("lists history with localized actions, system actors for LOCKED/DEV_ACCOUNT_DISABLED, console actors, and RENAMED details", async () => {
    vi.mocked(listStaffAccountEvents).mockResolvedValueOnce({
      items: [
        { id: "e5", accountId: "acc-mina", action: "RENAMED", actorId: "acc-self", actorName: "Dev admin", detail: "Mina->Mina Lin", createdAt: "2026-11-15T00:00:00Z" },
        { id: "e4", accountId: "acc-mina", action: "DEV_ACCOUNT_DISABLED", actorId: null, actorName: null, detail: null, createdAt: "2026-11-14T12:00:00Z" },
        { id: "e3", accountId: "acc-mina", action: "LOCKED", actorId: null, actorName: null, detail: null, createdAt: "2026-11-14T06:00:00Z" },
        { id: "e2", accountId: "acc-mina", action: "ROLE_CHANGED", actorId: "acc-self", actorName: "Dev admin", detail: "MODERATOR->ADMIN", createdAt: "2026-11-14T00:00:00Z" },
        { id: "e1", accountId: "acc-mina", action: "CREATED", actorId: null, actorName: null, detail: "MODERATOR", createdAt: "2026-11-02T00:00:00Z" }
      ]
    });
    await render();
    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffEventsShow")));
    await act(async () => Promise.resolve());
    expect(listStaffAccountEvents).toHaveBeenCalledWith("acc-mina", expect.anything());
    const rows = Array.from(mina.querySelectorAll("ol > li"));
    expect(rows[0].textContent).toContain(tr("admin.staffEvent.RENAMED"));
    expect(rows[0].textContent).toContain("Mina → Mina Lin");
    expect(rows[1].textContent).toContain(tr("admin.staffEvent.DEV_ACCOUNT_DISABLED"));
    expect(rows[1].textContent).toContain(tr("admin.actorSystem"));
    expect(rows[2].textContent).toContain(tr("admin.staffEvent.LOCKED"));
    expect(rows[2].textContent).toContain(tr("admin.actorSystem"));
    expect(rows[3].textContent).toContain(`${tr("admin.roleModerator")} → ${tr("admin.roleAdmin")}`);
    expect(rows[3].textContent).toContain(`${tr("admin.logActorLabel")} Dev admin`);
    expect(rows[4].textContent).toContain(tr("admin.staffEventConsole"));
  });

  it("lists another account's passkeys and removes one after a confirmation; your own are read-only here", async () => {
    const passkeys: StaffPasskeyListResponse = {
      items: [
        { id: "pk-1", nickname: "Laptop", createdAt: "2026-11-02T00:00:00Z", lastUsedAt: "2026-11-15T01:00:00Z", backedUp: false },
        { id: "pk-2", nickname: "Phone", createdAt: "2026-11-03T00:00:00Z", lastUsedAt: null, backedUp: true }
      ],
      limits: { nickname: { min: 1, max: 40 }, max: 10 }
    };
    vi.mocked(listStaffPasskeys).mockResolvedValue(passkeys);
    vi.mocked(removeStaffPasskey).mockResolvedValueOnce({ ...SELF, id: "acc-mina", passkeys: 1 }).mockRejectedValueOnce(new ApiError(404, "NOT_FOUND"));
    await render({ ...LIST, items: [SELF, { ...MINA, passkeys: 2, enrollmentPending: false, enrollmentExpiresAt: null }] });

    const mina = row("acc-mina");
    await click(button(mina, tr("admin.staffPasskeysShow")));
    expect(listStaffPasskeys).toHaveBeenCalledWith("acc-mina", expect.anything());
    const list = mina.querySelector(`section[aria-label="${tr("admin.staffPasskeysTitle", { name: "Mina" })}"]`) as HTMLElement;
    expect(list.textContent).toContain("Laptop");
    expect(list.textContent).toContain(tr("admin.passkeySynced"));
    expect(list.textContent).toContain(tr("admin.passkeyNeverUsed"));

    const remove = Array.from(list.querySelectorAll("button")).find((candidate) => candidate.getAttribute("aria-label") === tr("admin.staffPasskeyRemoveAria", { passkey: "Phone" }));
    await click(remove as HTMLButtonElement);
    const prompt = list.querySelector("#staff-passkey-pk-2-prompt");
    expect(prompt?.textContent).toBe(tr("admin.staffPasskeyRemoveConfirm", { passkey: "Phone", name: "Mina" }));
    expect(document.activeElement).toBe(prompt);
    expect(removeStaffPasskey).not.toHaveBeenCalled();
    await click(button(prompt!.parentElement!, tr("admin.passkeyRemove")));
    expect(removeStaffPasskey).toHaveBeenCalledWith("acc-mina", "pk-2");
    // The account list and the passkey list load again.
    expect(listStaffAccounts).toHaveBeenCalledTimes(2);
    expect(listStaffPasskeys).toHaveBeenCalledTimes(2);

    const again = row("acc-mina").querySelector("section") as HTMLElement;
    const removeLaptop = Array.from(again.querySelectorAll("button")).find((candidate) => candidate.getAttribute("aria-label") === tr("admin.staffPasskeyRemoveAria", { passkey: "Laptop" }));
    await click(removeLaptop as HTMLButtonElement);
    await click(button(row("acc-mina").querySelector("#staff-passkey-pk-1-prompt")!.parentElement!, tr("admin.passkeyRemove")));
    expect(alerts(row("acc-mina"))).toContain(tr("error.NOT_FOUND"));

    const self = row("acc-self");
    await click(button(self, tr("admin.staffPasskeysShow")));
    expect(self.textContent).toContain("Laptop");
    expect(Array.from(self.querySelectorAll("button")).some((candidate) => candidate.textContent?.trim() === tr("admin.passkeyRemove"))).toBe(false);
  });

  it("reads statuses, actions and details a newer server adds as unknown or as stored", () => {
    const t = createTranslator("en_US");
    expect(staffStatusKey("ACTIVE")).toBe("admin.staffStatus.ACTIVE");
    expect(staffStatusKey("ARCHIVED")).toBe("status.unrecognized");
    expect(staffEventKey("PASSPHRASE_CHANGED")).toBe("admin.staffEvent.PASSPHRASE_CHANGED");
    expect(staffEventKey("DEV_ACCOUNT_DISABLED")).toBe("admin.staffEvent.DEV_ACCOUNT_DISABLED");
    // Retired actions still read for old rows.
    expect(staffEventKey("LOCKED")).toBe("admin.staffEvent.LOCKED");
    expect(staffEventKey("TOTP_ENABLED")).toBe("admin.staffEvent.TOTP_ENABLED");
    expect(staffEventKey("PASSKEY_ADDED")).toBe("admin.staffEvent.PASSKEY_ADDED");
    expect(staffEventKey("ENROLLED")).toBe("admin.staffEvent.ENROLLED");
    expect(staffEventKey("SOMETHING_NEWER")).toBe("status.unrecognized");
    expect(eventDetail("ADMIN", t)).toBe(tr("admin.roleAdmin"));
    expect(eventDetail("Old->New", t, "RENAMED")).toBe("Old → New");
    expect(eventDetail("Laptop->Work laptop", t, "PASSKEY_RENAMED")).toBe("Laptop → Work laptop");
    expect(eventDetail("Phone", t, "PASSKEY_REMOVED")).toBe("Phone");
    expect(eventDetail("something else", t)).toBe("something else");
    expect(eventDetail(null, t)).toBeNull();
    expect(eventDetail("COUNSELOR", t)).toBe(tr("admin.roleCounselor"));
    expect(eventDetail("MODERATOR->COUNSELOR", t)).toBe(`${tr("admin.roleModerator")} → ${tr("admin.roleCounselor")}`);
    expect(eventDetail("COUNSELOR->ADMIN", t)).toBe(`${tr("admin.roleCounselor")} → ${tr("admin.roleAdmin")}`);
  });
});

describe("AdminStaffView with counselors", () => {
  const SORA: StaffAccountSummary = { ...MINA, id: "acc-sora", loginId: "sora", displayName: "Sora", role: "COUNSELOR" };

  async function pick(scope: HTMLElement, label: string) {
    await click(scope.querySelector('[role="combobox"]') as HTMLButtonElement);
    await click(Array.from(scope.querySelectorAll('[role="option"]')).find((option) => option.textContent === label) as HTMLElement);
  }

  it("creates a counselor account with the role picked, never turned into a moderator", async () => {
    vi.mocked(createStaffAccount).mockResolvedValueOnce({ account: { ...SORA, id: "acc-new" }, passphrase: WORDS });
    await render();
    const form = container.querySelector("form") as HTMLFormElement;
    await type(form.querySelector('input[name="loginId"]') as HTMLInputElement, "sora");
    await type(form.querySelector('input[name="displayName"]') as HTMLInputElement, "Sora");
    await pick(form, tr("admin.roleCounselor"));
    await act(async () => form.requestSubmit());
    await act(async () => Promise.resolve());
    expect(createStaffAccount).toHaveBeenCalledWith({ loginId: "sora", displayName: "Sora", role: "COUNSELOR" });
  });

  it("labels a counselor and keeps the role a save picks", async () => {
    vi.mocked(updateStaffAccount).mockResolvedValueOnce({ ...SORA, role: "MODERATOR" });
    await render({ ...LIST, items: [SELF, MINA, SORA] });
    const sora = row("acc-sora");
    expect(sora.textContent).toContain(tr("admin.roleCounselor"));
    expect(sora.textContent).not.toContain(tr("admin.roleModerator"));
    await click(button(sora, tr("admin.staffRoleSave")));
    // The picker starts on the counselor role; saving unchanged is not offered.
    expect((sora.querySelector('button[type="submit"]') as HTMLButtonElement).disabled).toBe(true);
    await pick(row("acc-sora"), tr("admin.roleModerator"));
    await act(async () => (row("acc-sora").querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => Promise.resolve());
    expect(updateStaffAccount).toHaveBeenCalledWith("acc-sora", { role: "MODERATOR" });

    // A moderator made a counselor is sent as COUNSELOR.
    vi.mocked(updateStaffAccount).mockResolvedValueOnce({ ...MINA, role: "COUNSELOR" });
    await click(button(row("acc-mina"), tr("admin.staffRoleSave")));
    await pick(row("acc-mina"), tr("admin.roleCounselor"));
    await act(async () => (row("acc-mina").querySelector("form") as HTMLFormElement).requestSubmit());
    await act(async () => Promise.resolve());
    expect(updateStaffAccount).toHaveBeenLastCalledWith("acc-mina", { role: "COUNSELOR" });
  });
});

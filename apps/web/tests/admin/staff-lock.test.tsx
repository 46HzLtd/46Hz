// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let pathname = "/admin/letters";
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), refresh: vi.fn() }),
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => pathname
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogout: vi.fn(async () => undefined),
  getAdminSession: vi.fn(),
  getMe: vi.fn(),
  touchStaffSession: vi.fn(),
  unlockStaffSession: vi.fn()
}));

import { ACTIVITY_PING_MS, StaffLock } from "@/components/staff-lock";
import { ApiError, STAFF_LOCKED_EVENT, api } from "@/lib/api/client";
import { adminLogout, getAdminSession, getMe, touchStaffSession, unlockStaffSession } from "@/lib/api/endpoints";
import { useApiQuery } from "@/lib/api/hooks";
import { I18nProvider, translate } from "@/lib/i18n";
import { SessionProvider, useSession } from "@/lib/session/provider";
import { installDialogPolyfill } from "../ui/dialog-polyfill";

installDialogPolyfill();

const MINA = { id: "acc-mina", loginId: "mina", displayName: "Mina", role: "MODERATOR" as const };
const IDLE = 1800;
const open = (lockInSeconds: number | null = IDLE) => ({ locked: false, lockInSeconds });
const LOCKED = { locked: true, lockInSeconds: null };

function serve(lock: { locked: boolean; lockInSeconds: number | null }) {
  vi.mocked(getMe).mockResolvedValue({
    user: null,
    staffRole: "MODERATOR",
    locale: "en_US",
    theme: "system",
    availableLocales: []
  } as never);
  vi.mocked(getAdminSession).mockResolvedValue({ role: "MODERATOR", expiresAt: null, capabilities: {}, account: MINA, ...lock } as never);
}

const load = vi.fn<() => Promise<string>>();

/** The channel between the tabs of one browser, without its delay. */
class Tab {
  static open = new Set<Tab>();
  onmessage: ((event: { data: unknown }) => void) | null = null;
  constructor(readonly name: string) {
    Tab.open.add(this);
  }
  postMessage(data: unknown) {
    for (const tab of Tab.open) if (tab !== this && tab.name === this.name) tab.onmessage?.({ data });
  }
  close() {
    Tab.open.delete(this);
  }
}

/** A staff page with something being written and something read from the server. */
function Page() {
  const { staffRole } = useSession();
  const [draft, setDraft] = useState("");
  const letters = useApiQuery(staffRole ? "letters" : null, load, { auth: "staff" });
  return (
    <main>
      <textarea name="reason" value={draft} onChange={(event) => setDraft(event.target.value)} />
      <p id="letters">{letters.data ?? "-"}</p>
      <p id="error">{letters.error ? "error" : ""}</p>
      <p id="role">{staffRole ?? "signed out"}</p>
    </main>
  );
}

let root: Root;
let container: HTMLDivElement;

async function settle(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <SessionProvider>
          <Page />
          <StaffLock />
        </SessionProvider>
      </I18nProvider>
    );
  });
  await settle();
}

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const cover = () => container.querySelector("dialog");
const text = (id: string) => container.querySelector(`#${id}`)?.textContent;
const reason = () => container.querySelector('textarea[name="reason"]') as HTMLTextAreaElement;
const codeField = () => container.querySelector('dialog input[name="code"]') as HTMLInputElement;
const button = (label: string) =>
  Array.from(container.querySelectorAll("button")).find((b) => b.textContent?.trim() === label) as HTMLButtonElement;

async function type(input: HTMLInputElement | HTMLTextAreaElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(input), "value")?.set;
  await act(async () => {
    setter?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function unlockWith(code: string) {
  await type(codeField(), code);
  await act(async () => button(tr("admin.lockOpen")).form!.requestSubmit());
  await settle(50);
}

const touch = () => act(async () => void window.dispatchEvent(new Event("keydown")));

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date", "requestAnimationFrame", "cancelAnimationFrame"] });
  vi.setSystemTime(new Date("2026-12-27T00:00:00Z"));
  vi.stubGlobal("BroadcastChannel", Tab);
  load.mockResolvedValue("two letters");
  vi.mocked(touchStaffSession).mockResolvedValue(open());
});

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  pathname = "/admin/letters";
});

describe("the idle lock of the staff console", () => {
  it("covers the console when the time is over, keeps what was being written and opens with a code", async () => {
    serve(open());
    await render();
    expect(cover()).toBeNull();
    expect(text("letters")).toBe("two letters");
    await type(reason(), "half a sentence");

    vi.mocked(getAdminSession).mockResolvedValue({ role: "MODERATOR", expiresAt: null, capabilities: {}, account: MINA, ...LOCKED } as never);
    await settle(IDLE * 1000 - 1);
    expect(cover()).toBeNull();
    await settle(1);
    expect(cover()?.open).toBe(true);
    expect(document.documentElement.hasAttribute("data-staff-locked")).toBe(true);
    expect(cover()?.textContent).toContain(tr("admin.lockAccount", { displayName: "Mina", loginId: "mina" }));
    expect(document.activeElement).toBe(codeField());
    // Neither Escape nor a browser that closes the dialog anyway takes the cover away.
    const cancel = new Event("cancel", { cancelable: true });
    cover()!.dispatchEvent(cancel);
    expect(cancel.defaultPrevented).toBe(true);
    await act(async () => cover()!.close());
    expect(cover()?.open).toBe(true);

    vi.mocked(unlockStaffSession).mockRejectedValueOnce(new ApiError(401, "STAFF_CODE_INVALID")).mockResolvedValueOnce(open());
    await unlockWith("000000");
    expect(cover()?.textContent).toContain(tr("error.STAFF_CODE_INVALID"));
    expect(codeField().value).toBe("");
    await unlockWith("123456");
    expect(unlockStaffSession).toHaveBeenLastCalledWith({ code: "123456" });
    expect(cover()).toBeNull();
    expect(document.documentElement.hasAttribute("data-staff-locked")).toBe(false);
    expect(reason().value).toBe("half a sentence");
    // The next watch starts from the answer.
    await settle((IDLE - 1) * 1000);
    expect(cover()).toBeNull();
  });

  it("covers first and uncovers when the server says somebody was there on another device", async () => {
    serve(open(60));
    await render();
    let answer: (value: unknown) => void = () => undefined;
    vi.mocked(getAdminSession).mockReturnValueOnce(new Promise((resolve) => (answer = resolve)) as never);
    await settle(60_000);
    expect(cover()).not.toBeNull();
    await act(async () => answer({ role: "MODERATOR", expiresAt: null, capabilities: {}, account: MINA, ...open(900) }));
    expect(cover()).toBeNull();
  });

  it("notices the time that passed while the computer slept", async () => {
    serve(open());
    await render();
    vi.mocked(getAdminSession).mockRejectedValue(new ApiError(0, "INTERNAL"));
    vi.setSystemTime(new Date("2026-12-27T08:00:00Z"));
    await act(async () => void window.dispatchEvent(new Event("focus")));
    // Offline: it stays covered, and the code is still asked for.
    expect(cover()?.open).toBe(true);
    vi.mocked(unlockStaffSession).mockResolvedValueOnce(open());
    await unlockWith("123456");
    expect(cover()).toBeNull();
  });

  it("follows the other tabs of the same browser", async () => {
    serve(open(60));
    await render();
    vi.mocked(getAdminSession).mockRejectedValue(new ApiError(0, "INTERNAL"));
    await settle(60_000);
    expect(cover()).not.toBeNull();
    // Another tab was opened with a code: this one needs none of its own.
    const other = new Tab("hz46-staff-lock");
    const heard = vi.fn();
    other.onmessage = heard;
    await act(async () => other.postMessage(open()));
    expect(cover()).toBeNull();
    // And what this one learns, the others hear.
    await touch();
    expect(heard).toHaveBeenCalledWith({ data: open() });
    other.close();
  });

  it("tells the server about a person's activity at most once a minute, the last touch included", async () => {
    serve(open());
    await render();
    expect(touchStaffSession).not.toHaveBeenCalled();
    await touch();
    expect(touchStaffSession).toHaveBeenCalledTimes(1);
    await settle(20_000);
    await touch();
    await touch();
    expect(touchStaffSession).toHaveBeenCalledTimes(1);
    await settle(ACTIVITY_PING_MS - 20_000);
    expect(touchStaffSession).toHaveBeenCalledTimes(2);
    // Nothing more happens by itself.
    await settle(10 * ACTIVITY_PING_MS);
    expect(touchStaffSession).toHaveBeenCalledTimes(2);
  });

  it("covers the console as soon as any staff call is refused, and asks again for it afterwards", async () => {
    serve(open());
    load.mockImplementationOnce(() => {
      // What lib/api/client.ts does with a 423.
      window.dispatchEvent(new Event(STAFF_LOCKED_EVENT));
      return Promise.reject(new ApiError(423, "STAFF_LOCKED"));
    });
    await render();
    expect(cover()?.open).toBe(true);
    expect([text("letters"), text("error")]).toEqual(["-", ""]);
    vi.mocked(unlockStaffSession).mockResolvedValueOnce(open());
    await unlockWith("123456");
    expect(cover()).toBeNull();
    expect(text("letters")).toBe("two letters");
  });

  it("signs out from the cover, and ends with a session no code can open any more", async () => {
    serve(LOCKED);
    await render();
    expect(cover()?.open).toBe(true);
    await act(async () => button(tr("admin.logout")).click());
    await settle();
    expect(adminLogout).toHaveBeenCalledTimes(1);
    expect(cover()).toBeNull();
    expect(text("role")).toBe("signed out");

    act(() => root.unmount());
    container.remove();
    await render();
    vi.mocked(unlockStaffSession).mockRejectedValueOnce(new ApiError(401, "UNAUTHENTICATED"));
    await unlockWith("123456");
    expect(cover()).toBeNull();
    expect(text("role")).toBe("signed out");
  });

  it("leaves the public pages alone, and an account that never locks", async () => {
    pathname = "/inbox";
    serve(LOCKED);
    await render();
    expect(cover()).toBeNull();
    await touch();
    expect(touchStaffSession).not.toHaveBeenCalled();
    act(() => root.unmount());
    container.remove();

    pathname = "/admin";
    serve(open(null));
    await render();
    await touch();
    await settle(24 * 3600 * 1000);
    expect(touchStaffSession).not.toHaveBeenCalled();
    expect(cover()).toBeNull();
  });

  it("hears of the lock from any refused call", async () => {
    const heard = vi.fn();
    window.addEventListener(STAFF_LOCKED_EVENT, heard);
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => new Response(JSON.stringify({ error: { code: "STAFF_LOCKED" } }), { status: 423 }))
    );
    await expect(api("/admin/letters")).rejects.toMatchObject({ status: 423, code: "STAFF_LOCKED" });
    expect(heard).toHaveBeenCalledTimes(1);
    window.removeEventListener(STAFF_LOCKED_EVENT, heard);
    vi.unstubAllGlobals();
  });
});

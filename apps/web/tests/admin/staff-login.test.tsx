// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
/** What this connection signs in with (`GET /admin/session`). */
let offered: StaffCodeAlone | null | undefined = "OFF";
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/admin"
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogin: vi.fn(),
  adminLoginCode: vi.fn(),
  adminLogout: vi.fn(),
  getAdminSession: vi.fn(async () => ({ codeAlone: offered })),
  isCodeStep: (answer: object) => "ticket" in answer,
  getAdminDashboard: vi.fn(() => new Promise(() => undefined))
}));
const session = {
  status: "ready",
  me: null,
  user: null,
  staffRole: null as "ADMIN" | "MODERATOR" | null,
  staff: null as null | { id: string; loginId: string; displayName: string; role: "ADMIN" | "MODERATOR" },
  isSysAdmin: false,
  localeOptions: [],
  error: null,
  refresh: vi.fn(async () => null),
  clear: vi.fn(),
  setUser: vi.fn()
};
vi.mock("@/lib/session/provider", () => ({ useSession: () => session }));

import { codeDigits, qrPath } from "@/components/staff-code";
import { loginFailure } from "@/components/staff-sign-in";
import { AdminView } from "@/components/views/AdminView";
import { ApiError } from "@/lib/api/client";
import { adminLogin, adminLoginCode, getAdminSession } from "@/lib/api/endpoints";
import type { StaffCodeAlone } from "@/lib/api/types.gen";
import { I18nProvider, translate } from "@/lib/i18n";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root;
let container: HTMLDivElement;

async function render() {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  await act(async () => {
    root.render(
      <I18nProvider locale="en_US">
        <AdminView />
      </I18nProvider>
    );
  });
  await settle();
}

async function settle() {
  await act(async () => {
    // Promise chains and the focus that follows React's commit (requestAnimationFrame).
    await new Promise((done) => setTimeout(done, 40));
  });
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  search = new URLSearchParams();
  offered = "OFF";
  session.staffRole = null;
  session.staff = null;
});

const tr = (key: string, values?: Record<string, string>) => translate("en_US", key, values);
const field = (name: string) => container.querySelector(`input[name="${name}"]`) as HTMLInputElement;
const button = (label: string) =>
  Array.from(container.querySelectorAll("button")).find((candidate) => candidate.textContent?.trim() === label) as HTMLButtonElement | undefined;
const alerts = () => Array.from(container.querySelectorAll('[role="alert"]')).map((node) => node.textContent ?? "");

async function type(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  await act(async () => {
    setter?.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function press(label: string) {
  const target = button(label);
  expect(target, label).toBeDefined();
  await act(async () => target!.form!.requestSubmit(target));
  await settle();
}

const next = () => press(tr("admin.loginNext"));
const signIn = () => press(tr("admin.loginSubmit"));
const WORDS = "velvet harbor lantern";
const KEY = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const CODE_STEP = { ticket: "ticket-1", expiresAt: "2026-12-27T01:05:00Z" };
const ENROLL_STEP = {
  ticket: "ticket-2",
  expiresAt: "2026-12-27T01:15:00Z",
  enrollment: {
    secret: KEY,
    otpauthUri: `otpauth://totp/Letters:mina?secret=${KEY}&issuer=Letters`,
    qrRows: ["1101", "0110", "1011", "0001"],
    issuer: "Letters",
    accountName: "mina"
  }
};

describe("staff sign-in, first step: the three words", () => {
  it("asks only for the three sign-in words, with no login id, passkey or code field", async () => {
    await render();
    expect(container.querySelector('input[name="loginId"]')).toBeNull();
    expect(container.querySelector('input[name="passcode"]')).toBeNull();
    expect(container.querySelector('input[name="code"]')).toBeNull();

    const words = field("passphrase");
    expect(words.type).toBe("password");
    expect(words.autocomplete).toBe("current-password");
    expect(words.required).toBe(true);
    expect(words.labels?.[0]?.textContent).toBe(tr("admin.loginPassphraseLabel"));
    expect(words.getAttribute("aria-describedby")).toContain("staff-login-passphrase-hint");
    expect(container.textContent).toContain(tr("admin.loginPassphraseHint"));
    expect(button(tr("admin.loginNext"))?.className).toContain("min-h-[44px]");
    for (const input of container.querySelectorAll("input")) expect(input.className).toContain("min-h-[44px]");
    for (const control of container.querySelectorAll("button")) expect(control.className).toContain("min-h-[44px]");
  });

  it("signs a development account in at once and never persists the words in storage or the URL", async () => {
    vi.mocked(adminLogin).mockResolvedValueOnce({} as never);
    await render();
    await type(field("passphrase"), WORDS);
    await next();

    expect(adminLogin).toHaveBeenCalledWith({ passphrase: WORDS }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(alerts()).toEqual([]);
    expect(field("passphrase").value).toBe("");
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain("velvet");
    expect(window.location.href).not.toContain("velvet");
    expect(container.innerHTML).not.toContain(WORDS);
  });

  it("clears wrong or expired words, focuses the field and keeps the limiter message separate", async () => {
    vi.mocked(adminLogin)
      .mockRejectedValueOnce(new ApiError(401, "INVALID_CREDENTIALS"))
      .mockRejectedValueOnce(new ApiError(401, "ENROLLMENT_EXPIRED"))
      .mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"));
    await render();

    await type(field("passphrase"), "wrong words here");
    await next();
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    expect(field("passphrase").value).toBe("");
    expect(field("passphrase").getAttribute("aria-invalid")).toBe("true");
    expect(field("passphrase").getAttribute("aria-describedby")).toContain("staff-login-error");
    expect(document.activeElement).toBe(field("passphrase"));

    await type(field("passphrase"), WORDS);
    await next();
    expect(alerts()).toEqual([tr("error.ENROLLMENT_EXPIRED")]);
    expect(field("passphrase").value).toBe("");
    expect(document.activeElement).toBe(field("passphrase"));

    await type(field("passphrase"), WORDS);
    await next();
    expect(alerts()).toEqual([tr("admin.rateLimited")]);
    expect(field("passphrase").value).toBe(WORDS);
    expect(router.replace).not.toHaveBeenCalled();
    expect(session.refresh).not.toHaveBeenCalled();
  });

  it("shows the limiter message from a v0.2.2 ?error= link and clears it after signing in", async () => {
    search = new URLSearchParams("error=rate_limited");
    vi.mocked(adminLogin).mockResolvedValueOnce({} as never);
    await render();
    expect(alerts()).toEqual([tr("admin.rateLimited")]);

    await type(field("passphrase"), WORDS);
    await next();
    expect(router.replace).toHaveBeenCalledWith("/admin");
  });

  it("maps server refusals and aborts cleanly", () => {
    expect(loginFailure(new ApiError(429, "RATE_LIMITED"))?.key).toBe("admin.rateLimited");
    expect(loginFailure(new ApiError(401, "INVALID_PASSCODE"))).toEqual({ key: "error.INVALID_PASSCODE", field: null, clearSecrets: true });
    expect(loginFailure(new ApiError(422, "CLIENT_UPDATE_REQUIRED"))).toEqual({ key: "error.CLIENT_UPDATE_REQUIRED", field: null, clearSecrets: true });
    expect(loginFailure(new ApiError(401, "INVALID_CREDENTIALS"))).toEqual({ key: "error.INVALID_CREDENTIALS", field: "passphrase", clearSecrets: true });
    expect(loginFailure(new ApiError(401, "ENROLLMENT_EXPIRED"))).toEqual({ key: "error.ENROLLMENT_EXPIRED", field: "passphrase", clearSecrets: true });
    expect(loginFailure(new ApiError(422, "VALIDATION_FAILED", [{ field: "passphrase", code: "type" }]))?.field).toBe("passphrase");
    expect(loginFailure(new ApiError(422, "VALIDATION_FAILED", [{ field: "other", code: "invalid" }]))?.field).toBeNull();
    expect(loginFailure(new ApiError(500, "INTERNAL"))?.key).toBe("error.INTERNAL");
    expect(loginFailure(new DOMException("aborted", "AbortError"))).toBeNull();
  });

  it("names the signed-in account on the dashboard", async () => {
    session.staffRole = "MODERATOR";
    session.staff = { id: "acc-1", loginId: "mina", displayName: "Mina", role: "MODERATOR" };
    await render();
    expect(container.textContent).toContain(tr("admin.signedInAs", { displayName: "Mina", loginId: "mina" }));
    expect(container.querySelector('a[href="/admin/account"]')).not.toBeNull();
    // A moderator sees the staff page as admin-only.
    expect(container.querySelector('a[href="/admin/staff"]')?.textContent).toContain(tr("admin.adminOnlyBadge"));
  });
});

describe("staff sign-in with the code alone", () => {
  it("starts with the code, ready to type, and sends nothing else", async () => {
    offered = "OPEN";
    vi.mocked(adminLoginCode).mockResolvedValueOnce({} as never);
    await render();
    expect(container.querySelector("h1")?.textContent).toBe(tr("admin.staffAccessTitle"));
    expect(container.textContent).toContain(tr("admin.codeAloneBody"));
    expect(container.querySelector('[role="note"]')?.textContent).toBe(tr("admin.staffAccessNotice"));
    expect(field("passphrase")).toBeNull();
    expect(document.activeElement).toBe(field("code"));
    for (const control of container.querySelectorAll("button, input")) expect(control.className).toContain("min-h-[44px]");
    await type(field("code"), "123456");
    await signIn();
    expect(adminLoginCode).toHaveBeenCalledWith({ code: "123456" }, expect.anything());
    expect(adminLogin).not.toHaveBeenCalled();
    expect(session.refresh).toHaveBeenCalledTimes(1);
  });

  it("keeps asking for the code after a wrong one, and for the words once the server wants them first", async () => {
    offered = "OPEN";
    vi.mocked(adminLoginCode)
      .mockRejectedValueOnce(new ApiError(401, "STAFF_CODE_INVALID"))
      .mockRejectedValueOnce(new ApiError(401, "STAFF_WORDS_REQUIRED"));
    await render();
    await type(field("code"), "000000");
    await signIn();
    expect(alerts()).toEqual([tr("error.STAFF_CODE_INVALID")]);
    expect(field("code").value).toBe("");
    expect(document.activeElement).toBe(field("code"));

    offered = "WORDS_FIRST";
    await type(field("code"), "111111");
    await signIn();
    expect(field("code")).toBeNull();
    // The page says why, once, and the keyboard goes on where the words are typed.
    expect(document.activeElement).toBe(field("passphrase"));
    expect(field("passphrase").getAttribute("aria-describedby")).toContain("staff-login-reason");
    expect(document.getElementById("staff-login-reason")?.textContent).toBe(tr("admin.codeAloneWordsFirst"));
    expect(alerts()).toEqual([]);
    expect(button(tr("admin.codeAloneBack"))).toBeUndefined();
    expect(session.refresh).not.toHaveBeenCalled();

    // The words and then a code still sign in.
    vi.mocked(adminLogin).mockResolvedValueOnce(CODE_STEP as never);
    vi.mocked(adminLoginCode).mockResolvedValueOnce({} as never);
    await type(field("passphrase"), WORDS);
    await next();
    await type(field("code"), "222222");
    await signIn();
    expect(adminLoginCode).toHaveBeenLastCalledWith({ ticket: "ticket-1", code: "222222" }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
  });

  it("lets a person choose the words, for a first sign-in, and come back", async () => {
    offered = "OPEN";
    await render();
    expect(container.textContent).toContain(tr("admin.codeAloneToWordsHint"));
    await act(async () => button(tr("admin.codeAloneToWords"))!.click());
    expect(document.activeElement).toBe(field("passphrase"));
    expect(container.textContent).toContain(tr("admin.loginSubtitle"));
    expect(alerts()).toEqual([]);

    vi.mocked(adminLogin).mockRejectedValueOnce(new ApiError(401, "INVALID_CREDENTIALS"));
    await type(field("passphrase"), "wrong words here");
    await next();
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    await act(async () => button(tr("admin.codeAloneBack"))!.click());
    expect(field("code")).not.toBeNull();
    expect(alerts()).toEqual([]);
  });

  it("says that the code alone was not enough when the operator turned it off meanwhile", async () => {
    offered = "OPEN";
    vi.mocked(adminLoginCode).mockRejectedValueOnce(new ApiError(401, "STAFF_WORDS_REQUIRED"));
    await render();
    offered = "OFF";
    await type(field("code"), "123456");
    await signIn();
    expect(alerts()).toEqual([tr("error.STAFF_WORDS_REQUIRED")]);
    expect(field("passphrase").getAttribute("aria-describedby")).toContain("staff-login-error");
    expect(field("passphrase").getAttribute("aria-invalid")).not.toBe("true");
    expect(document.activeElement).toBe(field("passphrase"));
  });

  it("asks for the words when the server cannot be asked, or knows nothing of the code alone", async () => {
    vi.mocked(getAdminSession).mockRejectedValueOnce(new ApiError(0, "INTERNAL"));
    await render();
    expect(field("passphrase")).not.toBeNull();
    expect(alerts()).toEqual([]);
    // Whoever has an app may try it all the same.
    await act(async () => button(tr("admin.codeAloneBack"))!.click());
    expect(field("code")).not.toBeNull();
    act(() => root.unmount());
    container.remove();

    offered = undefined;
    await render();
    expect(field("passphrase")).not.toBeNull();
    expect(button(tr("admin.codeAloneBack"))).toBeUndefined();
  });

  it("does not wait for that answer for ever", async () => {
    vi.useFakeTimers();
    try {
      vi.mocked(getAdminSession).mockImplementationOnce(() => new Promise(() => undefined));
      container = document.createElement("div");
      document.body.appendChild(container);
      root = createRoot(container);
      await act(async () =>
        root.render(
          <I18nProvider locale="en_US">
            <AdminView />
          </I18nProvider>
        )
      );
      expect(field("passphrase")).toBeNull();
      await act(async () => vi.advanceTimersByTime(8000));
      expect(field("passphrase")).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("keeps the words of an old link's message on the page while they are sent", async () => {
    offered = "OPEN";
    search = new URLSearchParams("error=1");
    vi.mocked(adminLogin).mockResolvedValueOnce(CODE_STEP as never);
    await render();
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    await type(field("passphrase"), WORDS);
    await next();
    expect(adminLogin).toHaveBeenCalledTimes(1);
    expect(container.querySelector("h1")?.textContent).toBe(tr("admin.loginCodeTitle"));
  });
});

describe("staff sign-in, second step: the code", () => {
  async function toCode(step: typeof CODE_STEP | typeof ENROLL_STEP) {
    vi.mocked(adminLogin).mockResolvedValueOnce(step as never);
    await render();
    await type(field("passphrase"), WORDS);
    await next();
  }

  it("asks for the six digits of the app and signs in with them", async () => {
    vi.mocked(adminLoginCode).mockResolvedValueOnce({} as never);
    await toCode(CODE_STEP);
    // Nobody is signed in by the words alone, and they are gone from the page.
    expect(session.refresh).not.toHaveBeenCalled();
    expect(field("passphrase")).toBeNull();
    expect(container.querySelector("h1")?.textContent).toBe(tr("admin.loginCodeTitle"));
    const code = field("code");
    expect(document.activeElement).toBe(code);
    expect([code.type, code.inputMode, code.autocomplete, code.required]).toEqual(["text", "numeric", "one-time-code", true]);
    expect(code.labels?.[0]?.textContent).toBe(tr("admin.codeLabel"));
    expect(document.getElementById(code.getAttribute("aria-describedby")!)?.textContent).toBe(tr("admin.codeHint"));
    expect(container.querySelector('svg[role="img"]')).toBeNull();
    for (const control of container.querySelectorAll("button, input")) expect(control.className).toContain("min-h-[44px]");

    await type(code, "123 456");
    expect(code.value).toBe("123456");
    await signIn();
    expect(adminLoginCode).toHaveBeenCalledWith({ ticket: "ticket-1", code: "123456" }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toMatch(/ticket-1|123456/);
  });

  it("has the app registered first when the account has none", async () => {
    vi.mocked(adminLoginCode).mockResolvedValueOnce({} as never);
    await toCode(ENROLL_STEP);
    expect(container.querySelector("h1")?.textContent).toBe(tr("admin.loginEnrollTitle"));
    expect(document.activeElement).toBe(container.querySelector("h1"));
    const qr = container.querySelector('svg[role="img"]')!;
    expect(qr.getAttribute("aria-label")).toBe(tr("admin.authenticatorQrLabel"));
    // Four modules and the quiet zone of four on every side.
    expect(qr.getAttribute("viewBox")).toBe("0 0 12 12");
    expect(container.querySelector("a[href^='otpauth://totp/']")?.textContent).toContain(tr("admin.authenticatorOpenApp"));
    const manual = container.querySelector("details")!;
    expect(manual.textContent).toContain("Letters (mina)");
    expect(manual.querySelector("[data-authenticator-key]")?.textContent).toBe(KEY.match(/.{4}/g)!.join(" "));
    await type(field("code"), "654321");
    await press(tr("admin.loginEnrollSubmit"));
    expect(adminLoginCode).toHaveBeenCalledWith({ ticket: "ticket-2", code: "654321" }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
  });

  it("keeps the step after a wrong code and goes back to the words when it is over", async () => {
    vi.mocked(adminLoginCode)
      .mockRejectedValueOnce(new ApiError(401, "STAFF_CODE_INVALID"))
      .mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"))
      .mockRejectedValueOnce(new ApiError(401, "STAFF_SIGN_IN_EXPIRED"));
    await toCode(CODE_STEP);
    await type(field("code"), "000000");
    await signIn();
    expect(alerts()).toEqual([tr("error.STAFF_CODE_INVALID")]);
    expect(field("code").value).toBe("");
    expect(field("code").getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(field("code"));

    await type(field("code"), "111111");
    expect(alerts()).toEqual([]);
    await signIn();
    expect(alerts()).toEqual([tr("admin.rateLimited")]);
    expect(field("code").value).toBe("111111");

    await signIn();
    expect(field("passphrase").value).toBe("");
    expect(alerts()).toEqual([tr("error.STAFF_SIGN_IN_EXPIRED")]);
    expect(session.refresh).not.toHaveBeenCalled();
  });

  it("lets the person start again with the words", async () => {
    await toCode(CODE_STEP);
    await act(async () => button(tr("admin.loginBackToWords"))!.click());
    expect(document.activeElement).toBe(field("passphrase"));
    expect(alerts()).toEqual([]);
  });

  it("reads a code the way people type and paste it, and draws the modules it is given", () => {
    expect(codeDigits("123 456")).toBe("123456");
    expect(codeDigits("12-34-56-78")).toBe("123456");
    expect(codeDigits("\uff11\uff12\uff13")).toBe("123");
    expect(codeDigits("abc")).toBe("");
    expect(qrPath(["110", "001"], 1)).toEqual({ size: 4, d: "M1 1h2v1h-2zM3 2h1v1h-1z" });
  });
});

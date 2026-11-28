// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import React, { act } from "react";
import { createRoot, type Root } from "react-dom/client";

const router = { push: vi.fn(), replace: vi.fn(), refresh: vi.fn() };
let search = new URLSearchParams();
vi.mock("next/navigation", () => ({
  useRouter: () => router,
  useSearchParams: () => search,
  usePathname: () => "/admin"
}));
vi.mock("@/lib/api/endpoints", () => ({
  adminLogin: vi.fn(),
  adminLoginOptions: vi.fn(),
  adminLogout: vi.fn(),
  getAdminDashboard: vi.fn(() => new Promise(() => undefined)),
  staffEnroll: vi.fn(),
  staffEnrollOptions: vi.fn()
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

import { AdminView, loginFailure } from "@/components/views/AdminView";
import { ApiError } from "@/lib/api/client";
import { adminLogin, adminLoginOptions, staffEnroll, staffEnrollOptions } from "@/lib/api/endpoints";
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

beforeEach(() => {
  vi.mocked(adminLoginOptions).mockResolvedValue(REQUEST_OPTIONS);
  stubPasskeys();
});

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  vi.clearAllMocks();
  unstubPasskeys();
  search = new URLSearchParams();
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

const signIn = () => press(tr("admin.passkeySignIn"));

describe("staff passkey sign-in", () => {
  it("offers a passkey button and the enrollment words, with no login id, password or code field", async () => {
    await render();
    expect(container.querySelector('input[name="loginId"]')).toBeNull();
    expect(container.querySelector('input[name="passcode"]')).toBeNull();
    expect(container.querySelector('input[name="otp"]')).toBeNull();
    expect(container.querySelector('input[autocomplete="current-password"]')).toBeNull();
    expect(button(tr("admin.passkeySignIn"))?.className).toContain("min-h-[44px]");
    expect(button(tr("admin.passkeySignIn"))?.getAttribute("aria-describedby")).toBe("staff-login-hint");
    expect(container.textContent).toContain(tr("admin.passkeySignInHint"));

    expect(container.textContent).toContain(tr("admin.enrollTitle"));
    const words = field("passphrase");
    expect(words.type).toBe("password");
    expect(words.autocomplete).toBe("off");
    expect(words.required).toBe(true);
    expect(words.labels?.[0]?.textContent).toBe(tr("admin.loginPassphraseLabel"));
    expect(words.getAttribute("aria-describedby")).toContain("staff-enroll-passphrase-hint");
    for (const input of container.querySelectorAll("input")) expect(input.className).toContain("min-h-[44px]");
    for (const control of container.querySelectorAll("button")) expect(control.className).toContain("min-h-[44px]");
    // The sign-in options are fetched ahead, so the browser asks for the passkey right in the click.
    expect(adminLoginOptions).toHaveBeenCalledTimes(1);
  });

  it("signs in with the prefetched options and sends only what the server verifies", async () => {
    credentials.get.mockResolvedValueOnce(fakeAssertion());
    vi.mocked(adminLogin).mockResolvedValueOnce({} as never);
    await render();
    await signIn();

    expect(adminLoginOptions).toHaveBeenCalledTimes(1);
    expect(credentials.get).toHaveBeenCalledTimes(1);
    const request = credentials.get.mock.calls[0][0] as { publicKey: PublicKeyCredentialRequestOptions; signal: AbortSignal };
    expect(b64u(request.publicKey.challenge as Uint8Array)).toBe(REQUEST_OPTIONS.challenge);
    expect(request.publicKey.rpId).toBe("localhost");
    expect(request.publicKey.userVerification).toBe("required");
    expect(request.publicKey.allowCredentials).toEqual([]);
    expect(request.signal).toBeInstanceOf(AbortSignal);
    expect(adminLogin).toHaveBeenCalledWith({ credential: ASSERTION_JSON }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(alerts()).toEqual([]);
  });

  it("uses the browser's JSON parsers and toJSON() when it has them, still sending nothing extra", async () => {
    const fake = stubPasskeys({ parsers: true });
    credentials.get.mockResolvedValueOnce(fakeAssertion(true));
    vi.mocked(adminLogin).mockResolvedValueOnce({} as never);
    await render();
    await signIn();
    expect(fake.parseRequestOptionsFromJSON).toHaveBeenCalledWith(
      expect.objectContaining({ challenge: REQUEST_OPTIONS.challenge, rpId: "localhost", userVerification: "required", allowCredentials: [] })
    );
    expect(adminLogin).toHaveBeenCalledWith({ credential: ASSERTION_JSON }, expect.anything());
  });

  it("says a cancelled prompt calmly, sends nothing and gets a fresh challenge", async () => {
    credentials.get.mockRejectedValueOnce(ceremonyError("NotAllowedError"));
    await render();
    await signIn();
    expect(alerts()).toEqual([tr("admin.passkeyCancelled")]);
    expect(adminLogin).not.toHaveBeenCalled();
    expect(adminLoginOptions).toHaveBeenCalledTimes(2);
    expect(session.refresh).not.toHaveBeenCalled();
  });

  it("gives one answer for a passkey the server does not accept, and the limiter's own message", async () => {
    credentials.get.mockResolvedValue(fakeAssertion());
    vi.mocked(adminLogin).mockRejectedValueOnce(new ApiError(401, "INVALID_CREDENTIALS")).mockRejectedValueOnce(new ApiError(429, "RATE_LIMITED"));
    await render();
    await signIn();
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    await signIn();
    expect(alerts()).toEqual([tr("admin.rateLimited")]);
    expect(router.replace).not.toHaveBeenCalled();
  });

  it("shows the limiter message from a v0.2.2 ?error= link", async () => {
    search = new URLSearchParams("error=rate_limited");
    await render();
    expect(alerts()).toEqual([tr("admin.rateLimited")]);
  });

  it("maps server refusals and browser refusals", () => {
    expect(loginFailure(new ApiError(429, "RATE_LIMITED"))?.key).toBe("admin.rateLimited");
    expect(loginFailure(new ApiError(401, "INVALID_PASSCODE"))).toEqual({ key: "error.INVALID_PASSCODE", field: null, clearSecrets: true });
    expect(loginFailure(new ApiError(422, "CLIENT_UPDATE_REQUIRED"))).toEqual({ key: "error.CLIENT_UPDATE_REQUIRED", field: null, clearSecrets: true });
    expect(loginFailure(new ApiError(401, "INVALID_CREDENTIALS"))).toEqual({ key: "error.INVALID_CREDENTIALS", field: "passphrase", clearSecrets: true });
    expect(loginFailure(new ApiError(401, "ENROLLMENT_EXPIRED"))).toEqual({ key: "error.ENROLLMENT_EXPIRED", field: "passphrase", clearSecrets: true });
    expect(loginFailure(new ApiError(422, "VALIDATION_FAILED", [{ field: "passphrase", code: "type" }]))?.field).toBe("passphrase");
    expect(loginFailure(new ApiError(422, "VALIDATION_FAILED", [{ field: "credential", code: "invalid" }]))?.field).toBeNull();
    expect(loginFailure(new ApiError(409, "CONFLICT"))?.key).toBe("admin.passkeyAlreadyRegistered");
    expect(loginFailure(new ApiError(400, "PASSKEY_REFUSED"))?.key).toBe("error.PASSKEY_REFUSED");
    expect(loginFailure(new ApiError(500, "INTERNAL"))?.key).toBe("error.INTERNAL");
    expect(loginFailure(ceremonyError("NotAllowedError"))?.key).toBe("admin.passkeyCancelled");
    expect(loginFailure(ceremonyError("InvalidStateError"))?.key).toBe("admin.passkeyAlreadyRegistered");
    expect(loginFailure(ceremonyError("SecurityError"))?.key).toBe("admin.passkeyWrongSite");
    expect(loginFailure(ceremonyError("NotSupportedError"))?.key).toBe("admin.passkeyUnsupported");
    expect(loginFailure(ceremonyError("AbortError"))).toBeNull();
    expect(loginFailure(new TypeError("broken credential"))?.key).toBe("admin.passkeyFailed");
  });

  it("explains a page that cannot use passkeys and asks for nothing", async () => {
    stubPasskeys({ secure: false });
    await render();
    expect(alerts()).toEqual([tr("admin.passkeyInsecureContext")]);
    expect(button(tr("admin.passkeySignIn"))).toBeUndefined();
    expect(container.querySelector('input[name="passphrase"]')).toBeNull();
    expect(adminLoginOptions).not.toHaveBeenCalled();
    act(() => root.unmount());
    container.remove();

    stubPasskeys({ api: false });
    await render();
    expect(alerts()).toEqual([tr("admin.passkeyUnsupported")]);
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

describe("first passkey with the enrollment words", () => {
  const WORDS = "velvet harbor lantern";

  it("checks the words, then creates the passkey in its own click and signs in; the words go nowhere else", async () => {
    vi.mocked(staffEnrollOptions).mockResolvedValueOnce(CREATION_OPTIONS);
    credentials.create.mockResolvedValueOnce(fakeRegistration());
    vi.mocked(staffEnroll).mockResolvedValueOnce({} as never);
    await render();
    await type(field("passphrase"), WORDS);
    await press(tr("admin.enrollContinue"));

    expect(staffEnrollOptions).toHaveBeenCalledWith({ passphrase: WORDS }, expect.anything());
    expect(credentials.create).not.toHaveBeenCalled();
    const ready = container.querySelector("#staff-enroll-ready");
    expect(ready?.textContent).toBe(tr("admin.enrollReadyFor", { displayName: "Jun", loginId: "jun" }));
    expect(document.activeElement).toBe(ready);

    await press(tr("admin.enrollCreate"));
    const request = credentials.create.mock.calls[0][0] as { publicKey: PublicKeyCredentialCreationOptions };
    expect(b64u(request.publicKey.challenge as Uint8Array)).toBe(CREATION_OPTIONS.challenge);
    expect(b64u(request.publicKey.user.id as Uint8Array)).toBe(CREATION_OPTIONS.user.id);
    expect(request.publicKey.rp).toEqual({ id: "localhost", name: "46Hz" });
    expect(request.publicKey.pubKeyCredParams.map((param) => param.alg)).toEqual([-7, -8, -257]);
    expect(request.publicKey.excludeCredentials?.map((entry) => b64u(entry.id as Uint8Array))).toEqual([b64u("old credential")]);
    expect(request.publicKey.authenticatorSelection).toEqual({ residentKey: "required", requireResidentKey: true, userVerification: "required" });
    expect(request.publicKey.attestation).toBe("none");
    expect(staffEnroll).toHaveBeenCalledWith({ passphrase: WORDS, credential: REGISTRATION_JSON }, expect.anything());
    expect(session.refresh).toHaveBeenCalledTimes(1);
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain("velvet");
    expect(window.location.href).not.toContain("velvet");
    expect(container.innerHTML).not.toContain(WORDS);
  });

  it("clears wrong or expired words and puts the focus back on them", async () => {
    vi.mocked(staffEnrollOptions)
      .mockRejectedValueOnce(new ApiError(401, "INVALID_CREDENTIALS"))
      .mockRejectedValueOnce(new ApiError(401, "ENROLLMENT_EXPIRED"));
    await render();
    await type(field("passphrase"), "wrong words here");
    await press(tr("admin.enrollContinue"));
    expect(alerts()).toEqual([tr("error.INVALID_CREDENTIALS")]);
    expect(field("passphrase").value).toBe("");
    expect(field("passphrase").getAttribute("aria-invalid")).toBe("true");
    expect(field("passphrase").getAttribute("aria-describedby")).toContain("staff-enroll-error");
    expect(document.activeElement).toBe(field("passphrase"));

    await type(field("passphrase"), WORDS);
    await press(tr("admin.enrollContinue"));
    expect(alerts()).toEqual([tr("error.ENROLLMENT_EXPIRED")]);
    expect(field("passphrase").value).toBe("");
  });

  it("stays on the create step after a browser refusal and returns to the words after a server one", async () => {
    vi.mocked(staffEnrollOptions).mockResolvedValue(CREATION_OPTIONS);
    credentials.create.mockRejectedValueOnce(ceremonyError("InvalidStateError")).mockResolvedValueOnce(fakeRegistration());
    vi.mocked(staffEnroll).mockRejectedValueOnce(new ApiError(400, "PASSKEY_REFUSED"));
    await render();
    await type(field("passphrase"), WORDS);
    await press(tr("admin.enrollContinue"));

    await press(tr("admin.enrollCreate"));
    expect(alerts()).toEqual([tr("admin.passkeyAlreadyRegistered")]);
    expect(staffEnroll).not.toHaveBeenCalled();
    expect(button(tr("admin.enrollCreate"))).toBeDefined();

    await press(tr("admin.enrollCreate"));
    expect(alerts()).toEqual([tr("error.PASSKEY_REFUSED")]);
    // The challenge was answered: the words stay, and checking them again gets a new one.
    expect(field("passphrase").value).toBe(WORDS);
    expect(session.refresh).not.toHaveBeenCalled();
  });

  it("goes back to the words on cancel", async () => {
    vi.mocked(staffEnrollOptions).mockResolvedValueOnce(CREATION_OPTIONS);
    await render();
    await type(field("passphrase"), WORDS);
    await press(tr("admin.enrollContinue"));
    await act(async () => button(tr("common.cancel"))!.click());
    await settle();
    expect(field("passphrase").value).toBe(WORDS);
    expect(document.activeElement).toBe(field("passphrase"));
    expect(credentials.create).not.toHaveBeenCalled();
  });
});

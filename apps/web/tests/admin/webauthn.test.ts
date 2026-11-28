// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { assertionJson, ceremonyMessageKey, fromBase64url, optionsFresh, passkeySupport, registrationJson, toBase64url } from "@/lib/webauthn";
import { ASSERTION_JSON, REGISTRATION_JSON, fakeAssertion, fakeRegistration, stubPasskeys, unstubPasskeys } from "./passkey-fakes";

afterEach(() => unstubPasskeys());

describe("lib/webauthn", () => {
  it("round-trips base64url without padding and refuses anything else", () => {
    const bytes = new Uint8Array([0xfb, 0xff, 0x00, 0x10]);
    expect(toBase64url(bytes)).toBe("-_8AEA");
    expect(toBase64url(bytes.buffer)).toBe("-_8AEA");
    expect(Array.from(fromBase64url("-_8AEA"))).toEqual([0xfb, 0xff, 0x00, 0x10]);
    expect(Array.from(fromBase64url("-_8AEA=="))).toEqual([0xfb, 0xff, 0x00, 0x10]);
    expect(() => fromBase64url("+/8AEA")).toThrow();
    expect(toBase64url(new Uint8Array([]))).toBe("");
  });

  it("knows whether the page can run a ceremony", () => {
    // jsdom: no secure context, no PublicKeyCredential.
    expect(passkeySupport()).toBe("insecure");
    stubPasskeys({ api: false });
    expect(passkeySupport()).toBe("unsupported");
    stubPasskeys();
    expect(passkeySupport()).toBe("supported");
  });

  it("sends only what the server verifies, from the browser's JSON or from the raw buffers", () => {
    expect(assertionJson(fakeAssertion() as never)).toEqual(ASSERTION_JSON);
    expect(assertionJson(fakeAssertion(true) as never)).toEqual(ASSERTION_JSON);
    expect(registrationJson(fakeRegistration() as never)).toEqual(REGISTRATION_JSON);
    // A broken toJSON() (a password manager's stand-in) falls back to the buffers.
    const broken = { ...fakeAssertion(), toJSON: () => { throw new Error("nope"); } };
    expect(assertionJson(broken as never)).toEqual(ASSERTION_JSON);
    // No user handle (an empty one counts as none).
    const anonymous = fakeAssertion();
    anonymous.response.userHandle = new ArrayBuffer(0);
    expect(assertionJson(anonymous as never).response.userHandle).toBeNull();
  });

  it("names browser refusals and keeps options only while they are fresh", () => {
    expect(ceremonyMessageKey(new DOMException("x", "NotAllowedError"))).toBe("admin.passkeyCancelled");
    expect(ceremonyMessageKey(new DOMException("x", "AbortError"))).toBeNull();
    expect(ceremonyMessageKey(new Error("x"))).toBe("admin.passkeyFailed");
    expect(optionsFresh(0, 300_000, 239_000)).toBe(true);
    expect(optionsFresh(0, 300_000, 240_000)).toBe(false);
    expect(optionsFresh(0, 30_000, 0)).toBe(false);
  });
});

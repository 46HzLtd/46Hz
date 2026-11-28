// Stand-ins for the browser's passkey API in jsdom (it has no `navigator.credentials` or `PublicKeyCredential`), with
// the hz-server options and the credential shapes the staff pages exchange.
import { vi } from "vitest";
import type { PasskeyCreationOptions, PasskeyRequestOptions } from "@/lib/api/types.gen";

/** base64url of bytes or of UTF-8 text. */
export const b64u = (value: Uint8Array | ArrayBuffer | string): string =>
  Buffer.from(typeof value === "string" ? new TextEncoder().encode(value) : value instanceof Uint8Array ? value : new Uint8Array(value)).toString("base64url");

function buffer(text: string): ArrayBuffer {
  const bytes = new TextEncoder().encode(text);
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

export const credentials = { get: vi.fn(), create: vi.fn() };

type Globals = Record<string, unknown>;

/**
 * Gives jsdom a passkey-capable browser: a secure context, `PublicKeyCredential` (with the JSON parsers when
 * `parsers`) and `navigator.credentials` (the `credentials` mocks). `secure: false` is plain http on a LAN address;
 * `api: false` an old browser.
 */
export function stubPasskeys({ secure = true, api = true, parsers = false }: { secure?: boolean; api?: boolean; parsers?: boolean } = {}) {
  Object.defineProperty(window, "isSecureContext", { value: secure, configurable: true });
  const fake = function PublicKeyCredential() {} as unknown as Globals;
  if (parsers) {
    fake.parseRequestOptionsFromJSON = vi.fn((json: { challenge: string; rpId: string; allowCredentials?: Array<{ id: string }> }) => ({
      ...json,
      challenge: new Uint8Array(Buffer.from(json.challenge, "base64url")),
      allowCredentials: (json.allowCredentials ?? []).map((entry) => ({ type: "public-key", id: new Uint8Array(Buffer.from(entry.id, "base64url")) }))
    }));
    fake.parseCreationOptionsFromJSON = vi.fn((json: { challenge: string; user: { id: string } }) => ({
      ...json,
      challenge: new Uint8Array(Buffer.from(json.challenge, "base64url")),
      user: { ...json.user, id: new Uint8Array(Buffer.from(json.user.id, "base64url")) }
    }));
  }
  if (api) {
    vi.stubGlobal("PublicKeyCredential", fake);
    Object.defineProperty(navigator, "credentials", { value: credentials, configurable: true });
  } else {
    vi.stubGlobal("PublicKeyCredential", undefined);
    Object.defineProperty(navigator, "credentials", { value: undefined, configurable: true });
  }
  return fake;
}

export function unstubPasskeys() {
  vi.unstubAllGlobals();
  delete (navigator as unknown as Globals).credentials;
  delete (window as unknown as Globals).isSecureContext;
  credentials.get.mockReset();
  credentials.create.mockReset();
}

export const USER_HANDLE = b64u("0123456789abcdef0123456789abcdef");

export const REQUEST_OPTIONS: PasskeyRequestOptions = {
  challenge: b64u("a sign-in challenge of the server"),
  timeout: 300000,
  rpId: "localhost",
  allowCredentials: [],
  userVerification: "required"
};

export const CREATION_OPTIONS: PasskeyCreationOptions = {
  rp: { id: "localhost", name: "46Hz" },
  user: { id: USER_HANDLE, name: "jun", displayName: "Jun" },
  challenge: b64u("an enrollment challenge of the server"),
  timeout: 300000,
  pubKeyCredParams: [
    { type: "public-key", alg: -7 },
    { type: "public-key", alg: -8 },
    { type: "public-key", alg: -257 }
  ],
  excludeCredentials: [{ type: "public-key", id: b64u("old credential") }],
  authenticatorSelection: { residentKey: "required", requireResidentKey: true, userVerification: "required" },
  attestation: "none"
};

/** What `navigator.credentials.get()` resolves with; `withJson` adds the browser's `toJSON()` (with extra members). */
export function fakeAssertion(withJson = false) {
  const credential = {
    id: b64u("credential one"),
    rawId: buffer("credential one"),
    type: "public-key",
    authenticatorAttachment: "platform",
    response: {
      clientDataJSON: buffer('{"type":"webauthn.get"}'),
      authenticatorData: buffer("authenticator data"),
      signature: buffer("signature"),
      userHandle: buffer("0123456789abcdef0123456789abcdef")
    },
    getClientExtensionResults: () => ({})
  };
  if (!withJson) return credential;
  return {
    ...credential,
    toJSON: () => ({
      id: credential.id,
      rawId: credential.id,
      type: "public-key",
      authenticatorAttachment: "cross-platform",
      clientExtensionResults: { credProps: { rk: true } },
      response: {
        clientDataJSON: b64u('{"type":"webauthn.get"}'),
        authenticatorData: b64u("authenticator data"),
        signature: b64u("signature"),
        userHandle: USER_HANDLE
      }
    })
  };
}

/** The JSON the server gets for {@link fakeAssertion}: only what it verifies. */
export const ASSERTION_JSON = {
  id: b64u("credential one"),
  rawId: b64u("credential one"),
  type: "public-key",
  response: {
    clientDataJSON: b64u('{"type":"webauthn.get"}'),
    authenticatorData: b64u("authenticator data"),
    signature: b64u("signature"),
    userHandle: USER_HANDLE
  }
};

/** What `navigator.credentials.create()` resolves with. */
export function fakeRegistration() {
  return {
    id: b64u("new credential"),
    rawId: buffer("new credential"),
    type: "public-key",
    authenticatorAttachment: "platform",
    response: {
      clientDataJSON: buffer('{"type":"webauthn.create"}'),
      attestationObject: buffer("attestation object"),
      getTransports: () => ["internal", "hybrid"]
    },
    getClientExtensionResults: () => ({})
  };
}

/** The JSON the server gets for {@link fakeRegistration}: no transports, attachment or extension results. */
export const REGISTRATION_JSON = {
  id: b64u("new credential"),
  rawId: b64u("new credential"),
  type: "public-key",
  response: { clientDataJSON: b64u('{"type":"webauthn.create"}'), attestationObject: b64u("attestation object") }
};

/** A refusal the browser throws from a ceremony. */
export const ceremonyError = (name: string) => new DOMException("refused", name);

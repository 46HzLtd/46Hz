// Passkey ceremonies for the staff console, with zero dependencies: hz-server's WebAuthn options (JSON, byte strings
// in base64url) become `navigator.credentials` calls, and the credential goes back as the JSON the server reads.
//
// - `PublicKeyCredential.parse*OptionsFromJSON` / `toJSON()` are used when the browser has them (Baseline 2025); a
//   small base64url conversion covers older browsers and password-manager extensions that replace the credential.
// - Only what the server verifies is sent back: no transports, attachment or extension results (no device detail).
// - Nothing here is stored or logged: options, words and credentials live in component state for one ceremony.
// - The ceremony runs on the page's own origin; hz-server checks it against `HZ_WEBAUTHN_ORIGINS` and the relying
//   party id `HZ_WEBAUTHN_RP_ID` (an IP address can never be one, and browsers allow passkeys only over https or on
//   localhost).
import type { PasskeyAssertion, PasskeyCreationOptions, PasskeyRegistration, PasskeyRequestOptions } from "@/lib/api/types.gen";

/** Whether this page can run a passkey ceremony: `insecure` = plain http on a host other than localhost. */
export type PasskeySupport = "supported" | "insecure" | "unsupported";

export function passkeySupport(): PasskeySupport {
  if (typeof window === "undefined") return "unsupported";
  if (!window.isSecureContext) return "insecure";
  const credentials = typeof navigator === "undefined" ? undefined : navigator.credentials;
  if (typeof window.PublicKeyCredential !== "function" || typeof credentials?.get !== "function" || typeof credentials.create !== "function") {
    return "unsupported";
  }
  return "supported";
}

/** An ArrayBuffer or a view of one (checked without `instanceof`, which fails across realms). */
function isBytes(value: unknown): value is ArrayBuffer | ArrayBufferView {
  return ArrayBuffer.isView(value) || Object.prototype.toString.call(value) === "[object ArrayBuffer]";
}

/** RFC 4648 base64url without padding. */
export function toBase64url(data: ArrayBuffer | ArrayBufferView): string {
  const bytes = ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** base64url (padding optional) to bytes; throws on anything else. */
export function fromBase64url(text: string): Uint8Array<ArrayBuffer> {
  const trimmed = text.replace(/=+$/, "");
  if (!/^[A-Za-z0-9_-]*$/.test(trimmed)) throw new TypeError("not base64url");
  const base64 = trimmed.replace(/-/g, "+").replace(/_/g, "/");
  const binary = atob(base64 + "=".repeat((4 - (base64.length % 4)) % 4));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

type Parser = {
  parseRequestOptionsFromJSON?: (options: PublicKeyCredentialRequestOptionsJSON) => PublicKeyCredentialRequestOptions;
  parseCreationOptionsFromJSON?: (options: PublicKeyCredentialCreationOptionsJSON) => PublicKeyCredentialCreationOptions;
};

/** The browser's parsers, when it has them (feature-detected: `lib.dom` declares them on every browser). */
function parser(): Parser {
  return (typeof PublicKeyCredential === "function" ? PublicKeyCredential : {}) as Parser;
}

const descriptor = (entry: { id: string }) => ({ type: "public-key" as const, id: entry.id });

/** `PublicKeyCredentialRequestOptions` for `navigator.credentials.get()`. */
export function requestOptions(options: PasskeyRequestOptions): PublicKeyCredentialRequestOptions {
  const json: PublicKeyCredentialRequestOptionsJSON = {
    challenge: options.challenge,
    rpId: options.rpId,
    timeout: options.timeout,
    userVerification: options.userVerification,
    allowCredentials: options.allowCredentials.map(descriptor)
  };
  const parse = parser().parseRequestOptionsFromJSON;
  if (typeof parse === "function") return parse(json);
  return {
    challenge: fromBase64url(options.challenge),
    rpId: options.rpId,
    timeout: options.timeout,
    userVerification: options.userVerification as UserVerificationRequirement,
    allowCredentials: options.allowCredentials.map((entry) => ({ type: "public-key", id: fromBase64url(entry.id) }))
  };
}

/** `PublicKeyCredentialCreationOptions` for `navigator.credentials.create()`. */
export function creationOptions(options: PasskeyCreationOptions): PublicKeyCredentialCreationOptions {
  const selection: AuthenticatorSelectionCriteria = {
    residentKey: options.authenticatorSelection.residentKey as ResidentKeyRequirement,
    requireResidentKey: options.authenticatorSelection.requireResidentKey,
    userVerification: options.authenticatorSelection.userVerification as UserVerificationRequirement
  };
  const params = options.pubKeyCredParams.map((param) => ({ type: "public-key" as const, alg: param.alg }));
  const json: PublicKeyCredentialCreationOptionsJSON = {
    rp: { id: options.rp.id, name: options.rp.name },
    user: { id: options.user.id, name: options.user.name, displayName: options.user.displayName },
    challenge: options.challenge,
    pubKeyCredParams: params,
    timeout: options.timeout,
    excludeCredentials: options.excludeCredentials.map(descriptor),
    authenticatorSelection: selection,
    attestation: options.attestation
  };
  const parse = parser().parseCreationOptionsFromJSON;
  if (typeof parse === "function") return parse(json);
  return {
    rp: { id: options.rp.id, name: options.rp.name },
    user: { id: fromBase64url(options.user.id), name: options.user.name, displayName: options.user.displayName },
    challenge: fromBase64url(options.challenge),
    pubKeyCredParams: params,
    timeout: options.timeout,
    excludeCredentials: options.excludeCredentials.map((entry) => ({ type: "public-key", id: fromBase64url(entry.id) })),
    authenticatorSelection: selection,
    attestation: options.attestation as AttestationConveyancePreference
  };
}

type Bytes = ArrayBuffer | ArrayBufferView;
interface CredentialLike {
  id: string;
  rawId: Bytes;
  type: string;
  response: Record<string, unknown>;
  toJSON?: () => unknown;
}

type JsonCredential = { id?: unknown; rawId?: unknown; type?: unknown; response?: Record<string, unknown> };

/** The browser's own JSON of the credential, when it has `toJSON()` and it works. */
function ownJson(credential: CredentialLike): JsonCredential | null {
  if (typeof credential.toJSON !== "function") return null;
  try {
    const json = credential.toJSON() as JsonCredential | null;
    return json && typeof json === "object" && json.response && typeof json.response === "object" ? json : null;
  } catch {
    return null;
  }
}

function bytesField(credential: CredentialLike, json: JsonCredential | null, name: string): string {
  const fromJson = json?.response?.[name];
  if (typeof fromJson === "string") return fromJson;
  const raw = credential.response[name];
  if (isBytes(raw)) return toBase64url(raw);
  throw new TypeError(`credential response has no ${name}`);
}

function base(credential: CredentialLike, json: JsonCredential | null) {
  const rawId = typeof json?.rawId === "string" ? json.rawId : toBase64url(credential.rawId);
  return { id: typeof json?.id === "string" ? json.id : credential.id || rawId, rawId, type: credential.type || "public-key" };
}

function asCredential(value: Credential | null): CredentialLike {
  if (!value || value.type !== "public-key") throw new DOMException("no passkey was chosen", "NotAllowedError");
  return value as unknown as CredentialLike;
}

/** `AuthenticationResponseJSON` with only what the server verifies. */
export function assertionJson(credential: CredentialLike): PasskeyAssertion {
  const json = ownJson(credential);
  const fromJson = json?.response?.userHandle;
  const rawHandle = credential.response.userHandle;
  const userHandle =
    typeof fromJson === "string" && fromJson ? fromJson : isBytes(rawHandle) ? toBase64url(rawHandle) || null : null;
  return {
    ...base(credential, json),
    response: {
      clientDataJSON: bytesField(credential, json, "clientDataJSON"),
      authenticatorData: bytesField(credential, json, "authenticatorData"),
      signature: bytesField(credential, json, "signature"),
      userHandle
    }
  };
}

/** `RegistrationResponseJSON` with only what the server verifies (the attestation object holds the key). */
export function registrationJson(credential: CredentialLike): PasskeyRegistration {
  const json = ownJson(credential);
  return {
    ...base(credential, json),
    response: {
      clientDataJSON: bytesField(credential, json, "clientDataJSON"),
      attestationObject: bytesField(credential, json, "attestationObject")
    }
  };
}

/** Asks the browser for a passkey answering `options` (sign-in, or the fresh check before adding one). */
export async function getPasskey(options: PasskeyRequestOptions, signal?: AbortSignal): Promise<PasskeyAssertion> {
  const credential = await navigator.credentials.get({ publicKey: requestOptions(options), signal });
  return assertionJson(asCredential(credential));
}

/** Asks the browser to create a passkey for `options`. */
export async function createPasskey(options: PasskeyCreationOptions, signal?: AbortSignal): Promise<PasskeyRegistration> {
  const credential = await navigator.credentials.create({ publicKey: creationOptions(options), signal });
  return registrationJson(asCredential(credential));
}

const CEREMONY_ERRORS: Record<string, string | null> = {
  // Cancelled, timed out, or no passkey offered: the person decides; the message is calm.
  NotAllowedError: "admin.passkeyCancelled",
  // The page aborted its own request (it moved on): nothing to say.
  AbortError: null,
  InvalidStateError: "admin.passkeyAlreadyRegistered",
  SecurityError: "admin.passkeyWrongSite",
  NotSupportedError: "admin.passkeyUnsupported"
};

/** True for an error a ceremony throws in the browser (a `DOMException`, not a server answer). */
export function isCeremonyError(error: unknown): boolean {
  return typeof DOMException !== "undefined" && error instanceof DOMException;
}

/**
 * Locale key for a browser-side ceremony failure (`null`: say nothing, the page aborted it). Any other error from the
 * ceremony (a malformed credential) reads as `admin.passkeyFailed`.
 */
export function ceremonyMessageKey(error: unknown): string | null {
  const name = (error as { name?: unknown } | null)?.name;
  if (typeof name === "string" && name in CEREMONY_ERRORS) return CEREMONY_ERRORS[name];
  return "admin.passkeyFailed";
}

/** The options are still worth using: fetched less than their `timeout` ago, with a margin for the person's touch. */
export function optionsFresh(fetchedAt: number, timeoutMs: number, now = Date.now()): boolean {
  return now - fetchedAt < Math.max(0, timeoutMs - 60_000);
}

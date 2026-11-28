// A software passkey for the verification scripts: WebAuthn registration and assertion answers (the JSON that
// `PublicKeyCredential.toJSON()` gives a browser page) made with node:crypto and a minimal CBOR writer, with zero
// dependencies (Node >= 24 runs this file directly). Unit tests: node --test scripts/passkey.test.ts
//
// It stands in for an authenticator that holds one discoverable credential: attestation `none`, user presence and
// user verification always reported (unless a test turns them off), ES256 (P-256, DER signatures) or EdDSA (Ed25519).
// `synced()` makes it a synced passkey (backup eligible and backed up, counter always 0). Like a browser, it refuses an
// origin that is not on the relying party id and honours `excludeCredentials` / `allowCredentials`, unless a negative
// test asks it not to (`unchecked`). Private keys, signatures and challenges are never logged here: callers must not
// print them either.
import { createHash, generateKeyPairSync, randomBytes, sign, type KeyObject } from "node:crypto";

// ───────────────────────────── base64url ─────────────────────────────

/** RFC 4648 base64url without padding (the encoding of every WebAuthn JSON byte string). */
export function base64url(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("base64url");
}

/** Decodes base64url, with or without padding. Throws on characters outside the alphabet. */
export function fromBase64url(text: string): Buffer {
  const trimmed = text.replace(/=+$/, "");
  if (!/^[A-Za-z0-9_-]*$/.test(trimmed)) throw new Error("not base64url");
  return Buffer.from(trimmed, "base64url");
}

// ───────────────────────────── CBOR ─────────────────────────────

/** The CBOR values WebAuthn needs: integers, byte strings, text, arrays, maps (in the given key order) and booleans. */
export type CborValue = number | bigint | Uint8Array | string | boolean | null | CborValue[] | CborMap;
export class CborMap {
  readonly entries: Array<[CborValue, CborValue]>;
  constructor(entries: Array<[CborValue, CborValue]>) {
    this.entries = entries;
  }
}

function head(major: number, value: number | bigint): Buffer {
  const n = BigInt(value);
  if (n < 24n) return Buffer.from([(major << 5) | Number(n)]);
  if (n < 0x100n) return Buffer.from([(major << 5) | 24, Number(n)]);
  if (n < 0x10000n) {
    const out = Buffer.alloc(3);
    out[0] = (major << 5) | 25;
    out.writeUInt16BE(Number(n), 1);
    return out;
  }
  if (n < 0x100000000n) {
    const out = Buffer.alloc(5);
    out[0] = (major << 5) | 26;
    out.writeUInt32BE(Number(n), 1);
    return out;
  }
  const out = Buffer.alloc(9);
  out[0] = (major << 5) | 27;
  out.writeBigUInt64BE(n, 1);
  return out;
}

/** Definite-length CBOR (RFC 8949) of `value`; map keys stay in the order given (pass them in canonical order). */
export function cborEncode(value: CborValue): Buffer {
  if (value === false) return Buffer.from([0xf4]);
  if (value === true) return Buffer.from([0xf5]);
  if (value === null) return Buffer.from([0xf6]);
  if (typeof value === "number" || typeof value === "bigint") {
    if (typeof value === "number" && !Number.isSafeInteger(value)) throw new Error("only integers");
    const n = BigInt(value);
    return n >= 0n ? head(0, n) : head(1, -1n - n);
  }
  if (typeof value === "string") {
    const bytes = Buffer.from(value, "utf8");
    return Buffer.concat([head(3, bytes.length), bytes]);
  }
  if (value instanceof Uint8Array) return Buffer.concat([head(2, value.length), Buffer.from(value)]);
  if (Array.isArray(value)) return Buffer.concat([head(4, value.length), ...value.map(cborEncode)]);
  return Buffer.concat([head(5, value.entries.length), ...value.entries.flatMap(([k, v]) => [cborEncode(k), cborEncode(v)])]);
}

/** Decodes one definite-length CBOR item (what {@link cborEncode} writes); maps come back as {@link CborMap}. */
export function cborDecode(bytes: Uint8Array): CborValue {
  const data = Buffer.from(bytes);
  let at = 0;
  const need = (n: number) => {
    if (at + n > data.length) throw new Error("CBOR: truncated");
  };
  const item = (): CborValue => {
    need(1);
    const first = data[at++];
    const major = first >> 5;
    const info = first & 0x1f;
    if (major === 7) {
      if (info === 20) return false;
      if (info === 21) return true;
      if (info === 22) return null;
      throw new Error("CBOR: unsupported simple value");
    }
    let length: bigint;
    if (info < 24) length = BigInt(info);
    else if (info <= 27) {
      const size = 1 << (info - 24);
      need(size);
      length = size === 8 ? data.readBigUInt64BE(at) : BigInt(data.readUIntBE(at, size));
      at += size;
    } else throw new Error("CBOR: indefinite length or reserved");
    const count = Number(length);
    switch (major) {
      case 0:
        return length <= BigInt(Number.MAX_SAFE_INTEGER) ? count : length;
      case 1: {
        const n = -1n - length;
        return n >= BigInt(Number.MIN_SAFE_INTEGER) ? Number(n) : n;
      }
      case 2:
        need(count);
        at += count;
        return new Uint8Array(data.subarray(at - count, at));
      case 3:
        need(count);
        at += count;
        return data.subarray(at - count, at).toString("utf8");
      case 4:
        return Array.from({ length: count }, item);
      case 5:
        return new CborMap(Array.from({ length: count }, () => [item(), item()] as [CborValue, CborValue]));
      default:
        throw new Error("CBOR: tags are not used by WebAuthn");
    }
  };
  const value = item();
  if (at !== data.length) throw new Error("CBOR: trailing bytes");
  return value;
}

/** The value under `key` in a decoded map (`undefined` when absent). */
export function cborGet(map: CborValue, key: CborValue): CborValue | undefined {
  if (!(map instanceof CborMap)) return undefined;
  return map.entries.find(([k]) => k === key)?.[1];
}

// ───────────────────────────── WebAuthn JSON ─────────────────────────────

export const COSE_ES256 = -7;
export const COSE_EDDSA = -8;

/** `PublicKeyCredentialCreationOptionsJSON`, as hz-server sends it (only the members this authenticator reads). */
export interface CreationOptionsJSON {
  rp: { id: string; name?: string };
  user: { id: string; name?: string; displayName?: string };
  challenge: string;
  pubKeyCredParams?: Array<{ type: string; alg: number }>;
  excludeCredentials?: Array<{ type?: string; id: string }>;
}

/** `PublicKeyCredentialRequestOptionsJSON` (only the members this authenticator reads). */
export interface RequestOptionsJSON {
  rpId: string;
  challenge: string;
  allowCredentials?: Array<{ type?: string; id: string }>;
}

export interface RegistrationResponseJSON {
  id: string;
  rawId: string;
  type: "public-key";
  response: { clientDataJSON: string; attestationObject: string; transports: string[] };
  clientExtensionResults: Record<string, never>;
  authenticatorAttachment: "platform";
}

export interface AuthenticationResponseJSON {
  id: string;
  rawId: string;
  type: "public-key";
  response: { clientDataJSON: string; authenticatorData: string; signature: string; userHandle: string | null };
  clientExtensionResults: Record<string, never>;
  authenticatorAttachment: "platform";
}

/** What a page's ceremony would throw (`DOMException.name`), for refusals a browser makes before any server call. */
export class CeremonyError extends Error {
  readonly name: "NotAllowedError" | "InvalidStateError" | "SecurityError" | "NotSupportedError";
  constructor(name: CeremonyError["name"], message: string) {
    super(message);
    this.name = name;
  }
}

/** Per-call overrides for negative tests: the authenticator then answers what a broken or hostile client would. */
export interface CeremonyOverrides {
  /** Skip the browser-side checks (origin on the relying party id, exclude/allow lists, algorithm offered). */
  unchecked?: boolean;
  /** `type` in clientDataJSON (default `webauthn.create` / `webauthn.get`). */
  type?: string;
  /** The relying party id whose SHA-256 goes into authenticatorData (default the options' id). */
  rpId?: string;
  /** The challenge to sign instead of the options' one (base64url). */
  challenge?: string;
  /** `crossOrigin` in clientDataJSON (default false). */
  crossOrigin?: boolean;
  /** The user handle an assertion returns (default the one registered; `null` returns none). */
  userHandle?: string | null;
}

const FLAG_UP = 0x01;
const FLAG_UV = 0x04;
const FLAG_BE = 0x08;
const FLAG_BS = 0x10;
const FLAG_AT = 0x40;

function hostOf(origin: string): string {
  try {
    return new URL(origin).hostname;
  } catch {
    return "";
  }
}

/** A browser's rule: the page's host is the relying party id or a name below it. */
export function originOnRpId(origin: string, rpId: string): boolean {
  const host = hostOf(origin);
  return host === rpId || host.endsWith(`.${rpId}`);
}

/** clientDataJSON as browsers serialize it (`type`, `challenge`, `origin`, `crossOrigin`, in that order). */
export function clientDataJSON(type: string, challenge: string, origin: string, crossOrigin = false): Buffer {
  return Buffer.from(JSON.stringify({ type, challenge, origin, crossOrigin }), "utf8");
}

/** One discoverable passkey on a software authenticator. */
export class SoftPasskey {
  readonly alg: number;
  readonly credentialId: Buffer;
  private readonly privateKey: KeyObject;
  private readonly cose: Buffer;
  /** The counter the next answer reports after adding {@link counterStep} (a synced passkey stays at 0). */
  signCount = 0;
  counterStep = 1;
  userPresent = true;
  userVerified = true;
  backupEligible = false;
  backupState = false;
  /** Set by {@link register}: the relying party and the account's user handle (base64url) it answers for. */
  rpId: string | null = null;
  userHandle: string | null = null;

  private constructor(alg: number, privateKey: KeyObject, cose: Buffer) {
    this.alg = alg;
    this.privateKey = privateKey;
    this.cose = cose;
    this.credentialId = randomBytes(32);
  }

  /** A P-256 passkey (COSE alg -7). */
  static es256(): SoftPasskey {
    const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
    const jwk = publicKey.export({ format: "jwk" });
    const cose = cborEncode(
      new CborMap([
        [1, 2],
        [3, COSE_ES256],
        [-1, 1],
        [-2, fromBase64url(jwk.x ?? "")],
        [-3, fromBase64url(jwk.y ?? "")]
      ])
    );
    return new SoftPasskey(COSE_ES256, privateKey, cose);
  }

  /** An Ed25519 passkey (COSE alg -8). */
  static ed25519(): SoftPasskey {
    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    const jwk = publicKey.export({ format: "jwk" });
    const cose = cborEncode(
      new CborMap([
        [1, 1],
        [3, COSE_EDDSA],
        [-1, 6],
        [-2, fromBase64url(jwk.x ?? "")]
      ])
    );
    return new SoftPasskey(COSE_EDDSA, privateKey, cose);
  }

  /** Makes this a synced passkey (a password manager's): backup eligible, backed up, counter always 0. */
  synced(): this {
    this.backupEligible = true;
    this.backupState = true;
    this.counterStep = 0;
    this.signCount = 0;
    return this;
  }

  /** The base64url credential id (`id` / `rawId` of its answers). */
  get id(): string {
    return base64url(this.credentialId);
  }

  /** The COSE public key it registers. */
  get publicKeyCose(): Buffer {
    return Buffer.from(this.cose);
  }

  /** authenticatorData: rpIdHash, flags, counter (big endian) and, for a registration, the attested credential data. */
  authenticatorData(rpId: string, attested: boolean): Buffer {
    this.signCount += this.counterStep;
    let flags = 0;
    if (this.userPresent) flags |= FLAG_UP;
    if (this.userVerified) flags |= FLAG_UV;
    if (this.backupEligible) flags |= FLAG_BE;
    if (this.backupState) flags |= FLAG_BS;
    if (attested) flags |= FLAG_AT;
    const counter = Buffer.alloc(4);
    counter.writeUInt32BE(this.signCount >>> 0);
    const parts: Buffer[] = [createHash("sha256").update(rpId, "utf8").digest(), Buffer.from([flags]), counter];
    if (attested) {
      const length = Buffer.alloc(2);
      length.writeUInt16BE(this.credentialId.length);
      parts.push(Buffer.alloc(16), length, this.credentialId, this.cose);
    }
    return Buffer.concat(parts);
  }

  /** A signature as WebAuthn carries it (ES256: ASN.1 DER; EdDSA: the raw 64 bytes). */
  sign(message: Uint8Array): Buffer {
    return this.alg === COSE_EDDSA ? sign(null, message, this.privateKey) : sign("sha256", message, { key: this.privateKey, dsaEncoding: "der" });
  }

  /** `navigator.credentials.create()` for `options` on a page at `origin`, as `PublicKeyCredential.toJSON()`. */
  register(options: CreationOptionsJSON, origin: string, overrides: CeremonyOverrides = {}): RegistrationResponseJSON {
    const rpId = options.rp.id;
    if (!overrides.unchecked) {
      if (!originOnRpId(origin, rpId)) throw new CeremonyError("SecurityError", "the origin is not on the relying party id");
      if ((options.excludeCredentials ?? []).some((entry) => entry.id === this.id)) {
        throw new CeremonyError("InvalidStateError", "this authenticator already holds a credential of the account");
      }
      if (options.pubKeyCredParams && !options.pubKeyCredParams.some((param) => param.alg === this.alg)) {
        throw new CeremonyError("NotSupportedError", "the algorithm is not offered");
      }
    }
    this.rpId = rpId;
    this.userHandle = options.user.id;
    const cdj = clientDataJSON(overrides.type ?? "webauthn.create", overrides.challenge ?? options.challenge, origin, overrides.crossOrigin);
    const attestationObject = cborEncode(
      new CborMap([
        ["fmt", "none"],
        ["attStmt", new CborMap([])],
        ["authData", this.authenticatorData(overrides.rpId ?? rpId, true)]
      ])
    );
    return {
      id: this.id,
      rawId: this.id,
      type: "public-key",
      response: { clientDataJSON: base64url(cdj), attestationObject: base64url(attestationObject), transports: ["internal"] },
      clientExtensionResults: {},
      authenticatorAttachment: "platform"
    };
  }

  /** `navigator.credentials.get()` for `options` on a page at `origin`, as `PublicKeyCredential.toJSON()`. */
  assert(options: RequestOptionsJSON, origin: string, overrides: CeremonyOverrides = {}): AuthenticationResponseJSON {
    const rpId = options.rpId;
    if (!overrides.unchecked) {
      if (!originOnRpId(origin, rpId)) throw new CeremonyError("SecurityError", "the origin is not on the relying party id");
      if (this.rpId !== null && this.rpId !== rpId) throw new CeremonyError("NotAllowedError", "no credential for this relying party");
      const allow = options.allowCredentials ?? [];
      if (allow.length > 0 && !allow.some((entry) => entry.id === this.id)) {
        throw new CeremonyError("NotAllowedError", "this credential is not allowed");
      }
    }
    const cdj = clientDataJSON(overrides.type ?? "webauthn.get", overrides.challenge ?? options.challenge, origin, overrides.crossOrigin);
    const authData = this.authenticatorData(overrides.rpId ?? rpId, false);
    const signature = this.sign(Buffer.concat([authData, createHash("sha256").update(cdj).digest()]));
    const userHandle = overrides.userHandle !== undefined ? overrides.userHandle : this.userHandle;
    return {
      id: this.id,
      rawId: this.id,
      type: "public-key",
      response: {
        clientDataJSON: base64url(cdj),
        authenticatorData: base64url(authData),
        signature: base64url(signature),
        userHandle
      },
      clientExtensionResults: {},
      authenticatorAttachment: "platform"
    };
  }
}

// Unit tests for the zero-dependency software passkey: node --test scripts/passkey.test.ts
import assert from "node:assert/strict";
import { createHash, createPublicKey, verify } from "node:crypto";
import { describe, it } from "node:test";
import {
  COSE_EDDSA,
  COSE_ES256,
  CborMap,
  CeremonyError,
  SoftPasskey,
  base64url,
  cborDecode,
  cborEncode,
  cborGet,
  fromBase64url,
  originOnRpId,
  type CborValue,
  type CreationOptionsJSON,
  type RequestOptionsJSON
} from "./passkey.ts";

const ORIGIN = "http://localhost:3000";
const CHALLENGE = base64url(Buffer.from("a challenge of the server, 32 bytes!"));
const USER = base64url(Buffer.from("0123456789abcdef0123456789abcdef"));

function creation(overrides: Partial<CreationOptionsJSON> = {}): CreationOptionsJSON {
  return {
    rp: { id: "localhost", name: "46Hz" },
    user: { id: USER, name: "admin", displayName: "Dev admin" },
    challenge: CHALLENGE,
    pubKeyCredParams: [
      { type: "public-key", alg: -7 },
      { type: "public-key", alg: -8 },
      { type: "public-key", alg: -257 }
    ],
    excludeCredentials: [],
    ...overrides
  };
}

const request = (overrides: Partial<RequestOptionsJSON> = {}): RequestOptionsJSON => ({ rpId: "localhost", challenge: CHALLENGE, allowCredentials: [], ...overrides });

/** The parts of authenticatorData (WebAuthn §6.1). */
function parseAuthData(data: Buffer) {
  const flags = data[32];
  const parsed = {
    rpIdHash: data.subarray(0, 32),
    up: (flags & 0x01) !== 0,
    uv: (flags & 0x04) !== 0,
    be: (flags & 0x08) !== 0,
    bs: (flags & 0x10) !== 0,
    at: (flags & 0x40) !== 0,
    signCount: data.readUInt32BE(33),
    credentialId: null as Buffer | null,
    cose: null as CborValue | null
  };
  if (parsed.at) {
    const length = data.readUInt16BE(53);
    parsed.credentialId = data.subarray(55, 55 + length);
    parsed.cose = cborDecode(data.subarray(55 + length));
  }
  return parsed;
}

/** A node:crypto public key from a COSE key (EC2 P-256 or OKP Ed25519). */
function publicKeyOf(cose: CborValue) {
  const kty = cborGet(cose, 1);
  const x = base64url(cborGet(cose, -2) as Uint8Array);
  if (kty === 2) return createPublicKey({ key: { kty: "EC", crv: "P-256", x, y: base64url(cborGet(cose, -3) as Uint8Array) }, format: "jwk" });
  return createPublicKey({ key: { kty: "OKP", crv: "Ed25519", x }, format: "jwk" });
}

describe("base64url", () => {
  it("round-trips bytes and accepts padding", () => {
    const bytes = Buffer.from([0xfb, 0xff, 0x00, 0x10]);
    assert.equal(base64url(bytes), "-_8AEA");
    assert.deepEqual(fromBase64url("-_8AEA"), bytes);
    assert.deepEqual(fromBase64url("-_8AEA=="), bytes);
    assert.throws(() => fromBase64url("+/8AEA"));
  });
});

describe("CBOR", () => {
  it("writes the RFC 8949 appendix A examples", () => {
    const vectors: Array<[CborValue, string]> = [
      [0, "00"],
      [23, "17"],
      [24, "1818"],
      [100, "1864"],
      [1000, "1903e8"],
      [1000000, "1a000f4240"],
      [-1, "20"],
      [-10, "29"],
      [-100, "3863"],
      [-1000, "3903e7"],
      [false, "f4"],
      [true, "f5"],
      [null, "f6"],
      [new Uint8Array([]), "40"],
      [new Uint8Array([1, 2, 3, 4]), "4401020304"],
      ["", "60"],
      ["a", "6161"],
      ["IETF", "6449455446"],
      [[1, 2, 3], "83010203"],
      [new CborMap([[1, 2], [3, 4]]), "a201020304"],
      [new CborMap([["a", 1], ["b", [2, 3]]]), "a26161016162820203"]
    ];
    for (const [value, hex] of vectors) {
      assert.equal(cborEncode(value).toString("hex"), hex, hex);
      assert.deepEqual(cborEncode(cborDecode(Buffer.from(hex, "hex"))).toString("hex"), hex, `round trip ${hex}`);
    }
  });

  it("refuses what WebAuthn never sends", () => {
    assert.throws(() => cborDecode(Buffer.from("5f", "hex")), /indefinite/);
    assert.throws(() => cborDecode(Buffer.from("c11a514b67b0", "hex")), /tags/);
    assert.throws(() => cborDecode(Buffer.from("0000", "hex")), /trailing/);
    assert.throws(() => cborDecode(Buffer.from("44010203", "hex")), /truncated/);
    assert.throws(() => cborEncode(1.5));
  });
});

describe("SoftPasskey", () => {
  it("registers an ES256 passkey with attestation none and a COSE key the signature verifies with", () => {
    const passkey = SoftPasskey.es256();
    const json = passkey.register(creation(), ORIGIN);
    assert.equal(json.type, "public-key");
    assert.equal(json.id, json.rawId);
    assert.equal(json.id, passkey.id);
    const client = JSON.parse(fromBase64url(json.response.clientDataJSON).toString("utf8"));
    assert.deepEqual(client, { type: "webauthn.create", challenge: CHALLENGE, origin: ORIGIN, crossOrigin: false });
    const attestation = cborDecode(fromBase64url(json.response.attestationObject));
    assert.equal(cborGet(attestation, "fmt"), "none");
    assert.deepEqual((cborGet(attestation, "attStmt") as CborMap).entries, []);
    const auth = parseAuthData(Buffer.from(cborGet(attestation, "authData") as Uint8Array));
    assert.deepEqual(auth.rpIdHash, createHash("sha256").update("localhost").digest());
    assert.ok(auth.up && auth.uv && auth.at && !auth.be && !auth.bs);
    assert.equal(auth.signCount, 1);
    assert.deepEqual(auth.credentialId, passkey.credentialId);
    assert.equal(cborGet(auth.cose!, 3), COSE_ES256);
    assert.deepEqual(cborEncode(auth.cose!), passkey.publicKeyCose);
    assert.equal(passkey.userHandle, USER);

    const assertion = passkey.assert(request(), ORIGIN);
    const authData = fromBase64url(assertion.response.authenticatorData);
    const cdj = fromBase64url(assertion.response.clientDataJSON);
    assert.equal(JSON.parse(cdj.toString("utf8")).type, "webauthn.get");
    assert.equal(parseAuthData(authData).signCount, 2);
    assert.equal(parseAuthData(authData).at, false);
    assert.equal(assertion.response.userHandle, USER);
    const signed = Buffer.concat([authData, createHash("sha256").update(cdj).digest()]);
    assert.ok(verify("sha256", signed, { key: publicKeyOf(auth.cose!), dsaEncoding: "der" }, fromBase64url(assertion.response.signature)));
  });

  it("makes a synced Ed25519 passkey whose counter stays at zero", () => {
    const passkey = SoftPasskey.ed25519().synced();
    const json = passkey.register(creation(), ORIGIN);
    const auth = parseAuthData(Buffer.from(cborGet(cborDecode(fromBase64url(json.response.attestationObject)), "authData") as Uint8Array));
    assert.ok(auth.be && auth.bs);
    assert.equal(auth.signCount, 0);
    assert.equal(cborGet(auth.cose!, 3), COSE_EDDSA);
    const assertion = passkey.assert(request(), ORIGIN);
    const authData = fromBase64url(assertion.response.authenticatorData);
    assert.equal(parseAuthData(authData).signCount, 0);
    const signed = Buffer.concat([authData, createHash("sha256").update(fromBase64url(assertion.response.clientDataJSON)).digest()]);
    assert.ok(verify(null, signed, publicKeyOf(auth.cose!), fromBase64url(assertion.response.signature)));
  });

  it("refuses what a browser refuses, unless a negative test asks it not to", () => {
    const passkey = SoftPasskey.es256();
    assert.throws(() => passkey.register(creation(), "http://127.0.0.1:3000"), (error: unknown) => error instanceof CeremonyError && error.name === "SecurityError");
    passkey.register(creation(), ORIGIN);
    assert.throws(
      () => passkey.register(creation({ excludeCredentials: [{ type: "public-key", id: passkey.id }] }), ORIGIN),
      (error: unknown) => error instanceof CeremonyError && error.name === "InvalidStateError"
    );
    assert.throws(
      () => passkey.assert(request({ allowCredentials: [{ type: "public-key", id: base64url(Buffer.alloc(32)) }] }), ORIGIN),
      (error: unknown) => error instanceof CeremonyError && error.name === "NotAllowedError"
    );
    assert.throws(() => passkey.assert(request({ rpId: "example.com" }), "https://example.com"), (error: unknown) => error instanceof CeremonyError);
    const forged = passkey.assert(request(), "http://127.0.0.1:3000", { unchecked: true, userHandle: null, type: "webauthn.create" });
    const client = JSON.parse(fromBase64url(forged.response.clientDataJSON).toString("utf8"));
    assert.equal(client.origin, "http://127.0.0.1:3000");
    assert.equal(client.type, "webauthn.create");
    assert.equal(forged.response.userHandle, null);
  });

  it("knows which origins sit on a relying party id", () => {
    assert.ok(originOnRpId("http://localhost:3000", "localhost"));
    assert.ok(originOnRpId("https://zetin.46hz.kr", "46hz.kr"));
    assert.ok(!originOnRpId("https://evil46hz.kr", "46hz.kr"));
    assert.ok(!originOnRpId("http://127.0.0.1:3000", "localhost"));
  });
});

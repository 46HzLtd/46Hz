import { strict as assert } from "node:assert";
import { test } from "node:test";
import { Authenticator, AuthenticatorBook, codeAt, fromBase32 } from "./authenticator.ts";

test("codes match the RFC 6238 vectors (their last six digits)", () => {
  const key = Buffer.from("12345678901234567890");
  assert.deepEqual(fromBase32("GEZD GNBV GY3T QOJQ GEZD GNBV GY3T QOJQ"), key);
  for (const [seconds, code] of [
    [59, "287082"],
    [1_111_111_109, "081804"],
    [1_234_567_890, "005924"],
    [20_000_000_000, "353130"]
  ] as const) {
    assert.equal(codeAt(key, Math.floor(seconds / 30)), code);
  }
  assert.throws(() => fromBase32("not base32!"));
});

test("an app never hands out a code twice, and its wrong code is none of them", async () => {
  const app = new Authenticator("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
  const codes = [await app.next(), await app.next()];
  assert.equal(new Set(codes).size, 2);
  assert.ok(!codes.includes(app.wrong()));
});

test("the book finds an app by the words, however they were typed, and follows a rotation", () => {
  const book = new AuthenticatorBook();
  const app = book.forWords("Amber-FALCON  window", "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
  assert.equal(book.forWords("amber falcon window"), app);
  book.rotated("amber falcon window", "coral river stone");
  assert.equal(book.forWords("coral river stone"), app);
  assert.throws(() => book.forWords("nobody knows these"));
});

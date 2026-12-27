import assert from "node:assert/strict";
import { test } from "node:test";
import { PushBrowser, openMessage } from "./web_push.ts";

const bytes = (text: string): Buffer => Buffer.from(text, "base64url");

// The example of RFC 8291, section 5 and appendix A.
const KEYS = {
  privateKey: bytes("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94"),
  publicKey: bytes("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"),
  auth: bytes("BTBZMqHH6r4Tts7J_aSIgg")
};
const BODY = bytes(
  "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
);

test("the example of the standard is read as the standard says", () => {
  assert.equal(openMessage(BODY, KEYS).toString("utf8"), "When I grow up, I want to be a watermelon");
});

test("a message for another browser, or a changed one, is not read", async () => {
  assert.throws(() => openMessage(BODY, { ...KEYS, auth: Buffer.alloc(16) }));
  const changed = Buffer.from(BODY);
  changed[changed.length - 1] ^= 1;
  assert.throws(() => openMessage(changed, KEYS));
  const browser = await PushBrowser.open();
  assert.match(browser.subscription.endpoint, /^http:\/\/127\.0\.0\.1:\d+\//);
  assert.equal(bytes(browser.subscription.p256dh).length, 65);
  assert.equal(await browser.next(10), null);
  await browser.close();
});

import { test } from "node:test";
import assert from "node:assert/strict";
import { publishArgs, signingEnabled } from "./package_client.ts";

test("both Windows targets publish their own self-contained runtime", () => {
  for (const arch of ["arm64", "x64"] as const) {
    const args = publishArgs(arch, "stage");
    assert.ok(args.includes("win-" + arch));
    assert.equal(args[args.indexOf("--self-contained") + 1], "true");
  }
});

test("store and sideload builds request exactly one format and disallow test HTTP", () => {
  for (const format of ["aab", "apk"] as const) {
    const args = publishArgs(format, "stage");
    assert.ok(args.includes("-p:AndroidPackageFormat=" + format));
    assert.ok(args.includes("-p:HzAllowLoopbackHttp=false"));
    assert.doesNotMatch(args.join(" "), /pass|keystore/i);
  }
});

test("incomplete signing configuration fails without printing values", () => {
  assert.equal(signingEnabled({}), false);
  assert.throws(() => signingEnabled({ HZ_ANDROID_KEY_PASS: "sample" }), /^Error: Incomplete Android signing environment$/);
  assert.equal(signingEnabled({ HZ_ANDROID_KEY_PASS: "a", HZ_ANDROID_KEYSTORE_PASS: "b",
    HZ_ANDROID_KEY_ALIAS: "c", HZ_ANDROID_KEYSTORE: "d" }), true);
});

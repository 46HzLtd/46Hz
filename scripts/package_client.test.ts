import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import {
  findWindowsSdkTool,
  msixPublishArgs,
  publishArgs,
  renderAppInstallerXml,
  signingEnabled,
  windowsSigningConfig
} from "./package_client.ts";

const repoRoot = resolve(import.meta.dirname, "..");

test("both Windows targets publish their own self-contained runtime", () => {
  for (const arch of ["arm64", "x64"] as const) {
    const args = publishArgs(arch, "stage");
    assert.ok(args.includes("win-" + arch));
    assert.equal(args[args.indexOf("--self-contained") + 1], "true");
  }
});

test("MSIX publish args enable MSIX packaging without signing secrets", () => {
  for (const arch of ["arm64", "x64"] as const) {
    const args = msixPublishArgs(arch, "stage", "out/appx", 7);
    assert.ok(args.includes("-p:WindowsPackageType=MSIX"));
    assert.ok(args.includes("-p:GenerateAppxPackageOnBuild=true"));
    assert.ok(args.includes("-p:AppxPackageSigningEnabled=false"));
    assert.ok(args.includes("-p:HzBuildNumber=7"));
    assert.ok(args.includes("-p:AppxPackageDir=out/appx\\"));
    assert.doesNotMatch(args.join(" "), /pass|pfx|sha1/i);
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

test("Windows signing config supports cert-store thumbprint or unsigned and rejects invalid values", () => {
  assert.deepEqual(windowsSigningConfig({}), { mode: "none" });

  const sha = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
  assert.deepEqual(
    windowsSigningConfig({ HZ_WINDOWS_CERT_SHA1: "a1:b2:c3:d4 e5f60718293a4b5c6d7e8f9012345678" }),
    { mode: "thumbprint", sha1: sha.toUpperCase(), store: "user", timestampUrl: "http://timestamp.digicert.com" }
  );
  assert.deepEqual(
    windowsSigningConfig({
      HZ_WINDOWS_CERT_SHA1: sha,
      HZ_WINDOWS_CERT_STORE: "machine",
      HZ_WINDOWS_TIMESTAMP_URL: "none"
    }),
    { mode: "thumbprint", sha1: sha.toUpperCase(), store: "machine", timestampUrl: null }
  );

  assert.throws(() => windowsSigningConfig({ HZ_WINDOWS_CERT_SHA1: "not-a-thumbprint" }), /Invalid HZ_WINDOWS_CERT_SHA1/);
  assert.throws(
    () => windowsSigningConfig({ HZ_WINDOWS_CERT_SHA1: sha, HZ_WINDOWS_CERT_STORE: "invalid" }),
    /Invalid HZ_WINDOWS_CERT_STORE/
  );
  assert.throws(
    () => windowsSigningConfig({ HZ_WINDOWS_CERT_SHA1: sha, HZ_WINDOWS_TIMESTAMP_URL: "ftp://bad" }),
    /Invalid HZ_WINDOWS_TIMESTAMP_URL/
  );
});

test("findWindowsSdkTool selects the newest NuGet BuildTools version matching host architecture", () => {
  const dir = mkdtempSync(join(tmpdir(), "hz46-sdk-tool-"));
  try {
    const oldTool = join(dir, "microsoft.windows.sdk.buildtools", "10.0.26100.1", "bin", "10.0.26100.0", "arm64", "makeappx.exe");
    const newTool = join(dir, "microsoft.windows.sdk.buildtools", "10.0.28000.2957", "bin", "10.0.28000.0", "arm64", "makeappx.exe");
    mkdirSync(join(oldTool, ".."), { recursive: true });
    mkdirSync(join(newTool, ".."), { recursive: true });
    writeFileSync(oldTool, "");
    writeFileSync(newTool, "");

    assert.equal(findWindowsSdkTool("makeappx.exe", { NUGET_PACKAGES: dir }, "arm64"), newTool);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("renderAppInstallerXml escapes XML attributes and requires HTTPS", () => {
  const xml = renderAppInstallerXml({
    version: "1.2.0.5",
    identityName: "kr.hz46.letterbox",
    publisher: 'CN=46Hz, O="A & B"',
    baseUrl: "https://releases.example.com/win/",
    bundleFileName: "46hz-client-1.2.0.5-windows.msixbundle"
  });
  assert.match(xml, /xmlns="http:\/\/schemas\.microsoft\.com\/appx\/appinstaller\/2018"/);
  assert.match(xml, /Uri="https:\/\/releases\.example\.com\/win\/46hz-client-windows\.appinstaller"/);
  assert.match(xml, /Publisher="CN=46Hz, O=&quot;A &amp; B&quot;"/);
  assert.match(xml, /Uri="https:\/\/releases\.example\.com\/win\/46hz-client-1\.2\.0\.5-windows\.msixbundle"/);

  assert.throws(
    () =>
      renderAppInstallerXml({
        version: "1.2.0",
        identityName: "kr.hz46.letterbox",
        publisher: "CN=46Hz",
        baseUrl: "https://releases.example.com",
        bundleFileName: "a.msixbundle"
      }),
    /Invalid 4-part MSIX version/
  );
  assert.throws(
    () =>
      renderAppInstallerXml({
        version: "1.2.0.5",
        identityName: "kr.hz46.letterbox",
        publisher: "CN=46Hz",
        baseUrl: "http://insecure.example.com",
        bundleFileName: "a.msixbundle"
      }),
    /https:\/\//
  );
});

test("Package.appxmanifest references only existing generated MSIX assets and least-privilege capabilities", () => {
  const manifestPath = join(repoRoot, "apps/native/winui/Package.appxmanifest");
  const xml = readFileSync(manifestPath, "utf8");
  assert.match(xml, /MinVersion="10\.0\.17763\.0"/);
  assert.match(xml, /<Capability Name="internetClient" \/>/);
  assert.match(xml, /<rescap:Capability Name="runFullTrust" \/>/);
  for (const match of xml.matchAll(/Assets\\Package\\[^"<]+/g)) {
    const rel = match[0].replaceAll("\\", "/");
    assert.ok(existsSync(join(repoRoot, "apps/native/winui", rel)), `Missing MSIX asset referenced by manifest: ${rel}`);
  }
});

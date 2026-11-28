// Unit tests for the key-PC kit script's pure helpers: node --test scripts/package_keypc.test.ts
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  APP_DIR,
  APP_EXE,
  APP_LAUNCHER,
  APP_PROJECT,
  APP_REQUIRED_FILES,
  appLauncher,
  appPublishArgs,
  forbiddenKitFiles,
  GUIDE,
  guideForKit,
  KIT_FILES,
  kitCommitLabel,
  kitName,
  kitTarget,
  missingAppFiles,
  missingKitFiles,
  parseOptions,
  UNSEALER_EXE,
  unsealerBuildArgs,
  UsageError
} from "./package_keypc.ts";
import { BINARIES } from "./package_windows.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const HEAD = "0ea3183c5b2e4d6f8a9b0c1d2e3f405162738495\n";

describe("package_keypc", () => {
  it("parses its options (x64 by default, the key PC's architecture otherwise)", () => {
    assert.deepEqual(parseOptions([]), { arch: "x64", out: "dist", skipSmoke: false, allowDirty: false });
    assert.deepEqual(parseOptions(["--arch", "arm64", "--out", "out", "--skip-smoke", "--allow-dirty"]), {
      arch: "arm64",
      out: "out",
      skipSmoke: true,
      allowDirty: true
    });
    for (const bad of ["x86", "aarch64", "ARM64", ""]) assert.throws(() => parseOptions(["--arch", bad]), UsageError, bad);
    assert.throws(() => parseOptions(["--out", " "]), UsageError);
    assert.throws(() => parseOptions(["extra"]), UsageError);
    assert.throws(() => parseOptions(["--target", "x86_64-pc-windows-gnullvm"]), UsageError);
  });

  it("builds hz-unseal alone for the gnullvm target of the architecture", () => {
    assert.deepEqual(kitTarget("x64"), { triple: "x86_64-pc-windows-gnullvm", rid: "win-x64", platform: "x64" });
    assert.deepEqual(kitTarget("arm64"), { triple: "aarch64-pc-windows-gnullvm", rid: "win-arm64", platform: "ARM64" });
    const host = "aarch64-pc-windows-gnullvm";
    const cross = unsealerBuildArgs("x86_64-pc-windows-gnullvm", host, join("C:", "t"));
    assert.deepEqual(cross.args, ["build", "--release", "--locked", "--target", "x86_64-pc-windows-gnullvm", "-p", "hz-unseal"]);
    assert.equal(cross.releaseDir, join("C:", "t", "x86_64-pc-windows-gnullvm", "release"));
    const native = unsealerBuildArgs(host, host, join("C:", "t"));
    assert.deepEqual(native.args, ["build", "--release", "--locked", "-p", "hz-unseal"]);
    assert.equal(native.releaseDir, join("C:", "t", "release"));
    // Never a server package or feature in the same cargo run.
    for (const args of [cross.args, native.args]) {
      assert.ok(!args.some((arg) => /hz-server|hz-indexer|embed-web|--workspace/.test(arg)), args.join(" "));
    }
  });

  it("names the kit after the version, the commit and the architecture, and refuses a dirty tree", () => {
    assert.equal(kitCommitLabel("", HEAD, false), "0ea3183c5b2e");
    assert.equal(kitCommitLabel("\n", HEAD, true), "0ea3183c5b2e");
    for (const status of [" M scripts/package_keypc.ts\n", "?? deploy/keypc/GUIDE-ko.txt\n"]) {
      assert.throws(() => kitCommitLabel(status, HEAD, false), UsageError);
      assert.equal(kitCommitLabel(status, HEAD, true), "0ea3183c5b2e-dirty");
    }
    assert.throws(() => kitCommitLabel("", "fatal: not a git repository", false));
    assert.equal(kitName("1.1.0", "0ea3183c5b2e", "x64"), "46hz-keypc-1.1.0-0ea3183c5b2e-x64");
    assert.equal(kitName("1.1.0", "0ea3183c5b2e-dirty", "arm64"), "46hz-keypc-1.1.0-0ea3183c5b2e-dirty-arm64");
  });

  it("publishes the key-PC app self-contained for the architecture", () => {
    const out = join("C:", "dist", "kit", APP_DIR);
    const args = appPublishArgs(kitTarget("arm64"), out);
    assert.equal(args[0], "publish");
    assert.equal(args[1], APP_PROJECT);
    const value = (flag: string) => args[args.indexOf(flag) + 1];
    assert.equal(value("-c"), "Release");
    assert.equal(value("-r"), "win-arm64");
    assert.equal(value("--self-contained"), "true");
    assert.equal(value("-o"), out);
    assert.ok(args.includes("-p:Platform=ARM64"));
    assert.ok(args.includes("-p:DebugType=None"), "no symbols in the kit");
    assert.ok(existsSync(join(REPO_ROOT, APP_PROJECT)), APP_PROJECT);
    const project = readFileSync(join(REPO_ROOT, APP_PROJECT), "utf8");
    for (const setting of [
      "<SelfContained>true</SelfContained>",
      "<WindowsAppSDKSelfContained>true</WindowsAppSDKSelfContained>",
      "<WindowsPackageType>None</WindowsPackageType>",
      "<EnableMsixTooling>true</EnableMsixTooling>",
      "<AssemblyName>Hz46.Unseal</AssemblyName>"
    ]) {
      assert.ok(project.includes(setting), `${APP_PROJECT} has ${setting}`);
    }
    assert.ok(APP_REQUIRED_FILES.includes(APP_EXE));
    assert.ok(APP_REQUIRED_FILES.includes("Hz46.Unseal.pri"), "the resource index holds the compiled XAML");
  });

  it("puts the app one folder below hz-unseal.exe, where the app looks for it", () => {
    // UnsealToolLocator: --tools-dir, else next to the app, else one folder up.
    const locator = readFileSync(join(REPO_ROOT, "apps/native/unseal/Core/Cli/UnsealCli.cs"), "utf8");
    assert.match(locator, /one folder up/);
    assert.match(locator, /ProgramName = "hz-unseal"/);
    assert.equal(UNSEALER_EXE, "hz-unseal.exe");
    const launcher = appLauncher();
    assert.equal(APP_LAUNCHER, "Hz46.Unseal.cmd");
    assert.ok(launcher.endsWith("\r\n"));
    assert.ok(!/(^|[^\r])\n/.test(launcher), "CRLF line endings only");
    assert.ok([...launcher].every((ch) => ch.charCodeAt(0) <= 0x7e), "ASCII only");
    assert.match(launcher, /^@echo off\r\n/);
    assert.ok(launcher.includes(`start "" "%~dp0${APP_DIR}\\${APP_EXE}" %*`));
  });

  it("ships the licence and the notices, and never the server's programs", () => {
    const targets = KIT_FILES.map(([, target]) => target);
    assert.ok(targets.includes("LICENSE"), "LICENSE ships with the kit");
    assert.ok(targets.includes("THIRD_PARTY_NOTICES.md"), "THIRD_PARTY_NOTICES.md ships with the kit");
    for (const [source] of [...KIT_FILES, GUIDE]) assert.ok(existsSync(join(REPO_ROOT, source)), source);
    const complete = [UNSEALER_EXE, APP_LAUNCHER, GUIDE[1], ...targets, `${APP_DIR}/${APP_EXE}`, `${APP_DIR}/Hz46.Unseal.dll`];
    assert.deepEqual(missingKitFiles(complete), []);
    assert.deepEqual(missingKitFiles(complete.filter((file) => file !== "LICENSE")), ["LICENSE"]);
    assert.deepEqual(missingKitFiles(complete.filter((file) => file !== "THIRD_PARTY_NOTICES.md")), ["THIRD_PARTY_NOTICES.md"]);
    assert.deepEqual(missingKitFiles(complete.filter((file) => file !== UNSEALER_EXE)), [UNSEALER_EXE]);
    // The server's programs are found anywhere in the kit; names that merely contain the words are not.
    assert.deepEqual(forbiddenKitFiles(complete), []);
    assert.deepEqual(forbiddenKitFiles([...complete, "hz-server.exe", `${APP_DIR}/hz-indexer.exe`, "HZ-SERVER"]), [
      "hz-server.exe",
      `${APP_DIR}/hz-indexer.exe`,
      "HZ-SERVER"
    ]);
    assert.deepEqual(forbiddenKitFiles(["hz-server.env.example", "notes-hz-server.txt"]), []);
    for (const binary of BINARIES) assert.deepEqual(forbiddenKitFiles([binary]), [binary], `${binary} never ships in the kit`);
    // And the kit script itself builds and copies no server program.
    const script = readFileSync(join(REPO_ROOT, "scripts/package_keypc.ts"), "utf8");
    assert.doesNotMatch(script, /"-p",\s*"hz-(server|indexer)"|"hz-(server|indexer)\.exe"/);
  });

  it("finds a published app that is not complete", () => {
    const dir = mkdtempSync(join(tmpdir(), "46hz-keypc-test-"));
    try {
      mkdirSync(join(dir, "Microsoft.UI.Xaml"), { recursive: true });
      for (const name of [APP_EXE, "Hz46.Unseal.dll", "Hz46.Unseal.Core.dll"]) writeFileSync(join(dir, name), name);
      assert.deepEqual(missingAppFiles(dir), ["Hz46.Unseal.pri"]);
      writeFileSync(join(dir, "Hz46.Unseal.pri"), "pri");
      assert.deepEqual(missingAppFiles(dir), []);
      assert.deepEqual(missingAppFiles(join(dir, "nowhere")), [...APP_REQUIRED_FILES]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("writes the guide for Notepad: UTF-8 with a byte order mark, CRLF", () => {
    const text = readFileSync(join(REPO_ROOT, GUIDE[0]), "utf8");
    const bytes = guideForKit(text);
    assert.deepEqual([...bytes.subarray(0, 3)], [0xef, 0xbb, 0xbf]);
    const body = bytes.subarray(3).toString("utf8");
    assert.ok(!/(^|[^\r])\n/.test(body), "CRLF line endings only");
    assert.equal(body.replace(/\r\n/g, "\n"), text.replace(/^\uFEFF/, ""));
    assert.deepEqual([...guideForKit("\uFEFFa\nb\r\n")], [0xef, 0xbb, 0xbf, 0x61, 0x0d, 0x0a, 0x62, 0x0d, 0x0a], "one BOM, never two");
    // The repository keeps the source plain (LF, no BOM) like every text file (.gitattributes).
    assert.ok(!text.startsWith("\uFEFF"), "no byte order mark in the repository");
    assert.ok(!text.includes("\r"), "LF line endings in the repository");
  });

  it("the guide covers what the spec asks of it", () => {
    const text = readFileSync(join(REPO_ROOT, GUIDE[0]), "utf8");
    for (const needle of [
      // offline PC, BitLocker on the key PC's disk and optional on the USB drives
      "인터넷에 연결하지 않는",
      "BitLocker",
      "BitLocker To Go는 선택",
      // the zip's SHA-256, carried apart from the zip
      "SHA-256",
      "Get-FileHash",
      "SHA256SUMS",
      // pure post-quantum v4 suite and the five files
      "ML-KEM-1024",
      "ML-DSA-87",
      "SLH-DSA-SHAKE-256s",
      "Argon2id",
      "Hz46.Unseal.cmd",
      "secret.asc",
      "secret-openssl.pem",
      "public.asc",
      "revocation.asc",
      "fingerprint.txt",
      "16자 이상",
      // the compromise procedure
      "HZ_SEAL_PUBLIC_KEYS",
      // the OpenSSL 3.5+ emergency fallback
      "OpenSSL 3.5",
      "openssl pkeyutl -decap",
      "openssl pkeyutl -verify",
      "seal-signer.spki.pem",
      "rmdir /s /q",
      "bundle-unpack",
      "check --bundle"
    ]) {
      assert.ok(text.includes(needle), `the guide mentions ${needle}`);
    }
    // No GnuPG / legacy OpenPGP instructions remain in the pure PQC v4 guide.
    assert.doesNotMatch(text, /secret-gnupg\.pgp|--allow-9980|Gpg4win/i);
    // A guide, never a place for a secret, a key or a path to real key material.
    assert.doesNotMatch(text, /BEGIN PGP|BEGIN 46HZ SEAL SECRET|[0-9A-F]{64}|D:\\work/i);
  });
});

// Key-PC kit: what the representative's offline key PC needs and nothing else (seal reset spec §8.2, decision D2).
//
//   node scripts/package_keypc.ts [--arch x64|arm64] [--out <dir>] [--skip-smoke] [--allow-dirty]
//
// Windows only (anywhere else it exits 2). Builds for the key PC's architecture (default x64; an arm64 key PC takes
// --arch arm64) with the gnullvm Rust target, cross-compiling when it is not the host's (install it once with
// `rustup target add x86_64-pc-windows-gnullvm`; Windows on Arm runs the x64 binary for the smoke test under
// emulation), then writes <out>/46hz-keypc-<version>-<commit>-<arch>.zip (default out: dist, git-ignored) and a
// .sha256 file next to it. The zip holds one folder with:
//   hz-unseal.exe        the unified unsealer: makes the seal key and opens seals and bundles in memory
//   Hz46.Unseal\         the key-PC app (self-contained: its .NET and Windows App SDK runtimes travel with it); it finds
//                        hz-unseal.exe one folder up (UnsealToolLocator)
//   Hz46.Unseal.cmd      starts the app
//   GUIDE-ko.txt         the Korean guide (deploy/keypc/GUIDE-ko.txt, written as UTF-8 with a BOM and CRLF for Notepad)
//   LICENSE, THIRD_PARTY_NOTICES.md, and SHA256SUMS (of every other file, the app folder included).
// Never hz-server or hz-indexer: the key PC opens, the server only seals (the test and the build check that). The kit
// is not a release asset (it is built on demand for one key PC); publishing it later means updating the 46hz-release skill.
// Steps:
//   0. A working tree with changes (`git status --porcelain`) is refused unless --allow-dirty; the kit is named after
//      the commit it is built from (`<commit>-dirty` with --allow-dirty).
//   1. `cargo build --release --locked -p hz-unseal` for the target (its own run, so no server feature reaches it).
//   2. `dotnet publish` of apps/native/unseal/Hz46.Unseal.csproj (Release, self-contained, win-x64 or win-arm64).
//   3. Smoke test of the staged kit unless --skip-smoke: `hz-unseal --version` and `hz-unseal selftest` (a throwaway
//      protected key in memory: seal, open and verify each format and a bundle, make and reopen a transfer copy).
//      The app itself needs a desktop session; only its required files are checked here.
//   4. SHA256SUMS, then the zip (C:\Windows\System32\tar.exe, which writes zip archives).
// Pure helpers are exported for scripts/package_keypc.test.ts. Zero dependencies (Node ≥ 24 runs this directly).

import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import {
  fullBuildVersion,
  reproducibleCargoEnv,
  resolveBuildNumber,
  resolveSourceDateEpoch,
  writeDeterministicZip
} from "./lib/reproducible.ts";
import { buildLayout, hostTriple, listFiles, sumLine, workspaceVersion } from "./package_windows.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TAG = "[package:keypc]";

export type KitArch = "x64" | "arm64";

/** The unsealer's binary at the top of the kit. */
export const UNSEALER_EXE = "hz-unseal.exe";
/** The key-PC app: its project, its folder in the kit, and the launcher at the top of the kit. */
export const APP_PROJECT = "apps/native/unseal/Hz46.Unseal.csproj";
export const APP_DIR = "Hz46.Unseal";
export const APP_EXE = "Hz46.Unseal.exe";
export const APP_LAUNCHER = "Hz46.Unseal.cmd";
/**
 * Files a published app cannot start without: the app, its assemblies and its resource index (Hz46.Unseal.pri holds
 * the compiled XAML; without EnableMsixTooling a publish leaves it out and the app dies at start).
 */
export const APP_REQUIRED_FILES: readonly string[] = [APP_EXE, "Hz46.Unseal.dll", "Hz46.Unseal.Core.dll", "Hz46.Unseal.pri"];
/** The Korean guide: [path in the repository, name in the kit]. */
export const GUIDE: readonly [string, string] = ["deploy/keypc/GUIDE-ko.txt", "GUIDE-ko.txt"];
/** Files copied into the kit as they are: [path in the repository, name in the kit]. */
export const KIT_FILES: readonly (readonly [string, string])[] = [
  ["LICENSE", "LICENSE"],
  ["THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"]
];
/** Programs that must never be in the kit: the server's. */
export const FORBIDDEN_IN_KIT = /(^|\/)hz-(server|indexer)(\.exe|\.pdb)?$/i;

export interface Options {
  arch: KitArch;
  out: string;
  skipSmoke: boolean;
  /** Package a working tree with changes; the kit's name then says `<commit>-dirty`. */
  allowDirty: boolean;
}

export class UsageError extends Error {}

export function parseOptions(argv: string[]): Options {
  let parsed;
  try {
    parsed = parseArgs({
      args: argv,
      options: {
        arch: { type: "string" },
        out: { type: "string" },
        "skip-smoke": { type: "boolean", default: false },
        "allow-dirty": { type: "boolean", default: false }
      },
      strict: true,
      allowPositionals: false
    });
  } catch (error) {
    throw new UsageError((error as Error).message);
  }
  const { values } = parsed;
  const arch = values.arch ?? "x64";
  if (arch !== "x64" && arch !== "arm64") throw new UsageError(`--arch must be x64 or arm64 (got "${arch}")`);
  if (values.out !== undefined && values.out.trim() === "") throw new UsageError("--out needs a directory");
  return {
    arch,
    out: values.out ?? "dist",
    skipSmoke: values["skip-smoke"] === true,
    allowDirty: values["allow-dirty"] === true
  };
}

/** The Rust target, .NET runtime and MSBuild platform of a kit architecture. */
export function kitTarget(arch: KitArch): { triple: string; rid: "win-x64" | "win-arm64"; platform: "x64" | "ARM64" } {
  return arch === "arm64"
    ? { triple: "aarch64-pc-windows-gnullvm", rid: "win-arm64", platform: "ARM64" }
    : { triple: "x86_64-pc-windows-gnullvm", rid: "win-x64", platform: "x64" };
}

/**
 * The commit part of the kit's name: HEAD's short hash for a clean working tree (`git status --porcelain` printed
 * nothing). A tree with changes is refused unless `allowDirty`, and then reads `<hash>-dirty`.
 */
export function kitCommitLabel(statusPorcelain: string, head: string, allowDirty: boolean): string {
  const hash = head.trim().slice(0, 12);
  if (!/^[0-9a-f]{12}$/.test(hash)) throw new Error(`git rev-parse HEAD printed no commit hash: "${head.trim()}"`);
  if (statusPorcelain.trim() === "") return hash;
  if (allowDirty) return `${hash}-dirty`;
  throw new UsageError(
    "the working tree has changes (git status --porcelain is not empty): the kit is named after the commit it is built " +
      "from, so commit first, or pass --allow-dirty for a kit named <commit>-dirty"
  );
}

export function kitName(version: string, commit: string, arch: KitArch): string {
  return `46hz-keypc-${version}-${commit}-${arch}`;
}

/** `cargo build` arguments of the unsealer (its own run, release, locked) for `triple` built on `host`. */
export function unsealerBuildArgs(triple: string, host: string, targetDir: string): { args: string[]; releaseDir: string } {
  const layout = buildLayout(targetDir, triple, host);
  return { args: ["build", "--release", "--locked", ...layout.args, "-p", "hz-unseal"], releaseDir: layout.releaseDir };
}

/**
 * The `dotnet publish` arguments of the key-PC app: Release, self-contained (the .NET and Windows App SDK runtimes
 * travel with it, so the offline key PC needs nothing installed), into `outDir`, without symbols.
 */
export function appPublishArgs(
  target: { rid: string; platform: string },
  outDir: string,
  buildNumber?: number
): string[] {
  return [
    "publish",
    APP_PROJECT,
    "-c",
    "Release",
    "-r",
    target.rid,
    `-p:Platform=${target.platform}`,
    "--self-contained",
    "true",
    "-p:PublishSingleFile=false",
    "-p:ContinuousIntegrationBuild=true",
    ...(buildNumber !== undefined ? [`-p:HzBuildNumber=${buildNumber}`] : []),
    "-p:DebugType=None",
    "-p:DebugSymbols=false",
    "-o",
    outDir,
    "-nologo"
  ];
}

/** Hz46.Unseal.cmd at the top of the kit: starts the app in its folder. ASCII with CRLF line endings, like every .cmd. */
export function appLauncher(): string {
  return [
    "@echo off",
    "rem Starts the 46Hz key-PC app. The app and its runtime are in Hz46.Unseal\\; it runs hz-unseal.exe from this folder.",
    `start "" "%~dp0${APP_DIR}\\${APP_EXE}" %*`,
    ""
  ].join("\r\n");
}

/** The guide as the kit carries it: UTF-8 with a byte order mark and CRLF line endings (Notepad on any Windows). */
export function guideForKit(text: string): Buffer {
  const crlf = text.replace(/^\uFEFF/, "").replace(/\r?\n/g, "\r\n");
  return Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from(crlf, "utf8")]);
}

/** The required app files missing from a publish folder (empty when it is complete). */
export function missingAppFiles(publishDir: string): string[] {
  return APP_REQUIRED_FILES.filter((name) => {
    try {
      return !statSync(join(publishDir, name)).isFile();
    } catch {
      return true;
    }
  });
}

/** Files of a staged kit (relative, `/` separators) that must not be there: the server's programs. */
export function forbiddenKitFiles(files: readonly string[]): string[] {
  return files.filter((file) => FORBIDDEN_IN_KIT.test(file));
}

/** What a complete staged kit must hold at its top (the app folder's own files are checked by missingAppFiles). */
export function missingKitFiles(files: readonly string[]): string[] {
  const required = [UNSEALER_EXE, APP_LAUNCHER, GUIDE[1], ...KIT_FILES.map(([, target]) => target), `${APP_DIR}/${APP_EXE}`];
  return required.filter((name) => !files.includes(name));
}

function sha256(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function log(message: string): void {
  console.log(`${TAG} ${message}`);
}

/** Runs a command in the repository root with inherited output; throws on a non-zero exit. */
function run(command: string, args: string[], env: NodeJS.ProcessEnv = process.env): void {
  log(`$ ${command} ${args.join(" ")}`);
  const result = spawnSync(command, args, { cwd: REPO_ROOT, stdio: "inherit", env, shell: false });
  if (result.error !== undefined) throw result.error;
  if (result.status !== 0) throw new Error(`${command} ${args[0] ?? ""} exited with ${result.status ?? result.signal}`);
}

function smokeTest(stage: string): void {
  const unsealer = join(stage, UNSEALER_EXE);
  run(unsealer, ["--version"]);
  log("smoke test: hz-unseal selftest (a throwaway protected post-quantum key, in memory)");
  run(unsealer, ["selftest"]);
  log("smoke test passed");
}

function main(): void {
  let options: Options;
  try {
    options = parseOptions(process.argv.slice(2));
  } catch (error) {
    if (error instanceof UsageError) {
      console.error(`${TAG} ${error.message}\nusage: node scripts/package_keypc.ts [--arch x64|arm64] [--out <dir>] [--skip-smoke] [--allow-dirty]`);
      process.exitCode = 2;
      return;
    }
    throw error;
  }
  if (process.platform !== "win32") {
    console.error(`${TAG} the key-PC kit is built on Windows`);
    process.exitCode = 2;
    return;
  }

  const git = (args: string[]): string => {
    const result = spawnSync("git", args, { cwd: REPO_ROOT, encoding: "utf8" });
    if (result.status !== 0) throw new Error(`git ${args.join(" ")} failed: ${result.stderr}`);
    return result.stdout;
  };
  let commit: string;
  try {
    commit = kitCommitLabel(git(["status", "--porcelain"]), git(["rev-parse", "HEAD"]), options.allowDirty);
  } catch (error) {
    if (!(error instanceof UsageError)) throw error;
    console.error(`${TAG} ${error.message}`);
    process.exitCode = 2;
    return;
  }

  const baseVersion = workspaceVersion(readFileSync(join(REPO_ROOT, "Cargo.toml"), "utf8"));
  const buildNumber = resolveBuildNumber(REPO_ROOT, baseVersion);
  const version = fullBuildVersion(baseVersion, buildNumber);
  const sourceDateEpoch = resolveSourceDateEpoch(REPO_ROOT);
  const rustc = spawnSync("rustc", ["-vV"], { encoding: "utf8" });
  if (rustc.status !== 0) throw new Error("rustc not found on PATH");
  const host = hostTriple(rustc.stdout);
  const target = kitTarget(options.arch);
  if (spawnSync("dotnet", ["--version"], { encoding: "utf8" }).status !== 0) {
    throw new Error("dotnet not found on PATH: the kit carries the key-PC app");
  }
  const name = kitName(version, commit, options.arch);
  log(`${name} (${target.triple}${target.triple === host ? "" : `, cross-compiled on ${host}`}, SOURCE_DATE_EPOCH=${sourceDateEpoch})`);

  const targetDir = resolve(REPO_ROOT, process.env.CARGO_TARGET_DIR ?? "target");
  const build = unsealerBuildArgs(target.triple, host, targetDir);
  const cargoEnv = reproducibleCargoEnv({
    repoRoot: REPO_ROOT,
    triple: target.triple,
    sourceDateEpoch,
    buildNumber,
    targetDir
  });
  run("cargo", build.args, cargoEnv);

  const out = resolve(REPO_ROOT, options.out);
  const stage = join(out, name);
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(stage, { recursive: true });
  copyFileSync(join(build.releaseDir, UNSEALER_EXE), join(stage, UNSEALER_EXE));
  for (const [source, targetName] of KIT_FILES) copyFileSync(join(REPO_ROOT, source), join(stage, targetName));
  writeFileSync(join(stage, GUIDE[1]), guideForKit(readFileSync(join(REPO_ROOT, GUIDE[0]), "utf8")));
  writeFileSync(join(stage, APP_LAUNCHER), appLauncher(), "utf8");

  const appDir = join(stage, APP_DIR);
  run("dotnet", appPublishArgs(target, appDir, buildNumber), {
    ...process.env,
    HZ_REPRODUCIBLE: "1",
    HZ_BUILD_NUMBER: String(buildNumber)
  });
  const missingApp = missingAppFiles(appDir);
  if (missingApp.length > 0) throw new Error(`the published key-PC app lacks ${missingApp.join(", ")} in ${appDir}`);

  const files = listFiles(stage).filter((file) => file !== "SHA256SUMS");
  const forbidden = forbiddenKitFiles(files);
  if (forbidden.length > 0) throw new Error(`the kit must not hold the server's programs: ${forbidden.join(", ")}`);
  const missing = missingKitFiles(files);
  if (missing.length > 0) throw new Error(`the kit lacks ${missing.join(", ")}`);

  if (options.skipSmoke) log("smoke test skipped (--skip-smoke)");
  else smokeTest(stage);

  writeFileSync(join(stage, "SHA256SUMS"), files.map((file) => sumLine(sha256(join(stage, file)), file)).join("\n") + "\n");

  const zip = join(out, `${name}.zip`);
  rmSync(zip, { force: true });
  log(`writing deterministic zip ${zip} (mtime=${sourceDateEpoch})`);
  writeDeterministicZip(out, [name], zip, sourceDateEpoch);
  const zipSum = sumLine(sha256(zip), `${name}.zip`);
  writeFileSync(`${zip}.sha256`, zipSum + "\n");
  log(`wrote ${zip}`);
  // Carry this value to the key PC apart from the zip (GUIDE-ko.txt, section 1).
  log(zipSum);
}

function isMainModule(): boolean {
  if (typeof import.meta.main === "boolean") return import.meta.main;
  // Node < 24.2 has no import.meta.main.
  if (process.argv[1] === undefined) return false;
  const canonical = (path: string) => {
    try {
      return realpathSync(path).toLowerCase();
    } catch {
      return resolve(path).toLowerCase();
    }
  };
  return canonical(process.argv[1]) === canonical(fileURLToPath(import.meta.url));
}

if (isMainModule()) {
  try {
    main();
  } catch (error) {
    console.error(`${TAG} FAILED: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  }
}

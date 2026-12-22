// Windows release package: hz-server (web UI embedded) and hz-indexer for running as Windows services, and the server
// manager Hz46.Mgr.exe. The representative's offline unsealer hz-unseal never ships here: it travels only in the key-PC
// kit (scripts/package_keypc.ts), and scripts/package_windows.test.ts and scripts/workspace_boundaries.test.ts keep it out.
//
//   node scripts/package_windows.ts [--target <triple>] [--out <dir>] [--skip-web-export] [--skip-smoke] [--skip-manager] [--allow-dirty]
//
// Windows only (anywhere else it exits 2). Builds for the host's Rust target (aarch64-pc-windows-gnullvm on this
// project's Windows on Arm machines) or for --target (x86_64-pc-windows-gnullvm for the x64 production server: install
// it once with `rustup target add x86_64-pc-windows-gnullvm`; llvm-mingw cross-compiles it, and Windows on Arm runs
// the x64 binaries for the smoke test under emulation), then writes <out>/46hz-<version>-windows-<arch>.zip (default
// out: target/package) and a .sha256 file next to it. The zip holds one folder with:
//   hz-server.exe, hz-indexer.exe, settings.toml, hz-server.env.example, Caddyfile.example,
//   CHECKLIST.md (the operator's checklist), the operations scripts Update-AsnData.ps1, Register-AsnUpdateTask.ps1 and
//   Backup-Hz46.ps1 (they expect hz-server.exe in their own folder), Watch-CaddyBind.ps1 (keeps Caddy's default_bind on a
//   DHCP address for HTTP/3), indexer.example.toml, servers.example.toml,
//   LICENSE, THIRD_PARTY_NOTICES.md, the licences of the fonts the embedded web UI carries (NAVER-FONTS-LICENSE.txt,
//   OFL-ResourceHanRounded.txt), the server manager (mgr\Hz46.Mgr.exe with its .NET and Windows App SDK runtime, and
//   Hz46.Mgr.cmd at the top, which starts it), and SHA256SUMS (of every other file, mgr/ included).
// The manager stays in its own mgr\ folder: a self-contained WinUI 3 app carries many runtime files, and whether a
// single-file publish (PublishSingleFile) starts reliably on Windows Server has not been tried yet (open question; until
// it is answered the folder is the safe layout). The manager finds hz-server.exe and hz-indexer.exe one folder up.
// Steps:
//   0. A working tree with changes (`git status --porcelain`) is refused unless --allow-dirty: hz-server states the
//      commit it is built from as the running version (HZ_BUILD_COMMIT, crates/hz-server/build.rs), so a clean tree
//      states HEAD and an --allow-dirty package states none.
//   1. The static web export (apps/web/out) unless --skip-web-export, then `cargo build --release --locked` of
//      hz-server --features embed-web and of hz-indexer (separate runs, like the Dockerfiles).
//   2. `dotnet publish` of apps/native/mgr/Hz46.Mgr.csproj (Release, self-contained, the target's runtime: win-arm64
//      or win-x64) into mgr\ unless --skip-manager (a package without the manager, for a PC without the .NET SDK).
//   3. Smoke test of the staged binaries unless --skip-smoke: scripts/verify_backend.ts end to end, the embedded web
//      UI at /, the staged Backup-Hz46.ps1 (Windows PowerShell 5.1, as on a fresh Windows Server) backing the running
//      server's database up and pruning only an old backup, and `service run` from a console must refuse with exit
//      code 2 (it only works under the service manager). Installing a service or a
//      scheduled task needs an elevated prompt, so neither is part of this script; the manager asks for one too, so
//      it is only checked to be complete here (scripts/verify_mgr.ts runs it).
//   4. SHA256SUMS, then the zip (C:\Windows\System32\tar.exe, which writes zip archives).
// Pure helpers are exported for scripts/package_windows.test.ts. Zero dependencies (Node ≥ 24 runs this directly).

import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { setTimeout as sleep } from "node:timers/promises";
import {
  fullBuildVersion,
  reproducibleCargoEnv,
  resolveBuildNumber,
  resolveSourceDateEpoch,
  writeDeterministicZip
} from "./lib/reproducible.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TAG = "[package:windows]";

/** Files copied into the package: [path in the repository or the release target directory, name in the package]. */
export const REPO_FILES: readonly (readonly [string, string])[] = [
  ["settings.toml", "settings.toml"],
  ["hz-server.env.example", "hz-server.env.example"],
  ["deploy/windows/Caddyfile.example", "Caddyfile.example"],
  ["deploy/windows/CHECKLIST.md", "CHECKLIST.md"],
  // The operations scripts sit next to hz-server.exe: Backup-Hz46.ps1 and Register-AsnUpdateTask.ps1 look for it,
  // hz-server.env and Update-AsnData.ps1 in their own folder.
  ["scripts/windows/Update-AsnData.ps1", "Update-AsnData.ps1"],
  ["scripts/windows/Register-AsnUpdateTask.ps1", "Register-AsnUpdateTask.ps1"],
  ["scripts/windows/Backup-Hz46.ps1", "Backup-Hz46.ps1"],
  // Keeps Caddy's default_bind on the server's current address (HTTP/3 with a DHCP address, Caddyfile.example).
  ["deploy/windows/Watch-CaddyBind.ps1", "Watch-CaddyBind.ps1"],
  ["indexer.example.toml", "indexer.example.toml"],
  ["servers.example.toml", "servers.example.toml"],
  ["LICENSE", "LICENSE"],
  ["THIRD_PARTY_NOTICES.md", "THIRD_PARTY_NOTICES.md"],
  // hz-server.exe embeds the web UI and with it these fonts, so their full licences ship too.
  ["apps/web/fonts/LICENSE.txt", "NAVER-FONTS-LICENSE.txt"],
  ["apps/web/fonts/OFL-ResourceHanRounded.txt", "OFL-ResourceHanRounded.txt"]
];
/** The server's programs. Never hz-unseal: the key PC's unsealer ships only in the key-PC kit (package_keypc.ts). */
export const BINARIES: readonly string[] = ["hz-server.exe", "hz-indexer.exe"];

/** The server manager: its project, its folder in the package, and the launcher at the top of the package. */
export const MANAGER_PROJECT = "apps/native/mgr/Hz46.Mgr.csproj";
export const MANAGER_DIR = "mgr";
export const MANAGER_EXE = "Hz46.Mgr.exe";
export const MANAGER_LAUNCHER = "Hz46.Mgr.cmd";
/**
 * Files a published manager cannot start without: the app, its assembly and its resource index (Hz46.Mgr.pri holds
 * the compiled XAML and the English strings; without EnableMsixTooling a publish leaves it out and the app dies at
 * start, see Hz46.WinUI.csproj).
 */
export const MANAGER_REQUIRED_FILES: readonly string[] = [MANAGER_EXE, "Hz46.Mgr.dll", "Hz46.Mgr.pri"];

export interface Options {
  /** Rust target triple; `undefined` builds for the host. */
  target?: string;
  out: string;
  skipWebExport: boolean;
  skipSmoke: boolean;
  skipManager: boolean;
  /** Package a working tree with changes; hz-server then states no build commit. */
  allowDirty: boolean;
}

/**
 * `HZ_BUILD_COMMIT` for the hz-server build (see crates/hz-server/build.rs). The home page states the commit as the
 * running version, so only a clean working tree (`git status --porcelain` printed nothing) may state HEAD. A tree
 * with changes is refused unless `allowDirty`, and then states no commit (the empty value).
 */
export function buildCommitEnv(statusPorcelain: string, head: string, allowDirty: boolean): string {
  if (statusPorcelain.trim() === "") return head.trim();
  if (allowDirty) return "";
  throw new UsageError(
    "the working tree has changes (git status --porcelain is not empty): a production package states the commit it is " +
      "built from, so commit first, or pass --allow-dirty for a package that states no commit"
  );
}

/** Windows targets the package can be built for (the triple decides the architecture label). */
const WINDOWS_TARGET = /^(aarch64|x86_64)-pc-windows-(gnullvm|msvc)$/;

export class UsageError extends Error {}

export function parseOptions(argv: string[]): Options {
  let parsed;
  try {
    parsed = parseArgs({
      args: argv,
      options: {
        target: { type: "string" },
        out: { type: "string" },
        "skip-web-export": { type: "boolean", default: false },
        "skip-smoke": { type: "boolean", default: false },
        "skip-manager": { type: "boolean", default: false },
        "allow-dirty": { type: "boolean", default: false }
      },
      strict: true,
      allowPositionals: false
    });
  } catch (error) {
    throw new UsageError((error as Error).message);
  }
  const { values } = parsed;
  if (values.out !== undefined && values.out.trim() === "") throw new UsageError("--out needs a directory");
  if (values.target !== undefined && !WINDOWS_TARGET.test(values.target)) {
    throw new UsageError(`--target must be a Windows target such as x86_64-pc-windows-gnullvm (got "${values.target}")`);
  }
  const options: Options = {
    out: values.out ?? "target/package",
    skipWebExport: values["skip-web-export"] === true,
    skipSmoke: values["skip-smoke"] === true,
    skipManager: values["skip-manager"] === true,
    allowDirty: values["allow-dirty"] === true
  };
  if (values.target !== undefined) options.target = values.target;
  return options;
}

/** The .NET runtime and MSBuild platform the manager is published for, from the package's Rust target triple. */
export function managerRuntime(triple: string): { rid: "win-arm64" | "win-x64"; platform: "ARM64" | "x64" } {
  switch (archLabel(triple)) {
    case "arm64":
      return { rid: "win-arm64", platform: "ARM64" };
    case "x64":
      return { rid: "win-x64", platform: "x64" };
    default:
      throw new Error(`the server manager is built for arm64 and x64 only, not ${triple}`);
  }
}

/**
 * The `dotnet publish` arguments of the manager: Release, self-contained (the .NET and Windows App SDK runtimes travel
 * with it, so the server needs nothing installed), into `outDir`. PublishSingleFile stays off on purpose (see the
 * header); symbols are left out of the package.
 */
export function managerPublishArgs(
  runtime: { rid: string; platform: string },
  outDir: string,
  buildNumber?: number
): string[] {
  return [
    "publish",
    MANAGER_PROJECT,
    "-c",
    "Release",
    "-r",
    runtime.rid,
    `-p:Platform=${runtime.platform}`,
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

/**
 * Hz46.Mgr.cmd at the top of the package: starts mgr\Hz46.Mgr.exe through `start`, which lets Windows ask for the
 * administrator rights the manager's manifest requires. ASCII with CRLF line endings, like every .cmd file.
 */
export function managerLauncher(): string {
  return [
    "@echo off",
    "rem Starts the 46Hz server manager (it asks for administrator rights). The manager and its runtime are in mgr\\.",
    `start "" "%~dp0${MANAGER_DIR}\\${MANAGER_EXE}" %*`,
    ""
  ].join("\r\n");
}

/** Every file under `dir`, as paths relative to it with `/` separators, sorted (for SHA256SUMS). */
export function listFiles(dir: string): string[] {
  const files: string[] = [];
  const walk = (folder: string, prefix: string): void => {
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      const relative = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
      if (entry.isDirectory()) walk(join(folder, entry.name), relative);
      else if (entry.isFile()) files.push(relative);
    }
  };
  walk(dir, "");
  return files.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

/** The required manager files missing from a publish folder (empty when it is complete). */
export function missingManagerFiles(publishDir: string): string[] {
  return MANAGER_REQUIRED_FILES.filter((name) => {
    try {
      return !statSync(join(publishDir, name)).isFile();
    } catch {
      return true;
    }
  });
}

/**
 * Cargo arguments and the release directory for `triple`: a build for the host keeps cargo's default layout
 * (`<target dir>/release`, shared with other release builds); a cross build passes `--target` and lands in
 * `<target dir>/<triple>/release`.
 */
export function buildLayout(targetDir: string, triple: string, host: string): { args: string[]; releaseDir: string } {
  return triple === host
    ? { args: [], releaseDir: join(targetDir, "release") }
    : { args: ["--target", triple], releaseDir: join(targetDir, triple, "release") };
}

/** `version` of `[workspace.package]` in the root Cargo.toml. */
export function workspaceVersion(cargoToml: string): string {
  const section = /^\[workspace\.package\]\s*$([\s\S]*?)(?=^\[|$(?![\s\S]))/m.exec(cargoToml);
  const version = section === null ? null : /^version\s*=\s*"([^"]+)"/m.exec(section[1]);
  if (version === null) throw new Error("no version in [workspace.package] of Cargo.toml");
  return version[1];
}

/** The `host:` line of `rustc -vV`. */
export function hostTriple(rustcVersion: string): string {
  const host = /^host:\s*(\S+)\s*$/m.exec(rustcVersion);
  if (host === null) throw new Error("`rustc -vV` printed no host triple");
  return host[1];
}

/** Package architecture label of a Windows Rust target triple. */
export function archLabel(triple: string): string {
  const [arch, , os] = triple.split("-");
  if (os !== "windows") throw new Error(`${triple} is not a Windows target`);
  switch (arch) {
    case "aarch64":
      return "arm64";
    case "x86_64":
      return "x64";
    case "i686":
      return "x86";
    default:
      throw new Error(`unknown architecture in ${triple}`);
  }
}

export function packageName(version: string, arch: string): string {
  return `46hz-${version}-windows-${arch}`;
}

/** One `sha256sum`-style line (two spaces, file name). */
export function sumLine(hash: string, name: string): string {
  return `${hash}  ${name}`;
}

function sha256(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

/** The name `hz-server backup` gives a copy of the embedded database (hz_storage::backup). */
export const BACKUP_FILE = /^46hz-backup-\d{8}T\d{6}Z\.db$/;

/** Windows PowerShell 5.1, which every Windows Server has (PowerShell 7 may not be installed there). */
export function windowsPowerShell(systemRoot: string | undefined): string {
  return join(systemRoot ?? "C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe");
}

/**
 * The environment the smoke test runs Backup-Hz46.ps1 in: this process's, without its own HZ_* and DATABASE_URL (the
 * server's settings come from `server`) and without PSModulePath (a PowerShell 7 module path breaks Windows
 * PowerShell 5.1's module loading; it builds its own when the variable is missing). Keys are compared without case,
 * as Windows does, so `server` replaces `Path` with `PATH` instead of adding a second one.
 */
export function backupScriptEnv(base: NodeJS.ProcessEnv, server: Readonly<Record<string, string>>): Record<string, string> {
  const replaced = new Set(Object.keys(server).map((key) => key.toUpperCase()));
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(base)) {
    if (value === undefined || replaced.has(key.toUpperCase()) || /^(HZ_|DATABASE_URL$|PSMODULEPATH$)/i.test(key)) continue;
    env[key] = value;
  }
  return { ...env, ...server };
}

/**
 * The staged Backup-Hz46.ps1 next to the server running on `serverEnv`'s database: it must write one checked copy
 * with its .sha256, delete an expired backup and its checksum, and leave every other file alone. It runs with
 * -KeepCount 1: by default the newest 7 backups stay whatever their age (a clock jump must not delete them all), and
 * here the new backup is the only one that may stay.
 */
function backupSmokeTest(
  stage: string,
  work: string,
  serverEnv: Readonly<Record<string, string>>,
  serverUrl: string
): void {
  const out = join(work, "backups");
  mkdirSync(out, { recursive: true });
  const expired = "46hz-backup-20000101T000000Z.db";
  writeFileSync(join(out, expired), "expired");
  writeFileSync(join(out, `${expired}.sha256`), `${sumLine("0".repeat(64), expired)}\n`);
  const unrelated = ["notes.txt", `${expired}.partial`, `old-${expired}`];
  for (const name of unrelated) writeFileSync(join(out, name), "keep");

  const powershell = windowsPowerShell(process.env.SystemRoot);
  // -ServerUrl: the period comes from the running server's backupRetentionDays (the code path a service uses).
  const args = [
    "-NoProfile",
    "-NonInteractive",
    "-ExecutionPolicy",
    "Bypass",
    "-File",
    join(stage, "Backup-Hz46.ps1"),
    "-OutDir",
    out,
    "-KeepCount",
    "1",
    "-ServerUrl",
    serverUrl
  ];
  log(`$ ${powershell} ${args.join(" ")}`);
  const result = spawnSync(powershell, args, { cwd: work, env: backupScriptEnv(process.env, serverEnv), encoding: "utf8" });
  if (result.error !== undefined) throw result.error;
  if (result.status !== 0) {
    throw new Error(`Backup-Hz46.ps1 exited with ${result.status ?? result.signal}\n${result.stdout}\n${result.stderr}`);
  }
  if (!/backupRetentionDays of the server/.test(result.stdout)) {
    throw new Error(`Backup-Hz46.ps1 did not read backupRetentionDays from ${serverUrl}\n${result.stdout}\n${result.stderr}`);
  }

  const names = readdirSync(out);
  const copies = names.filter((name) => BACKUP_FILE.test(name));
  const [copy] = copies;
  if (copies.length !== 1 || copy === undefined || copy === expired) {
    throw new Error(`Backup-Hz46.ps1 should leave exactly the new backup, found: ${names.join(", ")}`);
  }
  const checksum = join(out, `${copy}.sha256`);
  if (!existsSync(checksum)) throw new Error(`Backup-Hz46.ps1 wrote no ${copy}.sha256`);
  if (readFileSync(checksum, "utf8").trim() !== sumLine(sha256(join(out, copy)), copy)) {
    throw new Error(`${copy}.sha256 does not match the backup`);
  }
  if (names.includes(`${expired}.sha256`)) throw new Error("Backup-Hz46.ps1 kept the expired backup's checksum");
  for (const name of unrelated) {
    if (!names.includes(name)) throw new Error(`Backup-Hz46.ps1 deleted ${name}, which is not a backup`);
  }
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

/** npm is a .cmd script on Windows, which Node only starts through a shell. */
function runNpm(script: string, env: NodeJS.ProcessEnv = process.env): void {
  log(`$ npm run ${script}`);
  const result = spawnSync(`npm run ${script}`, { cwd: REPO_ROOT, stdio: "inherit", env, shell: true });
  if (result.status !== 0) throw new Error(`npm run ${script} exited with ${result.status ?? result.signal}`);
}

async function freePort(): Promise<number> {
  return await new Promise((resolvePort, reject) => {
    const server = createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address !== null ? address.port : 0;
      server.close(() => resolvePort(port));
    });
  });
}

async function smokeTest(stage: string): Promise<void> {
  const server = join(stage, "hz-server.exe");
  const indexer = join(stage, "hz-indexer.exe");
  for (const exe of [server, indexer]) run(exe, ["--version"]);

  // verify_backend seals with the post-quantum test key; without an hz-unseal beside the staged hz-server it skips
  // opening the bundles (the key-PC kit carries the unsealer, never this package).
  log("smoke test: scripts/verify_backend.ts against the staged hz-server");
  run(process.execPath, ["scripts/verify_backend.ts", "--server-bin", server]);

  log("smoke test: `service run` outside the service manager");
  const refused = spawnSync(server, ["service", "run", "--env-file", join(stage, "missing.env")], { encoding: "utf8" });
  if (refused.status !== 2 || !/service manager/.test(refused.stderr)) {
    throw new Error(`hz-server service run should refuse with exit code 2, got ${refused.status}: ${refused.stderr}`);
  }

  log("smoke test: the embedded web UI");
  const work = mkdtempSync(join(tmpdir(), "46hz-package-"));
  const port = await freePort();
  // The server's own settings; `hz-server backup` (through Backup-Hz46.ps1) reads the same database with them.
  const serverEnv: Record<string, string> = {
    HZ_ENV: "development",
    HZ_DB_ENGINE: "embedded",
    HZ_DATABASE_PATH: join(work, "data", "46hz.db"),
    HZ_SETTINGS_PATH: join(REPO_ROOT, "settings.toml"),
    HZ_SETTINGS_OVERRIDE_PATH: join(work, "data", "override.json"),
    RUST_LOG: "warn"
  };
  const child = spawn(server, ["serve"], {
    cwd: work,
    stdio: ["ignore", "ignore", "pipe"],
    env: {
      SystemRoot: process.env.SystemRoot,
      PATH: process.env.PATH,
      HZ_BIND: `127.0.0.1:${port}`,
      ...serverEnv
    }
  });
  let stderr = "";
  child.stderr?.on("data", (chunk: Buffer) => (stderr += chunk.toString()));
  try {
    let page: string | null = null;
    for (let attempt = 0; attempt < 60 && page === null; attempt++) {
      await sleep(500);
      if (child.exitCode !== null) break;
      try {
        const response = await fetch(`http://127.0.0.1:${port}/`, { signal: AbortSignal.timeout(2000) });
        if (response.ok) page = await response.text();
      } catch {
        // not listening yet
      }
    }
    if (page === null) throw new Error(`hz-server did not serve / on port ${port}\n${stderr}`);
    if (!/<html/i.test(page)) throw new Error("hz-server served / without the embedded web UI");

    log("smoke test: Backup-Hz46.ps1 (hz-server backup next to the running server, then pruning)");
    backupSmokeTest(stage, work, serverEnv, `http://127.0.0.1:${port}`);
  } finally {
    child.kill();
    await sleep(500);
    rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
  log("smoke test passed");
}

async function main(): Promise<void> {
  let options: Options;
  try {
    options = parseOptions(process.argv.slice(2));
  } catch (error) {
    if (error instanceof UsageError) {
      console.error(
        `${TAG} ${error.message}\nusage: node scripts/package_windows.ts [--target <triple>] [--out <dir>] [--skip-web-export] [--skip-smoke] [--skip-manager] [--allow-dirty]`
      );
      process.exitCode = 2;
      return;
    }
    throw error;
  }
  if (process.platform !== "win32") {
    console.error(`${TAG} the Windows package is built on Windows`);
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
  const triple = options.target ?? host;
  const arch = archLabel(triple);
  const name = packageName(version, arch);
  log(`${name} (${triple}${triple === host ? "" : `, cross-compiled on ${host}`}, SOURCE_DATE_EPOCH=${sourceDateEpoch})`);
  // Before the long Rust builds: a missing .NET SDK should stop the run at once, not after them.
  const managerTarget = options.skipManager ? null : managerRuntime(triple);
  if (managerTarget !== null && spawnSync("dotnet", ["--version"], { encoding: "utf8" }).status !== 0) {
    throw new Error("dotnet not found on PATH, or pass --skip-manager for a package without the server manager");
  }
  const git = (args: string[]): string => {
    const result = spawnSync("git", args, { cwd: REPO_ROOT, encoding: "utf8" });
    if (result.status !== 0) throw new Error(`git ${args.join(" ")} failed: ${result.stderr}`);
    return result.stdout;
  };
  let buildCommit: string;
  try {
    buildCommit = buildCommitEnv(git(["status", "--porcelain"]), git(["rev-parse", "HEAD"]), options.allowDirty);
  } catch (error) {
    if (!(error instanceof UsageError)) throw error;
    console.error(`${TAG} ${error.message}`);
    process.exitCode = 2;
    return;
  }
  log(buildCommit === "" ? "build commit: none stated (--allow-dirty, the tree has changes)" : `build commit: ${buildCommit}`);

  if (!options.skipWebExport) {
    runNpm("build:web:export", {
      ...process.env,
      HZ_BUILD_COMMIT: buildCommit,
      HZ_BUILD_NUMBER: String(buildNumber),
      SOURCE_DATE_EPOCH: String(sourceDateEpoch)
    });
  }
  if (!existsSync(join(REPO_ROOT, "apps/web/out/index.html"))) {
    throw new Error("apps/web/out/index.html is missing: run the web export (drop --skip-web-export)");
  }
  const targetDir = resolve(REPO_ROOT, process.env.CARGO_TARGET_DIR ?? "target");
  const layout = buildLayout(targetDir, triple, host);
  const release = ["build", "--release", "--locked", ...layout.args];
  const cargoEnv = reproducibleCargoEnv({
    repoRoot: REPO_ROOT,
    triple,
    sourceDateEpoch,
    buildNumber,
    targetDir,
    env: { ...process.env, HZ_BUILD_COMMIT: buildCommit }
  });
  run("cargo", [...release, "-p", "hz-server", "--features", "embed-web"], cargoEnv);
  run("cargo", [...release, "-p", "hz-indexer"], cargoEnv);

  const out = resolve(REPO_ROOT, options.out);
  const stage = join(out, name);
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(stage, { recursive: true });
  for (const binary of BINARIES) copyFileSync(join(layout.releaseDir, binary), join(stage, binary));
  for (const [source, target] of REPO_FILES) copyFileSync(join(REPO_ROOT, source), join(stage, target));

  const managerFiles: string[] = [];
  if (managerTarget === null) {
    log("server manager skipped (--skip-manager)");
  } else {
    const publishDir = join(stage, MANAGER_DIR);
    run("dotnet", managerPublishArgs(managerTarget, publishDir, buildNumber), {
      ...process.env,
      HZ_REPRODUCIBLE: "1",
      HZ_BUILD_NUMBER: String(buildNumber)
    });
    const missing = missingManagerFiles(publishDir);
    if (missing.length > 0) throw new Error(`the published server manager lacks ${missing.join(", ")} in ${publishDir}`);
    writeFileSync(join(stage, MANAGER_LAUNCHER), managerLauncher(), "utf8");
    managerFiles.push(MANAGER_LAUNCHER, ...listFiles(publishDir).map((file) => `${MANAGER_DIR}/${file}`));
    log(`server manager: ${MANAGER_DIR}\\${MANAGER_EXE} (${managerTarget.rid}), started by ${MANAGER_LAUNCHER}`);
  }

  if (options.skipSmoke) log("smoke test skipped (--skip-smoke)");
  else await smokeTest(stage);

  const files = [...BINARIES, ...REPO_FILES.map(([, target]) => target), ...managerFiles];
  writeFileSync(join(stage, "SHA256SUMS"), files.map((file) => sumLine(sha256(join(stage, file)), file)).join("\n") + "\n");

  const zip = join(out, `${name}.zip`);
  rmSync(zip, { force: true });
  log(`writing deterministic zip ${zip} (mtime=${sourceDateEpoch})`);
  writeDeterministicZip(out, [name], zip, sourceDateEpoch);
  const zipSum = sumLine(sha256(zip), `${name}.zip`);
  writeFileSync(`${zip}.sha256`, zipSum + "\n");
  log(`wrote ${zip}`);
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
  main().catch((error: unknown) => {
    console.error(`${TAG} FAILED: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  });
}

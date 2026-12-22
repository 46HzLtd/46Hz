// Verifies bit-for-bit reproducibility of 46Hz Rust binaries (and optionally the embedded static web export)
// by running two clean release builds into differently named target directories at different wall-clock times,
// comparing binary SHA-256 digests, verifying deterministic ZIP archives, and checking that no host workspace
// or target directory paths leak into the compiled binaries.
//
//   node scripts/verify_reproducible.ts [--target <triple>] [--embed-web] [--bins hz-unseal,hz-indexer,hz-server]
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import {
  fullBuildVersion,
  reproducibleCargoEnv,
  resolveBuildNumber,
  resolveSourceDateEpoch,
  writeDeterministicZip
} from "./lib/reproducible.ts";
import { buildLayout, hostTriple, workspaceVersion } from "./package_windows.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const TAG = "[verify:reproducible]";
const ALLOWED_BINS = new Set(["hz-unseal", "hz-indexer", "hz-server"]);

function log(message: string): void {
  console.log(`${TAG} ${message}`);
}

function sha256File(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

function run(command: string, args: string[], env: NodeJS.ProcessEnv, shell = false): void {
  log(`$ ${command} ${args.join(" ")}`);
  const res = spawnSync(command, args, { cwd: REPO_ROOT, stdio: "inherit", env, shell });
  if (res.error) throw res.error;
  if (res.status !== 0) throw new Error(`${command} ${args[0] ?? ""} exited with ${res.status ?? res.signal}`);
}

function containsBytes(haystack: Buffer, needle: string): boolean {
  if (!needle) return false;
  return haystack.includes(Buffer.from(needle, "utf8"));
}

function firstDiffOffset(a: Buffer, b: Buffer): number {
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i++) {
    if (a[i] !== b[i]) return i;
  }
  return a.length === b.length ? -1 : len;
}

async function main(): Promise<void> {
  const parsed = parseArgs({
    args: process.argv.slice(2),
    options: {
      target: { type: "string" },
      "embed-web": { type: "boolean", default: false },
      bins: { type: "string", default: "hz-unseal,hz-indexer,hz-server" }
    },
    strict: true,
    allowPositionals: false
  });

  const bins = parsed.values.bins
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (bins.length === 0 || bins.some((b) => !ALLOWED_BINS.has(b))) {
    throw new Error(`--bins must be a comma-separated subset of hz-unseal,hz-indexer,hz-server (got "${parsed.values.bins}")`);
  }

  const rustc = spawnSync("rustc", ["-vV"], { encoding: "utf8" });
  if (rustc.status !== 0) throw new Error("rustc not found on PATH");
  const host = hostTriple(rustc.stdout);
  const triple = parsed.values.target ?? host;
  const isWindowsTarget = triple.includes("-windows-");
  const exeSuffix = isWindowsTarget ? ".exe" : "";

  const baseVersion = workspaceVersion(readFileSync(join(REPO_ROOT, "Cargo.toml"), "utf8"));
  const buildNumber = resolveBuildNumber(REPO_ROOT, baseVersion);
  const version = fullBuildVersion(baseVersion, buildNumber);
  const sourceDateEpoch = resolveSourceDateEpoch(REPO_ROOT);
  const head = spawnSync("git", ["rev-parse", "HEAD"], { cwd: REPO_ROOT, encoding: "utf8" });
  const buildCommit = head.status === 0 ? head.stdout.trim() : "";
  const embedWeb = parsed.values["embed-web"] === true;

  log(`target=${triple} version=${version} commit=${buildCommit.slice(0, 7) || "none"} SOURCE_DATE_EPOCH=${sourceDateEpoch}`);
  log(`bins=${bins.join(",")} embed-web=${embedWeb}`);

  const work = mkdtempSync(join(tmpdir(), "46hz-repro-check-"));
  // Deliberately use two differently-lengthed target directories to catch any leaked path lengths or prefixes.
  const targetA = join(work, "t-a");
  const targetB = join(work, "target-second-build-b");
  const stageA = join(work, "stage-a");
  const stageB = join(work, "stage-b");
  mkdirSync(stageA, { recursive: true });
  mkdirSync(stageB, { recursive: true });

  try {
    const buildPass = (label: string, targetDir: string, stageDir: string) => {
      if (embedWeb && bins.includes("hz-server")) {
        log(`[${label}] building static web export`);
        run(
          "npm",
          ["run", "build:web:export"],
          {
            ...process.env,
            HZ_BUILD_COMMIT: buildCommit,
            HZ_BUILD_NUMBER: String(buildNumber),
            SOURCE_DATE_EPOCH: String(sourceDateEpoch)
          },
          process.platform === "win32"
        );
      }
      const layout = buildLayout(targetDir, triple, host);
      const cargoEnv = reproducibleCargoEnv({
        repoRoot: REPO_ROOT,
        triple,
        sourceDateEpoch,
        buildNumber,
        targetDir,
        env: { ...process.env, CARGO_TARGET_DIR: targetDir, HZ_BUILD_COMMIT: buildCommit }
      });
      for (const bin of bins) {
        const extra = bin === "hz-server" && embedWeb ? ["--features", "embed-web"] : [];
        log(`[${label}] cargo build ${bin}${extra.length ? " (embed-web)" : ""}`);
        run("cargo", ["build", "--release", "--locked", ...layout.args, "-p", bin, ...extra], cargoEnv);
        const built = join(layout.releaseDir, `${bin}${exeSuffix}`);
        if (!existsSync(built)) throw new Error(`missing built binary ${built}`);
        copyFileSync(built, join(stageDir, `${bin}${exeSuffix}`));
      }
    };

    buildPass("build-1", targetA, stageA);
    // Advance wall clock between independent builds to catch embedded timestamps.
    await sleep(2100);
    buildPass("build-2", targetB, stageB);

    const leakedPaths = [
      REPO_ROOT,
      REPO_ROOT.replace(/\\/g, "/"),
      targetA,
      targetA.replace(/\\/g, "/"),
      targetB,
      targetB.replace(/\\/g, "/")
    ];

    let failures = 0;
    for (const bin of bins) {
      const fileName = `${bin}${exeSuffix}`;
      const pathA = join(stageA, fileName);
      const pathB = join(stageB, fileName);
      const bufA = readFileSync(pathA);
      const bufB = readFileSync(pathB);
      const hashA = sha256File(pathA);
      const hashB = sha256File(pathB);
      if (hashA !== hashB) {
        const diffAt = firstDiffOffset(bufA, bufB);
        console.error(
          `${TAG} MISMATCH ${fileName}:\n  build-1: ${hashA} (${bufA.length} bytes)\n  build-2: ${hashB} (${bufB.length} bytes)\n  first differing byte offset: ${diffAt}`
        );
        failures += 1;
      } else {
        log(`MATCH ${fileName}: ${hashA} (${bufA.length} bytes)`);
      }
      for (const forbidden of leakedPaths) {
        if (containsBytes(bufA, forbidden)) {
          console.error(`${TAG} PATH LEAK in ${fileName}: found "${forbidden}"`);
          failures += 1;
        }
      }
    }

    const zipA = join(work, "bundle-a.zip");
    const zipB = join(work, "bundle-b.zip");
    const names = bins.map((b) => `${b}${exeSuffix}`);
    writeDeterministicZip(stageA, names, zipA, sourceDateEpoch);
    await sleep(1100);
    writeDeterministicZip(stageB, names, zipB, sourceDateEpoch);
    const zipHashA = sha256File(zipA);
    const zipHashB = sha256File(zipB);
    if (zipHashA !== zipHashB) {
      console.error(`${TAG} MISMATCH deterministic zip: ${zipHashA} != ${zipHashB}`);
      failures += 1;
    } else {
      log(`MATCH deterministic zip: ${zipHashA}`);
    }

    if (failures > 0) {
      throw new Error(`reproducibility check failed with ${failures} error(s)`);
    }
    log("PASS: every binary and archive matched bit-for-bit with zero leaked host paths");
  } finally {
    rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  }
}

main().catch((error: unknown) => {
  console.error(`${TAG} FAILED: ${error instanceof Error ? error.message : String(error)}`);
  process.exitCode = 1;
});

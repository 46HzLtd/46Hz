// Checks that this machine can run the 46Hz gates: the tools AGENTS.md section 2 names, at the versions the
// repository itself pins (package.json engines, global.json, Cargo.toml rust-version), plus the optional pieces
// (PostgreSQL for the storage tests, GitHub CLI, the WSL2 distro for Linux builds). It installs and changes nothing.
//
//   npm run doctor            one line per check; exit 1 when a required tool is missing or too old
//   npm run doctor -- --json  the same as JSON (for agents)
//
// An agent that starts work on a new machine, or after a toolchain update, runs this first.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export type Version = [number, number, number];
export type Status = "ok" | "old" | "missing" | "warn";
export interface Finding {
  name: string;
  required: boolean;
  status: Status;
  found: string;
  needs: string;
}

/** The first `x.y[.z]` in a tool's version output. */
export function parseVersion(text: string): Version | null {
  const match = /(\d+)\.(\d+)(?:\.(\d+))?/.exec(text);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3] ?? 0)] : null;
}

export function compareVersions(a: Version, b: Version): number {
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1;
  }
  return 0;
}

/** package.json `engines.node` as this repository writes it: `^24.0.0 || >=26.0.0`. */
export function nodeEngineAllows(range: string, version: Version): boolean {
  return range.split("||").some((part) => {
    const wanted = parseVersion(part);
    if (!wanted) return false;
    const text = part.trim();
    if (text.startsWith("^")) return version[0] === wanted[0] && compareVersions(version, wanted) >= 0;
    if (text.startsWith(">=")) return compareVersions(version, wanted) >= 0;
    return compareVersions(version, wanted) === 0;
  });
}

/** Turns one tool's version output (null when it did not run) into a finding. */
export function judge(name: string, required: boolean, output: string | null, needs: string, allows: (v: Version) => boolean): Finding {
  if (output === null) return { name, required, status: required ? "missing" : "warn", found: "not found", needs };
  const version = parseVersion(output);
  if (!version) return { name, required, status: required ? "missing" : "warn", found: "no version in its output", needs };
  const found = version.join(".");
  if (allows(version)) return { name, required, status: "ok", found, needs };
  return { name, required, status: required ? "old" : "warn", found, needs };
}

export function failed(findings: Finding[]): boolean {
  return findings.some((f) => f.required && f.status !== "ok");
}

function run(command: string, args: string[] = [], shell = false): string | null {
  const result = shell
    ? spawnSync([command, ...args].join(" "), { encoding: "utf8", shell: true })
    : spawnSync(command, args, { encoding: "utf8", shell: false });
  if (result.error || result.status !== 0) return null;
  // wsl.exe answers in UTF-16; drop the NULs so both encodings read the same.
  return `${result.stdout ?? ""}${result.stderr ?? ""}`.replaceAll("\0", "").trim();
}

const atLeast = (min: Version) => (v: Version) => compareVersions(v, min) >= 0;
const any = () => true;

function repositoryPins(): { node: string; dotnet: Version; rust: Version | null } {
  const pkg = JSON.parse(readFileSync(join(REPO_ROOT, "package.json"), "utf8"));
  const global = JSON.parse(readFileSync(join(REPO_ROOT, "global.json"), "utf8"));
  const rust = /^rust-version\s*=\s*"([^"]+)"/m.exec(readFileSync(join(REPO_ROOT, "Cargo.toml"), "utf8"));
  const dotnet = parseVersion(global.sdk.version);
  if (!dotnet) throw new Error("global.json: sdk.version is not a version");
  return { node: pkg.engines.node, dotnet, rust: rust ? parseVersion(rust[1]) : null };
}

function wslFindings(): Finding[] {
  const list = run("wsl.exe", ["-l", "-q"]);
  const distro = list?.split(/\r?\n/).map((line) => line.trim()).find((line) => line.length > 0);
  if (!distro) return [{ name: "WSL2 distro", required: false, status: "warn", found: "none", needs: "Linux builds and the Linux CI runner (scripts/wsl/README.md)" }];
  const inside = (command: string) => run("wsl.exe", ["-d", distro, "-u", "root", "--exec", "bash", "-lc", command]);
  const binfmt = inside("ls /proc/sys/fs/binfmt_misc | grep -c qemu");
  return [
    { name: "WSL2 distro", required: false, status: "ok", found: distro, needs: "Linux builds and the Linux CI runner" },
    judge("wsl: node", false, inside("node --version"), "24 or newer", atLeast([24, 0, 0])),
    judge("wsl: cargo", false, inside("cargo --version"), "stable", any),
    judge("wsl: docker", false, inside("docker --version"), "with buildx and compose", any),
    judge("wsl: docker buildx", false, inside("docker buildx version"), "multi-platform image builds", any),
    { name: "wsl: qemu binfmt", required: false, status: binfmt && Number(binfmt) > 0 ? "ok" : "warn", found: binfmt && Number(binfmt) > 0 ? "registered" : "not registered", needs: "smoke tests of the other architecture" },
  ];
}

export function collect(): Finding[] {
  const pins = repositoryPins();
  const findings: Finding[] = [
    judge("node", true, process.version, pins.node, (v) => nodeEngineAllows(pins.node, v)),
    judge("npm", true, run("npm", ["--version"], true), "comes with node", any),
    judge("git", true, run("git", ["--version"]), "any", any),
    judge("rustc", true, run("rustc", ["--version"]), pins.rust ? `${pins.rust.join(".")} or newer` : "stable", pins.rust ? atLeast(pins.rust) : any),
    judge("cargo fmt", true, run("cargo", ["fmt", "--version"]), "rustfmt component", any),
    judge("cargo clippy", true, run("cargo", ["clippy", "--version"]), "clippy component", any),
    judge("dotnet", true, run("dotnet", ["--version"]), `${pins.dotnet.join(".")} or a newer feature band (global.json)`, (v) => v[0] === pins.dotnet[0] && compareVersions(v, pins.dotnet) >= 0),
    judge("java", false, run("java", ["-version"]), "21 or newer (Android build)", atLeast([21, 0, 0])),
    judge("gh", false, run("gh", ["--version"]), "checking CI after a push", any),
    judge("psql", false, run("psql", ["--version"]), "PostgreSQL storage tests (HZ_TEST_DATABASE_URL)", any),
  ];
  const workloads = run("dotnet", ["workload", "list"]);
  findings.push({ name: "dotnet workload maui-android", required: false, status: workloads?.includes("maui-android") ? "ok" : "warn", found: workloads?.includes("maui-android") ? "installed" : "not installed", needs: "MAUI Android build" });
  const sdk = process.env.ANDROID_HOME ?? process.env.ANDROID_SDK_ROOT;
  findings.push({ name: "Android SDK", required: false, status: sdk && existsSync(sdk) ? "ok" : "warn", found: sdk && existsSync(sdk) ? "found" : "ANDROID_HOME not set", needs: "MAUI Android build" });
  findings.push({ name: "HZ_TEST_DATABASE_URL", required: false, status: process.env.HZ_TEST_DATABASE_URL ? "ok" : "warn", found: process.env.HZ_TEST_DATABASE_URL ? "set" : "not set", needs: "the PostgreSQL variants of the Rust tests (they print \"skipped\" without it)" });
  if (process.platform === "win32") findings.push(...wslFindings());
  return findings;
}

export function render(findings: Finding[]): string {
  const label: Record<Status, string> = { ok: "ok     ", old: "OLD    ", missing: "MISSING", warn: "warn   " };
  const width = Math.max(...findings.map((f) => f.name.length));
  return findings.map((f) => `${label[f.status]} ${f.name.padEnd(width)}  ${f.found}${f.status === "ok" ? "" : `  (needs: ${f.needs})`}`).join("\n");
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const findings = collect();
  if (process.argv.includes("--json")) console.log(JSON.stringify(findings, null, 2));
  else {
    console.log(render(findings));
    console.log(failed(findings) ? "\nA required tool is missing or too old. docs/development.md lists what each platform needs; a PC that builds through the dev shell loads it first (scripts/windows-arm64/README.md)." : "\nThis machine can run the gates. Lines marked warn only limit optional gates.");
  }
  process.exitCode = failed(findings) ? 1 : 0;
}

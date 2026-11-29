#!/usr/bin/env node
// Selective local gate runner (AGENTS.md section 2): plans and runs the gates matching changed
// repository paths, or every gate with --all.
//
//   node scripts/gate.ts                  plan from `git status --porcelain` and run matching gates
//   node scripts/gate.ts --list           print matching gates, warnings and notes without running
//   node scripts/gate.ts --since <ref>    plan from `git diff --name-only <ref>..HEAD` + working tree
//   node scripts/gate.ts --all            run every gate in canonical order
//
// Continues running remaining gates even when one fails, reports pass/fail/exit code/elapsed time
// for each gate, and exits non-zero if any gate failed. Pure helpers are exported for
// scripts/gate.test.ts. Zero dependencies (Node >= 24 runs this file directly).

import { spawnSync } from "node:child_process";
import { realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

export const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export const DOCKER_NOTE =
  "이미지는 CI(WSL 러너)가 빌드합니다 / Container images are built by the CI WSL runner";

export const DB_URL_WARNING =
  "HZ_TEST_DATABASE_URL is not set — PostgreSQL variants of storage/scheduler/server tests will be skipped " +
  "(set e.g. $env:HZ_TEST_DATABASE_URL = 'postgres://hz46@localhost:5432/hz46_test').";

export const USAGE = `Usage: node scripts/gate.ts [options]
  --list           print planned gates, warnings and notes without running them
  --all            select every gate in canonical order
  --since <ref>    include committed changes in <ref>..HEAD plus working tree changes
  -h, --help       show this help`;

export type GateId =
  | "cargo-fmt"
  | "cargo-clippy-workspace"
  | "cargo-clippy-embed-web"
  | "cargo-test"
  | "codegen-check"
  | "test-contracts"
  | "test-launcher"
  | "test-scripts"
  | "lint"
  | "test-web"
  | "build-web"
  | "build-web-export"
  | "test-native"
  | "dotnet-test-native-release"
  | "dotnet-build-maui"
  | "dotnet-build-winui-arm64"
  | "dotnet-build-winui-x64"
  | "dotnet-build-mgr-arm64"
  | "dotnet-build-mgr-x64"
  | "dotnet-build-unseal-arm64"
  | "dotnet-build-unseal-x64"
  | "verify-backend"
  | "verify-web"
  | "verify-maui"
  | "verify-winui"
  | "verify-mgr";

export interface GateSpec {
  id: GateId;
  label: string;
  command: string;
  args: readonly string[];
}

/** All local verification gates in canonical execution order (fast/compile checks before E2E verify). */
export const GATES: readonly GateSpec[] = [
  { id: "cargo-fmt", label: "cargo fmt --all --check", command: "cargo", args: ["fmt", "--all", "--check"] },
  {
    id: "cargo-clippy-workspace",
    label: "cargo clippy --workspace --all-targets --locked -- -D warnings",
    command: "cargo",
    args: ["clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"]
  },
  {
    id: "cargo-clippy-embed-web",
    label: "cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings",
    command: "cargo",
    args: ["clippy", "-p", "hz-server", "--all-targets", "--features", "embed-web", "--locked", "--", "-D", "warnings"]
  },
  { id: "cargo-test", label: "cargo test --workspace --locked", command: "cargo", args: ["test", "--workspace", "--locked"] },
  { id: "codegen-check", label: "npm run codegen:check", command: "npm", args: ["run", "codegen:check"] },
  { id: "test-contracts", label: "npm run test:contracts", command: "npm", args: ["run", "test:contracts"] },
  { id: "test-launcher", label: "npm run test:launcher", command: "npm", args: ["run", "test:launcher"] },
  { id: "test-scripts", label: "npm run test:scripts", command: "npm", args: ["run", "test:scripts"] },
  { id: "lint", label: "npm run lint", command: "npm", args: ["run", "lint"] },
  { id: "test-web", label: "npm run test:web", command: "npm", args: ["run", "test:web"] },
  { id: "build-web", label: "npm run build:web", command: "npm", args: ["run", "build:web"] },
  { id: "build-web-export", label: "npm run build:web:export", command: "npm", args: ["run", "build:web:export"] },
  { id: "test-native", label: "npm run test:native", command: "npm", args: ["run", "test:native"] },
  {
    id: "dotnet-test-native-release",
    label: "dotnet test apps/native/tests -c Release -nr:false",
    command: "dotnet",
    args: ["test", "apps/native/tests", "-c", "Release", "-nr:false"]
  },
  {
    id: "dotnet-build-maui",
    label: "dotnet build apps/native/Hz46.Maui.sln -c Release -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.Maui.sln", "-c", "Release", "-nr:false"]
  },
  {
    id: "dotnet-build-winui-arm64",
    label: "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.WinUI.sln", "-c", "Release", "-p:Platform=ARM64", "-nr:false"]
  },
  {
    id: "dotnet-build-winui-x64",
    label: "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=x64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.WinUI.sln", "-c", "Release", "-p:Platform=x64", "-nr:false"]
  },
  {
    id: "dotnet-build-mgr-arm64",
    label: "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.Mgr.sln", "-c", "Release", "-p:Platform=ARM64", "-nr:false"]
  },
  {
    id: "dotnet-build-mgr-x64",
    label: "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=x64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.Mgr.sln", "-c", "Release", "-p:Platform=x64", "-nr:false"]
  },
  {
    id: "dotnet-build-unseal-arm64",
    label: "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=ARM64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.Unseal.sln", "-c", "Release", "-p:Platform=ARM64", "-nr:false"]
  },
  {
    id: "dotnet-build-unseal-x64",
    label: "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=x64 -nr:false",
    command: "dotnet",
    args: ["build", "apps/native/Hz46.Unseal.sln", "-c", "Release", "-p:Platform=x64", "-nr:false"]
  },
  { id: "verify-backend", label: "npm run verify:backend", command: "npm", args: ["run", "verify:backend"] },
  { id: "verify-web", label: "npm run verify:web", command: "npm", args: ["run", "verify:web"] },
  { id: "verify-maui", label: "npm run verify:maui", command: "npm", args: ["run", "verify:maui"] },
  { id: "verify-winui", label: "npm run verify:winui", command: "npm", args: ["run", "verify:winui"] },
  { id: "verify-mgr", label: "npm run verify:mgr", command: "npm", args: ["run", "verify:mgr"] }
] as const;

export interface CliOptions {
  list: boolean;
  all: boolean;
  since?: string;
  help: boolean;
}

export interface GatePlan {
  gates: GateSpec[];
  notes: string[];
  warnings: string[];
  markdownOnly: boolean;
  unmatchedPaths: string[];
}

export interface GateResult {
  gate: GateSpec;
  ok: boolean;
  exitCode: number | null;
  signal: NodeJS.Signals | null;
  error?: string;
  elapsedMs: number;
}

export class UsageError extends Error {}

/** Parses command-line options for the gate runner. */
export function parseOptions(argv: readonly string[]): CliOptions {
  let parsed;
  try {
    parsed = parseArgs({
      args: [...argv],
      options: {
        list: { type: "boolean", default: false },
        all: { type: "boolean", default: false },
        since: { type: "string" },
        help: { type: "boolean", short: "h", default: false }
      },
      strict: true,
      allowPositionals: false
    });
  } catch (error) {
    throw new UsageError((error as Error).message);
  }
  const { values } = parsed;
  const help = values.help === true;
  if (help) return { list: values.list === true, all: values.all === true, help: true };
  if (values.all && values.since !== undefined) {
    throw new UsageError("--all and --since cannot be used together");
  }
  if (values.since !== undefined) {
    const trimmed = values.since.trim();
    if (trimmed === "") throw new UsageError("--since needs a git ref");
    if (trimmed.startsWith("-")) throw new UsageError(`invalid --since ref: "${values.since}"`);
    return { list: values.list === true, all: false, since: trimmed, help: false };
  }
  return { list: values.list === true, all: values.all === true, help: false };
}

const C_ESCAPES: Readonly<Record<string, number>> = {
  a: 0x07,
  b: 0x08,
  t: 0x09,
  n: 0x0a,
  v: 0x0b,
  f: 0x0c,
  r: 0x0d,
  '"': 0x22,
  "\\": 0x5c
};

/** Decodes Git C-quoted paths (including multi-byte UTF-8 octal sequences such as `\355\225\234`). */
export function unquoteGitPath(raw: string): string {
  if (!raw.startsWith('"') || !raw.endsWith('"') || raw.length < 2) return raw;
  const inner = raw.slice(1, -1);
  const bytes: number[] = [];
  for (let i = 0; i < inner.length; i++) {
    const ch = inner[i]!;
    if (ch !== "\\") {
      const cp = inner.codePointAt(i)!;
      bytes.push(...Buffer.from(String.fromCodePoint(cp), "utf8"));
      if (cp > 0xffff) i += 1;
      continue;
    }
    const next = inner[i + 1];
    if (next === undefined) {
      bytes.push(0x5c);
      break;
    }
    const octal = inner.slice(i + 1, i + 4);
    if (/^[0-7]{3}$/.test(octal)) {
      bytes.push(Number.parseInt(octal, 8));
      i += 3;
      continue;
    }
    if (next in C_ESCAPES) {
      bytes.push(C_ESCAPES[next]!);
      i += 1;
      continue;
    }
    bytes.push(...Buffer.from(next, "utf8"));
    i += 1;
  }
  return Buffer.from(bytes).toString("utf8");
}

/** Normalizes a repository-relative path to POSIX separators without leading `./` or trailing `/`. */
export function normalizeRepoPath(raw: string): string {
  let path = raw.replaceAll("\\", "/");
  while (path.startsWith("./")) path = path.slice(2);
  while (path.endsWith("/") && path.length > 1) path = path.slice(0, -1);
  return path;
}

function findClosingQuote(text: string, openIndex: number): number {
  for (let i = openIndex + 1; i < text.length; i++) {
    const ch = text[i]!;
    if (ch === "\\") {
      i += 1;
      continue;
    }
    if (ch === '"') return i;
  }
  return -1;
}

function parseRenamePayload(payload: string): string[] {
  if (payload.startsWith('"')) {
    const endQuote = findClosingQuote(payload, 0);
    if (endQuote !== -1 && payload.slice(endQuote + 1, endQuote + 5) === " -> ") {
      return [unquoteGitPath(payload.slice(0, endQuote + 1)), unquoteGitPath(payload.slice(endQuote + 5))];
    }
  }
  const arrow = payload.indexOf(" -> ");
  if (arrow !== -1) {
    return [unquoteGitPath(payload.slice(0, arrow)), unquoteGitPath(payload.slice(arrow + 4))];
  }
  return [unquoteGitPath(payload)];
}

function dedupePaths(paths: readonly string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of paths) {
    const normalized = normalizeRepoPath(raw);
    if (normalized.length === 0 || seen.has(normalized)) continue;
    seen.add(normalized);
    out.push(normalized);
  }
  return out;
}

/** Extracts normalized changed paths from `git status --porcelain` output (handles renames, copies, untracked and quoted paths). */
export function parseGitStatusPorcelain(output: string): string[] {
  const collected: string[] = [];
  for (const line of output.split(/\r?\n/)) {
    if (line.length < 4 || line[2] !== " ") continue;
    const x = line[0]!;
    const y = line[1]!;
    if (x === "!" && y === "!") continue;
    const payload = line.slice(3);
    if (x === "R" || x === "C" || y === "R" || y === "C") {
      collected.push(...parseRenamePayload(payload));
    } else {
      collected.push(unquoteGitPath(payload));
    }
  }
  return dedupePaths(collected);
}

/** Extracts normalized changed paths from `git diff --name-only` output. */
export function parseGitDiffNameOnly(output: string): string[] {
  const collected: string[] = [];
  for (const rawLine of output.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (trimmed.length === 0) continue;
    collected.push(unquoteGitPath(trimmed));
  }
  return dedupePaths(collected);
}

function matchesPrefix(path: string, prefix: string): boolean {
  return path === prefix || path.startsWith(`${prefix}/`);
}

function isSkillPath(path: string): boolean {
  return matchesPrefix(path, ".agents/skills") || matchesPrefix(path, ".claude/skills");
}

function isTestedMarkdownDoc(path: string): boolean {
  return isSkillPath(path) || path === "deploy/windows/CHECKLIST.md";
}

function isMarkdownDoc(path: string): boolean {
  return path.toLowerCase().endsWith(".md") && !isTestedMarkdownDoc(path);
}

interface PathRule {
  matches: (path: string) => boolean;
  gates: readonly GateId[];
  note?: string;
  needsDbWarning?: boolean;
}

const RULES: readonly PathRule[] = [
  {
    matches: (p) =>
      matchesPrefix(p, "crates") ||
      p === "Cargo.toml" ||
      p === "Cargo.lock" ||
      p === "settings.toml" ||
      matchesPrefix(p, "shared/locales"),
    gates: ["cargo-fmt", "cargo-clippy-workspace", "cargo-clippy-embed-web", "cargo-test"]
  },
  {
    matches: (p) =>
      matchesPrefix(p, "crates/hz-storage") ||
      matchesPrefix(p, "crates/hz-scheduler") ||
      matchesPrefix(p, "crates/hz-server"),
    gates: [],
    needsDbWarning: true
  },
  {
    // The seal writer (hz-seal) and the key PC's unsealer (hz-unseal): verify_backend seals to a key hz-unseal makes
    // and opens the bundles with it, and the key-PC app's integration tests (Hz46.Tests, Unseal/) run hz-unseal.
    matches: (p) => matchesPrefix(p, "crates/hz-seal") || matchesPrefix(p, "crates/hz-unseal"),
    gates: ["test-native", "verify-backend"]
  },
  {
    matches: (p) => matchesPrefix(p, "crates/hz-server") || matchesPrefix(p, "shared/openapi"),
    gates: ["codegen-check", "verify-backend"]
  },
  {
    matches: (p) => matchesPrefix(p, "shared"),
    gates: ["codegen-check", "test-contracts", "lint", "test-web", "test-native"]
  },
  {
    matches: (p) => matchesPrefix(p, "apps/web"),
    gates: ["lint", "test-web", "build-web", "build-web-export", "verify-web"]
  },
  {
    // The letter apps' shared core and its tests (the server manager's and the key-PC app's tests are their own rules').
    matches: (p) =>
      matchesPrefix(p, "apps/native/core") ||
      (matchesPrefix(p, "apps/native/tests") &&
        !matchesPrefix(p, "apps/native/tests/Manager") &&
        !matchesPrefix(p, "apps/native/tests/Unseal")) ||
      p === "apps/native/Directory.Build.props" ||
      p === "apps/native/Directory.Packages.props",
    gates: [
      "test-native",
      "dotnet-test-native-release",
      "dotnet-build-maui",
      "dotnet-build-winui-arm64",
      "dotnet-build-winui-x64",
      "verify-maui",
      "verify-winui"
    ]
  },
  {
    // The server manager's tests (Hz46.Tests, Manager/): they test Hz46.Mgr.Core, not the letter apps.
    matches: (p) => matchesPrefix(p, "apps/native/tests/Manager"),
    gates: ["test-native", "dotnet-test-native-release"]
  },
  {
    matches: (p) => matchesPrefix(p, "apps/native/maui") || p === "apps/native/Hz46.Maui.sln",
    gates: ["dotnet-build-maui", "verify-maui"]
  },
  {
    matches: (p) => matchesPrefix(p, "apps/native/winui") || p === "apps/native/Hz46.WinUI.sln",
    gates: ["dotnet-build-winui-arm64", "dotnet-build-winui-x64", "verify-winui"]
  },
  {
    // The server manager Hz46.Mgr: its core (tested by apps/native/tests) and resources (linked into the tests) as well.
    matches: (p) => matchesPrefix(p, "apps/native/mgr"),
    gates: ["test-native", "dotnet-test-native-release", "dotnet-build-mgr-arm64", "dotnet-build-mgr-x64", "verify-mgr"]
  },
  {
    // Its solution, and the shared build settings every native project uses.
    matches: (p) =>
      p === "apps/native/Hz46.Mgr.sln" || p === "apps/native/Directory.Build.props" || p === "apps/native/Directory.Packages.props",
    gates: ["dotnet-build-mgr-arm64", "dotnet-build-mgr-x64", "verify-mgr"]
  },
  {
    // The key-PC app Hz46.Unseal and its solution: its core (Hz46.Unseal.Core) is tested by apps/native/tests.
    matches: (p) => matchesPrefix(p, "apps/native/unseal") || p === "apps/native/Hz46.Unseal.sln",
    gates: ["test-native", "dotnet-test-native-release", "dotnet-build-unseal-arm64", "dotnet-build-unseal-x64"]
  },
  {
    // The key-PC app's tests (Hz46.Tests, Unseal/): they test Hz46.Unseal.Core, not the letter apps.
    matches: (p) => matchesPrefix(p, "apps/native/tests/Unseal"),
    gates: ["test-native", "dotnet-test-native-release"]
  },
  {
    // The shared build settings reach the key-PC app too.
    matches: (p) => p === "apps/native/Directory.Build.props" || p === "apps/native/Directory.Packages.props",
    gates: ["dotnet-build-unseal-arm64", "dotnet-build-unseal-x64"]
  },
  {
    matches: (p) => matchesPrefix(p, "scripts") || isSkillPath(p),
    gates: ["test-scripts"]
  },
  {
    // scripts/ci_changes.test.ts reads the workflows: what ci.yml calls and what its "CI passed" job waits for.
    matches: (p) => matchesPrefix(p, ".github/workflows"),
    gates: ["test-scripts"]
  },
  {
    // crates/hz-server/src/env_vars.rs reads hz-server.env.example with include_str!.
    matches: (p) => p === "hz-server.env.example",
    gates: ["cargo-test"]
  },
  {
    // Shipped deployment examples: scripts/deploy_examples.test.ts and scripts/package_windows.test.ts check them.
    matches: (p) => matchesPrefix(p, "deploy") || p === "hz-server.env.example" || p === ".env.example" || p === "compose.yaml",
    gates: ["test-scripts"]
  },
  { matches: (p) => p === "scripts/verify_backend.ts", gates: ["verify-backend"] },
  { matches: (p) => p === "scripts/verify_web.ts", gates: ["verify-web"] },
  { matches: (p) => p === "scripts/verify_maui.ts", gates: ["verify-maui"] },
  { matches: (p) => p === "scripts/verify_winui.ts", gates: ["verify-winui"] },
  // verify_mgr.ts reuses verify_winui.ts's helpers, so a change there is checked against the manager too.
  { matches: (p) => p === "scripts/verify_mgr.ts" || p === "scripts/verify_winui.ts", gates: ["verify-mgr"] },
  // The software passkey the end-to-end runs sign staff in with (verify_backend, verify_web, verify_maui).
  { matches: (p) => p === "scripts/passkey.ts", gates: ["verify-backend", "verify-web", "verify-maui"] },
  {
    matches: (p) => p === "start.ts" || p === "start.test.ts",
    gates: ["test-launcher"]
  },
  {
    matches: (p) => matchesPrefix(p, "docker") || p === "compose.yaml" || p === ".dockerignore",
    gates: [],
    note: DOCKER_NOTE
  }
];

/** Pure path-to-gate planner: deduplicates matching gates in canonical order and collects warnings/notes. */
export function planGates(
  changedPaths: readonly string[],
  options: { all?: boolean; env?: Record<string, string | undefined> } = {}
): GatePlan {
  const env = options.env ?? {};
  const hasTestDatabaseUrl = Boolean(env.HZ_TEST_DATABASE_URL?.trim());

  if (options.all) {
    return {
      gates: [...GATES],
      notes: [],
      warnings: hasTestDatabaseUrl ? [] : [DB_URL_WARNING],
      markdownOnly: false,
      unmatchedPaths: []
    };
  }

  const uniquePaths = dedupePaths(changedPaths);
  const selectedIds = new Set<GateId>();
  const notesSet = new Set<string>();
  const unmatchedPaths: string[] = [];
  let needsDbWarning = false;
  let sawMarkdownDoc = false;

  for (const path of uniquePaths) {
    if (isMarkdownDoc(path)) {
      sawMarkdownDoc = true;
      continue;
    }
    let matched = false;
    for (const rule of RULES) {
      if (!rule.matches(path)) continue;
      matched = true;
      for (const id of rule.gates) selectedIds.add(id);
      if (rule.note) notesSet.add(rule.note);
      if (rule.needsDbWarning) needsDbWarning = true;
    }
    if (!matched) unmatchedPaths.push(path);
  }

  const gates = GATES.filter((gate) => selectedIds.has(gate.id));
  const markdownOnly =
    uniquePaths.length > 0 && sawMarkdownDoc && gates.length === 0 && notesSet.size === 0 && unmatchedPaths.length === 0;

  return {
    gates,
    notes: [...notesSet],
    warnings: needsDbWarning && !hasTestDatabaseUrl ? [DB_URL_WARNING] : [],
    markdownOnly,
    unmatchedPaths
  };
}

/** Resolves how a gate command is spawned on the current OS (routes `npm` through `cmd.exe` on Windows without `shell: true`). */
export function buildCommandInvocation(
  spec: GateSpec,
  platform: NodeJS.Platform = process.platform,
  comSpec: string = process.env.ComSpec || "cmd.exe"
): { command: string; args: string[] } {
  if (platform === "win32" && spec.command === "npm") {
    return { command: comSpec, args: ["/d", "/c", "npm", ...spec.args] };
  }
  return { command: spec.command, args: [...spec.args] };
}

/** Formats elapsed milliseconds cleanly for per-gate logs and summary lines. */
export function formatDuration(elapsedMs: number): string {
  const seconds = Math.max(0, elapsedMs) / 1000;
  if (seconds < 60) return `${seconds.toFixed(1)}s`;
  const mins = Math.floor(seconds / 60);
  const rem = seconds - mins * 60;
  return `${mins}m ${rem.toFixed(1)}s`;
}

/** Renders the planned gates, warnings and notes for `--list` or pre-run output. */
export function formatPlan(
  plan: GatePlan,
  context: { all: boolean; since?: string; changedPaths: readonly string[] }
): string {
  const lines: string[] = [];
  const source = context.all
    ? "all gates (--all)"
    : context.since !== undefined
      ? `git diff --name-only ${context.since}..HEAD + working tree (${context.changedPaths.length} changed path(s))`
      : `git status --porcelain (${context.changedPaths.length} changed path(s))`;
  lines.push(`[gate] Source: ${source}`);

  if (!context.all && context.changedPaths.length > 0) {
    const limit = 25;
    for (const path of context.changedPaths.slice(0, limit)) lines.push(`  - ${path}`);
    if (context.changedPaths.length > limit) {
      lines.push(`  ... and ${context.changedPaths.length - limit} more`);
    }
  }

  for (const note of plan.notes) lines.push(`[gate] Note: ${note}`);
  for (const warning of plan.warnings) lines.push(`[gate] WARNING: ${warning}`);
  if (plan.unmatchedPaths.length > 0) {
    lines.push(`[gate] Unmatched paths (no specific gate rule; use --all if needed): ${plan.unmatchedPaths.join(", ")}`);
  }

  if (plan.gates.length === 0) {
    lines.push(
      plan.markdownOnly
        ? "[gate] Only Markdown files changed — no gates to run."
        : "[gate] No gates to run."
    );
    return lines.join("\n");
  }

  lines.push(`[gate] Planned gates (${plan.gates.length}):`);
  for (let i = 0; i < plan.gates.length; i++) {
    lines.push(`  ${i + 1}. ${plan.gates[i]!.label}`);
  }
  return lines.join("\n");
}

function exitDetail(result: GateResult): string {
  if (result.error) return `error: ${result.error}`;
  if (result.signal) return `signal ${result.signal}`;
  return `exit ${result.exitCode ?? "unknown"}`;
}

/** Renders the final multi-gate summary block with pass/fail status, exit codes and timings. */
export function formatSummary(results: readonly GateResult[], plan: GatePlan, totalElapsedMs: number): string {
  const lines: string[] = [];
  lines.push("");
  lines.push(`[gate] Summary (total ${formatDuration(totalElapsedMs)}):`);
  for (const r of results) {
    const tag = r.ok ? "PASS" : "FAIL";
    lines.push(`  ${tag}  ${r.gate.label} (${formatDuration(r.elapsedMs)}, ${exitDetail(r)})`);
  }
  for (const warning of plan.warnings) lines.push(`[gate] WARNING: ${warning}`);
  for (const note of plan.notes) lines.push(`[gate] Note: ${note}`);
  const passed = results.filter((r) => r.ok).length;
  const failed = results.length - passed;
  lines.push(`[gate] ${passed} passed, ${failed} failed`);
  return lines.join("\n");
}

function runGit(args: readonly string[], root: string): string {
  const result = spawnSync("git", [...args], {
    cwd: root,
    encoding: "utf8",
    shell: false,
    maxBuffer: 16 * 1024 * 1024
  });
  if (result.error) throw new Error(`git ${args[0] ?? ""} failed: ${result.error.message}`);
  if (result.status !== 0) {
    const detail = (result.stderr ?? "").trim() || (result.stdout ?? "").trim() || `exit ${result.status}`;
    throw new Error(`git ${args.join(" ")} failed: ${detail}`);
  }
  return result.stdout ?? "";
}

/** Collects changed repository paths via `git status --porcelain` (and `git diff` when `--since` is provided). */
export function collectChangedPaths(since?: string, root: string = REPO_ROOT): string[] {
  const statusOut = runGit(["status", "--porcelain", "-uall"], root);
  const workingTree = parseGitStatusPorcelain(statusOut);
  if (since === undefined) return workingTree;

  const verify = spawnSync("git", ["rev-parse", "--verify", "--quiet", `${since}^{commit}`], {
    cwd: root,
    encoding: "utf8",
    shell: false
  });
  if (verify.error || verify.status !== 0) {
    throw new UsageError(`unknown git ref for --since: "${since}"`);
  }

  const diffOut = runGit(["diff", "--name-only", "--no-renames", `${since}..HEAD`], root);
  return dedupePaths([...parseGitDiffNameOnly(diffOut), ...workingTree]);
}

function runGate(spec: GateSpec, root: string = REPO_ROOT, env: NodeJS.ProcessEnv = process.env): GateResult {
  const invocation = buildCommandInvocation(spec);
  const started = performance.now();
  const result = spawnSync(invocation.command, invocation.args, {
    cwd: root,
    env,
    stdio: "inherit",
    shell: false
  });
  const elapsedMs = performance.now() - started;
  if (result.error) {
    console.error(`[gate] failed to start "${spec.label}": ${result.error.message}`);
    return { gate: spec, ok: false, exitCode: null, signal: null, error: result.error.message, elapsedMs };
  }
  return {
    gate: spec,
    ok: result.status === 0,
    exitCode: result.status,
    signal: result.signal,
    elapsedMs
  };
}

/** Executes each planned gate in order without stopping on failure and collects timings/outcomes. */
export function executeGates(
  gates: readonly GateSpec[],
  runner: (spec: GateSpec, index: number, total: number) => GateResult = (spec) => runGate(spec, REPO_ROOT, process.env),
  log: (line: string) => void = console.log
): { results: GateResult[]; totalElapsedMs: number; allPassed: boolean } {
  const totalStart = performance.now();
  const results: GateResult[] = [];
  for (let i = 0; i < gates.length; i++) {
    const gate = gates[i]!;
    log(`\n[gate] (${i + 1}/${gates.length}) Running: ${gate.label}`);
    const result = runner(gate, i, gates.length);
    results.push(result);
    const status = result.ok ? "PASS" : `FAIL (${exitDetail(result)})`;
    log(`[gate] (${i + 1}/${gates.length}) ${status}: ${gate.label} (${formatDuration(result.elapsedMs)})`);
  }
  const totalElapsedMs = performance.now() - totalStart;
  return { results, totalElapsedMs, allPassed: results.every((r) => r.ok) };
}

function main(): number {
  let options: CliOptions;
  try {
    options = parseOptions(process.argv.slice(2));
  } catch (error) {
    if (error instanceof UsageError) {
      console.error(`[gate] ${error.message}\n${USAGE}`);
      return 2;
    }
    throw error;
  }

  if (options.help) {
    console.log(USAGE);
    return 0;
  }

  let changedPaths: string[] = [];
  if (!options.all) {
    try {
      changedPaths = collectChangedPaths(options.since, REPO_ROOT);
    } catch (error) {
      if (error instanceof UsageError) {
        console.error(`[gate] ${error.message}\n${USAGE}`);
        return 2;
      }
      console.error(`[gate] ${error instanceof Error ? error.message : String(error)}`);
      return 1;
    }
  }

  const plan = planGates(changedPaths, { all: options.all, env: process.env });
  console.log(formatPlan(plan, { all: options.all, since: options.since, changedPaths }));

  if (options.list || plan.gates.length === 0) return 0;

  const { results, totalElapsedMs, allPassed } = executeGates(plan.gates);
  console.log(formatSummary(results, plan, totalElapsedMs));
  return allPassed ? 0 : 1;
}

function isMainModule(): boolean {
  if (typeof import.meta.main === "boolean") return import.meta.main;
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
  process.exitCode = main();
}

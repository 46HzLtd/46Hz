#!/usr/bin/env node
// Decides which path-dependent jobs of .github/workflows/ci.yml a change needs.
//
// ci.yml calls two more workflows, maui-windows-arm64.yml and winui-windows-arm64.yml, only when a file they build
// from changed. They are jobs of ci.yml and not path-filtered workflows of their own because the ruleset of main
// requires the check "CI passed", and that job can only wait for jobs of its own workflow.
//
// This script lists the files a pull request or a push changed, through GitHub's REST API (so the job's one-commit
// checkout is enough, on a self-hosted runner too), and writes one output per job to $GITHUB_OUTPUT:
// maui=true|false and winui=true|false.
//
// It fails open: when the files cannot be listed (another event, an API error, a list that may be cut short), every
// job runs, and the step still succeeds.
//
//   node scripts/ci_changes.ts               in a workflow step (GITHUB_EVENT_NAME, GITHUB_EVENT_PATH, GITHUB_TOKEN)
//   node scripts/ci_changes.ts <path>...     what a change to these paths would run (no network)
//
// Pure helpers are exported for scripts/ci_changes.test.ts. Zero dependencies.

import { appendFileSync, readFileSync, realpathSync } from "node:fs";
import { resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

export type JobId = "maui" | "winui";

/** The path-dependent jobs of ci.yml, each an output of its `changes` job. */
export const JOBS: readonly JobId[] = ["maui", "winui"];

// A change to how ci.yml decides and calls is checked by running what it calls.
const CI_WIRING: readonly string[] = [".github/workflows/ci.yml", "scripts/ci_changes.ts"];

/**
 * What each job builds from. `dir/**` is every file under `dir`; anything else is one file.
 * Keep the WinUI list in step with what Hz46.WinUI.csproj and Hz46.Unseal link from outside their folders.
 */
export const WATCHED: Readonly<Record<JobId, readonly string[]>> = {
  // The Android app, Hz46.Tests, the web fonts and licence files the app links, and every crate the end-to-end run's
  // hz-server and hz-indexer build from.
  maui: [
    "apps/native/core/**",
    "apps/native/maui/**",
    "apps/native/tests/**",
    "apps/native/Directory.Build.props",
    "apps/native/Directory.Packages.props",
    "apps/native/Hz46.Maui.sln",
    "apps/web/fonts/**",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "LICENSES/Apache-2.0.txt",
    "shared/**",
    "crates/**",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/**",
    "scripts/verify_maui.ts",
    "scripts/package_client.ts",
    "scripts/package_client.test.ts",
    "global.json",
    ".github/actions/**",
    ".github/workflows/maui-windows-arm64.yml",
    ...CI_WIRING
  ],
  // The Windows client, the key-PC app, what their projects link (fonts, the EXIT sign, the licence files, the shared
  // locales), and every crate the launch check's hz-server and hz-indexer build from.
  winui: [
    "apps/native/winui/**",
    "apps/native/core/**",
    "apps/native/unseal/**",
    "apps/native/Directory.Build.props",
    "apps/native/Directory.Packages.props",
    "apps/native/Hz46.WinUI.sln",
    "apps/native/Hz46.Unseal.sln",
    "apps/native/maui/Resources/Images/exit_sign.svg",
    "apps/web/fonts/**",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "LICENSES/Apache-2.0.txt",
    "shared/**",
    "crates/**",
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/**",
    "scripts/verify_winui.ts",
    "scripts/package_client.ts",
    "scripts/package_client.test.ts",
    "global.json",
    ".github/actions/**",
    ".github/workflows/winui-windows-arm64.yml",
    ...CI_WIRING
  ]
};

/** Whether a watched pattern covers a repository path (forward slashes, no leading slash). */
export function watches(pattern: string, path: string): boolean {
  if (pattern.endsWith("/**")) return path.startsWith(pattern.slice(0, -2));
  return path === pattern;
}

export type Decision = Readonly<Record<JobId, boolean>>;

/** Which jobs run for these changed files. `null` means the files are not known: everything runs. */
export function decide(files: readonly string[] | null): Decision {
  const runs = (job: JobId): boolean =>
    files === null || files.some((file) => WATCHED[job].some((pattern) => watches(pattern, file)));
  return { maui: runs("maui"), winui: runs("winui") };
}

/** One line per job for the log: whether it runs and the first changed file that made it. */
export function explain(files: readonly string[] | null): string[] {
  const decision = decide(files);
  return JOBS.map((job) => {
    if (!decision[job]) return `${job}: skipped (no watched path changed)`;
    if (files === null) return `${job}: runs (the changed files are not known)`;
    const first = files.find((file) => WATCHED[job].some((pattern) => watches(pattern, file)));
    return `${job}: runs (${first})`;
  });
}

/** The changed files, or `null` when they are not known; `why` is one line for the log. */
export interface Listing {
  files: string[] | null;
  why: string;
  /** True when the files should have been listed and were not (an error, not just another kind of event). */
  failed?: boolean;
}

export interface FetchResponse {
  ok: boolean;
  status: number;
  json(): Promise<unknown>;
}

export type Fetch = (url: string, init: { headers: Record<string, string> }) => Promise<FetchResponse>;

export interface ListOptions {
  fetch: Fetch;
  /** Waits between attempts; tests pass a function that does not wait. */
  sleep?: (milliseconds: number) => Promise<unknown>;
}

/** The pull request files endpoint returns no more than this many files. */
export const MAX_PULL_REQUEST_FILES = 3000;
/** The compare endpoint returns no more than this many files for the whole comparison. */
export const MAX_COMPARE_FILES = 300;
const PAGE_SIZE = 100;
const ATTEMPTS = 3;

const SHA = /^[0-9a-f]{40}([0-9a-f]{24})?$/;

function unknown(why: string, failed = false): Listing {
  return failed ? { files: null, why, failed } : { files: null, why };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** The names a list of file entries touches: a renamed file counts under its old name too. */
function names(entries: readonly unknown[]): string[] | null {
  const collected: string[] = [];
  for (const entry of entries) {
    if (!isRecord(entry) || typeof entry.filename !== "string") return null;
    collected.push(entry.filename);
    if (typeof entry.previous_filename === "string") collected.push(entry.previous_filename);
  }
  return collected;
}

async function getJson(url: string, token: string | undefined, options: ListOptions): Promise<unknown> {
  const headers: Record<string, string> = {
    accept: "application/vnd.github+json",
    "x-github-api-version": "2022-11-28",
    "user-agent": "46hz-ci-changes"
  };
  if (token) headers.authorization = `Bearer ${token}`;
  const sleep = options.sleep ?? delay;
  let last = "no attempt was made";
  for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
    if (attempt > 1) await sleep(2000 * (attempt - 1));
    try {
      const response = await options.fetch(url, { headers });
      if (response.ok) return await response.json();
      last = `HTTP ${response.status}`;
      // Only a busy or failing server is worth another attempt.
      if (response.status !== 429 && response.status < 500) break;
    } catch (error) {
      last = error instanceof Error ? error.message : String(error);
    }
  }
  throw new Error(last);
}

async function pullRequestFiles(api: string, repository: string, token: string | undefined, pull: Record<string, unknown>, options: ListOptions): Promise<Listing> {
  const number = pull.number;
  if (typeof number !== "number" || !Number.isInteger(number)) return unknown("the event names no pull request", true);
  const expected = typeof pull.changed_files === "number" ? pull.changed_files : undefined;
  if (expected !== undefined && expected >= MAX_PULL_REQUEST_FILES) {
    return unknown(`the pull request changes ${expected} files, more than the API lists`);
  }
  const files: string[] = [];
  let entries = 0;
  for (let page = 1; ; page++) {
    const body = await getJson(`${api}/repos/${repository}/pulls/${number}/files?per_page=${PAGE_SIZE}&page=${page}`, token, options);
    const pageNames = Array.isArray(body) ? names(body) : null;
    if (!Array.isArray(body) || pageNames === null) return unknown("the API answered with something that is not a list of files", true);
    files.push(...pageNames);
    entries += body.length;
    if (body.length < PAGE_SIZE) break;
    if (entries >= MAX_PULL_REQUEST_FILES) return unknown(`the API listed ${entries} files and may have more`);
  }
  // The event carries the number of changed files: a shorter or longer list is not trusted.
  if (expected !== undefined && entries !== expected) {
    return unknown(`the API listed ${entries} files but the pull request changes ${expected}`, true);
  }
  return { files, why: `pull request #${number}: ${entries} changed files` };
}

async function pushFiles(api: string, repository: string, token: string | undefined, event: Record<string, unknown>, sha: string | undefined, options: ListOptions): Promise<Listing> {
  const before = event.before;
  const after = typeof event.after === "string" ? event.after : sha;
  if (typeof before !== "string" || !SHA.test(before) || typeof after !== "string" || !SHA.test(after)) {
    return unknown("the push names no pair of commits", true);
  }
  if (/^0+$/.test(before) || event.created === true) return unknown("the push created the branch");
  if (event.forced === true) return unknown("the push was forced");
  // The files of a comparison come with its first page, whatever the page size of its commits.
  const body = await getJson(`${api}/repos/${repository}/compare/${before}...${after}?per_page=1`, token, options);
  const entries = isRecord(body) && Array.isArray(body.files) ? body.files : null;
  const files = entries === null ? null : names(entries);
  if (entries === null || files === null) return unknown("the API answered with something that is not a comparison", true);
  if (entries.length >= MAX_COMPARE_FILES) return unknown(`the push changes ${entries.length} or more files, more than the API lists`);
  return { files, why: `push ${before.slice(0, 7)}..${after.slice(0, 7)}: ${entries.length} changed files` };
}

/**
 * Lists the files the event's change touches. Only `pull_request` and `push` have such a list; on every other
 * event (workflow_dispatch, for one) and on any error the result is `null`, which runs everything.
 */
export async function listChangedFiles(env: Readonly<Record<string, string | undefined>>, event: unknown, options: ListOptions): Promise<Listing> {
  const name = env.GITHUB_EVENT_NAME ?? "";
  if (name !== "pull_request" && name !== "push") return unknown(`event "${name}": every job runs`);
  const repository = env.GITHUB_REPOSITORY;
  if (!repository || !/^[^/\s]+\/[^/\s]+$/.test(repository)) return unknown("GITHUB_REPOSITORY is not set", true);
  if (!isRecord(event)) return unknown("the event payload could not be read", true);
  const api = (env.GITHUB_API_URL || "https://api.github.com").replace(/\/+$/, "");
  try {
    if (name === "pull_request") {
      if (!isRecord(event.pull_request)) return unknown("the event names no pull request", true);
      return await pullRequestFiles(api, repository, env.GITHUB_TOKEN, event.pull_request, options);
    }
    return await pushFiles(api, repository, env.GITHUB_TOKEN, event, env.GITHUB_SHA, options);
  } catch (error) {
    return unknown(`the changed files could not be listed (${error instanceof Error ? error.message : String(error)})`, true);
  }
}

/** The lines appended to $GITHUB_OUTPUT. */
export function outputLines(decision: Decision): string {
  return JOBS.map((job) => `${job}=${decision[job]}\n`).join("");
}

function readEvent(path: string | undefined): unknown {
  if (!path) return undefined;
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return undefined;
  }
}

async function main(argv: readonly string[]): Promise<number> {
  if (argv.length > 0) {
    // Local use: what a change to these paths would run.
    const files = argv.map((path) => path.replaceAll("\\", "/").replace(/^\.\//, ""));
    for (const line of explain(files)) console.log(line);
    return 0;
  }
  const listing = await listChangedFiles(process.env, readEvent(process.env.GITHUB_EVENT_PATH), { fetch: (url, init) => fetch(url, init) });
  console.log(listing.why);
  if (listing.failed) console.log(`::warning title=Changed paths::${listing.why}: every path-dependent job runs`);
  for (const line of explain(listing.files)) console.log(line);
  const lines = outputLines(decide(listing.files));
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, lines, "utf8");
  else process.stdout.write(lines);
  return 0;
}

function isMainModule(): boolean {
  if (process.argv[1] === undefined) return false;
  const canonical = (path: string): string => {
    try {
      return realpathSync(path);
    } catch {
      return resolve(path);
    }
  };
  return canonical(process.argv[1]) === canonical(fileURLToPath(import.meta.url));
}

if (isMainModule()) {
  main(process.argv.slice(2)).then(
    (code) => {
      process.exitCode = code;
    },
    (error) => {
      // Not reached for a listing problem (that fails open above): only a bug in this script lands here.
      console.error(error);
      process.exitCode = 1;
    }
  );
}

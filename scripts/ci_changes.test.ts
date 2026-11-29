// Unit tests for the changed-path decision of ci.yml and for the workflow wiring around it:
// node --test scripts/ci_changes.test.ts
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  JOBS,
  MAX_COMPARE_FILES,
  MAX_PULL_REQUEST_FILES,
  WATCHED,
  decide,
  explain,
  listChangedFiles,
  outputLines,
  watches,
  type Fetch,
  type FetchResponse
} from "./ci_changes.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path: string): string => readFileSync(join(REPO_ROOT, path), "utf8");

const BEFORE = "1".repeat(40);
const AFTER = "2".repeat(40);

function ok(body: unknown): FetchResponse {
  return { ok: true, status: 200, json: async () => body };
}

function status(code: number): FetchResponse {
  return { ok: false, status: code, json: async () => ({ message: "error" }) };
}

/** A fetch that answers from a list, in order, and records what was asked. */
function scripted(answers: Array<FetchResponse | Error>): { fetch: Fetch; calls: Array<{ url: string; headers: Record<string, string> }> } {
  const calls: Array<{ url: string; headers: Record<string, string> }> = [];
  const fetch: Fetch = async (url, init) => {
    calls.push({ url, headers: init.headers });
    const answer = answers.shift();
    if (answer === undefined) throw new Error(`unexpected request: ${url}`);
    if (answer instanceof Error) throw answer;
    return answer;
  };
  return { fetch, calls };
}

const noSleep = async (): Promise<void> => {};
const entries = (count: number, prefix = "docs/file"): Array<{ filename: string }> =>
  Array.from({ length: count }, (_, index) => ({ filename: `${prefix}${index}.md` }));

const PULL_ENV = { GITHUB_EVENT_NAME: "pull_request", GITHUB_REPOSITORY: "owner/repo", GITHUB_TOKEN: "token" };
const PUSH_ENV = { GITHUB_EVENT_NAME: "push", GITHUB_REPOSITORY: "owner/repo", GITHUB_TOKEN: "token", GITHUB_SHA: AFTER };

describe("watched paths", () => {
  it("a pattern is one file or everything under a folder", () => {
    assert.equal(watches("crates/**", "crates/hz-core/src/lib.rs"), true);
    assert.equal(watches("crates/**", "crates"), false);
    assert.equal(watches("crates/**", "cratesx/a.rs"), false);
    assert.equal(watches("LICENSE", "LICENSE"), true);
    assert.equal(watches("LICENSE", "LICENSES/Apache-2.0.txt"), false);
    assert.equal(watches("Cargo.toml", "crates/hz-core/Cargo.toml"), false);
  });

  it("every pattern is plain, listed once and names something that exists", () => {
    for (const job of JOBS) {
      const patterns = WATCHED[job];
      assert.equal(new Set(patterns).size, patterns.length, `${job}: a pattern is listed twice`);
      for (const pattern of patterns) {
        const path = pattern.endsWith("/**") ? pattern.slice(0, -3) : pattern;
        assert.doesNotMatch(path, /[*?[\]{}\\]|^\/|\/$/, `${job}: ${pattern} is not a plain path or dir/**`);
        assert.ok(existsSync(join(REPO_ROOT, path)), `${job}: ${pattern} names nothing in the repository`);
      }
    }
  });

  it("each job watches its own workflow, the shared actions and the wiring in ci.yml", () => {
    assert.ok(WATCHED.maui.includes(".github/workflows/maui-windows-arm64.yml"));
    assert.ok(WATCHED.winui.includes(".github/workflows/winui-windows-arm64.yml"));
    for (const job of JOBS) {
      for (const pattern of [".github/actions/**", ".github/workflows/ci.yml", "scripts/ci_changes.ts", "crates/**", "shared/**"]) {
        assert.ok(WATCHED[job].includes(pattern), `${job} watches ${pattern}`);
      }
    }
  });

  it("the end-to-end scripts are watched with what they import", () => {
    for (const [job, script] of [["maui", "scripts/verify_maui.ts"], ["winui", "scripts/verify_winui.ts"]] as const) {
      assert.ok(WATCHED[job].includes(script), `${job} watches ${script}`);
      for (const match of read(script).matchAll(/from "\.\/([\w.-]+\.ts)"/g)) {
        assert.ok(WATCHED[job].includes(`scripts/${match[1]}`), `${job} watches scripts/${match[1]}, which ${script} imports`);
      }
    }
  });
});

describe("decision", () => {
  it("documents and server-only tooling run neither job", () => {
    assert.deepEqual(decide(["README.md", "docs/development.md", "AGENTS.md", "apps/web/app/page.tsx", "scripts/gate.ts"]), { maui: false, winui: false });
    assert.deepEqual(decide([]), { maui: false, winui: false });
    // No workflow builds the server manager.
    assert.deepEqual(decide(["apps/native/mgr/App.xaml.cs"]), { maui: false, winui: false });
  });

  it("each client runs for its own folder, both for what they share", () => {
    assert.deepEqual(decide(["apps/native/maui/MauiProgram.cs"]), { maui: true, winui: false });
    assert.deepEqual(decide(["apps/native/winui/App.xaml.cs"]), { maui: false, winui: true });
    assert.deepEqual(decide(["apps/native/unseal/App.xaml.cs"]), { maui: false, winui: true });
    assert.deepEqual(decide(["LICENSE"]), { maui: true, winui: true });
    assert.deepEqual(decide(["LICENSES/Apache-2.0.txt"]), { maui: true, winui: true });
    assert.deepEqual(decide(["apps/native/tests/Api/ClientTests.cs"]), { maui: true, winui: false });
    assert.deepEqual(decide(["apps/native/maui/Resources/Images/exit_sign.svg"]), { maui: true, winui: true });
    for (const shared of ["apps/native/core/Api/Client.cs", "crates/hz-server/src/main.rs", "shared/locales/ko_KR.json", "Cargo.lock", "global.json", ".cargo/config.toml", "apps/web/fonts/LICENSE.txt"]) {
      assert.deepEqual(decide(["README.md", shared]), { maui: true, winui: true }, shared);
    }
  });

  it("a change to the wiring runs what it calls", () => {
    assert.deepEqual(decide([".github/workflows/ci.yml"]), { maui: true, winui: true });
    assert.deepEqual(decide(["scripts/ci_changes.ts"]), { maui: true, winui: true });
    assert.deepEqual(decide([".github/actions/setup-rust/action.yml"]), { maui: true, winui: true });
    assert.deepEqual(decide([".github/workflows/maui-windows-arm64.yml"]), { maui: true, winui: false });
    assert.deepEqual(decide([".github/workflows/release.yml"]), { maui: false, winui: false });
  });

  it("unknown files run everything", () => {
    assert.deepEqual(decide(null), { maui: true, winui: true });
    assert.deepEqual(explain(null), ["maui: runs (the changed files are not known)", "winui: runs (the changed files are not known)"]);
  });

  it("the log names the first file that made a job run", () => {
    assert.deepEqual(explain(["README.md", "apps/native/winui/App.xaml.cs", "apps/native/unseal/App.xaml.cs"]), [
      "maui: skipped (no watched path changed)",
      "winui: runs (apps/native/winui/App.xaml.cs)"
    ]);
  });

  it("the outputs are one line per job", () => {
    assert.equal(outputLines({ maui: true, winui: false }), "maui=true\nwinui=false\n");
  });
});

describe("listing the changed files", () => {
  it("a pull request: every page, old names of renamed files, and the count the event gives", async () => {
    const first = entries(100);
    const second = [...entries(4, "docs/more"), { filename: "apps/native/winui/New.cs", previous_filename: "apps/native/maui/Old.cs" }];
    const { fetch, calls } = scripted([ok(first), ok(second)]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 105 } }, { fetch, sleep: noSleep });
    assert.equal(listing.files?.length, 106);
    assert.ok(listing.files?.includes("apps/native/maui/Old.cs"));
    assert.deepEqual(decide(listing.files), { maui: true, winui: true });
    assert.deepEqual(calls.map((call) => call.url), [
      "https://api.github.com/repos/owner/repo/pulls/7/files?per_page=100&page=1",
      "https://api.github.com/repos/owner/repo/pulls/7/files?per_page=100&page=2"
    ]);
    assert.equal(calls[0]?.headers.authorization, "Bearer token");
    assert.match(listing.why, /pull request #7: 105 changed files/);
  });

  it("a pull request whose last page is full asks for one more", async () => {
    const { fetch, calls } = scripted([ok(entries(100)), ok([])]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 100 } }, { fetch, sleep: noSleep });
    assert.equal(listing.files?.length, 100);
    assert.equal(calls.length, 2);
  });

  it("a list that does not match the event's count is not trusted", async () => {
    const { fetch } = scripted([ok(entries(3))]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 5 } }, { fetch, sleep: noSleep });
    assert.equal(listing.files, null);
    assert.equal(listing.failed, true);
    assert.deepEqual(decide(listing.files), { maui: true, winui: true });
  });

  it("a pull request too large for the API runs everything without asking", async () => {
    const { fetch, calls } = scripted([]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: MAX_PULL_REQUEST_FILES } }, { fetch, sleep: noSleep });
    assert.equal(listing.files, null);
    assert.equal(calls.length, 0);
  });

  it("without a count in the event the list is taken as it ends", async () => {
    const { fetch } = scripted([ok(entries(2))]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7 } }, { fetch, sleep: noSleep });
    assert.deepEqual(listing.files, ["docs/file0.md", "docs/file1.md"]);
  });

  it("a push: the comparison of the two commits", async () => {
    const { fetch, calls } = scripted([ok({ files: [{ filename: "crates/hz-core/src/lib.rs" }, { filename: "README.md" }] })]);
    const listing = await listChangedFiles(PUSH_ENV, { before: BEFORE, after: AFTER }, { fetch, sleep: noSleep });
    assert.deepEqual(listing.files, ["crates/hz-core/src/lib.rs", "README.md"]);
    assert.deepEqual(calls.map((call) => call.url), [`https://api.github.com/repos/owner/repo/compare/${BEFORE}...${AFTER}?per_page=1`]);
  });

  it("a push that created the branch, was forced or names no commits runs everything without asking", async () => {
    for (const event of [{ before: "0".repeat(40), after: AFTER }, { before: BEFORE, after: AFTER, created: true }, { before: BEFORE, after: AFTER, forced: true }, { before: "main", after: AFTER }, {}]) {
      const { fetch, calls } = scripted([]);
      const listing = await listChangedFiles({ ...PUSH_ENV, GITHUB_SHA: undefined }, event, { fetch, sleep: noSleep });
      assert.equal(listing.files, null, JSON.stringify(event));
      assert.equal(calls.length, 0, JSON.stringify(event));
    }
  });

  it("a comparison that may be cut short runs everything", async () => {
    const { fetch } = scripted([ok({ files: entries(MAX_COMPARE_FILES) })]);
    const listing = await listChangedFiles(PUSH_ENV, { before: BEFORE, after: AFTER }, { fetch, sleep: noSleep });
    assert.equal(listing.files, null);
  });

  it("another event lists nothing and runs everything", async () => {
    for (const name of ["workflow_dispatch", "schedule", ""]) {
      const { fetch, calls } = scripted([]);
      const listing = await listChangedFiles({ ...PULL_ENV, GITHUB_EVENT_NAME: name }, {}, { fetch, sleep: noSleep });
      assert.equal(listing.files, null);
      assert.equal(listing.failed, undefined, "another event is not an error");
      assert.equal(calls.length, 0);
    }
  });

  it("a failing server is asked three times, then everything runs", async () => {
    const waits: number[] = [];
    const { fetch, calls } = scripted([status(502), new Error("socket hang up"), status(500)]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 1 } }, { fetch, sleep: async (ms) => void waits.push(ms) });
    assert.equal(listing.files, null);
    assert.equal(listing.failed, true);
    assert.match(listing.why, /HTTP 500/);
    assert.equal(calls.length, 3);
    assert.deepEqual(waits, [2000, 4000]);
  });

  it("a second attempt that answers is used", async () => {
    const { fetch } = scripted([status(503), ok([{ filename: "README.md" }])]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 1 } }, { fetch, sleep: noSleep });
    assert.deepEqual(listing.files, ["README.md"]);
  });

  it("a refusal is not asked again", async () => {
    const { fetch, calls } = scripted([status(403)]);
    const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7, changed_files: 1 } }, { fetch, sleep: noSleep });
    assert.equal(listing.files, null);
    assert.equal(calls.length, 1);
  });

  it("an answer of another shape runs everything", async () => {
    for (const body of [{ message: "Not Found" }, [{ name: "x" }], "text", null]) {
      const { fetch } = scripted([ok(body)]);
      const listing = await listChangedFiles(PULL_ENV, { pull_request: { number: 7 } }, { fetch, sleep: noSleep });
      assert.equal(listing.files, null, JSON.stringify(body));
    }
    const { fetch } = scripted([ok({ files: "none" })]);
    assert.equal((await listChangedFiles(PUSH_ENV, { before: BEFORE, after: AFTER }, { fetch, sleep: noSleep })).files, null);
  });

  it("the API address and a missing token follow the environment", async () => {
    const { fetch, calls } = scripted([ok([])]);
    const env = { GITHUB_EVENT_NAME: "pull_request", GITHUB_REPOSITORY: "owner/repo", GITHUB_API_URL: "https://ghe.example/api/v3/" };
    const listing = await listChangedFiles(env, { pull_request: { number: 2, changed_files: 0 } }, { fetch, sleep: noSleep });
    assert.deepEqual(listing.files, []);
    assert.equal(calls[0]?.url, "https://ghe.example/api/v3/repos/owner/repo/pulls/2/files?per_page=100&page=1");
    assert.equal("authorization" in (calls[0]?.headers ?? {}), false);
  });

  it("a missing repository or payload runs everything", async () => {
    const { fetch, calls } = scripted([]);
    assert.equal((await listChangedFiles({ GITHUB_EVENT_NAME: "push" }, { before: BEFORE, after: AFTER }, { fetch })).files, null);
    assert.equal((await listChangedFiles(PULL_ENV, undefined, { fetch })).files, null);
    assert.equal((await listChangedFiles(PULL_ENV, { pull_request: {} }, { fetch })).files, null);
    assert.equal(calls.length, 0);
  });
});

describe("the script as a step", () => {
  const script = join(REPO_ROOT, "scripts", "ci_changes.ts");

  it("writes both outputs as true on an event without a file list, and succeeds", () => {
    const dir = mkdtempSync(join(tmpdir(), "hz-ci-changes-"));
    try {
      const output = join(dir, "output");
      writeFileSync(output, "", "utf8");
      const run = spawnSync(process.execPath, [script], {
        encoding: "utf8",
        env: { ...process.env, GITHUB_EVENT_NAME: "workflow_dispatch", GITHUB_OUTPUT: output, GITHUB_EVENT_PATH: join(dir, "missing.json") }
      });
      assert.equal(run.status, 0, run.stderr);
      assert.equal(readFileSync(output, "utf8"), "maui=true\nwinui=true\n");
      assert.doesNotMatch(run.stdout, /::warning/);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("says what a list of paths would run", () => {
    const run = spawnSync(process.execPath, [script, "README.md", ".\\apps\\native\\winui\\App.xaml.cs"], { encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
    assert.deepEqual(run.stdout.trim().split(/\r?\n/), ["maui: skipped (no watched path changed)", "winui: runs (apps/native/winui/App.xaml.cs)"]);
  });
});

// The workflow files are read as text (the repository has no YAML parser): job blocks are the two-space keys under
// `jobs:`, as every workflow here is written.
function jobBlocks(workflow: string): Map<string, string> {
  const lines = workflow.split(/\r?\n/);
  const start = lines.findIndex((line) => line === "jobs:");
  assert.ok(start >= 0, "the workflow has a jobs: key");
  const blocks = new Map<string, string>();
  let current: string | undefined;
  for (const line of lines.slice(start + 1)) {
    const header = /^  ([A-Za-z_][\w-]*):\s*$/.exec(line);
    if (header) {
      current = header[1]!;
      blocks.set(current, "");
    } else if (current !== undefined) {
      blocks.set(current, `${blocks.get(current)}${line}\n`);
    }
  }
  return blocks;
}

/** The top-level keys of a workflow's `on:` block (four-space keys under it are filters and inputs). */
function triggers(workflow: string): string[] {
  const lines = workflow.split(/\r?\n/);
  const start = lines.findIndex((line) => line === "on:");
  assert.ok(start >= 0, "the workflow has an on: key");
  const keys: string[] = [];
  for (const line of lines.slice(start + 1)) {
    if (/^\S/.test(line)) break;
    const key = /^  ([a-z_]+):/.exec(line);
    if (key) keys.push(key[1]!);
  }
  return keys;
}

function concurrencyGroup(workflow: string): string {
  const match = /^concurrency:\r?\n  group: (.+)$/m.exec(workflow);
  assert.ok(match, "the workflow sets a concurrency group");
  return match[1]!.trim();
}

describe("ci.yml wiring", () => {
  const ci = read(".github/workflows/ci.yml");
  const jobs = jobBlocks(ci);
  const called: Record<string, string> = { maui: "maui-windows-arm64.yml", winui: "winui-windows-arm64.yml" };

  it("CI passed waits for every other job and always runs", () => {
    const block = jobs.get("ci-passed");
    assert.ok(block, "ci.yml has the ci-passed job");
    assert.match(block, /^    name: CI passed$/m, "the name the ruleset of main requires");
    assert.match(block, /^    if: always\(\)$/m, "a skipped required check would count as passed");
    const needs = /^    needs: \[([^\]]+)\]$/m.exec(block);
    assert.ok(needs, "ci-passed lists its needs on one line");
    const listed = needs[1]!.split(",").map((job) => job.trim());
    const others = [...jobs.keys()].filter((job) => job !== "ci-passed");
    assert.deepEqual([...listed].sort(), [...others].sort(), "ci-passed needs every other job of ci.yml, and only those");
    assert.match(block, /contains\(needs\.\*\.result, 'failure'\) \|\| contains\(needs\.\*\.result, 'cancelled'\)/);
  });

  it("the changes job gives one output per path-dependent job", () => {
    const block = jobs.get("changes");
    assert.ok(block, "ci.yml has the changes job");
    assert.match(block, /^        run: node scripts\/ci_changes\.ts$/m);
    assert.match(block, /^        id: paths$/m);
    assert.match(block, /^          GITHUB_TOKEN: \$\{\{ github\.token \}\}$/m, "the script lists the files through the API");
    assert.match(block, /^      pull-requests: read$/m, "the token may list a pull request's files");
    assert.match(block, /^      contents: read$/m);
    for (const job of JOBS) {
      assert.ok(block.includes(`      ${job}: \${{ steps.paths.outputs.${job} }}\n`), `changes exposes the output ${job}`);
    }
  });

  it("each path-dependent job calls its workflow only when its output is true", () => {
    assert.deepEqual(Object.keys(called).sort(), [...JOBS].sort());
    for (const job of JOBS) {
      const block = jobs.get(job);
      assert.ok(block, `ci.yml has the ${job} job`);
      assert.match(block, /^    needs: changes$/m);
      assert.ok(block.includes(`    if: \${{ needs.changes.outputs.${job} == 'true' }}\n`), `${job} runs when changes says so`);
      assert.ok(block.includes(`    uses: ./.github/workflows/${called[job]}\n`), `${job} calls ${called[job]}`);
    }
  });

  it("the called workflows start only from ci.yml or by hand, in a concurrency group of their own", () => {
    const groups = new Set([concurrencyGroup(ci)]);
    for (const job of JOBS) {
      const workflow = read(`.github/workflows/${called[job]}`);
      assert.deepEqual(triggers(workflow).sort(), ["workflow_call", "workflow_dispatch"], `${called[job]} has no push or pull_request trigger of its own`);
      assert.doesNotMatch(workflow, /^\s+paths:/m, `${called[job]} filters no paths: scripts/ci_changes.ts decides`);
      // The same group as the caller's would cancel the run that called it.
      const group = concurrencyGroup(workflow);
      assert.equal(groups.has(group), false, `${called[job]} shares the concurrency group ${group}`);
      groups.add(group);
    }
  });
});

// Unit tests for the selective gate runner: node --test scripts/gate.test.ts
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";
import {
  DB_URL_WARNING,
  DOCKER_NOTE,
  GATES,
  UsageError,
  buildCommandInvocation,
  collectChangedPaths,
  executeGates,
  formatDuration,
  formatPlan,
  formatSummary,
  normalizeRepoPath,
  parseGitDiffNameOnly,
  parseGitStatusPorcelain,
  parseOptions,
  planGates,
  unquoteGitPath,
  type GateResult
} from "./gate.ts";

function labels(paths: readonly string[], options: { all?: boolean; env?: Record<string, string | undefined> } = {}): string[] {
  return planGates(paths, options).gates.map((g) => g.label);
}

describe("parseOptions", () => {
  it("parses defaults and supported flags", () => {
    assert.deepEqual(parseOptions([]), { list: false, all: false, help: false });
    assert.deepEqual(parseOptions(["--list"]), { list: true, all: false, help: false });
    assert.deepEqual(parseOptions(["--all"]), { list: false, all: true, help: false });
    assert.deepEqual(parseOptions(["--all", "--list"]), { list: true, all: true, help: false });
    assert.deepEqual(parseOptions(["--since", "origin/main"]), { list: false, all: false, since: "origin/main", help: false });
    assert.deepEqual(parseOptions(["--since=HEAD~2", "--list"]), { list: true, all: false, since: "HEAD~2", help: false });
    assert.equal(parseOptions(["--help"]).help, true);
    assert.equal(parseOptions(["-h"]).help, true);
  });

  it("rejects conflicting, empty or unknown flags", () => {
    assert.throws(() => parseOptions(["--all", "--since", "main"]), UsageError);
    assert.throws(() => parseOptions(["--since", ""]), UsageError);
    assert.throws(() => parseOptions(["--since", "   "]), UsageError);
    assert.throws(() => parseOptions(["--since", "-bad"]), UsageError);
    assert.throws(() => parseOptions(["--bogus"]), UsageError);
    assert.throws(() => parseOptions(["extra"]), UsageError);
  });
});

describe("git path decoding and porcelain/diff parsing", () => {
  it("decodes Git C-quoted paths including UTF-8 octal sequences and escapes", () => {
    assert.equal(unquoteGitPath("apps/web/page.tsx"), "apps/web/page.tsx");
    assert.equal(unquoteGitPath('"apps/web/hello world.tsx"'), "apps/web/hello world.tsx");
    assert.equal(unquoteGitPath('"apps/web/\\"quoted\\".tsx"'), 'apps/web/"quoted".tsx');
    assert.equal(unquoteGitPath('"apps/web/a\\tb\\\\c.ts"'), "apps/web/a\tb\\c.ts");
    // UTF-8 for "한글" = ED 95 9C (\355\225\234) + EA B8 80 (\352\270\200).
    assert.equal(
      unquoteGitPath('"shared/locales/\\355\\225\\234\\352\\270\\200.json"'),
      "shared/locales/한글.json"
    );
  });

  it("normalizes Windows separators, leading ./ and trailing /", () => {
    assert.equal(normalizeRepoPath(".\\apps\\web\\page.tsx"), "apps/web/page.tsx");
    assert.equal(normalizeRepoPath("./scripts/gate.ts"), "scripts/gate.ts");
    assert.equal(normalizeRepoPath("apps/native/maui/"), "apps/native/maui");
  });

  it("parses git status --porcelain without losing leading-space status columns", () => {
    const output = [
      " M crates/hz-core/src/lib.rs",
      "M  apps/web/app/page.tsx",
      "MM settings.toml",
      "A  scripts/gate.ts",
      " D apps/web/old.tsx",
      "?? apps/native/maui/",
      '?? "apps/web/새 파일.tsx"',
      "!! ignored/secret.env",
      ""
    ].join("\r\n");
    assert.deepEqual(parseGitStatusPorcelain(output), [
      "crates/hz-core/src/lib.rs",
      "apps/web/app/page.tsx",
      "settings.toml",
      "scripts/gate.ts",
      "apps/web/old.tsx",
      "apps/native/maui",
      "apps/web/새 파일.tsx"
    ]);
  });

  it("extracts both old and new paths on renames and copies, including quoted arrows", () => {
    const output = [
      "R  apps/maui/Foo.cs -> apps/native/core/Foo.cs",
      "RM crates/hz-core/a.rs -> crates/hz-server/b.rs",
      'R  "apps/web/a -> b.ts" -> "apps/web/c d.ts"',
      "C  start.ts -> scripts/start-copy.ts",
      "R  apps/web/old.ts -> apps/web/old.ts"
    ].join("\n");
    assert.deepEqual(parseGitStatusPorcelain(output), [
      "apps/maui/Foo.cs",
      "apps/native/core/Foo.cs",
      "crates/hz-core/a.rs",
      "crates/hz-server/b.rs",
      "apps/web/a -> b.ts",
      "apps/web/c d.ts",
      "start.ts",
      "scripts/start-copy.ts",
      "apps/web/old.ts"
    ]);
  });

  it("parses git diff --name-only output including quoted paths", () => {
    const output = 'crates/hz-core/src/lib.rs\r\n"apps/web/my file.tsx"\r\ncrates/hz-core/src/lib.rs\r\n';
    assert.deepEqual(parseGitDiffNameOnly(output), ["crates/hz-core/src/lib.rs", "apps/web/my file.tsx"]);
  });
});

describe("planGates", () => {
  it("plans no gates for an empty path list or Markdown-only documentation edits", () => {
    assert.deepEqual(planGates([]), {
      gates: [],
      notes: [],
      warnings: [],
      markdownOnly: false,
      unmatchedPaths: []
    });

    const mdPlan = planGates(["README.md", "shared/README.md", "scripts/wsl/README.md", "crates/hz-indexer/README.md"]);
    assert.deepEqual(mdPlan.gates, []);
    assert.equal(mdPlan.markdownOnly, true);
    assert.deepEqual(mdPlan.notes, []);
    assert.deepEqual(mdPlan.warnings, []);
    assert.deepEqual(mdPlan.unmatchedPaths, []);
  });

  it("treats non-skill Markdown alongside code as doc-only without pulling in unrelated area gates", () => {
    assert.deepEqual(labels(["shared/README.md", "apps/web/app/page.tsx"]), [
      "npm run lint",
      "npm run test:web",
      "npm run build:web",
      "npm run build:web:export",
      "npm run verify:web"
    ]);
  });

  it("still runs test:scripts for skill Markdown files under .agents/skills and .claude/skills", () => {
    assert.deepEqual(labels([".agents/skills/46hz-windows-shell/SKILL.md"]), ["npm run test:scripts"]);
    assert.deepEqual(labels([".claude/skills/46hz-release/SKILL.md"]), ["npm run test:scripts"]);
  });

  it("maps Rust core, Cargo manifests and settings.toml to the Rust gates without DB warning", () => {
    const expectedRust = [
      "cargo fmt --all --check",
      "cargo clippy --workspace --all-targets --locked -- -D warnings",
      "cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings",
      "cargo test --workspace --locked"
    ];
    for (const path of ["crates/hz-core/src/lib.rs", "Cargo.toml", "Cargo.lock", "settings.toml"]) {
      const plan = planGates([path]);
      assert.deepEqual(plan.gates.map((g) => g.label), expectedRust, path);
      assert.deepEqual(plan.warnings, [], path);
    }
  });

  it("warns when storage, scheduler or server changes without HZ_TEST_DATABASE_URL", () => {
    for (const path of ["crates/hz-storage/src/lib.rs", "crates/hz-scheduler/src/lib.rs", "crates/hz-server/src/main.rs"]) {
      assert.deepEqual(planGates([path]).warnings, [DB_URL_WARNING], path);
      assert.deepEqual(planGates([path], { env: { HZ_TEST_DATABASE_URL: "   " } }).warnings, [DB_URL_WARNING], path);
      assert.deepEqual(
        planGates([path], { env: { HZ_TEST_DATABASE_URL: "postgres://hz46@localhost:5432/hz46_test" } }).warnings,
        [],
        path
      );
    }
  });

  it("adds codegen:check and verify:backend for crates/hz-server/** and shared/openapi/**", () => {
    assert.deepEqual(labels(["crates/hz-server/src/routes.rs"]), [
      "cargo fmt --all --check",
      "cargo clippy --workspace --all-targets --locked -- -D warnings",
      "cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings",
      "cargo test --workspace --locked",
      "npm run codegen:check",
      "npm run verify:backend"
    ]);
    assert.deepEqual(labels(["shared/openapi/openapi.v1.json"]), [
      "npm run codegen:check",
      "npm run test:contracts",
      "npm run lint",
      "npm run test:web",
      "npm run test:native",
      "npm run verify:backend"
    ]);
  });

  it("maps shared/locales/** to both Rust and shared contract/client gates without duplicates", () => {
    assert.deepEqual(labels(["shared/locales/ko_KR.json"]), [
      "cargo fmt --all --check",
      "cargo clippy --workspace --all-targets --locked -- -D warnings",
      "cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings",
      "cargo test --workspace --locked",
      "npm run codegen:check",
      "npm run test:contracts",
      "npm run lint",
      "npm run test:web",
      "npm run test:native"
    ]);
  });

  it("maps shared/** non-locale/non-openapi files to contract, web and native core tests", () => {
    assert.deepEqual(labels(["shared/tokens/design-tokens.json"]), [
      "npm run codegen:check",
      "npm run test:contracts",
      "npm run lint",
      "npm run test:web",
      "npm run test:native"
    ]);
  });

  it("maps apps/web/** to lint, unit tests, standalone/export builds and verify:web", () => {
    assert.deepEqual(labels(["apps/web/app/page.tsx"]), [
      "npm run lint",
      "npm run test:web",
      "npm run build:web",
      "npm run build:web:export",
      "npm run verify:web"
    ]);
  });

  it("maps post-TODO #6 apps/native/{core,tests,maui,winui} layouts cleanly", () => {
    const coreExpected = [
      "npm run test:native",
      "dotnet test apps/native/tests -c Release -nr:false",
      "dotnet build apps/native/Hz46.Maui.sln -c Release -nr:false",
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=x64 -nr:false",
      "npm run verify:maui",
      "npm run verify:winui"
    ];
    assert.deepEqual(labels(["apps/native/core/Api/HzApiClient.cs"]), coreExpected);
    assert.deepEqual(labels(["apps/native/tests/ViewModels/InboxTests.cs"]), coreExpected);
    // The shared build settings reach the server manager and the key-PC app too.
    for (const props of ["apps/native/Directory.Packages.props", "apps/native/Directory.Build.props"]) {
      assert.deepEqual(
        labels([props]),
        [
          "npm run test:native",
          "dotnet test apps/native/tests -c Release -nr:false",
          "dotnet build apps/native/Hz46.Maui.sln -c Release -nr:false",
          "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64 -nr:false",
          "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=x64 -nr:false",
          "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64 -nr:false",
          "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=x64 -nr:false",
          "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=ARM64 -nr:false",
          "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=x64 -nr:false",
          "npm run verify:maui",
          "npm run verify:winui",
          "npm run verify:mgr"
        ],
        props
      );
    }

    assert.deepEqual(labels(["apps/native/maui/MainPage.xaml"]), [
      "dotnet build apps/native/Hz46.Maui.sln -c Release -nr:false",
      "npm run verify:maui"
    ]);
    assert.deepEqual(labels(["apps/native/Hz46.Maui.sln"]), [
      "dotnet build apps/native/Hz46.Maui.sln -c Release -nr:false",
      "npm run verify:maui"
    ]);

    assert.deepEqual(labels(["apps/native/winui/Views/InboxPage.xaml.cs"]), [
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=x64 -nr:false",
      "npm run verify:winui"
    ]);
    assert.deepEqual(labels(["apps/native/Hz46.WinUI.sln"]), [
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.WinUI.sln -c Release -p:Platform=x64 -nr:false",
      "npm run verify:winui"
    ]);
  });

  it("maps the server manager apps/native/mgr, its solution and its tests", () => {
    const mgrExpected = [
      "npm run test:native",
      "dotnet test apps/native/tests -c Release -nr:false",
      "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=x64 -nr:false",
      "npm run verify:mgr"
    ];
    assert.deepEqual(labels(["apps/native/mgr/Views/IndexerPage.xaml"]), mgrExpected);
    assert.deepEqual(labels(["apps/native/mgr/Core/ViewModels/IndexerViewModel.cs"]), mgrExpected);
    assert.deepEqual(labels(["apps/native/mgr/Strings/en-US/Resources.resw"]), mgrExpected);
    assert.deepEqual(labels(["apps/native/Hz46.Mgr.sln"]), [
      "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.Mgr.sln -c Release -p:Platform=x64 -nr:false",
      "npm run verify:mgr"
    ]);
    // The manager's tests test Hz46.Mgr.Core only: no letter app build for them.
    assert.deepEqual(labels(["apps/native/tests/Manager/IndexerViewModelTests.cs"]), [
      "npm run test:native",
      "dotnet test apps/native/tests -c Release -nr:false"
    ]);
    assert.deepEqual(planGates(["apps/native/mgr/App.xaml.cs"]).unmatchedPaths, []);
  });

  it("maps the key-PC app apps/native/unseal, its solution and its tests", () => {
    const unsealExpected = [
      "npm run test:native",
      "dotnet test apps/native/tests -c Release -nr:false",
      "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=ARM64 -nr:false",
      "dotnet build apps/native/Hz46.Unseal.sln -c Release -p:Platform=x64 -nr:false"
    ];
    assert.deepEqual(labels(["apps/native/unseal/Views/Views.xaml"]), unsealExpected);
    assert.deepEqual(labels(["apps/native/unseal/Core/Cli/UnsealCli.cs"]), unsealExpected);
    assert.deepEqual(labels(["apps/native/unseal/Hz46.Unseal.csproj"]), unsealExpected);
    assert.deepEqual(labels(["apps/native/Hz46.Unseal.sln"]), unsealExpected);
    // The key-PC app's tests test Hz46.Unseal.Core only: no letter app build for them.
    assert.deepEqual(labels(["apps/native/tests/Unseal/WizardViewModelTests.cs"]), [
      "npm run test:native",
      "dotnet test apps/native/tests -c Release -nr:false"
    ]);
    assert.deepEqual(planGates(["apps/native/unseal/App.xaml.cs"]).unmatchedPaths, []);
  });

  it("maps the seal writer and the unsealer crates to the Rust gates, the native tests and verify:backend", () => {
    // verify_backend opens the bundles with hz-unseal; the key-PC app's integration tests run it too.
    const expected = [
      "cargo fmt --all --check",
      "cargo clippy --workspace --all-targets --locked -- -D warnings",
      "cargo clippy -p hz-server --all-targets --features embed-web --locked -- -D warnings",
      "cargo test --workspace --locked",
      "npm run test:native",
      "npm run verify:backend"
    ];
    for (const path of ["crates/hz-unseal/src/main.rs", "crates/hz-unseal/Cargo.toml", "crates/hz-seal/src/keys.rs", "crates/hz-seal/tests/fixtures/good.asc"]) {
      const plan = planGates([path]);
      assert.deepEqual(plan.gates.map((g) => g.label), expected, path);
      assert.deepEqual(plan.warnings, [], `${path} needs no PostgreSQL warning`);
    }
    assert.equal(planGates(["crates/hz-unseal/README.md"]).markdownOnly, true);
    // A neighbour whose name starts the same is not the seal crate.
    assert.ok(!labels(["crates/hz-sealx/src/lib.rs"]).includes("npm run verify:backend"));
  });

  it("maps scripts/** and each verify_*.ts script to test:scripts plus matching verify:*", () => {
    assert.deepEqual(labels(["scripts/doctor.ts"]), ["npm run test:scripts"]);
    assert.deepEqual(labels(["scripts/verify_backend.ts"]), ["npm run test:scripts", "npm run verify:backend"]);
    assert.deepEqual(labels(["scripts/verify_web.ts"]), ["npm run test:scripts", "npm run verify:web"]);
    assert.deepEqual(labels(["scripts/verify_maui.ts"]), ["npm run test:scripts", "npm run verify:maui"]);
    // verify_mgr.ts imports verify_winui.ts's helpers.
    assert.deepEqual(labels(["scripts/verify_winui.ts"]), ["npm run test:scripts", "npm run verify:winui", "npm run verify:mgr"]);
    assert.deepEqual(labels(["scripts/verify_winui.test.ts"]), ["npm run test:scripts"]);
    assert.deepEqual(labels(["scripts/verify_mgr.ts"]), ["npm run test:scripts", "npm run verify:mgr"]);
    assert.deepEqual(labels(["scripts/verify_mgr.test.ts"]), ["npm run test:scripts"]);
    // The software passkey signs staff in for the backend, web and MAUI runs.
    assert.deepEqual(labels(["scripts/passkey.ts"]), ["npm run test:scripts", "npm run verify:backend", "npm run verify:web", "npm run verify:maui"]);
    assert.deepEqual(labels(["scripts/passkey.test.ts"]), ["npm run test:scripts"]);
    assert.deepEqual(labels(["scripts/package_windows.ts"]), ["npm run test:scripts"]);
  });

  it("maps the shipped deployment examples and compose.yaml to test:scripts (and cargo-test for hz-server.env.example)", () => {
    assert.deepEqual(labels(["deploy/windows/Caddyfile.example"]), ["npm run test:scripts"]);
    assert.deepEqual(labels(["hz-server.env.example"]), ["cargo test --workspace --locked", "npm run test:scripts"]);
    assert.deepEqual(labels([".env.example"]), ["npm run test:scripts"]);
    // The checklist is pinned by scripts/package_windows.test.ts, so it runs test:scripts.
    const checklistPlan = planGates(["deploy/windows/CHECKLIST.md"]);
    assert.deepEqual(checklistPlan.gates.map((g) => g.label), ["npm run test:scripts"]);
    assert.equal(checklistPlan.markdownOnly, false);
  });

  it("maps the workflow files to test:scripts", () => {
    // scripts/ci_changes.test.ts checks how ci.yml calls the client workflows and what "CI passed" waits for.
    assert.deepEqual(labels([".github/workflows/ci.yml"]), ["npm run test:scripts"]);
    assert.deepEqual(labels([".github/workflows/maui-windows-arm64.yml"]), ["npm run test:scripts"]);
    assert.deepEqual(planGates([".github/workflows/release.yml"]).unmatchedPaths, []);
    assert.deepEqual(labels(["scripts/ci_changes.ts"]), ["npm run test:scripts"]);
  });

  it("maps start.ts and start.test.ts to test:launcher", () => {
    assert.deepEqual(labels(["start.ts"]), ["npm run test:launcher"]);
    assert.deepEqual(labels(["start.test.ts"]), ["npm run test:launcher"]);
  });

  it("emits the CI WSL note for docker/**, compose.yaml and .dockerignore, plus test:scripts for compose.yaml", () => {
    const dockerOnly = planGates(["docker/Dockerfile.server", ".dockerignore"]);
    assert.deepEqual(dockerOnly.gates, []);
    assert.deepEqual(dockerOnly.notes, [DOCKER_NOTE]);
    assert.equal(dockerOnly.markdownOnly, false);

    const composePlan = planGates(["compose.yaml"]);
    assert.deepEqual(composePlan.gates.map((g) => g.label), ["npm run test:scripts"]);
    assert.deepEqual(composePlan.notes, [DOCKER_NOTE]);
    assert.equal(composePlan.markdownOnly, false);

    const mixed = planGates(["compose.yaml", "start.ts"]);
    assert.deepEqual(mixed.gates.map((g) => g.label), ["npm run test:launcher", "npm run test:scripts"]);
    assert.deepEqual(mixed.notes, [DOCKER_NOTE]);
  });

  it("deduplicates overlapping rules while keeping canonical order independent of input order", () => {
    const forward = labels([
      "apps/native/winui/App.xaml",
      "apps/web/app/page.tsx",
      "shared/locales/en_US.json",
      "crates/hz-server/src/main.rs",
      "scripts/verify_web.ts"
    ]);
    const reversed = labels([
      "scripts/verify_web.ts",
      "crates/hz-server/src/main.rs",
      "shared/locales/en_US.json",
      "apps/web/app/page.tsx",
      "apps/native/winui/App.xaml"
    ]);
    assert.deepEqual(forward, reversed);
    assert.equal(new Set(forward).size, forward.length);
    assert.ok(forward.indexOf("npm run codegen:check") < forward.indexOf("npm run build:web"));
    assert.ok(forward.indexOf("npm run build:web:export") < forward.indexOf("npm run verify:web"));
  });

  it("selects all 26 gates in canonical order when --all is set", () => {
    const withoutDb = planGates([], { all: true });
    assert.equal(withoutDb.gates.length, GATES.length);
    assert.equal(GATES.length, 26);
    assert.equal(new Set(GATES.map((gate) => gate.id)).size, GATES.length, "gate ids are unique");
    // Builds before the end-to-end checks.
    const ids = GATES.map((gate) => gate.id);
    assert.ok(ids.indexOf("dotnet-build-mgr-x64") < ids.indexOf("verify-backend"));
    assert.ok(ids.indexOf("dotnet-build-unseal-x64") < ids.indexOf("verify-backend"));
    assert.ok(ids.indexOf("dotnet-build-mgr-x64") < ids.indexOf("dotnet-build-unseal-arm64"));
    assert.equal(ids.at(-1), "verify-mgr");
    assert.deepEqual(withoutDb.gates, [...GATES]);
    assert.deepEqual(withoutDb.warnings, [DB_URL_WARNING]);

    const withDb = planGates([], { all: true, env: { HZ_TEST_DATABASE_URL: "postgres://hz46@localhost/hz46_test" } });
    assert.deepEqual(withDb.warnings, []);
  });

  it("records unmatched non-markdown paths without failing", () => {
    const plan = planGates([".gitignore"]);
    assert.deepEqual(plan.gates, []);
    assert.equal(plan.markdownOnly, false);
    assert.deepEqual(plan.unmatchedPaths, [".gitignore"]);
  });
});

describe("execution helpers and formatting", () => {
  it("invokes npm through cmd.exe on Windows without shell:true, and directly on POSIX", () => {
    const npmGate = GATES.find((g) => g.id === "test-scripts")!;
    const cargoGate = GATES.find((g) => g.id === "cargo-fmt")!;
    assert.deepEqual(buildCommandInvocation(npmGate, "win32", "C:\\Windows\\System32\\cmd.exe"), {
      command: "C:\\Windows\\System32\\cmd.exe",
      args: ["/d", "/c", "npm", "run", "test:scripts"]
    });
    assert.deepEqual(buildCommandInvocation(npmGate, "linux"), {
      command: "npm",
      args: ["run", "test:scripts"]
    });
    assert.deepEqual(buildCommandInvocation(cargoGate, "win32"), {
      command: "cargo",
      args: ["fmt", "--all", "--check"]
    });
  });

  it("continues running remaining gates after a failure and reports overall failure", () => {
    const selected = GATES.slice(0, 3);
    const seen: string[] = [];
    const logs: string[] = [];
    const exec = executeGates(
      selected,
      (spec) => {
        seen.push(spec.id);
        if (spec.id === "cargo-clippy-workspace") {
          return { gate: spec, ok: false, exitCode: 101, signal: null, elapsedMs: 2500 };
        }
        return { gate: spec, ok: true, exitCode: 0, signal: null, elapsedMs: 1200 };
      },
      (line) => logs.push(line)
    );

    assert.deepEqual(seen, ["cargo-fmt", "cargo-clippy-workspace", "cargo-clippy-embed-web"]);
    assert.equal(exec.allPassed, false);
    assert.equal(exec.results.length, 3);
    assert.equal(exec.results[1]?.exitCode, 101);

    const summary = formatSummary(exec.results, { gates: [...selected], notes: [DOCKER_NOTE], warnings: [DB_URL_WARNING], markdownOnly: false, unmatchedPaths: [] }, 4000);
    assert.match(summary, /PASS {2}cargo fmt --all --check \(1\.2s, exit 0\)/);
    assert.match(summary, /FAIL {2}cargo clippy --workspace --all-targets --locked -- -D warnings \(2\.5s, exit 101\)/);
    assert.match(summary, /2 passed, 1 failed/);
    assert.match(summary, /HZ_TEST_DATABASE_URL/);
    assert.match(summary, /Container images are built by the CI WSL runner/);
  });

  it("formats durations and --list plans clearly", () => {
    assert.equal(formatDuration(1400), "1.4s");
    assert.equal(formatDuration(65200), "1m 5.2s");

    const mdPlanText = formatPlan(planGates(["README.md"]), { all: false, changedPaths: ["README.md"] });
    assert.match(mdPlanText, /Only Markdown files changed — no gates to run/);

    const listPlan = planGates(["docker/Dockerfile.server", "start.ts"]);
    const listText = formatPlan(listPlan, { all: false, since: "HEAD~1", changedPaths: ["docker/Dockerfile.server", "start.ts"] });
    assert.match(listText, /HEAD\~1\.\.HEAD/);
    assert.match(listText, /Container images are built by the CI WSL runner/);
    assert.match(listText, /1\. npm run test:launcher/);

    const sampleResult: GateResult = { gate: GATES[0]!, ok: false, exitCode: null, signal: null, error: "ENOENT", elapsedMs: 10 };
    const summary = formatSummary([sampleResult], { gates: [GATES[0]!], notes: [], warnings: [], markdownOnly: false, unmatchedPaths: [] }, 10);
    assert.match(summary, /error: ENOENT/);
  });
});

describe("collectChangedPaths (git integration)", () => {
  it("reads working tree and --since <ref>..HEAD changes from a scratch repository", () => {
    const dir = mkdtempSync(join(tmpdir(), "46hz-gate-git-"));
    const git = (args: string[]) => {
      const res = spawnSync("git", args, { cwd: dir, encoding: "utf8", shell: false });
      assert.equal(res.status, 0, `git ${args.join(" ")} failed: ${res.stderr}`);
      return res.stdout;
    };
    try {
      git(["init", "-q"]);
      git(["config", "user.name", "Test"]);
      git(["config", "user.email", "test@example.com"]);
      git(["config", "commit.gpgsign", "false"]);

      mkdirSync(join(dir, "apps", "web"), { recursive: true });
      mkdirSync(join(dir, "crates", "hz-core"), { recursive: true });
      writeFileSync(join(dir, "README.md"), "# initial\n");
      writeFileSync(join(dir, "apps", "web", "a.ts"), "export const a = 1;\n");
      git(["add", "."]);
      git(["commit", "-q", "-m", "initial"]);

      writeFileSync(join(dir, "crates", "hz-core", "lib.rs"), "pub fn x() {}\n");
      git(["add", "."]);
      git(["commit", "-q", "-m", "second"]);

      // Working tree: modify committed file + add untracked file + stage a rename.
      writeFileSync(join(dir, "apps", "web", "a.ts"), "export const a = 2;\n");
      writeFileSync(join(dir, "start.ts"), "// untracked\n");
      writeFileSync(join(dir, "README.md"), "# edited\n");
      git(["mv", "README.md", "GUIDE.md"]);

      assert.deepEqual(collectChangedPaths(undefined, dir).sort(), [
        "GUIDE.md",
        "README.md",
        "apps/web/a.ts",
        "start.ts"
      ]);

      assert.deepEqual(collectChangedPaths("HEAD~1", dir).sort(), [
        "GUIDE.md",
        "README.md",
        "apps/web/a.ts",
        "crates/hz-core/lib.rs",
        "start.ts"
      ]);

      assert.throws(() => collectChangedPaths("no-such-ref", dir), UsageError);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

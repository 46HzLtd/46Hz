// Unit tests for the Windows package script's pure helpers: node --test scripts/package_windows.test.ts
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import {
  archLabel,
  BACKUP_FILE,
  backupScriptEnv,
  BINARIES,
  buildCommitEnv,
  buildLayout,
  hostTriple,
  listFiles,
  MANAGER_DIR,
  MANAGER_EXE,
  MANAGER_LAUNCHER,
  MANAGER_PROJECT,
  MANAGER_REQUIRED_FILES,
  managerLauncher,
  managerPublishArgs,
  managerRuntime,
  missingManagerFiles,
  packageName,
  parseOptions,
  REPO_FILES,
  sumLine,
  UsageError,
  windowsPowerShell,
  workspaceVersion
} from "./package_windows.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

describe("package_windows", () => {
  it("parses its options", () => {
    assert.deepEqual(parseOptions([]), {
      out: "target/package",
      skipWebExport: false,
      skipSmoke: false,
      skipManager: false,
      allowDirty: false
    });
    assert.deepEqual(parseOptions(["--out", "dist", "--skip-web-export", "--skip-smoke", "--skip-manager", "--allow-dirty"]), {
      out: "dist",
      skipWebExport: true,
      skipSmoke: true,
      skipManager: true,
      allowDirty: true
    });
    assert.deepEqual(parseOptions(["--target", "x86_64-pc-windows-gnullvm"]), {
      target: "x86_64-pc-windows-gnullvm",
      out: "target/package",
      skipWebExport: false,
      skipSmoke: false,
      skipManager: false,
      allowDirty: false
    });
    assert.equal(parseOptions(["--target", "x86_64-pc-windows-msvc"]).target, "x86_64-pc-windows-msvc");
    for (const bad of ["x86_64-unknown-linux-musl", "i686-pc-windows-gnullvm", "x64", ""]) {
      assert.throws(() => parseOptions(["--target", bad]), UsageError, bad);
    }
    assert.throws(() => parseOptions(["extra"]), UsageError);
    assert.throws(() => parseOptions(["--out", " "]), UsageError);
  });

  it("states HEAD as the build commit only for a clean tree", () => {
    const head = "070e47562593012d6d2cf21c60b2cfdba987563d\n";
    assert.equal(buildCommitEnv("", head, false), "070e47562593012d6d2cf21c60b2cfdba987563d");
    assert.equal(buildCommitEnv("\n", head, true), "070e47562593012d6d2cf21c60b2cfdba987563d");
    // A changed or untracked file: refused, or with --allow-dirty no commit at all (the empty value).
    for (const status of [" M crates/hz-server/src/api/config.rs\n", "?? crates/hz-server/build.rs\n"]) {
      assert.throws(() => buildCommitEnv(status, head, false), UsageError);
      assert.equal(buildCommitEnv(status, head, true), "");
    }
  });

  it("reads the workspace version, not a member's", () => {
    const toml = '[workspace]\nmembers = ["a"]\n\n[workspace.package]\nedition = "2024"\nversion = "1.2.3"\n\n[workspace.dependencies]\nfoo = { version = "9" }\n';
    assert.equal(workspaceVersion(toml), "1.2.3");
    assert.match(workspaceVersion(readFileSync(join(REPO_ROOT, "Cargo.toml"), "utf8")), /^\d+\.\d+\.\d+/);
    assert.throws(() => workspaceVersion('[package]\nversion = "1.0.0"\n'));
  });

  it("names the package after the host target", () => {
    const rustc = "rustc 1.99.0 (abc 2026-10-01)\nbinary: rustc\nhost: aarch64-pc-windows-gnullvm\nrelease: 1.99.0\n";
    const triple = hostTriple(rustc);
    assert.equal(triple, "aarch64-pc-windows-gnullvm");
    assert.equal(archLabel(triple), "arm64");
    assert.equal(archLabel("aarch64-pc-windows-msvc"), "arm64");
    assert.equal(archLabel("x86_64-pc-windows-msvc"), "x64");
    assert.throws(() => archLabel("aarch64-unknown-linux-musl"));
    assert.throws(() => hostTriple("rustc 1.99.0"));
    assert.equal(packageName("1.0.0", "arm64"), "46hz-1.0.0-windows-arm64");
    assert.equal(archLabel("x86_64-pc-windows-gnullvm"), "x64");
  });

  it("cross-builds into the target's own release folder", () => {
    const host = "aarch64-pc-windows-gnullvm";
    assert.deepEqual(buildLayout(join("C:", "t"), host, host), { args: [], releaseDir: join("C:", "t", "release") });
    assert.deepEqual(buildLayout(join("C:", "t"), "x86_64-pc-windows-gnullvm", host), {
      args: ["--target", "x86_64-pc-windows-gnullvm"],
      releaseDir: join("C:", "t", "x86_64-pc-windows-gnullvm", "release")
    });
  });

  it("packages files that exist and writes sha256sum lines", () => {
    for (const [source] of REPO_FILES) assert.ok(existsSync(join(REPO_ROOT, source)), source);
    assert.ok(
      REPO_FILES.some(([, target]) => target === "Caddyfile.example"),
      "the Caddy front end ships with the package"
    );
    assert.ok(
      REPO_FILES.some(([, target]) => target === "Update-AsnData.ps1"),
      "the ASN table updater script ships with the package"
    );
    assert.ok(
      REPO_FILES.every(([source, target]) => !/^data[/\\]|\.(tsv|tsv\.gz)$/i.test(source) && !/\.(tsv|tsv\.gz)$/i.test(target)),
      "the offline ASN data file never ships in the release package"
    );
    assert.deepEqual(BINARIES, ["hz-server.exe", "hz-indexer.exe"]);
    const names = [...BINARIES, ...REPO_FILES.map(([, target]) => target)];
    assert.equal(new Set(names).size, names.length, "no duplicate names");
    assert.equal(sumLine("ab".repeat(32), "hz-server.exe"), `${"ab".repeat(32)}  hz-server.exe`);
  });

  it("never ships the key PC's unsealer with the server", () => {
    // hz-unseal makes and opens with the representative's secret key: it travels only in the key-PC kit
    // (scripts/package_keypc.ts), never next to hz-server.
    for (const binary of BINARIES) assert.doesNotMatch(binary, /unseal/i, binary);
    for (const [source, target] of REPO_FILES) {
      assert.doesNotMatch(source, /unseal/i, source);
      assert.doesNotMatch(target, /unseal/i, target);
    }
    // Nor does the script build it: no cargo run of the hz-unseal package or of a bin of that name.
    const script = readFileSync(join(REPO_ROOT, "scripts/package_windows.ts"), "utf8");
    assert.doesNotMatch(script, /"-p",\s*"hz-unseal"|"--bin",\s*"hz-unseal"|join\([^)]*"hz-unseal\.exe"\)/);
  });

  it("ships the operations scripts and the checklist next to hz-server.exe", () => {
    const targets = REPO_FILES.map(([, target]) => target);
    for (const name of ["Backup-Hz46.ps1", "Register-AsnUpdateTask.ps1", "Update-AsnData.ps1", "Watch-CaddyBind.ps1", "CHECKLIST.md"]) {
      assert.ok(targets.includes(name), `${name} ships with the package`);
    }
    // The scripts find hz-server.exe, hz-server.env and Update-AsnData.ps1 in their own folder.
    assert.ok(targets.every((target) => !/[/\\]/.test(target)), "everything sits at the root of the package folder");
    const checklist = readFileSync(join(REPO_ROOT, "deploy/windows/CHECKLIST.md"), "utf8");
    for (const script of ["Backup-Hz46.ps1", "Register-AsnUpdateTask.ps1", "Watch-CaddyBind.ps1"]) {
      assert.ok(checklist.includes(script), `the checklist tells the operator to use ${script}`);
    }
    // The zip holds one top-level folder (tar -C out <name>): the checklist says to move its contents into the
    // service folder, under the name the package gets, and how to upgrade without touching the operator's files.
    assert.equal(packageName("<버전>", "x64"), "46hz-<버전>-windows-x64");
    assert.ok(checklist.includes("46hz-<버전>-windows-x64\\*"), "the checklist copies the top folder's contents");
    assert.ok(checklist.includes("### 업그레이드"), "the checklist has an upgrade procedure");
    assert.ok(/덮어쓰지 않아요/.test(checklist), "the upgrade keeps hz-server.env, settings.toml and data");
  });

  it("tells the operator how to move an embedded database to PostgreSQL", () => {
    // `hz-server transfer` ships inside hz-server.exe; the checklist and the service template, both in the zip, are
    // where the operator on the server PC finds the order. This pins what must survive an edit: dry run first, the
    // service stopped, only the engine switched, the nightly backup replaced, an end date for the old file, and no
    // connection URL on a command line.
    const targets = REPO_FILES.map(([, target]) => target);
    assert.ok(targets.includes("hz-server.env.example"), "the service template ships with the package");
    const template = readFileSync(join(REPO_ROOT, "hz-server.env.example"), "utf8");
    assert.match(template, /^# .*hz-server\.exe transfer/m, "the service template points at the transfer");
    const checklist = readFileSync(join(REPO_ROOT, "deploy/windows/CHECKLIST.md"), "utf8");
    const start = checklist.indexOf("### PostgreSQL로 옮기기");
    assert.notEqual(start, -1, "the checklist has the move to PostgreSQL");
    const section = checklist.slice(start, checklist.indexOf("\n## ", start));
    const steps = [
      "hz-server.exe transfer --dry-run --env-file",
      "hz-server.exe service stop",
      "hz-server.exe transfer --env-file",
      '{"HZ_DB_ENGINE": "postgres"}',
      "hz-server.exe service start"
    ];
    const order = steps.map((step) => section.indexOf(step));
    assert.ok(order.every((at) => at !== -1), `every step is in the section: ${order.join(", ")}`);
    assert.deepEqual(order, [...order].sort((a, b) => a - b), "dry run, stop, transfer, switch the engine, start");
    for (const kept of ["HZ_MIGRATION_CODE_PEPPER", "HZ_SESSION_SECRET", "HZ_SETTINGS_ENCRYPTION_KEY", "HZ_WEBAUTHN_RP_ID"]) {
      assert.ok(section.includes(kept), `the section says ${kept} stays as it is`);
    }
    assert.ok(section.includes("pg_dump") && section.includes("Backup-Hz46.ps1"), "the nightly backup is replaced");
    assert.ok(section.includes("46hz.db-wal") && section.includes("backupRetentionDays"), "the old file gets an end date");
    assert.ok(
      section.includes("log_error_verbosity = terse") && section.includes("log_statement") && section.includes("icacls"),
      "the checklist hardens PostgreSQL logging and data/log folder permissions"
    );
    assert.ok(section.includes("개인정보 처리방침"), "the checklist mentions updating the privacy policy for external/overseas PostgreSQL");
    assert.ok(
      section.includes("it is not known whether the copy was committed"),
      "the checklist distinguishes COMMIT failures from pre-commit refusals"
    );
    assert.ok(section.includes("SOURCE_UNCHANGED"), "the checklist explains why the manager app is closed");
    assert.doesNotMatch(section, /hz-server\.exe[^\n]*postgres(ql)?:\/\//, "no command line carries the connection URL");
  });

  it("keeps the PowerShell scripts readable by Windows PowerShell 5.1", () => {
    // Windows PowerShell 5.1 reads a script without a byte order mark in the ANSI code page, so anything but ASCII
    // (a Korean word, a typographic dash) would arrive garbled on a fresh Windows Server.
    const scripts = REPO_FILES.filter(([source]) => source.endsWith(".ps1"));
    assert.ok(scripts.length >= 3);
    for (const [source] of scripts) {
      const text = readFileSync(join(REPO_ROOT, source), "utf8");
      const offending = [...text].findIndex((ch) => ch.charCodeAt(0) > 0x7e || (ch.charCodeAt(0) < 0x20 && !"\t\n\r".includes(ch)));
      assert.equal(offending, -1, `${source} has a non-ASCII or control character at index ${offending}`);
    }
  });

  it("prunes only the names hz-server backup writes", () => {
    for (const name of ["46hz-backup-20261116T013000Z.db", "46hz-backup-20000101T000000Z.db"]) assert.match(name, BACKUP_FILE);
    for (const name of [
      "46hz-backup-20261116T013000Z.db.sha256",
      "46hz-backup-20261116T013000Z.db-wal",
      "46hz-backup-20261116T0130Z.db",
      "old-46hz-backup-20261116T013000Z.db",
      "46hz.db"
    ]) {
      assert.doesNotMatch(name, BACKUP_FILE);
    }
    // The script and the Rust side agree on the name (hz_storage::backup).
    const storage = readFileSync(join(REPO_ROOT, "crates/hz-storage/src/backup.rs"), "utf8");
    assert.match(storage, /BACKUP_FILE_PREFIX: &str = "46hz-backup-";/);
    assert.match(storage, /BACKUP_FILE_EXTENSION: &str = "\.db";/);
    assert.match(storage, /CHECKSUM_FILE_EXTENSION: &str = "\.sha256";/);
    assert.match(storage, /%Y%m%dT%H%M%SZ/);
    const script = readFileSync(join(REPO_ROOT, "scripts/windows/Backup-Hz46.ps1"), "utf8");
    assert.ok(script.includes(String.raw`'^46hz-backup-(\d{8}T\d{6})Z\.db(\.sha256)?$'`), "Backup-Hz46.ps1 prunes the same names");
    assert.ok(script.includes("--json"), "Backup-Hz46.ps1 reads the JSON report");
  });

  it("publishes the server manager for the package's architecture into mgr", () => {
    assert.deepEqual(managerRuntime("aarch64-pc-windows-gnullvm"), { rid: "win-arm64", platform: "ARM64" });
    assert.deepEqual(managerRuntime("x86_64-pc-windows-gnullvm"), { rid: "win-x64", platform: "x64" });
    assert.deepEqual(managerRuntime("x86_64-pc-windows-msvc"), { rid: "win-x64", platform: "x64" });
    assert.throws(() => managerRuntime("i686-pc-windows-gnullvm"));

    const out = join("C:", "pkg", "46hz-1.0.0-windows-x64", MANAGER_DIR);
    const args = managerPublishArgs(managerRuntime("x86_64-pc-windows-gnullvm"), out);
    assert.equal(args[0], "publish");
    assert.equal(args[1], MANAGER_PROJECT);
    const value = (flag: string) => args[args.indexOf(flag) + 1];
    assert.equal(value("-c"), "Release");
    assert.equal(value("-r"), "win-x64");
    assert.equal(value("--self-contained"), "true");
    assert.equal(value("-o"), out);
    assert.ok(args.includes("-p:Platform=x64"));
    // The single-file question is open: the manager ships as a folder until it is tried on Windows Server.
    assert.ok(args.includes("-p:PublishSingleFile=false"));
    assert.ok(existsSync(join(REPO_ROOT, MANAGER_PROJECT)), MANAGER_PROJECT);
    assert.ok(MANAGER_REQUIRED_FILES.includes(MANAGER_EXE));
    assert.ok(MANAGER_REQUIRED_FILES.includes("Hz46.Mgr.pri"), "the resource index holds the compiled XAML and the strings");
  });

  it("keeps the manager project self-contained, unpackaged and elevated", () => {
    const project = readFileSync(join(REPO_ROOT, MANAGER_PROJECT), "utf8");
    for (const setting of [
      "<SelfContained>true</SelfContained>",
      "<WindowsAppSDKSelfContained>true</WindowsAppSDKSelfContained>",
      "<WindowsPackageType>None</WindowsPackageType>",
      "<EnableMsixTooling>true</EnableMsixTooling>",
      "<AssemblyName>Hz46.Mgr</AssemblyName>"
    ]) {
      assert.ok(project.includes(setting), `${MANAGER_PROJECT} has ${setting}`);
    }
    const manifest = readFileSync(join(REPO_ROOT, "apps/native/mgr/app.manifest"), "utf8");
    assert.match(manifest, /requestedExecutionLevel level="requireAdministrator"/);
    // The manager finds the programs one folder up when it sits in mgr\ (Core/Cli/ToolLocator.cs).
    const locator = readFileSync(join(REPO_ROOT, "apps/native/mgr/Core/Cli/ToolLocator.cs"), "utf8");
    assert.match(locator, /one folder up/);
  });

  it("starts the manager from a launcher at the top of the package", () => {
    const launcher = managerLauncher();
    assert.equal(MANAGER_LAUNCHER, "Hz46.Mgr.cmd");
    assert.ok(launcher.endsWith("\r\n"));
    assert.ok(!/(^|[^\r])\n/.test(launcher), "CRLF line endings only");
    assert.ok([...launcher].every((ch) => ch.charCodeAt(0) <= 0x7e), "ASCII only");
    assert.match(launcher, /^@echo off\r\n/);
    // `start` goes through the shell, so Windows asks for the administrator rights the manifest requires.
    assert.ok(launcher.includes(`start "" "%~dp0${MANAGER_DIR}\\${MANAGER_EXE}" %*`));
    assert.ok(![...BINARIES, ...REPO_FILES.map(([, target]) => target)].includes(MANAGER_LAUNCHER), "no name clash at the top");
  });

  it("lists the published files for SHA256SUMS and finds a publish that is not complete", () => {
    const dir = mkdtempSync(join(tmpdir(), "46hz-package-test-"));
    try {
      mkdirSync(join(dir, "Microsoft.UI.Xaml", "Assets"), { recursive: true });
      writeFileSync(join(dir, MANAGER_EXE), "exe");
      writeFileSync(join(dir, "Hz46.Mgr.dll"), "dll");
      writeFileSync(join(dir, "Microsoft.UI.Xaml", "Assets", "NoiseAsset_256x256_PNG.png"), "png");
      assert.deepEqual(listFiles(dir), ["Hz46.Mgr.dll", MANAGER_EXE, "Microsoft.UI.Xaml/Assets/NoiseAsset_256x256_PNG.png"]);
      assert.deepEqual(missingManagerFiles(dir), ["Hz46.Mgr.pri"]);
      writeFileSync(join(dir, "Hz46.Mgr.pri"), "pri");
      assert.deepEqual(missingManagerFiles(dir), []);
      assert.deepEqual(missingManagerFiles(join(dir, "nowhere")), [...MANAGER_REQUIRED_FILES]);
      assert.equal(sumLine("cd".repeat(32), `${MANAGER_DIR}/${MANAGER_EXE}`), `${"cd".repeat(32)}  mgr/Hz46.Mgr.exe`);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("runs the backup smoke test in a clean environment", () => {
    assert.equal(windowsPowerShell("C:\\Windows"), join("C:\\Windows", "System32", "WindowsPowerShell", "v1.0", "powershell.exe"));
    const env = backupScriptEnv(
      {
        Path: "C:\\bin",
        SystemRoot: "C:\\Windows",
        HZ_DB_ENGINE: "postgres",
        hz_session_secret: "secret",
        DATABASE_URL: "postgres://x",
        PSModulePath: "C:\\Program Files\\PowerShell\\7\\Modules",
        TEMP: "C:\\Temp",
        EMPTY: undefined
      },
      { PATH: "C:\\other", HZ_ENV: "development", HZ_DB_ENGINE: "embedded", HZ_DATABASE_PATH: "C:\\work\\data\\46hz.db" }
    );
    assert.deepEqual(env, {
      SystemRoot: "C:\\Windows",
      TEMP: "C:\\Temp",
      PATH: "C:\\other",
      HZ_ENV: "development",
      HZ_DB_ENGINE: "embedded",
      HZ_DATABASE_PATH: "C:\\work\\data\\46hz.db"
    });
  });
});

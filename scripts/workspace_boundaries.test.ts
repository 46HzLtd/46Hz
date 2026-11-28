// Keeps the representative's unsealer out of everything that ships with the server: node --test scripts/workspace_boundaries.test.ts
//
// crates/hz-unseal is the only program of 46Hz that accepts, unlocks or makes a secret key or decrypts a seal
// (AGENTS.md, "Origin seal"). It is a bin-only workspace member that nothing depends on: never a dependency of
// another crate, never in [workspace.dependencies], never built into the container images or the Linux tarballs
// (the server zip has its own guard in scripts/package_windows.test.ts). This test reads the manifests and build
// files as text, so it needs no cargo and runs on the contracts runner too.
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path: string): string => readFileSync(join(REPO_ROOT, path), "utf8");

const UNSEALER = "hz-unseal";
/** A crate name as Cargo matches it (`-` and `_` are the same name). */
const UNSEALER_NAME = /^hz[-_]unseal$/;
/** The unsealer's name anywhere in a value (a renamed package, a path). */
const UNSEALER_TEXT = /hz[-_]unseal/;

/** One dependency a manifest declares: the table it sits in, its key, and the text of its value. */
export interface DeclaredDependency {
  table: string;
  name: string;
  value: string;
}

/** The text of a TOML line without its comment (a `#` outside a string). */
export function stripTomlComment(line: string): string {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i]!;
    if (quote !== null) {
      if (ch === "\\" && quote === '"') i += 1;
      else if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") {
      quote = ch;
    } else if (ch === "#") {
      return line.slice(0, i);
    }
  }
  return line;
}

/** `true` for a table that lists dependencies: `[dependencies]`, `[dev-dependencies]`, `[target.'cfg(..)'.build-dependencies]`, `[workspace.dependencies]`. */
function isDependencyTable(table: string): boolean {
  return /(^|\.)(dev-|build-)?dependencies$/.test(table);
}

/**
 * Every dependency a Cargo manifest declares, in the shapes Cargo accepts: `name = ...` and `name.workspace = true`
 * lines in a dependency table, and `[dependencies.name]` tables (their keys become the value). Comments are left out,
 * so a description or a comment may name a crate without declaring it.
 */
export function declaredDependencies(manifest: string): DeclaredDependency[] {
  const found: DeclaredDependency[] = [];
  let table = "";
  let dependencyTable: DeclaredDependency | null = null;
  for (const raw of manifest.split(/\r?\n/)) {
    const line = stripTomlComment(raw).trim();
    if (line === "") continue;
    const header = /^\[\[?([^\]]+)\]\]?$/.exec(line);
    if (header) {
      table = header[1]!.replace(/\s+/g, "");
      dependencyTable = null;
      // [dependencies.hz-unseal], [target.'cfg(windows)'.dependencies.hz-unseal]
      const named = /^(.*(?:^|\.)(?:dev-|build-)?dependencies)\.("?)([^".]+)\2$/.exec(table);
      if (named) {
        dependencyTable = { table: named[1]!, name: named[3]!, value: "" };
        found.push(dependencyTable);
      }
      continue;
    }
    if (dependencyTable !== null) {
      dependencyTable.value += `${line}\n`;
      continue;
    }
    if (!isDependencyTable(table)) continue;
    const entry = /^("?)([A-Za-z0-9_-]+)\1\s*(?:\.\s*[A-Za-z0-9_-]+\s*)?=\s*(.*)$/.exec(line);
    if (entry) found.push({ table, name: entry[2]!, value: entry[3]! });
  }
  return found;
}

/** The dependencies of `manifest` that are the unsealer: by name, by a renamed `package`, or by a `path` to it. */
export function unsealerDependencies(manifest: string): DeclaredDependency[] {
  return declaredDependencies(manifest).filter((dep) => UNSEALER_NAME.test(dep.name) || UNSEALER_TEXT.test(dep.value));
}

/** The workspace members listed in the root manifest's `[workspace] members`. */
export function workspaceMembers(rootManifest: string): string[] {
  const text = rootManifest
    .split(/\r?\n/)
    .map((line) => stripTomlComment(line))
    .join("\n");
  const members = /^\s*members\s*=\s*\[([\s\S]*?)\]/m.exec(text);
  if (members === null) return [];
  return [...members[1]!.matchAll(/"([^"]+)"/g)].map((match) => match[1]!);
}

/** Lines of a Dockerfile or shell script that are not whole-line comments. */
function activeLines(text: string): string[] {
  return text.split(/\r?\n/).filter((line) => !/^\s*#/.test(line));
}

const crateManifests = (): string[] =>
  readdirSync(join(REPO_ROOT, "crates"), { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && existsSync(join(REPO_ROOT, "crates", entry.name, "Cargo.toml")))
    .map((entry) => `crates/${entry.name}/Cargo.toml`);

describe("workspace boundaries: the unsealer ships with nothing", () => {
  it("reads dependencies the way Cargo declares them, comments and descriptions left out", () => {
    const manifest = [
      "[package]",
      'name = "hz-example"',
      'description = "checks keys; opening is the offline hz-unseal\'s job" # hz-unseal',
      "",
      "[dependencies]",
      "hz-seal.workspace = true",
      '# hz-unseal = { path = "../hz-unseal" }',
      'tokio = { version = "1", features = ["full"] } # not hz-unseal',
      "",
      "[target.'cfg(windows)'.dev-dependencies]",
      'opener = { package = "hz-unseal", path = "../hz-unseal" }',
      "",
      "[build-dependencies.hz_unseal]",
      'path = "../hz-unseal"',
      "",
      "[features]",
      'hz-unseal = []'
    ].join("\n");
    assert.deepEqual(
      declaredDependencies(manifest).map((dep) => `${dep.table}:${dep.name}`),
      ["dependencies:hz-seal", "dependencies:tokio", "target.'cfg(windows)'.dev-dependencies:opener", "build-dependencies:hz_unseal"]
    );
    assert.deepEqual(
      unsealerDependencies(manifest).map((dep) => dep.name),
      ["opener", "hz_unseal"],
      "a renamed package, a path and the underscore spelling all count"
    );
    assert.deepEqual(unsealerDependencies('[package]\nname = "x"\ndescription = "hz-unseal opens"\n'), []);
    assert.equal(stripTomlComment('a = "#not a comment" # comment'), 'a = "#not a comment" ');
  });

  it("no crate but the unsealer itself depends on it", () => {
    const manifests = crateManifests();
    assert.ok(manifests.includes("crates/hz-unseal/Cargo.toml"), "crates/hz-unseal is a crate of the workspace");
    assert.ok(manifests.length >= 9, `found the workspace's crates: ${manifests.join(", ")}`);
    for (const manifest of manifests) {
      if (manifest === "crates/hz-unseal/Cargo.toml") continue;
      assert.deepEqual(unsealerDependencies(read(manifest)), [], `${manifest} must not depend on ${UNSEALER}`);
    }
  });

  it("the root manifest lists it as a member but never in [workspace.dependencies]", () => {
    const root = read("Cargo.toml");
    // A member under crates/: the images copy crates/ whole, and Cargo needs every member's manifest to build -p hz-server.
    assert.ok(workspaceMembers(root).includes("crates/hz-unseal"), "crates/hz-unseal is a workspace member");
    const workspaceDeps = declaredDependencies(root).filter((dep) => dep.table === "workspace.dependencies");
    assert.ok(workspaceDeps.some((dep) => dep.name === "hz-seal"), "the workspace dependencies were read");
    assert.deepEqual(
      workspaceDeps.filter((dep) => UNSEALER_NAME.test(dep.name) || UNSEALER_TEXT.test(dep.value)),
      [],
      "nothing can `workspace = true` the unsealer"
    );
    assert.deepEqual(unsealerDependencies(root), [], "the root manifest declares no dependency on the unsealer");
  });

  it("the unsealer is bin-only, so no crate can link its decryption or key code", () => {
    assert.ok(!existsSync(join(REPO_ROOT, "crates/hz-unseal/src/lib.rs")), "crates/hz-unseal has no src/lib.rs");
    const manifest = read("crates/hz-unseal/Cargo.toml")
      .split(/\r?\n/)
      .map((line) => stripTomlComment(line).trim());
    assert.ok(!manifest.includes("[lib]"), "crates/hz-unseal declares no [lib] target");
    assert.ok(manifest.includes("[[bin]]"), "crates/hz-unseal declares its binary");
    assert.ok(manifest.includes('name = "hz-unseal"'), "the package and the binary are named hz-unseal");
    assert.ok(existsSync(join(REPO_ROOT, "crates/hz-unseal/src/main.rs")), "crates/hz-unseal/src/main.rs exists");
  });

  it("the container images and the Linux tarballs build only hz-server and hz-indexer", () => {
    const files = [
      ...readdirSync(join(REPO_ROOT, "docker"))
        .filter((name) => name.startsWith("Dockerfile."))
        .map((name) => `docker/${name}`),
      "scripts/ci/build-linux-binaries.sh"
    ];
    assert.ok(files.includes("docker/Dockerfile.server") && files.includes("docker/Dockerfile.indexer"), files.join(", "));
    let builds = 0;
    for (const file of files) {
      const lines = activeLines(read(file));
      for (const line of lines) {
        assert.doesNotMatch(line, UNSEALER_TEXT, `${file} must not name ${UNSEALER}: ${line.trim()}`);
        // A cargo command (`cargo build`, `RUN cargo ...`, `&& cargo ...`), not a progress line that names one.
        if (!/^\s*(?:RUN\s+)?(?:&&\s*)?cargo\s+(build|install)\b/.test(line)) continue;
        builds += 1;
        // One named package per build, and never a build of the whole workspace (which would include hz-unseal).
        assert.match(line, /\s-p\s+hz-(server|indexer)\b/, `${file} builds a named server package: ${line.trim()}`);
        assert.doesNotMatch(line, /\s--(workspace|all|bins)\b/, `${file} never builds the whole workspace: ${line.trim()}`);
      }
    }
    assert.ok(builds >= 4, `found the image and tarball builds (${builds})`);
  });

  it("the image build context keeps the unsealer's crate, so Cargo finds every member", () => {
    const ignored = activeLines(read(".dockerignore")).map((line) => line.trim());
    for (const line of ignored) {
      assert.doesNotMatch(line, UNSEALER_TEXT, `.dockerignore must not drop ${UNSEALER}: ${line}`);
      assert.ok(!/^\/?crates\/?(\*\*?)?$/.test(line), `.dockerignore must keep crates/: ${line}`);
    }
  });

  it("pure post-quantum v4 removes rPGP (pgp) completely and keeps argon2 out of server crates", () => {
    const lock = read("Cargo.lock");
    assert.doesNotMatch(lock, /^name = "pgp"$/m, "Cargo.lock must not contain legacy rPGP (pgp)");
    for (const manifest of ["crates/hz-seal/Cargo.toml", "crates/hz-server/Cargo.toml"]) {
      const deps = declaredDependencies(read(manifest)).filter((dep) => dep.table === "dependencies");
      assert.deepEqual(
        deps.filter((dep) => dep.name === "argon2" || dep.name === "pgp"),
        [],
        `${manifest} must not declare argon2 or pgp in [dependencies]`
      );
    }
  });
});

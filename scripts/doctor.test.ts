// The environment check (npm run doctor): version parsing, the repository's own pins and the verdicts.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, it } from "node:test";

import { REPO_ROOT, compareVersions, failed, judge, nodeEngineAllows, parseVersion, render } from "./doctor.ts";

describe("doctor", () => {
  it("reads the first version in a tool's output", () => {
    assert.deepEqual(parseVersion("rustc 1.99.0 (b940084d7 2026-09-28)"), [1, 99, 0]);
    assert.deepEqual(parseVersion("v26.12.1"), [26, 12, 1]);
    assert.deepEqual(parseVersion('openjdk version "21.0.4" 2026-07-16 LTS'), [21, 0, 4]);
    assert.deepEqual(parseVersion("Docker version 29.1, build abc"), [29, 1, 0]);
    assert.equal(parseVersion("command not found"), null);
  });

  it("orders versions", () => {
    assert.equal(compareVersions([1, 2, 3], [1, 2, 3]), 0);
    assert.equal(compareVersions([1, 10, 0], [1, 9, 9]), 1);
    assert.equal(compareVersions([11, 0, 100], [11, 0, 200]), -1);
  });

  it("understands the node range package.json really uses", () => {
    const range = JSON.parse(readFileSync(join(REPO_ROOT, "package.json"), "utf8")).engines.node;
    assert.ok(nodeEngineAllows(range, [24, 3, 0]));
    assert.ok(nodeEngineAllows(range, [26, 0, 0]));
    assert.ok(!nodeEngineAllows(range, [25, 9, 0]));
    assert.ok(!nodeEngineAllows(range, [22, 12, 0]));
  });

  it("fails only on required tools", () => {
    const atLeast21 = (v: [number, number, number]) => v[0] >= 21;
    const missing = judge("rustc", true, null, "stable", () => true);
    const old = judge("java", true, 'openjdk version "17.0.1"', "21 or newer", atLeast21);
    const optional = judge("psql", false, null, "PostgreSQL tests", () => true);
    const fine = judge("java", true, 'openjdk version "21.0.4"', "21 or newer", atLeast21);
    assert.equal(missing.status, "missing");
    assert.equal(old.status, "old");
    assert.equal(optional.status, "warn");
    assert.equal(fine.status, "ok");
    assert.ok(failed([fine, missing]));
    assert.ok(failed([old]));
    assert.ok(!failed([fine, optional]));
    assert.match(render([fine, optional]), /^ok {6}java {2}21\.0\.4\nwarn {4}psql {2}not found {2}\(needs: PostgreSQL tests\)$/);
  });
});

// The project's agent skills: .claude/skills mirrors .agents/skills (npm run skills:sync) and every skill has the
// frontmatter agents read (name matching its folder, a description).

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";

import { REPO_ROOT, mirrorDrift, mirroredSkills, syncMirror } from "./sync-agent-skills.ts";

describe("agent skills", () => {
  it("the .claude mirror is in step with .agents/skills", () => {
    assert.deepEqual(mirrorDrift(), [], "run npm run skills:sync");
  });

  it("every mirrored skill names itself and says when to use it", () => {
    const skills = mirroredSkills();
    for (const expected of ["46hz-add-api-route", "46hz-add-locale-key", "46hz-add-migration", "46hz-release", "46hz-windows-shell"]) {
      assert.ok(skills.includes(expected), expected);
    }
    for (const skill of skills) {
      const text = readFileSync(join(REPO_ROOT, ".agents", "skills", skill, "SKILL.md"), "utf8");
      const front = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text);
      assert.ok(front, `${skill}: frontmatter`);
      assert.match(front[1], new RegExp(`^name: ${skill}$`, "m"), `${skill}: name`);
      assert.match(front[1], /^description: \S/m, `${skill}: description`);
    }
  });

  it("finds, copies and removes drift in a scratch tree", () => {
    const root = mkdtempSync(join(tmpdir(), "hz46-skills-"));
    try {
      mkdirSync(join(root, ".agents", "skills", "46hz-demo", "refs"), { recursive: true });
      mkdirSync(join(root, ".agents", "skills", "third-party"), { recursive: true });
      writeFileSync(join(root, ".agents", "skills", "46hz-demo", "SKILL.md"), "a");
      writeFileSync(join(root, ".agents", "skills", "46hz-demo", "refs", "x.md"), "b");
      writeFileSync(join(root, ".agents", "skills", "third-party", "SKILL.md"), "c");
      assert.deepEqual(mirroredSkills(root), ["46hz-demo"]);
      assert.equal(mirrorDrift(root).length, 2);
      assert.deepEqual(syncMirror(root), ["46hz-demo"]);
      assert.deepEqual(mirrorDrift(root), []);
      writeFileSync(join(root, ".claude", "skills", "46hz-demo", "stale.md"), "d");
      writeFileSync(join(root, ".claude", "skills", "46hz-demo", "SKILL.md"), "changed");
      assert.deepEqual(mirrorDrift(root).map((line) => line.split(" ")[0]).sort(), ["differs", "extra"]);
      syncMirror(root);
      assert.deepEqual(mirrorDrift(root), []);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

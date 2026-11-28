// Mirrors the project's own agent skills from .agents/skills (the tool-neutral home, edited by hand) to .claude/skills
// (where Claude Code looks), byte for byte (AGENTS.md section 6).
//
//   node scripts/sync-agent-skills.ts           copy every mirrored skill over its .claude copy
//   node scripts/sync-agent-skills.ts --check   exit 1 and list the differences instead of copying
//
// Mirrored skills: every .agents/skills/46hz-* folder. Those are the only skills the repository tracks: a skill a
// skills manager installs from elsewhere, or a maintainer's private one, stays on the machine (.gitignore) and is
// left alone. Pure helpers are exported for scripts/agent-skills.test.ts. Zero dependencies (Node >= 24 runs this
// file directly).

import { cpSync, existsSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const SOURCE = join(".agents", "skills");
const MIRROR = join(".claude", "skills");

/** Skill folder names under .agents/skills that are mirrored. */
export function mirroredSkills(root: string = REPO_ROOT): string[] {
  const source = join(root, SOURCE);
  if (!existsSync(source)) return [];
  return readdirSync(source, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && entry.name.startsWith("46hz-"))
    .map((entry) => entry.name)
    .sort();
}

function files(dir: string): string[] {
  if (!existsSync(dir)) return [];
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...files(path));
    else if (entry.isFile()) out.push(path);
  }
  return out;
}

/** Differences between each mirrored skill and its .claude copy (empty when in step). */
export function mirrorDrift(root: string = REPO_ROOT): string[] {
  const drift: string[] = [];
  for (const skill of mirroredSkills(root)) {
    const from = join(root, SOURCE, skill);
    const to = join(root, MIRROR, skill);
    const wanted = new Set(files(from).map((f) => relative(from, f)));
    const present = new Set(files(to).map((f) => relative(to, f)));
    for (const file of wanted) {
      const target = join(to, file);
      if (!present.has(file)) drift.push(`missing ${relative(root, target)}`);
      else if (!readFileSync(join(from, file)).equals(readFileSync(target))) drift.push(`differs ${relative(root, target)}`);
    }
    for (const file of present) {
      if (!wanted.has(file)) drift.push(`extra ${relative(root, join(to, file))}`);
    }
  }
  return drift;
}

/** Replaces each mirrored skill's .claude copy with the .agents original. */
export function syncMirror(root: string = REPO_ROOT): string[] {
  const synced: string[] = [];
  for (const skill of mirroredSkills(root)) {
    const from = join(root, SOURCE, skill);
    const to = join(root, MIRROR, skill);
    if (existsSync(to) && statSync(to).isDirectory()) rmSync(to, { recursive: true, force: true });
    cpSync(from, to, { recursive: true });
    synced.push(skill);
  }
  return synced;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.includes("--check")) {
    const drift = mirrorDrift();
    if (drift.length > 0) {
      console.error("[skills] .claude/skills is out of step with .agents/skills (run npm run skills:sync):");
      for (const line of drift) console.error(`  ${line}`);
      process.exit(1);
    }
    console.log("[skills] .claude/skills matches .agents/skills");
  } else {
    for (const skill of syncMirror()) console.log(`[skills] mirrored ${skill}`);
  }
}

// The crisis word lists exist twice: hz-ai screens every letter with them, and the native apps show the same result
// before the letter is sent. The shared vectors (shared/fixtures/offline-safety-vectors.json) check sentences; this test
// checks that no single pattern was changed on one side only.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { test } from "node:test";

const root = path.resolve(import.meta.dirname, "..");
const read = (file: string) => readFileSync(path.join(root, file), "utf8").replaceAll("\r\n", "\n");

const LISTS = [
  ["CRISIS", "Crisis"],
  ["DANGER", "Danger"],
  ["THREAT", "Threat"],
  ["SUFFERING", "Suffering"],
  ["VIOLENCE", "Violence"],
  ["REMORSE", "Remorse"],
  ["FIGURE", "Figure"]
] as const;

/** `source` + `ignoreCase` of every entry between `start` and the closing line of the list. */
function patterns(text: string, start: string, end: string, entry: RegExp): string[] {
  const from = text.indexOf(start);
  assert.notEqual(from, -1, `"${start}" is missing`);
  const body = text.slice(from + start.length, text.indexOf(end, from));
  return [...body.matchAll(entry)].map((match) => `${match[2]} ${match[1]}`);
}

test("hz-ai and the native apps carry the same crisis word lists", () => {
  const rust = read("crates/hz-ai/src/offline/lexicon.rs");
  const native = read("apps/native/core/Safety/CrisisLexicon.cs");
  for (const [rustName, nativeName] of LISTS) {
    const ours = patterns(rust, `const ${rustName}: &[Pattern] = &[`, "\n];", /r"([^"]*)",\s*(true|false)/g);
    const theirs = patterns(native, `(string Source, bool IgnoreCase)[] ${nativeName} =`, "\n    ];", /@"([^"]*)",\s*(true|false)/g);
    assert.ok(ours.length >= 3, `${rustName}: only ${ours.length} patterns were read`);
    assert.deepEqual(theirs, ours, `${nativeName} in CrisisLexicon.cs differs from ${rustName} in lexicon.rs`);
  }
});

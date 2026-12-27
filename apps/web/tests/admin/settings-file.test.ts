import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import type { SystemSettings } from "@/lib/api/types.gen";
import { NAMED_WHEN_CHANGED, SETTINGS_FILE_NAMES, settingsFile } from "@/lib/settings-file";
import { SETTINGS } from "./settings-fixtures";

/** `table.key` of every value in a TOML text of plain tables. */
function namesIn(text: string): string[] {
  let table = "";
  const names: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    const head = /^\[([a-z0-9_.]+)\]/.exec(line);
    if (head) table = head[1];
    const key = /^([a-z_]+)\s*=/.exec(line);
    if (key) names.push(`${table}.${key[1]}`);
  }
  return names;
}

describe("the settings page's draft as a settings.toml", () => {
  // `repository_settings_toml_names_every_setting` (crates/hz-core/src/settings.rs) holds the file of the repository to
  // the names the server takes, and leaves out the same ones.
  it("uses the names of the file the server reads", () => {
    const repository = namesIn(readFileSync(join(import.meta.dirname, "../../../../settings.toml"), "utf8"));
    expect(repository.length).toBeGreaterThan(60);
    const whenChanged = [...NAMED_WHEN_CHANGED].map((setting) => SETTINGS_FILE_NAMES[setting]);
    expect(Object.values(SETTINGS_FILE_NAMES).sort()).toEqual([...repository, ...whenChanged].sort());
    expect(namesIn(settingsFile(SETTINGS, SETTINGS)).sort()).toEqual(repository.sort());
  });

  it("names what follows the release only when it was changed", () => {
    const changed: SystemSettings = { ...SETTINGS, brandVersion: "2.0.0", aiSystemPrompt: 'Say "yes".\nKindly.' };
    const file = settingsFile(changed, SETTINGS);
    expect(file).toContain('version = "2.0.0"');
    expect(file).toContain('system_prompt = "Say \\"yes\\".\\nKindly."');
    expect(settingsFile(SETTINGS, SETTINGS)).not.toMatch(/^(version|base_url|system_prompt|prompt_\w+) =/m);
  });

  it("has no place for the AI key", () => {
    expect(settingsFile({ ...SETTINGS, aiApiKey: "typed-key" }, SETTINGS)).not.toMatch(/typed-key|api_key/);
  });
});

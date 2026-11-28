import { describe, expect, it } from "vitest";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { dictionaries } from "@/locales";
import { localeOptions } from "@/lib/i18n";

const webRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

function sourceFiles(dir: string, found: string[] = []): string[] {
  if (!existsSync(dir)) return found;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) sourceFiles(path, found);
    else if (/\.(ts|tsx)$/.test(entry.name) && !entry.name.endsWith(".gen.ts")) found.push(path);
  }
  return found;
}

describe("locale parity", () => {
  it("the three generated dictionaries have identical key sets", () => {
    const ko = Object.keys(dictionaries.ko_KR).sort();
    expect(Object.keys(dictionaries.en_US).sort()).toEqual(ko);
    expect(Object.keys(dictionaries.zh_CN).sort()).toEqual(ko);
    expect(ko.length).toBeGreaterThan(800);
  });

  it("every literal t(\"…\") key used in app/, components/ and lib/ exists", () => {
    const files = ["app", "components", "lib"].flatMap((dir) => sourceFiles(join(webRoot, dir)));
    const missing: string[] = [];
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      for (const match of text.matchAll(/\bt\(\s*"([A-Za-z][\w-]*(?:\.[\w-]+)+)"/g)) {
        if (!(match[1] in dictionaries.ko_KR)) missing.push(`${relative(webRoot, file).split(sep).join("/")}: ${match[1]}`);
      }
    }
    expect(missing).toEqual([]);
  });

  it("locale options are endonyms from the catalog", () => {
    expect(localeOptions.map((option) => option.value)).toEqual(["ko_KR", "en_US", "zh_CN"]);
    expect(localeOptions.map((option) => option.label)).toEqual([
      dictionaries.ko_KR["common.langKo"],
      dictionaries.en_US["common.langEn"],
      dictionaries.zh_CN["common.langZh"]
    ]);
  });
});

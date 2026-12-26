// Tests for shared/scripts/sync-contracts.ts — run with `node --test shared/scripts/` (npm run test:contracts).
import { describe, test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, unlinkSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Hct, argbFromHex } from "@material/material-color-utilities";

import {
  CS_LOCALE_KEYS_RESERVED,
  CS_UNSEAL_RESERVED,
  ENDONYM_KEYS,
  LOCALE_IDS,
  UNSEAL_KEY_PREFIX,
  WEB_EXPORT_NAMES,
  buildCSharpIdentifierMap,
  buildUnsealIdentifierMap,
  canonicalLocaleJson,
  placeholdersOf,
  renderCSharpLocaleKeys,
  renderUnsealText,
  renderWebLocale,
  renderWinUiStrings,
  scanTopLevelKeys,
  toCSharpIdentifier,
  validateLocales
} from "./lib/locales.ts";
import type { LocaleMap } from "./lib/locales.ts";
import {
  CONTRAST_PAIRS,
  REQUIRED_COLOR_KEYS,
  WINUI_ACCENT_RAMP,
  WINUI_BRUSHES,
  WINUI_THEMES,
  collectTokens,
  composite,
  contrastRatio,
  measuredContrastPairs,
  cssValue,
  colorCssVar,
  parseColor,
  androidColorName,
  renderAndroidM3ColorsXml,
  renderMauiColorsXaml,
  renderTokensCss,
  renderWinUiTokensXaml,
  toCssHex,
  toCssHslChannels,
  toMauiHex,
  toXamlArgbHex,
  translucentColorNames,
  validateTokens,
  winUiAccentContrast,
  winUiAccentRamp,
  winUiColorKey
} from "./lib/tokens.ts";
import type { Color, TokenTree } from "./lib/tokens.ts";
import {
  assignTsNames,
  buildCompatBaseline,
  readApiDocument,
  readCompatBaseline,
  renderApiCSharp,
  renderApiTypeScript,
  renderCompatBaseline,
  validateApiDocument
} from "./lib/openapi.ts";
import type { ApiDocument, CompatBaseline } from "./lib/openapi.ts";
import { buildDefaultsFromSettings, parseToml, renderMauiBuildDefaults, renderWebConfigDefaults } from "./lib/settings.ts";
import type { BuildDefaults, TomlTable } from "./lib/settings.ts";
import { GENERATED_BY, pascalCase } from "./lib/text.ts";
import type { Issue } from "./lib/text.ts";
import { DEFAULT_ROOT, OPENAPI_MISSING_NOTE, OUTPUTS, PATHS, buildOutputs, compareWithDisk } from "./sync-contracts.ts";

const here = dirname(fileURLToPath(import.meta.url));
const fixtures = join(here, "__fixtures__");
const script = join(here, "sync-contracts.ts");

function readLocaleDir(dir: string): Array<{ id: string; text: string }> {
  return LOCALE_IDS.map((id) => ({ id, text: readFileSync(join(dir, `${id}.json`), "utf8") }));
}

function errorMessages(issues: Issue[]): string[] {
  return issues.filter((issue) => issue.severity === "error").map((issue) => `${issue.file}: ${issue.message}`);
}

function readJson<T>(path: string): T {
  return JSON.parse(readFileSync(path, "utf8")) as T;
}

/** Evaluates a generated apps/web/locales/*.ts object literal back into a key/value map. */
function evaluateWebLocale(source: string, exportName: string): LocaleMap {
  const body = source
    .split("\n")
    .filter((line) => !line.startsWith("//") && !line.startsWith("import "))
    .join("\n")
    .replace(`export const ${exportName}: Translations =`, "return");
  return new Function(body)() as LocaleMap;
}

function makeTempRoot(options: { openapi: boolean }): string {
  const root = mkdtempSync(join(tmpdir(), "hz-contracts-"));
  cpSync(join(DEFAULT_ROOT, "shared", "locales"), join(root, "shared", "locales"), { recursive: true });
  cpSync(join(DEFAULT_ROOT, "shared", "tokens"), join(root, "shared", "tokens"), { recursive: true });
  cpSync(join(DEFAULT_ROOT, PATHS.settings), join(root, PATHS.settings));
  if (options.openapi) {
    mkdirSync(join(root, "shared", "openapi"), { recursive: true });
    cpSync(join(fixtures, "openapi.fixture.json"), join(root, PATHS.openapi));
    writeFileSync(join(root, PATHS.compatBaseline), renderCompatBaseline(buildCompatBaseline(loadApi("openapi.fixture.json"))));
  }
  return root;
}

/**
 * openapi-compat.fixture.json as an older server sends it: the baseline does not list the properties added since
 * (NoteResponse pinned/mood/tags/words, its inline author's since, Note.editedAt, NoteCreated.at).
 */
const OLDER_SERVER_BASELINE: CompatBaseline = new Map([
  ["MoodUpdate", new Set(["mood"])],
  ["Note", new Set(["text"])],
  ["NoteCreated", new Set(["noteId"])],
  ["NoteResponse", new Set(["author", "createdAt", "id", "note"])],
  ["NoteResponse/properties/author", new Set(["handle"])],
  ["Problem", new Set(["code", "fields"])]
]);

function runCli(args: string[]): { status: number | null; output: string } {
  const result = spawnSync(process.execPath, [script, ...args], { encoding: "utf8" });
  return { status: result.status, output: `${result.stdout}\n${result.stderr}` };
}

function warningMessages(issues: Issue[]): string[] {
  return issues.filter((issue) => issue.severity === "warning").map((issue) => issue.message);
}

/** `text` as a RegExp source that matches it literally. */
function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function loadApi(fixture: string): ApiDocument {
  const issues: Issue[] = [];
  const api = readApiDocument(readFileSync(join(fixtures, fixture), "utf8"), issues);
  assert.ok(api, `${fixture} must parse`);
  assert.deepEqual(errorMessages(issues), []);
  return api;
}

/** Exported declaration names per TypeScript namespace; duplicates are compile errors (TS2300) that type stripping hides. */
function tsDeclarations(source: string): { types: string[]; values: string[] } {
  const types: string[] = [];
  const values: string[] = [];
  for (const match of source.matchAll(/^export (type|interface|const) ([A-Za-z_$][A-Za-z0-9_$]*)\b/gm)) {
    (match[1] === "const" ? values : types).push(match[2]);
  }
  return { types, values };
}

function duplicatesOf(names: string[]): string[] {
  return names.filter((name, index) => names.indexOf(name) !== index);
}

/** A .NET SDK >= 11 (net11.0, the target of Hz46.Core, is the probe target), or null to skip the C# compile tests. */
function findDotnet(): string | null {
  if (process.env.HZ_CONTRACTS_SKIP_DOTNET === "1") return null;
  const exe = process.platform === "win32" ? "dotnet.exe" : "dotnet";
  const candidates = [
    process.env.DOTNET_ROOT ? join(process.env.DOTNET_ROOT, exe) : "",
    join(homedir(), ".dotnet", exe),
    "dotnet"
  ];
  for (const candidate of candidates) {
    if (!candidate || (candidate !== "dotnet" && !existsSync(candidate))) continue;
    const probe = spawnSync(candidate, ["--list-sdks"], { encoding: "utf8" });
    if (probe.status !== 0) continue;
    const majors = [...probe.stdout.matchAll(/^(\d+)\./gm)].map((match) => Number(match[1]));
    if (majors.some((major) => major >= 11)) return candidate;
  }
  return null;
}

/** The `typescript` compiler of the web workspace when dependencies are installed, else null. */
function findTypeScriptCompiler(): string | null {
  for (const base of [join(DEFAULT_ROOT, "apps", "web"), DEFAULT_ROOT]) {
    const manifest = join(base, "node_modules", "typescript", "package.json");
    if (!existsSync(manifest)) continue;
    const bin = readJson<{ bin?: Record<string, string> }>(manifest).bin?.tsc;
    if (bin) return join(dirname(manifest), bin);
  }
  return null;
}

/** Builds and runs a throwaway net11.0 console project (warnings are errors); returns the combined output. */
function runCSharpProbe(dotnet: string, sources: Record<string, string>): { ok: boolean; output: string } {
  const dir = mkdtempSync(join(tmpdir(), "hz-contracts-cs-"));
  try {
    writeFileSync(
      join(dir, "Probe.csproj"),
      [
        '<Project Sdk="Microsoft.NET.Sdk">',
        "  <PropertyGroup>",
        "    <OutputType>Exe</OutputType>",
        "    <TargetFramework>net11.0</TargetFramework>",
        "    <Nullable>enable</Nullable>",
        "    <ImplicitUsings>disable</ImplicitUsings>",
        "    <TreatWarningsAsErrors>true</TreatWarningsAsErrors>",
        "    <GenerateDocumentationFile>true</GenerateDocumentationFile>",
        "    <NoWarn>CS1591</NoWarn>",
        "    <InvariantGlobalization>true</InvariantGlobalization>",
        "    <AssemblyName>Probe</AssemblyName>",
        "  </PropertyGroup>",
        "</Project>",
        ""
      ].join("\n")
    );
    for (const [name, content] of Object.entries(sources)) writeFileSync(join(dir, name), content);
    const env = {
      ...process.env,
      DOTNET_CLI_TELEMETRY_OPTOUT: "1",
      DOTNET_NOLOGO: "1",
      DOTNET_SKIP_FIRST_TIME_EXPERIENCE: "1",
      DOTNET_CLI_UI_LANGUAGE: "en",
      MSBUILDDISABLENODEREUSE: "1",
      ...(dotnet === "dotnet" ? {} : { DOTNET_ROOT: dirname(dotnet) })
    };
    const out = join(dir, "out");
    const build = spawnSync(
      dotnet,
      ["build", join(dir, "Probe.csproj"), "-c", "Release", "-o", out, "--nologo", "-v", "q", "--disable-build-servers"],
      { encoding: "utf8", env }
    );
    if (build.status !== 0) return { ok: false, output: `${build.stdout}\n${build.stderr}` };
    const run = spawnSync(dotnet, [join(out, "Probe.dll")], { encoding: "utf8", env });
    return { ok: run.status === 0, output: `${run.stdout}\n${run.stderr}` };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/**
 * Reorders everything in an OpenAPI document whose order carries no meaning: object keys (except `properties`,
 * whose order is the declared field order), `components.schemas` and `required` arrays.
 */
function permuteOpenApi(node: unknown, parentKey = ""): unknown {
  if (Array.isArray(node)) {
    const items = node.map((item) => permuteOpenApi(item));
    return parentKey === "required" ? items.reverse() : items;
  }
  if (node === null || typeof node !== "object") return node;
  const entries = Object.entries(node as Record<string, unknown>).map(([key, value]) => [key, permuteOpenApi(value, key)] as const);
  return Object.fromEntries(parentKey === "properties" ? entries : entries.reverse());
}

/** weight -> file of every localFont({ src, variable }) call in apps/web/app/layout.tsx, keyed by the variable. */
function webFontFaces(layout: string): Map<string, Record<string, string>> {
  const result = new Map<string, Record<string, string>>();
  for (const chunk of layout.split("localFont(").slice(1)) {
    const variable = /variable:\s*"(--[a-z0-9-]+)"/.exec(chunk);
    if (!variable) continue;
    const faces: Record<string, string> = {};
    for (const match of chunk.slice(0, variable.index).matchAll(/path:\s*"(?:[^"]*\/)?([^"/]+)"\s*,\s*weight:\s*"(\d+)"/g)) {
      faces[match[2]] = match[1];
    }
    result.set(variable[1], faces);
  }
  return result;
}

/** Every code point an OpenType font maps (its Windows Unicode cmap: format 12, else format 4). */
function fontCodePoints(path: string): Set<number> {
  const data = readFileSync(path);
  const tables = data.readUInt16BE(4);
  let cmap = -1;
  for (let i = 0; i < tables; i++) {
    const record = 12 + i * 16;
    if (data.toString("latin1", record, record + 4) === "cmap") cmap = data.readUInt32BE(record + 8);
  }
  if (cmap < 0) throw new Error(`${path}: no cmap table`);
  const subtables = data.readUInt16BE(cmap + 2);
  let best = -1;
  let bestFormat = 0;
  for (let i = 0; i < subtables; i++) {
    const entry = cmap + 4 + i * 8;
    const platform = data.readUInt16BE(entry);
    const encoding = data.readUInt16BE(entry + 2);
    const offset = cmap + data.readUInt32BE(entry + 4);
    const format = data.readUInt16BE(offset);
    if (platform === 3 && ((encoding === 10 && format === 12) || (encoding === 1 && format === 4 && bestFormat !== 12))) {
      best = offset;
      bestFormat = format;
    }
  }
  if (best < 0) throw new Error(`${path}: no Windows Unicode cmap subtable`);
  const points = new Set<number>();
  if (bestFormat === 12) {
    const groups = data.readUInt32BE(best + 12);
    for (let g = 0; g < groups; g++) {
      const start = data.readUInt32BE(best + 16 + g * 12);
      const end = data.readUInt32BE(best + 20 + g * 12);
      for (let cp = start; cp <= end; cp++) points.add(cp);
    }
  } else {
    const segments = data.readUInt16BE(best + 6) / 2;
    for (let s = 0; s < segments; s++) {
      const end = data.readUInt16BE(best + 14 + s * 2);
      const start = data.readUInt16BE(best + 16 + segments * 2 + s * 2);
      for (let cp = start; cp <= end && cp !== 0xffff; cp++) points.add(cp);
    }
  }
  return points;
}

/** Font stack as a list of family names (quotes removed) so `"Roboto"` and `Roboto` compare equal. */
function fontStack(value: string): string[] {
  return value.split(",").map((family) => family.trim().replace(/^"(.*)"$/, "$1"));
}

/**
 * Well-formedness problems of an XML document: unbalanced or crossed elements, unquoted attributes, stray angle
 * brackets, "--" inside a comment, more than one root element. Empty when the document is well-formed.
 */
function xmlProblems(xml: string): string[] {
  const problems: string[] = [];
  const open: string[] = [];
  let roots = 0;
  const markup = /<!--([\s\S]*?)-->|<\/([A-Za-z_][\w.:-]*)\s*>|<([A-Za-z_][\w.:-]*)((?:\s+[A-Za-z_][\w.:-]*="[^"<]*")*)\s*(\/?)>|[<>]/g;
  for (const match of xml.matchAll(markup)) {
    const [whole, comment, closing, opening, , selfClosing] = match;
    if (comment !== undefined) {
      if (comment.includes("--")) problems.push(`"--" inside a comment at ${match.index}`);
    } else if (closing !== undefined) {
      const top = open.pop();
      if (top !== closing) problems.push(`</${closing}> closes <${top ?? "nothing"}> at ${match.index}`);
    } else if (opening !== undefined) {
      if (open.length === 0) roots += 1;
      if (selfClosing !== "/") open.push(opening);
    } else {
      problems.push(`stray "${whole}" at ${match.index}`);
    }
  }
  if (open.length > 0) problems.push(`unclosed <${open.join("> <")}>`);
  if (roots !== 1) problems.push(`${roots} root elements`);
  return problems;
}

/** The body of the theme dictionary `key` of a rendered Tokens.g.xaml. */
function themeDictionary(xaml: string, key: string): string {
  const match = new RegExp(`<ResourceDictionary x:Key="${key}">([\\s\\S]*?)</ResourceDictionary>`).exec(xaml);
  assert.ok(match, `theme dictionary ${key}`);
  return match[1];
}

/** x:Key values in document order. */
function xamlKeys(fragment: string): string[] {
  return [...fragment.matchAll(/x:Key="([^"]*)"/g)].map((match) => match[1]);
}

/** Source files of apps/web (generated output and dependency/build folders excluded). */
function webSourceFiles(dir: string, found: string[] = []): string[] {
  if (!existsSync(dir)) return found;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (!["node_modules", ".next", "out", ".turbo", "coverage"].includes(entry.name)) webSourceFiles(join(dir, entry.name), found);
    } else if (/\.(css|scss|ts|tsx|mdx)$/.test(entry.name) && !entry.name.endsWith(".gen.css")) {
      found.push(join(dir, entry.name));
    }
  }
  return found;
}

// ---------------------------------------------------------------------------------------------

describe("locales", () => {
  test("the real shared/locales pass validation with full parity", () => {
    const result = validateLocales(readLocaleDir(join(DEFAULT_ROOT, "shared", "locales")));
    assert.deepEqual(errorMessages(result.issues), []);
    assert.ok(result.keys.length > 800, `expected 800+ keys, got ${result.keys.length}`);
    for (const id of LOCALE_IDS) assert.equal(Object.keys(result.maps.get(id) as LocaleMap).length, result.keys.length);
  });

  test("the invalid fixture reports every class of problem precisely", () => {
    const result = validateLocales(readLocaleDir(join(fixtures, "locales-invalid")));
    const errors = errorMessages(result.issues);
    const expected = [
      'shared/locales/en_US.json: missing key "common.greeting" (present in ko_KR, zh_CN)',
      'shared/locales/en_US.json: "common.empty": empty value',
      'shared/locales/ko_KR.json: "common.cancel": duplicate key',
      'shared/locales/ko_KR.json: keys not sorted (ordinal): "admin.title" must come before "common.greeting"',
      'shared/locales/zh_CN.json: "common.greeting": placeholders {user} differ from ko_KR {name}',
      'shared/locales/zh_CN.json: "common.total": placeholders {total} differ from ko_KR {count, total}'
    ];
    for (const message of expected) assert.ok(errors.includes(message), `missing error: ${message}\n${errors.join("\n")}`);
  });

  test("placeholder extraction is sorted and unique", () => {
    assert.deepEqual(placeholdersOf("{total}: {count} / {total} {not a placeholder}"), ["count", "total"]);
    assert.deepEqual(placeholdersOf("no placeholders"), []);
  });

  test("top-level key scanner sees duplicates JSON.parse would merge", () => {
    assert.deepEqual(scanTopLevelKeys('{"a": "{x}", "b": {"a": 1}, "a": "y"}'), ["a", "b", "a"]);
  });

  test("generated web locale round-trips to the JSON map", () => {
    const map = readJson<LocaleMap>(join(DEFAULT_ROOT, "shared", "locales", "ko_KR.json"));
    const source = renderWebLocale("ko_KR", "koKR", map);
    assert.ok(source.startsWith(`// ${GENERATED_BY}\n`));
    assert.match(source, /^import type \{ Translations \} from "@\/lib\/i18n\/types";$/m);
    assert.deepEqual(evaluateWebLocale(source, "koKR"), map);
  });

  test("error.* copy hardcodes no numbers (error bodies carry no parameters; caps and leases are settings)", () => {
    for (const id of LOCALE_IDS) {
      const map = readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale(id)));
      const offenders = Object.entries(map).filter(([key, value]) => key.startsWith("error.") && /[0-9]/.test(value));
      assert.deepEqual(offenders, [], `${id}: error copy must not contain digits`);
    }
  });

  test("Korean copy is in 해요체, and official texts are in 합니다체: the privacy policy, NAVER's font notice, the documents for an authority", () => {
    // AGENTS.md keeps the screens people use in the warm 해요체 and the privacy policy in formal 합니다체. Three sentences
    // named privacy.* stand on other screens. license.fontNotice* reproduce NAVER's official notice word for word.
    // disclosureDoc.* is not screen copy: hz-unseal writes these lines into the papers the representative hands to an
    // authority (the provision record, the request to limit use, the receipt), which are formal documents.
    const formal = /[가-힣](?:니다|니까)(?=$|[\s.!?,)…·"'\]:;~-])|십시오|십시요/u;
    const exempt = ["license.fontNotice", "disclosureDoc."];
    const map = readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale("ko_KR")));
    const policy = (key: string) =>
      key.startsWith("privacy.") && !["privacy.onboardingNote", "privacy.originNotice", "privacy.settingsDesc"].includes(key);
    const offenders = Object.entries(map)
      .filter(([key, value]) => !policy(key) && !exempt.some((prefix) => key.startsWith(prefix)) && formal.test(value))
      .map(([key, value]) => `${key}: ${value}`);
    assert.deepEqual(offenders, []);
    // Nouns such as 필요 end like the casual form.
    const casual = Object.entries(map)
      .filter(([key, value]) => policy(key) && (value.match(/[가-힣]요(?![가-힣])/gu) ?? []).some((end) => !/[필개주중]요/u.test(end)))
      .map(([key, value]) => `${key}: ${value}`);
    assert.deepEqual(casual, [], "the privacy policy speaks in 합니다체");
  });

  test("non-canonical formatting is reported with the canonical text; CRLF and BOM are tolerated", () => {
    const map: LocaleMap = { "a.one": "하나", "b.two": "둘 {count}" };
    const canonical = canonicalLocaleJson(map);
    assert.equal(canonical, '{\n  "a.one": "하나",\n  "b.two": "둘 {count}"\n}\n');
    const fourSpaces = JSON.stringify(map, null, 4);
    const result = validateLocales([
      { id: "ko_KR", text: canonical },
      { id: "en_US", text: fourSpaces },
      { id: "zh_CN", text: `﻿${canonical.replace(/\n/g, "\r\n")}` }
    ]);
    assert.deepEqual(errorMessages(result.issues), []);
    assert.deepEqual(result.nonCanonical, [{ id: "en_US", canonical }]);
  });

  test("the web client gets each locale's own name and the build default's dictionary, not every dictionary", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    const endonyms = result.files.find((file) => file.path === PATHS.webEndonyms)?.content ?? "";
    for (const id of LOCALE_IDS) {
      const own = readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale(id)))[ENDONYM_KEYS[id]];
      assert.ok(own, `${id} names itself with ${ENDONYM_KEYS[id]}`);
      assert.ok(endonyms.includes(`  ${id}: ${JSON.stringify(own)}`), `${id} is labelled "${own}"`);
    }
    assert.doesNotMatch(endonyms, /from "@\/locales/, "the endonym map imports no dictionary");
    const settings = readFileSync(join(DEFAULT_ROOT, PATHS.settings), "utf8");
    const defaultLocale = /default_locale = "(\w+)"/.exec(settings)?.[1] as (typeof LOCALE_IDS)[number];
    const defaultDictionary = result.files.find((file) => file.path === PATHS.webDefaultDictionary)?.content ?? "";
    assert.match(defaultDictionary, new RegExp(`^export \\{ ${WEB_EXPORT_NAMES[defaultLocale]} as defaultDictionary \\} from "\\./${defaultLocale}";$`, "m"));
    assert.equal((defaultDictionary.match(/^export /gm) ?? []).length, 1, "one dictionary only");
  });
});

describe("C# identifiers for locale keys", () => {
  test("mapping rules", () => {
    assert.equal(toCSharpIdentifier("account.createHelp"), "AccountCreateHelp");
    assert.equal(toCSharpIdentifier("replyType.JUST_BEING_HEARD"), "ReplyTypeJustBeingHeard");
    assert.equal(toCSharpIdentifier("error.AI_UNAVAILABLE"), "ErrorAiUnavailable");
    assert.equal(toCSharpIdentifier("flag.too_advice_heavy"), "FlagTooAdviceHeavy");
    assert.equal(toCSharpIdentifier("resources.hotlineDesc9191"), "ResourcesHotlineDesc9191");
    assert.equal(toCSharpIdentifier("404.title"), "_404Title");
  });

  test("every real key maps to a unique, valid identifier with no collisions", () => {
    const keys = Object.keys(readJson<LocaleMap>(join(DEFAULT_ROOT, "shared", "locales", "ko_KR.json")));
    const map = buildCSharpIdentifierMap(keys);
    const identifiers = [...map.byKey.values()];
    assert.equal(map.collisions.length, 0, map.collisions.join("\n"));
    assert.equal(new Set(identifiers).size, keys.length);
    for (const identifier of identifiers) assert.match(identifier, /^[A-Za-z_][A-Za-z0-9_]*$/);
  });

  test("colliding keys are disambiguated deterministically", () => {
    // All three map to "ABC"; ordinal order is "a.B_C" < "a.bC" < "a.b_c". "a.BC" is "ABc" (ALL-CAPS word rule).
    const keys = ["a.b_c", "a.bC", "a.B_C", "a.BC", "count", "locale.keys"];
    const first = buildCSharpIdentifierMap(keys);
    const second = buildCSharpIdentifierMap([...keys].reverse());
    assert.deepEqual([...first.byKey.entries()].sort(), [...second.byKey.entries()].sort());
    assert.equal(new Set(first.byKey.values()).size, keys.length);
    assert.equal(first.byKey.get("a.B_C"), "ABC");
    assert.equal(first.byKey.get("a.bC"), "ABC_2");
    assert.equal(first.byKey.get("a.b_c"), "ABC_3");
    assert.equal(first.byKey.get("a.BC"), "ABc");
    assert.equal(first.byKey.get("count"), "Count_2", "Count is reserved by LocaleKeys.Count");
    assert.equal(first.byKey.get("locale.keys"), "LocaleKeys_2", "class name is reserved (CS0542)");
    assert.equal(first.collisions.length, 4);
  });

  test("members inherited from System.Object are reserved (CS0108)", () => {
    const keys = ["equals", "get.hash.code", "get.type", "to.string", "reference.equals", "memberwise.clone", "finalize"];
    const map = buildCSharpIdentifierMap(keys);
    for (const member of ["Equals", "GetHashCode", "GetType", "ToString", "ReferenceEquals", "MemberwiseClone", "Finalize"]) {
      assert.ok(CS_LOCALE_KEYS_RESERVED.includes(member), `${member} must be reserved`);
    }
    assert.equal(map.byKey.get("equals"), "Equals_2");
    assert.equal(map.byKey.get("get.hash.code"), "GetHashCode_2");
    assert.equal(map.byKey.get("get.type"), "GetType_2");
    assert.equal(map.byKey.get("to.string"), "ToString_2");
    assert.equal(map.byKey.get("reference.equals"), "ReferenceEquals_2");
    assert.equal(map.byKey.get("memberwise.clone"), "MemberwiseClone_2");
    assert.equal(map.byKey.get("finalize"), "Finalize_2");
    assert.equal(map.collisions.length, keys.length);
  });

  test("LocaleKeys.g.cs shape", () => {
    const map: LocaleMap = { "a.title": "제목 <b>", "b.count": "{count}개" };
    const keys = Object.keys(map);
    const source = renderCSharpLocaleKeys(keys, map, "ko_KR", buildCSharpIdentifierMap(keys));
    assert.ok(source.startsWith(`// ${GENERATED_BY}\n// <auto-generated />\n`));
    assert.match(source, /^namespace Hz46\.Core\.Localization;$/m);
    assert.match(source, /^public static class LocaleKeys$/m);
    assert.match(source, /^ {4}public const int Count = 2;$/m);
    assert.match(source, /^ {4}\/\/\/ <summary>제목 &lt;b&gt;<\/summary>$/m);
    assert.match(source, /^ {4}public const string ATitle = "a\.title";$/m);
    assert.match(source, /^ {4}public const string BCount = "b\.count";$/m);
  });

  test("the class name and the hand-written members of the WinUI Strings class are reserved", () => {
    const keys = ["strings", "get", "property.changed", "strings.title"];
    const map = buildCSharpIdentifierMap(keys);
    for (const member of ["Strings", "Get", "PropertyChanged"]) assert.ok(CS_LOCALE_KEYS_RESERVED.includes(member), `${member} must be reserved`);
    assert.equal(map.byKey.get("strings"), "Strings_2", "a property named like its class is CS0542");
    assert.equal(map.byKey.get("get"), "Get_2", "Strings.cs declares Get");
    assert.equal(map.byKey.get("property.changed"), "PropertyChanged_2", "Strings.cs declares the PropertyChanged event");
    assert.equal(map.byKey.get("strings.title"), "StringsTitle");
    assert.equal(map.collisions.length, 3);
  });

  test("Strings.g.cs shape (WinUI): one property per LocaleKeys constant, under the same name", () => {
    const map: LocaleMap = { "a.title": "제목 <b> & \"따옴표\"", "b.count": "{count}개\n둘째 줄", get: "가져오기" };
    const keys = Object.keys(map);
    const identifiers = buildCSharpIdentifierMap(keys);
    const source = renderWinUiStrings(keys, map, "ko_KR", identifiers);
    const header = source.split("\n").slice(0, 2);
    assert.deepEqual(header, [`// ${GENERATED_BY}`, "// <auto-generated />"]);
    assert.match(source, /^#nullable enable$/m);
    assert.match(source, /^using Hz46\.Core\.Localization;$/m);
    assert.match(source, /^namespace Hz46\.WinUI\.Localization;$/m);
    assert.match(source, /^public sealed partial class Strings\n\{\n/m);
    assert.ok(source.indexOf("#nullable enable") < source.indexOf("using Hz46.Core.Localization;"));
    assert.ok(source.indexOf("using Hz46.Core.Localization;") < source.indexOf("namespace Hz46.WinUI.Localization;"));
    assert.match(source, /^ {4}\/\/\/ <summary>제목 &lt;b&gt; &amp; &quot;따옴표&quot;<\/summary>\n {4}public string ATitle => Get\(LocaleKeys\.ATitle\);$/m);
    assert.match(source, /^ {4}\/\/\/ <summary>\{count\}개 둘째 줄<\/summary>\n {4}public string BCount => Get\(LocaleKeys\.BCount\);$/m);
    assert.match(source, /^ {4}public string Get_2 => Get\(LocaleKeys\.Get_2\);$/m);
    assert.ok(source.endsWith("\n}\n"));
    // The doc comments are the ones LocaleKeys.g.cs shows.
    const localeKeys = renderCSharpLocaleKeys(keys, map, "ko_KR", identifiers);
    const summaries = (text: string): string[] =>
      [...text.matchAll(/^ {4}(\/\/\/ <summary>.*<\/summary>)\n {4}public (?:const )?string (\w+)/gm)].map((match) => `${match[2]} ${match[1]}`);
    assert.deepEqual(summaries(source), summaries(localeKeys));
  });

  test("UnsealText.g.cs shape (key-PC app): only unseal.* keys, named without the prefix, its own reserved names", () => {
    const map: LocaleMap = {
      "unseal.home.title": "봉인된 기록 열기",
      "unseal.error.KEY_SECRET": "비밀 열쇠예요 & \"따옴표\"",
      "unseal.get": "가져오기",
      "unseal.unsealText": "클래스 이름",
      "unseal.format": "형식",
      "home.title": "다른 앱의 글",
      "common.langKo": "한국어"
    };
    const keys = Object.keys(map);
    const identifiers = buildUnsealIdentifierMap(keys);
    assert.equal(identifiers.byKey.size, 5, "only the unseal.* keys");
    assert.equal(identifiers.byKey.get("unseal.home.title"), "HomeTitle");
    assert.equal(identifiers.byKey.get("unseal.error.KEY_SECRET"), "ErrorKeySecret");
    for (const member of ["Get", "Format", "UnsealText", "UnsealKeys", "PropertyChanged", "Count", "All"]) {
      assert.ok(CS_UNSEAL_RESERVED.includes(member), `${member} must be reserved`);
    }
    assert.equal(identifiers.byKey.get("unseal.get"), "Get_2", "UnsealText.cs declares Get");
    assert.equal(identifiers.byKey.get("unseal.format"), "Format_2", "UnsealText.cs declares Format");
    assert.equal(identifiers.byKey.get("unseal.unsealText"), "UnsealText_2", "a member named like its class is CS0542");
    assert.equal(identifiers.collisions.length, 3);

    const source = renderUnsealText(keys, map, "ko_KR", identifiers);
    assert.deepEqual(source.split("\n").slice(0, 2), [`// ${GENERATED_BY}`, "// <auto-generated />"]);
    assert.match(source, /^namespace Hz46\.Unseal\.Core\.Localization;$/m);
    assert.match(source, /^public static class UnsealKeys\n\{\n/m);
    assert.match(source, /^public sealed partial class UnsealText\n\{\n/m);
    assert.match(source, /^ {4}public const int Count = 5;$/m);
    assert.match(source, /^ {4}public const string HomeTitle = "unseal\.home\.title";$/m);
    assert.match(
      source,
      /^ {4}\/\/\/ <summary>비밀 열쇠예요 &amp; &quot;따옴표&quot;<\/summary>\n {4}public string ErrorKeySecret => Get\(UnsealKeys\.ErrorKeySecret\);$/m
    );
    assert.doesNotMatch(source, /"home\.title"|common\.langKo/, "keys of the other apps stay out");
    assert.ok(source.endsWith("\n}\n"));
  });

  test("every public or internal member of the hand-written UnsealText.cs is a reserved name", () => {
    const half = readFileSync(join(DEFAULT_ROOT, "apps/native/unseal/Core/Localization/UnsealText.cs"), "utf8").replace(/\r\n/g, "\n");
    const members = [...half.matchAll(/^ {4}(?:public|internal)\s[^=(;{]*?\b(\w+)\s*(?:\(|\{|=>|=|;)/gm)].map((match) => match[1]);
    assert.ok(members.length >= 10, `expected the members of UnsealText.cs, found ${members.join(", ")}`);
    for (const member of members) assert.ok(CS_UNSEAL_RESERVED.includes(member), `${member} (UnsealText.cs) must be in CS_UNSEAL_RESERVED`);
  });
});

describe("design tokens", () => {
  const fixture = readJson<TokenTree>(join(fixtures, "tokens.fixture.json"));

  test("color parsing and conversions", () => {
    const hex = parseColor("#FAF7F2");
    assert.ok(hex);
    assert.equal(toCssHex(hex), "#FAF7F2");
    assert.equal(toMauiHex(hex), "#FAF7F2");
    // hex sources: channels round-trip to the same bytes
    const back = parseColor(`hsl(${toCssHslChannels(hex)})`);
    assert.ok(back);
    assert.equal(toCssHex(back), "#FAF7F2");
    // hsl() sources are reproduced exactly
    const hsl = parseColor("hsl(216 22% 76%)");
    assert.ok(hsl);
    assert.equal(toCssHslChannels(hsl), "216 22% 76%");
    // alpha: CSS #RRGGBBAA vs XAML #AARRGGBB
    const ring = parseColor("#35796E66");
    assert.ok(ring);
    assert.equal(toCssHex(ring), "#35796E66");
    assert.equal(toMauiHex(ring), "#6635796E");
    assert.equal(toCssHslChannels(ring).endsWith(" / 0.4"), true);
    const rgba = parseColor("rgba(255, 255, 255, 0.5)");
    assert.ok(rgba);
    assert.equal(toMauiHex(rgba), "#80FFFFFF");
    assert.equal(parseColor("not-a-color"), null);
    const black = parseColor("#000");
    const white = parseColor("#fff");
    assert.ok(black && white);
    assert.equal(Math.round(contrastRatio(black, white)), 21);
  });

  test("CSS generation from the token fixture", () => {
    const css = renderTokensCss(fixture);
    assert.ok(css.startsWith(`/* ${GENERATED_BY} */\n`));
    assert.match(css, /^:root,\nhtml\.theme-light,\n:root\[data-theme="light"\] \{$/m);
    assert.match(css, /^html\.theme-dark,\n:root\[data-theme="dark"\] \{$/m);
    assert.match(css, /^@media \(prefers-color-scheme: dark\) \{\n {2}html\.theme-system,\n {2}:root\[data-theme="system"\] \{$/m);
    assert.match(css, /^ {2}--foreground: [\d.]+ [\d.]+% [\d.]+%; \/\* #222834 \*\/$/m, "cssVar extension maps ink to --foreground");
    assert.match(css, /^ {2}--accent: 168 46% 28%; \/\* #27685B \*\/$/m);
    assert.match(css, /^ {2}--focus-ring: [\d.]+ [\d.]+% [\d.]+% \/ 0\.4; \/\* #3DBBA566 \*\/$/m);
    assert.match(css, /^ {4}--accent: 168 46% 46%; \/\* #3FAB96 \*\/$/m, "system-dark block repeats dark colors");
    assert.match(css, /^ {2}--hz-radius-card: 1rem;$/m);
    assert.match(css, /^ {2}--hz-motion-easing-standard: cubic-bezier\(0\.16, 1, 0\.3, 1\);$/m);
    assert.match(css, /^ {2}--hz-accessibility-touch-target-min: 44px;$/m);
    assert.match(css, /@media \(prefers-reduced-motion: reduce\) \{\n {2}:root \{\n {4}--hz-motion-duration-entry: 150ms;\n {2}\}\n\}/);
    assert.doesNotMatch(css, /contrast/, "css:false groups are not emitted");
    assert.doesNotMatch(css, /ambient/, "booleans have no CSS form");
  });

  test("XAML generation from the token fixture", () => {
    const xaml = renderMauiColorsXaml(fixture);
    assert.ok(xaml.startsWith(`<!-- ${GENERATED_BY} -->\n`));
    assert.match(xaml, /<ResourceDictionary xmlns="http:\/\/schemas\.microsoft\.com\/dotnet\/2021\/maui"/);
    assert.match(xaml, /<Color x:Key="BackgroundLight">#FAF7F2<\/Color>/);
    assert.match(xaml, /<Color x:Key="BackgroundDark">#0F131A<\/Color>/);
    assert.match(xaml, /<Color x:Key="InkLight">#222834<\/Color>/);
    assert.match(xaml, /<Color x:Key="AccentLight">#27685B<\/Color>/);
    assert.match(xaml, /<Color x:Key="FocusRingDark">#663DBBA5<\/Color>/);
    assert.match(xaml, /<SolidColorBrush x:Key="AccentDarkBrush" Color="\{StaticResource AccentDark\}" \/>/);
    for (const comment of xaml.matchAll(/<!--([\s\S]*?)-->/g)) {
      assert.ok(!comment[1].includes("--"), `"--" is not allowed inside XML comments: ${comment[1]}`);
    }
  });

  test("Android Material 3 color resources hold only the md* roles, per mode", () => {
    assert.equal(androidColorName("mdSurfaceContainerLow"), "hz_md_surface_container_low");
    assert.equal(androidColorName("mdOnPrimaryFixedVariant"), "hz_md_on_primary_fixed_variant");
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const light = renderAndroidM3ColorsXml(tree, "light");
    const dark = renderAndroidM3ColorsXml(tree, "dark");
    for (const xml of [light, dark]) {
      assert.ok(xml.startsWith(`<!-- ${GENERATED_BY} -->\n`), "first line is the generated header (no XML declaration)");
      assert.match(xml, /<resources>\n[\s\S]*<\/resources>\n$/);
      assert.equal((xml.match(/<color name="hz_md_[a-z_]+">#[0-9A-F]{6}<\/color>/g) ?? []).length, 49);
      assert.doesNotMatch(xml, /hz_(background|accent|ink)"/, "brand tokens stay out of the Material 3 resources");
      for (const comment of xml.matchAll(/<!--([\s\S]*?)-->/g)) assert.ok(!comment[1].includes("--"), comment[1]);
    }
    assert.notEqual(light, dark);
  });

  test("the md* roles match what shared/scripts/m3-scheme.ts derives from the brand anchors", async () => {
    const { rewriteTokens } = await import("./m3-scheme.ts");
    const text = readFileSync(join(DEFAULT_ROOT, PATHS.tokens), "utf8").replace(/\r\n/g, "\n");
    assert.equal(rewriteTokens(text, JSON.parse(text)), text, "run `npm run tokens:m3`, then `npm run codegen`");
  });

  test("the canonical token file passes validation and pins the blueprint palette", () => {
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    assert.deepEqual(errorMessages(validateTokens(tree)), []);
    const xaml = renderMauiColorsXaml(tree);
    const pinned: Array<[string, string]> = [
      ["BackgroundLight", "#FAF7F2"],
      ["SurfaceLight", "#FCFAF7"],
      ["InkLight", "#222834"],
      ["AccentLight", "#2F6E64"],
      ["BackgroundDark", "#0F131A"],
      ["SurfaceDark", "#181F2A"],
      ["InkDark", "#E7ECF3"],
      ["AccentDark", "#3DBBA5"]
    ];
    for (const [key, hex] of pinned) assert.ok(xaml.includes(`<Color x:Key="${key}">${hex}</Color>`), `${key} should be ${hex}`);
    const touch = collectTokens(tree).find((token) => token.path.join(".") === "accessibility.touchTargetMin");
    assert.equal(touch?.value, 44);
  });

  test("validation rejects incomplete trees, bad values and low contrast", () => {
    const errors = errorMessages(validateTokens(fixture)).join("\n");
    assert.match(errors, /color\.\{light,dark\}\.surface: required color token missing/);
    const broken = structuredClone(fixture) as TokenTree;
    const color = broken.color as Record<string, Record<string, Record<string, unknown>>>;
    color.light.ink.$value = "#DDDDDD";
    color.dark.accent.$value = "hsl(nope)";
    delete color.dark.focusRing;
    const brokenErrors = errorMessages(validateTokens(broken)).join("\n");
    assert.match(brokenErrors, /color\.light: ink\/background contrast [\d.]+:1 is below the required 12\.3:1/);
    assert.match(brokenErrors, /color\.dark\.accent: invalid color "hsl\(nope\)"/);
    assert.match(brokenErrors, /color\.dark\.focusRing: missing \(defined in color\.light\)/);
  });

  test("semantic text, control boundaries and the focus ring meet their contrast floors in both modes", () => {
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const measured = measuredContrastPairs(tree);
    // Every pair is measured in both modes (no color is translucent or missing).
    assert.equal(measured.length, CONTRAST_PAIRS.length * 2);
    const floor = (label: string): number => (label.startsWith("inputBorder/") || label.startsWith("focusRing/") ? 3 : label === "ink/surface" ? 7 : 4.5);
    for (const { mode, label, ratio } of measured) assert.ok(ratio >= floor(label), `${mode} ${label}: ${ratio.toFixed(2)}:1`);
    for (const label of ["inputBorder/background", "inputBorder/surface", "inputBorder/surfacePaper", "focusRing/surface", "accent on accent at 15% over surface", "danger on danger at 10% over surface", "warningText on warning at 10% over surface", "dangerInk/danger"]) {
      assert.ok(measured.some((pair) => pair.label === label), `${label} is checked`);
    }
    // Text on a tint is measured on the blended fill, as browsers paint hsl(var(--accent) / 0.15).
    const white = parseColor("#FFFFFF") as Color;
    const black = parseColor("#000000") as Color;
    assert.equal(toCssHex(composite(black, 0.1, white)), "#E6E6E6");
    assert.ok(Math.abs(contrastRatio(composite(black, 0.15, white), white) - 1.41) < 0.01);

    const weak = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const color = weak.color as Record<string, Record<string, Record<string, unknown>>>;
    color.light.inputBorder.$value = "hsl(216 22% 76%)";
    color.dark.focusRing.$value = "#3DBBA566";
    color.light.accent.$value = "#35796E";
    color.dark.danger.$value = "hsl(356 70% 60%)";
    color.light.warningText.$value = "hsl(38 88% 46%)";
    const errors = errorMessages(validateTokens(weak)).join("\n");
    assert.match(errors, /color\.light: inputBorder\/surface contrast 1\.78:1 is below 3:1/);
    assert.match(errors, /color\.dark\.focusRing: must be opaque/);
    assert.match(errors, /color\.light: accent on accent at 15% over surface contrast 4\.05:1 is below 4\.5:1/);
    assert.match(errors, /color\.dark: danger\/surface contrast 4\.36:1 is below 4\.5:1/);
    assert.match(errors, /color\.light: warningText\/surface contrast 2\.48:1 is below 4\.5:1/);
  });

  test("validation rejects duplicate CSS variables and XAML keys", () => {
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    // "typography" is dropped from --hz-* names, so a top-level fontSize group shadows typography.fontSize.
    tree.fontSize = { $type: "dimension", xs: { $value: "1rem" } };
    // pascalCase("ink-muted") === pascalCase("inkMuted"); a distinct cssVar keeps the color cssVar check quiet.
    const color = tree.color as Record<string, Record<string, unknown>>;
    for (const mode of ["light", "dark"]) {
      color[mode]["ink-muted"] = { $value: "#445566", $extensions: { "kr.46hz": { cssVar: "--ink-muted-alt" } } };
    }
    // A color variable in the --hz-* namespace collides with a token variable on :root.
    color.light.border = { $value: "hsl(216 22% 76%)", $extensions: { "kr.46hz": { cssVar: "--hz-radius-card" } } };
    const errors = errorMessages(validateTokens(tree)).join("\n");
    assert.match(errors, /fontSize\.xs: CSS variable "--hz-font-size-xs" is also emitted for typography\.fontSize\.xs/);
    assert.match(errors, /color\.light\.ink-muted: XAML key "InkMutedLight" is also emitted for color\.light\.inkMuted/);
    assert.match(errors, /color\.dark\.ink-muted: XAML key "InkMutedDark" is also emitted for color\.dark\.inkMuted/);
    assert.match(errors, /radius\.card: CSS variable "--hz-radius-card" is also emitted for color\.\*\.border/);
    assert.match(errors, /color\.light\.ink-muted: WinUI key "HzInkMutedColor" \(Light\) is also emitted for color\.light\.inkMuted/);
    assert.match(errors, /color\.dark\.ink-muted: WinUI key "HzInkMutedColor" \(Dark\) is also emitted for color\.dark\.inkMuted/);
    // Sanity: the generated outputs really would contain the duplicates.
    assert.equal((renderTokensCss(tree).match(/--hz-font-size-xs:/g) ?? []).length, 2);
    assert.equal((renderMauiColorsXaml(tree).match(/x:Key="InkMutedLight"/g) ?? []).length, 2);
    assert.equal((themeDictionary(renderWinUiTokensXaml(tree), "Light").match(/x:Key="HzInkMutedColor"/g) ?? []).length, 2);
  });

  test("font families lead with the next/font variable and their faces match apps/web/app/layout.tsx", () => {
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const css = renderTokensCss(tree);
    // The self-hosted Chinese face (Han and Chinese punctuation only, by unicode-range) ahead of the brand face.
    assert.match(css, /^ {2}--hz-font-family-ui: var\(--font-chinese\), var\(--font-ui\), "NanumSquareRound", ui-sans-serif, /m);
    assert.match(css, /^ {2}--hz-font-family-letter: var\(--font-chinese\), var\(--font-letter\), "MaruBuri", ui-serif, /m);
    assert.match(css, /^ {2}--hz-font-family-chinese: var\(--font-chinese\), "Resource Han Rounded SC", /m);

    const layoutPath = join(DEFAULT_ROOT, "apps", "web", "app", "layout.tsx");
    const globalsPath = join(DEFAULT_ROOT, "apps", "web", "app", "globals.css");
    const layoutFaces = webFontFaces(readFileSync(layoutPath, "utf8"));
    const globals = existsSync(globalsPath) ? readFileSync(globalsPath, "utf8") : "";
    const families = collectTokens(tree).filter((token) => token.type === "fontFamily");
    assert.equal(families.length, 3);
    for (const token of families) {
      const fontVar = token.ext.cssFontVar as string;
      const where = token.path.join(".");
      assert.ok(layoutFaces.has(fontVar), `layout.tsx must declare localFont({ variable: "${fontVar}" }) for ${where}`);
      assert.deepEqual(token.ext.faces, layoutFaces.get(fontVar), `${where}.faces must equal the localFont src of ${fontVar}`);
      // While globals.css still spells the stack out (--font-sans / --font-serif), it must agree with the token.
      // The declaration whose own variable follows any number of leading variables (whatever they are, so a dropped or
      // reordered leading face fails the comparison instead of skipping it).
      const declared = new RegExp(`^\\s*--[a-z-]+:\\s*((?:var\\(--[a-z0-9-]+\\),\\s*)*var\\(${fontVar}\\)(?!,\\s*var\\()[^;]*);`, "m").exec(globals);
      if (Array.isArray(token.ext.cssLeadingFontVars) && globals) assert.ok(declared, `globals.css must declare the ${where} stack`);
      if (declared) assert.deepEqual(fontStack(cssValue(token) as string), fontStack(declared[1]), `${where} vs globals.css`);
    }
  });

  test("the bundled Chinese font has every Han character the Chinese UI uses", () => {
    // A 46Hz subset (GB2312 + the zh_CN strings): copy that adds a rarer character must rebuild the font first.
    const text = Object.values(readJson<Record<string, string>>(join(DEFAULT_ROOT, "shared", "locales", "zh_CN.json"))).join("");
    const han = new Set([...text].map((ch) => ch.codePointAt(0) as number).filter((cp) => (cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0x3400 && cp <= 0x4dbf)));
    assert.ok(han.size > 100, "zh_CN.json should be mostly Chinese");
    // The web puts the face before the brand face, so it holds Han and the Chinese full-width punctuation only, and
    // its unicode-range there covers every character of the font and names no block the font lacks (a Korean page
    // with a compatibility ideograph would download the face for nothing).
    const punctuation = new Set([..."、。，：；！？（）"].map((ch) => ch.codePointAt(0) as number));
    const isHan = (cp: number) => (cp >= 0x4e00 && cp <= 0x9fff) || (cp >= 0x3400 && cp <= 0x4dbf) || (cp >= 0xf900 && cp <= 0xfaff);
    const hanBlocks = [[0x4e00, 0x9fff], [0x3400, 0x4dbf], [0xf900, 0xfaff]] as const;
    const layout = readFileSync(join(DEFAULT_ROOT, "apps", "web", "app", "layout.tsx"), "utf8");
    const range = /prop: "unicode-range",\s*value: "([^"]+)"/.exec(layout);
    assert.ok(range, "layout.tsx must limit the Chinese face with a unicode-range declaration");
    const ranges = range[1].split(",").map((part) => {
      const [from, to] = part.trim().replace(/^U\+/i, "").split("-").map((hex) => Number.parseInt(hex, 16));
      return [from, to ?? from] as const;
    });
    const inRange = (cp: number) => ranges.some(([from, to]) => cp >= from && cp <= to);
    for (const cp of punctuation) assert.ok(inRange(cp), `the unicode-range must include U+${cp.toString(16).toUpperCase()}`);
    for (const style of ["Regular", "Bold"]) {
      const covered = fontCodePoints(join(DEFAULT_ROOT, "apps", "web", "fonts", `ResourceHanRoundedSC-${style}.ttf`));
      const missing = [...han, ...punctuation].filter((cp) => !covered.has(cp)).map((cp) => String.fromCodePoint(cp));
      assert.deepEqual(missing, [], `ResourceHanRoundedSC-${style}.ttf lacks ${missing.join("")}: rerun scripts/fonts/build_resource_han_rounded.py`);
      const extra = [...covered].filter((cp) => !isHan(cp) && !punctuation.has(cp)).map((cp) => `U+${cp.toString(16).toUpperCase()}`);
      assert.deepEqual(extra, [], `ResourceHanRoundedSC-${style}.ttf must hold only Han and Chinese punctuation`);
      const outside = [...covered].filter((cp) => !inRange(cp)).map((cp) => `U+${cp.toString(16).toUpperCase()}`);
      assert.deepEqual(outside.slice(0, 5), [], `the unicode-range must cover every character of ResourceHanRoundedSC-${style}.ttf`);
      const fontBlocks = hanBlocks.filter(([from, to]) => [...covered].some((cp) => cp >= from && cp <= to));
      for (const [from, to] of ranges) {
        for (let cp = from; cp <= to; cp++) {
          if (punctuation.has(cp) || fontBlocks.some(([b0, b1]) => cp >= b0 && cp <= b1)) continue;
          assert.fail(`the unicode-range must name only the Han blocks the font has and ${[...punctuation].map((p) => String.fromCodePoint(p)).join("")}, not U+${cp.toString(16).toUpperCase()}`);
        }
      }
    }
  });

  test("validation rejects font weights without a face and malformed font extensions", () => {
    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const fontFamily = (tree.typography as Record<string, Record<string, Record<string, unknown>>>).fontFamily;
    const ui = (fontFamily.ui.$extensions as Record<string, Record<string, unknown>>)["kr.46hz"];
    delete (ui.faces as Record<string, string>)["500"];
    const letter = (fontFamily.letter.$extensions as Record<string, Record<string, unknown>>)["kr.46hz"];
    letter.cssFontVar = "font-letter";
    (letter.faces as Record<string, string>)["450x"] = "MaruBuri-Regular.woff2";
    ui.cssLeadingFontVars = ["--font-nowhere"];
    const errors = errorMessages(validateTokens(tree)).join("\n");
    assert.match(errors, /typography\.fontFamily\.ui: typography\.fontWeight\.medium \(500\) is inside this family's weight range 400\.\.900 but has no face/);
    assert.match(errors, /typography\.fontFamily\.letter: cssFontVar must be a CSS custom property name/);
    assert.match(errors, /typography\.fontFamily\.letter: faces weight "450x" must be an integer 1\.\.1000/);
    assert.match(errors, /typography\.fontFamily\.ui: cssLeadingFontVars entry "--font-nowhere" must be another font family's cssFontVar/);
  });

  test("translucent colors are documented as hsl(var(--x)) only, and apps/web never appends an alpha to them", () => {
    const fixtureCss = renderTokensCss(fixture);
    assert.match(fixtureCss, /Translucent colors carry their own alpha \("H S% L% \/ A"\) and must be consumed as hsl\(var\(--name\)\) only;/);
    assert.match(fixtureCss, /^ \* --focus-ring\.$/m);
    assert.match(fixtureCss, /^ \* Opaque colors are bare HSL channel triplets, consumed as hsl\(var\(--name\)\) or hsl\(var\(--name\) \/ 0\.4\)\.$/m);
    assert.doesNotMatch(fixtureCss, /optionally "\/ alpha"/, "the old header promised the / alpha form for every color");

    const tree = readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
    const translucent = translucentColorNames(tree).map((name) => colorCssVar(tree, name));
    assert.deepEqual(translucent, [
      "--paper-highlight",
      "--card-highlight",
      "--backdrop-glow",
      "--letter-rule",
      "--letter-shade",
      "--envelope-edge"
    ]);
    assert.ok(renderTokensCss(tree).includes(`\n * ${translucent.join(", ")}.\n`), "the generated header names each of them");
    const misuse = new RegExp(`hsla?\\(\\s*var\\(\\s*(${translucent.join("|")})\\s*\\)\\s*/`);
    const offenders = webSourceFiles(join(DEFAULT_ROOT, "apps", "web")).filter((file) => misuse.test(readFileSync(file, "utf8")));
    assert.deepEqual(offenders, [], "hsl(var(--translucent) / alpha) is invalid CSS; use hsl(var(--x)) or color-mix()");
  });

  test("apps/web draws focus with the focusRing outline, sizes text in rem and takes colors from the tokens", () => {
    const web = join(DEFAULT_ROOT, "apps", "web");
    const globals = readFileSync(join(web, "app", "globals.css"), "utf8");
    // One opaque outline for every focusable element (a box-shadow ring vanishes in forced colors).
    assert.match(globals, /:focus-visible \{\n\s*outline: var\(--hz-accessibility-focus-ring-width\) solid hsl\(var\(--focus-ring\)\);/);
    assert.match(globals, /--text-2xs: var\(--hz-font-size-2xs\);/);
    const rules: Array<[RegExp, string]> = [
      [/(?:^|[\s"'`])(?:focus|focus-visible|focus-within):ring-/, "a box-shadow focus ring (the global :focus-visible outline draws focus)"],
      [/(?:^|[\s"'`])(?:focus|focus-visible):outline-none/, "a suppressed focus outline"],
      [/(?:^|[\s"'`:])text-\[\d+(?:\.\d+)?px\]/, "a px font size (use text-2xs, text-3xs or the rem scale)"],
      [/(?:^|[\s"'`:])(?:text|bg|border|ring|outline)-\[#[0-9a-fA-F]{3,8}\]/, "a hardcoded hex color (use a token: success, exit, ...)"]
    ];
    const offenders: string[] = [];
    for (const file of webSourceFiles(web).filter((path) => path.endsWith(".tsx"))) {
      readFileSync(file, "utf8")
        .split("\n")
        .forEach((line, index) => {
          for (const [pattern, what] of rules) if (pattern.test(line)) offenders.push(`${file.slice(web.length + 1)}:${index + 1}: ${what}`);
        });
    }
    assert.deepEqual(offenders, []);
  });
});

describe("WinUI outputs (apps/native/winui)", () => {
  const tokens = (): TokenTree => readJson<TokenTree>(join(DEFAULT_ROOT, PATHS.tokens));
  const colorsOf = (tree: TokenTree): Record<string, Record<string, Record<string, unknown>>> =>
    tree.color as Record<string, Record<string, Record<string, unknown>>>;
  const tokenColor = (tree: TokenTree, mode: string, name: string): Color => {
    const color = parseColor(String(colorsOf(tree)[mode][name].$value));
    assert.ok(color, `color.${mode}.${name}`);
    return color;
  };

  test("Tokens.g.xaml is well-formed and holds Light, Dark and HighContrast theme dictionaries", () => {
    const xaml = renderWinUiTokensXaml(tokens());
    assert.ok(xaml.startsWith(`<!-- ${GENERATED_BY} -->\n<!-- Source: shared/tokens/design-tokens.json.`), "generated header like the other XAML outputs");
    assert.deepEqual(xmlProblems(xaml), []);
    assert.match(
      xaml,
      /^<ResourceDictionary xmlns="http:\/\/schemas\.microsoft\.com\/winfx\/2006\/xaml\/presentation"\n {20}xmlns:x="http:\/\/schemas\.microsoft\.com\/winfx\/2006\/xaml">\n {4}<ResourceDictionary\.ThemeDictionaries>$/m
    );
    assert.deepEqual([...xaml.matchAll(/<ResourceDictionary x:Key="([^"]+)">/g)].map((match) => match[1]), [...WINUI_THEMES]);
    assert.deepEqual(WINUI_THEMES, ["Light", "Dark", "HighContrast"]);
    assert.doesNotMatch(xaml, /<\?xaml-comp/, "MAUI's XAML compilation instruction is not WinUI's");
  });

  test("every purpose-named brush is in all three theme dictionaries; Light and Dark point it at its color", () => {
    const tree = tokens();
    const xaml = renderWinUiTokensXaml(tree);
    // The WinUI app's XAML refers to these keys.
    const roles = Object.fromEntries(WINUI_BRUSHES.map((brush) => [brush.key, brush.role]));
    assert.deepEqual(roles, {
      HzPageBackgroundBrush: "background",
      HzCardBackgroundBrush: "surface",
      HzStationeryBrush: "surfacePaper",
      HzChipFillBrush: "muted",
      HzTextPrimaryBrush: "ink",
      HzTextSecondaryBrush: "inkMuted",
      HzAccentBrush: "accent",
      HzTextOnAccentBrush: "accentInk",
      HzDangerBrush: "danger",
      HzSuccessBrush: "success",
      HzFocusRingBrush: "focusRing",
      HzExitFillBrush: "exit",
      HzExitStrokeBrush: "exit",
      HzExitTextBrush: "exitInk",
      HzExitBeaconBrush: "exitBeacon",
      HzDecorativeStrokeBrush: "border"
    });
    for (const brush of WINUI_BRUSHES) {
      assert.ok((REQUIRED_COLOR_KEYS as readonly string[]).includes(brush.role), `color.*.${brush.role} must be required: ${brush.key} paints with it`);
    }
    for (const theme of WINUI_THEMES) {
      const keys = xamlKeys(themeDictionary(xaml, theme));
      assert.equal(new Set(keys).size, keys.length, `${theme}: duplicate x:Key`);
      for (const brush of WINUI_BRUSHES) assert.ok(keys.includes(brush.key), `${theme} must define ${brush.key}`);
      for (const key of keys) assert.match(key, /^[A-Za-z_][A-Za-z0-9_]*$/, `${theme}: ${key} is not an identifier`);
    }
    for (const [theme, mode] of [["Light", "light"], ["Dark", "dark"]] as const) {
      const dictionary = themeDictionary(xaml, theme);
      for (const name of Object.keys(colorsOf(tree)[mode]).filter((key) => !key.startsWith("$"))) {
        const key = winUiColorKey(name);
        if (/^md[A-Z]/.test(name)) {
          assert.ok(!dictionary.includes(`x:Key="${key}"`), `${key}: the Material 3 roles are Android's`);
        } else {
          const color = toXamlArgbHex(tokenColor(tree, mode, name));
          assert.match(color, /^#[0-9A-F]{8}$/);
          assert.ok(dictionary.includes(`<Color x:Key="${key}">${color}</Color>`), `${theme}: ${key} must be ${color}`);
        }
      }
      for (const brush of WINUI_BRUSHES) {
        const element = `<SolidColorBrush x:Key="${brush.key}" Color="{StaticResource ${winUiColorKey(brush.role)}}" />`;
        assert.ok(dictionary.includes(element), `${theme}: ${element}`);
        assert.ok(dictionary.indexOf(`<Color x:Key="${winUiColorKey(brush.role)}">`) < dictionary.indexOf(element), "a StaticResource is defined before its use");
      }
    }
    assert.equal(winUiColorKey("surfacePaper"), "HzSurfacePaperColor");
    assert.ok(themeDictionary(xaml, "Light").includes('<Color x:Key="HzPaperHighlightColor">#80FFFFFF</Color>'), "translucent colors keep their alpha");
    assert.ok(themeDictionary(xaml, "Light").includes('<Color x:Key="HzFocusRingColor">#FF2F6E64</Color>'), "the focus ring is opaque");
  });

  test("HighContrast maps every brush to a system color and leaves the system accent alone", () => {
    const highContrast = themeDictionary(renderWinUiTokensXaml(tokens()), "HighContrast");
    const expected: Record<string, string> = {
      HzPageBackgroundBrush: "SystemColorWindowColor",
      HzCardBackgroundBrush: "SystemColorWindowColor",
      HzStationeryBrush: "SystemColorWindowColor",
      HzChipFillBrush: "SystemColorWindowColor",
      HzTextPrimaryBrush: "SystemColorWindowTextColor",
      HzTextSecondaryBrush: "SystemColorWindowTextColor",
      HzDangerBrush: "SystemColorWindowTextColor",
      HzSuccessBrush: "SystemColorWindowTextColor",
      HzAccentBrush: "SystemColorHighlightColor",
      HzTextOnAccentBrush: "SystemColorHighlightTextColor",
      HzFocusRingBrush: "SystemColorHighlightColor",
      HzExitFillBrush: "SystemColorButtonFaceColor",
      HzExitStrokeBrush: "SystemColorWindowTextColor",
      HzExitTextBrush: "SystemColorButtonTextColor",
      HzExitBeaconBrush: "SystemColorButtonTextColor",
      HzDecorativeStrokeBrush: "SystemColorWindowTextColor"
    };
    assert.deepEqual(xamlKeys(highContrast).sort(), Object.keys(expected).sort());
    for (const [key, system] of Object.entries(expected)) {
      assert.ok(highContrast.includes(`<SolidColorBrush x:Key="${key}" Color="{ThemeResource ${system}}" />`), `${key} -> ${system}`);
    }
    assert.doesNotMatch(highContrast, /SystemAccentColor|StaticResource|<Color /);
  });

  test("the accent ramp: Dark1 is the light accent, Light2 the dark accent, one ramp ordered by tone", () => {
    const tree = tokens();
    const ramp = winUiAccentRamp(tree);
    assert.ok(ramp);
    assert.deepEqual(ramp.map((step) => step.key), [...WINUI_ACCENT_RAMP]);
    assert.deepEqual(WINUI_ACCENT_RAMP, [
      "SystemAccentColorDark3",
      "SystemAccentColorDark2",
      "SystemAccentColorDark1",
      "SystemAccentColor",
      "SystemAccentColorLight1",
      "SystemAccentColorLight2",
      "SystemAccentColorLight3"
    ]);
    const lightAccent = toXamlArgbHex(tokenColor(tree, "light", "accent"));
    const darkAccent = toXamlArgbHex(tokenColor(tree, "dark", "accent"));
    assert.equal(toXamlArgbHex(ramp[2].color), lightAccent);
    assert.equal(toXamlArgbHex(ramp[5].color), darkAccent);
    for (let i = 1; i < ramp.length; i += 1) {
      assert.ok(ramp[i].tone > ramp[i - 1].tone, `${ramp[i].key} (tone ${ramp[i].tone}) must be lighter than ${ramp[i - 1].key} (tone ${ramp[i - 1].tone})`);
    }
    const xaml = renderWinUiTokensXaml(tree);
    const rampOf = (theme: string): string[] =>
      [...themeDictionary(xaml, theme).matchAll(/<Color x:Key="(SystemAccentColor\w*)">(#[0-9A-F]{8})<\/Color>/g)].map((match) => `${match[1]} ${match[2]}`);
    assert.deepEqual(rampOf("Light"), ramp.map((step) => `${step.key} ${toXamlArgbHex(step.color)}`));
    assert.deepEqual(rampOf("Dark"), rampOf("Light"), "one ramp for both themes");
    assert.ok(rampOf("Light").includes(`SystemAccentColorDark1 ${lightAccent}`));
    assert.ok(rampOf("Light").includes(`SystemAccentColorLight2 ${darkAccent}`));
    // The derived steps come from the accents' HCT tonal palettes: opaque, on the accents' hue (8-bit rounding and the
    // sRGB gamut move it by less than a degree or two).
    const hueOf = (color: Color): number => Hct.fromInt(argbFromHex(toCssHex({ ...color, a: 1 }))).hue;
    const hues = [hueOf(tokenColor(tree, "light", "accent")), hueOf(tokenColor(tree, "dark", "accent"))];
    for (const step of ramp) {
      assert.equal(step.color.a, 1, step.key);
      const hue = hueOf(step.color);
      assert.ok(hue >= Math.min(...hues) - 2 && hue <= Math.max(...hues) + 2, `${step.key}: hue ${hue.toFixed(1)} is off the accents' ${hues.map((h) => h.toFixed(1))}`);
    }
  });

  test("the accent ramp keeps every text WinUI draws with it at 4.5:1 or more", () => {
    const tree = tokens();
    const ramp = winUiAccentRamp(tree);
    assert.ok(ramp);
    const checks = winUiAccentContrast(tree, ramp);
    assert.deepEqual(checks.map((check) => check.label), [
      "white text on SystemAccentColorDark1, the accent fill of Light",
      "black text on SystemAccentColorLight2, the accent fill of Dark",
      "accent text SystemAccentColorDark2 on color.light.background",
      "accent text SystemAccentColorDark2 on color.light.surface",
      "accent text SystemAccentColorDark2 on color.light.surfacePaper",
      "accent text SystemAccentColorLight3 on color.dark.background",
      "accent text SystemAccentColorLight3 on color.dark.surface",
      "accent text SystemAccentColorLight3 on color.dark.surfacePaper",
      "white selected text on SystemAccentColor"
    ]);
    for (const check of checks) {
      assert.equal(check.min, 4.5);
      assert.ok(check.ratio >= 4.5, `${check.label}: ${check.ratio.toFixed(2)}:1`);
    }
    const white = parseColor("#FFFFFF") as Color;
    const dark1 = ramp.find((step) => step.key === "SystemAccentColorDark1") as { color: Color };
    assert.equal(checks[0].ratio, contrastRatio(white, dark1.color));
  });

  test("validation stops codegen for a misordered or illegible ramp and a translucent accent", () => {
    const withAccents = (light: string, dark: string): TokenTree => {
      const tree = tokens();
      colorsOf(tree).light.accent.$value = light;
      colorsOf(tree).dark.accent.$value = dark;
      return tree;
    };
    assert.deepEqual(errorMessages(validateTokens(tokens())), []);

    const swapped = errorMessages(validateTokens(withAccents("#3DBBA5", "#35796E"))).join("\n");
    assert.match(swapped, /WinUI accent ramp: SystemAccentColorDark1 #3DBBA5 \(tone 68\.9\) must be lighter than SystemAccentColorDark2 #[0-9A-F]{6} \(tone [\d.]+\); Dark1 is color\.light\.accent, Light2 color\.dark\.accent/);
    assert.match(swapped, /WinUI accent ramp: white text on SystemAccentColorDark1, the accent fill of Light is 2\.37:1, below 4\.5:1/);
    assert.match(swapped, /WinUI accent ramp: black text on SystemAccentColorLight2, the accent fill of Dark is 4\.11:1, below 4\.5:1/);

    const tooLight = errorMessages(validateTokens(withAccents("#4A9A8C", "#3DBBA5"))).join("\n");
    assert.match(tooLight, /WinUI accent ramp: white text on SystemAccentColorDark1, the accent fill of Light is [\d.]+:1, below 4\.5:1/);
    assert.match(tooLight, /WinUI accent ramp: SystemAccentColor #[0-9A-F]{6} \(tone [\d.]+\) must be lighter than SystemAccentColorDark1 #4A9A8C/);

    // Accent text on the opaque surfaces text sits on (cards and stationery, not only the page).
    const paper = tokens();
    colorsOf(paper).light.surfacePaper.$value = "#9AA0A6";
    assert.match(
      errorMessages(validateTokens(paper)).join("\n"),
      /WinUI accent ramp: accent text SystemAccentColorDark2 on color\.light\.surfacePaper is [\d.]+:1, below 4\.5:1/
    );

    const translucent = errorMessages(validateTokens(withAccents("#35796EE6", "#3DBBA5"))).join("\n");
    assert.match(translucent, /color\.light\.accent: must be opaque \(it is SystemAccentColorDark1 of the WinUI accent ramp\)/);

    // A stricter stated text minimum applies to the WinUI checks.
    const strict = tokens();
    ((strict.accessibility as Record<string, Record<string, Record<string, unknown>>>).contrast.textMinimum).$value = 6;
    assert.match(errorMessages(validateTokens(strict)).join("\n"), /WinUI accent ramp: white text on SystemAccentColorDark1, the accent fill of Light is 5\.94:1, below 6:1/);
  });

  test("theme-independent sizes are px of the tokens; validation requires the ones the app uses", () => {
    const tree = tokens();
    const xaml = renderWinUiTokensXaml(tree);
    const shared = xaml.slice(xaml.indexOf("</ResourceDictionary.ThemeDictionaries>"));
    const entries = [...shared.matchAll(/<(x:Double|CornerRadius) x:Key="(\w+)">([\d.]+)<\/\1>/g)].map((match) => [match[2], match[1], Number(match[3])]);
    const rem = (path: string[]): number => {
      let node: unknown = tree;
      for (const segment of path) node = (node as Record<string, unknown>)[segment];
      const value = String((node as Record<string, unknown>).$value);
      assert.match(value, /^[\d.]+rem$/, path.join("."));
      return parseFloat(value) * 16;
    };
    const expected: Array<[string, string, number]> = [["HzTouchTargetMin", "x:Double", 44]];
    for (const name of ["xs", "sm", "base", "lg", "xl", "2xl", "3xl", "4xl"]) {
      expected.push([`HzFontSize${pascalCase(name)}`, "x:Double", rem(["typography", "fontSize", name])]);
    }
    for (const name of ["sm", "md", "lg", "xl", "2xl", "card", "paper"]) expected.push([`HzRadius${pascalCase(name)}`, "CornerRadius", rem(["radius", name])]);
    for (const name of ["unit", "xs", "sm", "md", "lg", "xl", "2xl"]) expected.push([`HzSpacing${pascalCase(name)}`, "x:Double", rem(["spacing", name])]);
    assert.deepEqual(entries, expected);
    for (const [key, value] of [["HzFontSize2xl", 24], ["HzFontSizeBase", 16], ["HzRadiusCard", 16], ["HzRadiusPaper", 18], ["HzSpacingUnit", 4]] as const) {
      assert.ok(expected.some(([name, , px]) => name === key && px === value), `${key} = ${value}`);
    }
    for (const theme of WINUI_THEMES) {
      const keys = xamlKeys(themeDictionary(xaml, theme));
      for (const [key] of expected) assert.ok(!keys.includes(key), `${theme} must not shadow ${key}`);
    }

    const broken = tokens();
    const radius = broken.radius as Record<string, unknown>;
    delete radius.paper;
    ((broken.spacing as Record<string, Record<string, unknown>>).unit).$value = "0.5em";
    ((broken.typography as Record<string, Record<string, Record<string, unknown>>>).fontSize.base).$value = "0";
    const color = colorsOf(broken);
    delete color.light.exitBeacon;
    delete color.dark.exitBeacon;
    const errors = errorMessages(validateTokens(broken)).join("\n");
    assert.match(errors, /radius\.paper: the WinUI resource HzRadiusPaper needs a non-negative px or rem dimension/);
    assert.match(errors, /spacing\.unit: the WinUI resource HzSpacingUnit needs a non-negative px or rem dimension/);
    assert.match(errors, /typography\.fontSize\.base: the WinUI resource HzFontSizeBase needs a positive px or rem dimension/);
    assert.match(errors, /color\.\{light,dark\}\.exitBeacon: required color token missing/);
  });

  test("Strings.g.cs has a property for every LocaleKeys constant, under the same name and doc comment", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    assert.deepEqual(errorMessages(result.issues), []);
    const localeKeys = result.files.find((file) => file.path === PATHS.mauiLocaleKeys)?.content ?? "";
    const strings = result.files.find((file) => file.path === PATHS.winuiStrings)?.content ?? "";
    assert.ok(strings.startsWith(`// ${GENERATED_BY}\n// <auto-generated />\n`));
    const constants = [...localeKeys.matchAll(/^ {4}public const string (\w+) = "/gm)].map((match) => match[1]);
    const properties = [...strings.matchAll(/^ {4}public string (\w+) => Get\(LocaleKeys\.(\w+)\);$/gm)];
    assert.ok(constants.length > 800, `expected 800+ constants, got ${constants.length}`);
    assert.deepEqual(properties.map((match) => match[1]), constants);
    for (const match of properties) assert.equal(match[1], match[2]);
    const summaries = (text: string): string[] =>
      [...text.matchAll(/^ {4}(\/\/\/ <summary>.*<\/summary>)\n {4}public (?:const )?string (\w+)/gm)].map((match) => `${match[2]} ${match[1]}`);
    assert.deepEqual(summaries(strings), summaries(localeKeys));
    assert.equal((strings.match(/^ {4}public /gm) ?? []).length, constants.length, "nothing but the properties");
  });

  test("UnsealText.g.cs has a constant and a property for every unseal.* key of the real locales", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    assert.deepEqual(errorMessages(result.issues), []);
    assert.deepEqual(
      result.issues.filter((issue) => issue.message.includes("key-PC app")),
      [],
      "no unseal.* key needs a numeric suffix"
    );
    const text = result.files.find((file) => file.path === PATHS.unsealText)?.content ?? "";
    const reference = readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale("ko_KR")));
    const own = Object.keys(reference).filter((key) => key.startsWith(UNSEAL_KEY_PREFIX));
    assert.ok(own.length > 100, `expected 100+ unseal.* keys, got ${own.length}`);
    const constants = [...text.matchAll(/^ {4}public const string (\w+) = "([^"]+)";$/gm)];
    assert.deepEqual(
      constants.map((match) => match[2]),
      [...own].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
    );
    const properties = [...text.matchAll(/^ {4}public string (\w+) => Get\(UnsealKeys\.(\w+)\);$/gm)];
    assert.deepEqual(
      properties.map((match) => match[1]),
      constants.map((match) => match[1])
    );
    for (const match of properties) assert.equal(match[1], match[2]);
  });

  test("CLI: a hand edit is stale, a deleted file missing, a leftover generated file orphaned; a write repairs them", () => {
    const root = makeTempRoot({ openapi: false });
    try {
      const first = runCli(["--root", root]);
      assert.equal(first.status, 0, first.output);
      assert.match(first.output, /wrote {6}apps\/native\/winui\/Themes\/Tokens\.g\.xaml/, "the folders are created");
      assert.match(first.output, /wrote {6}apps\/native\/winui\/Localization\/Strings\.g\.cs/);
      const tokensFile = join(root, PATHS.winuiTokens);
      const stringsFile = join(root, PATHS.winuiStrings);
      const generatedTokens = readFileSync(tokensFile, "utf8");
      const generatedStrings = readFileSync(stringsFile, "utf8");

      // Hand-written files next to the outputs (the other half of Strings, the app's styles) are never touched.
      const handStrings = join(dirname(stringsFile), "Strings.cs");
      const handStyles = join(dirname(tokensFile), "Styles.xaml");
      writeFileSync(handStrings, "namespace Hz46.WinUI.Localization;\n\npublic sealed partial class Strings;\n");
      writeFileSync(handStyles, '<ResourceDictionary xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" />\n');
      const clean = runCli(["--check", "--root", root]);
      assert.equal(clean.status, 0, clean.output);

      writeFileSync(tokensFile, generatedTokens.replace('<x:Double x:Key="HzTouchTargetMin">44', '<x:Double x:Key="HzTouchTargetMin">40'));
      unlinkSync(stringsFile);
      // Left behind by a renamed output: the generated header, but no output has that path.
      const oldTokens = join(dirname(tokensFile), "Tokens.old.g.xaml");
      const oldStrings = join(dirname(stringsFile), "AppStrings.g.cs");
      writeFileSync(oldTokens, generatedTokens);
      writeFileSync(oldStrings, generatedStrings.replace(/\n/g, "\r\n"));
      const check = runCli(["--check", "--root", root]);
      assert.equal(check.status, 1, check.output);
      assert.match(check.output, /1 stale, 1 missing, 2 orphaned generated file\(s\)/);
      assert.match(check.output, /stale {4}apps\/native\/winui\/Themes\/Tokens\.g\.xaml/);
      assert.match(check.output, /missing {2}apps\/native\/winui\/Localization\/Strings\.g\.cs/);
      assert.match(check.output, /orphaned apps\/native\/winui\/Localization\/AppStrings\.g\.cs \(generated, but no output has this path\)/);
      assert.match(check.output, /orphaned apps\/native\/winui\/Themes\/Tokens\.old\.g\.xaml \(generated, but no output has this path\)/);
      assert.doesNotMatch(check.output, /Strings\.cs|Styles\.xaml/);

      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      assert.match(write.output, /removed {4}apps\/native\/winui\/Themes\/Tokens\.old\.g\.xaml \(generated, but no output has this path\)/);
      assert.match(write.output, /removed {4}apps\/native\/winui\/Localization\/AppStrings\.g\.cs/);
      assert.equal(existsSync(oldTokens), false);
      assert.equal(existsSync(oldStrings), false);
      assert.equal(readFileSync(tokensFile, "utf8"), generatedTokens);
      assert.equal(readFileSync(stringsFile, "utf8"), generatedStrings);
      assert.equal(readFileSync(handStrings, "utf8"), "namespace Hz46.WinUI.Localization;\n\npublic sealed partial class Strings;\n");
      assert.ok(existsSync(handStyles));
      assert.equal(runCli(["--check", "--root", root]).status, 0, "a write repairs everything");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("OpenAPI generation", () => {
  const issues: Issue[] = [];
  const api = readApiDocument(readFileSync(join(fixtures, "openapi.fixture.json"), "utf8"), issues) as ApiDocument;

  test("fixture parses without issues", () => {
    assert.ok(api);
    assert.deepEqual(issues, []);
    assert.deepEqual(validateApiDocument(api), []);
    assert.equal(api.names.length, 16);
  });

  test("TypeScript output", () => {
    const ts = renderApiTypeScript(api);
    assert.ok(ts.startsWith(`// ${GENERATED_BY}\n`));
    const expectations: RegExp[] = [
      /^export type LetterStatus = "DRAFT" \| "PENDING" \| "APPROVED" \| "REJECTED" \| "ROUTED_TO_SUPPORT";$/m,
      /^export const LetterStatusValues = \["DRAFT", "PENDING", "APPROVED", "REJECTED", "ROUTED_TO_SUPPORT"\] as const;$/m,
      /^\/\*\* A letter as seen by its author\. \*\/\nexport interface LetterDto \{$/m,
      /^ {2}id: string;$/m,
      /^ {2}status: LetterStatus;$/m,
      /^ {2}riskLevel\?: RiskLevel \| null;$/m,
      /^ {2}excerpt\?: string \| null;$/m,
      /^ {2}tags: string\[\];$/m,
      /^ {2}\/\*\* @format date-time \*\/\n {2}dispatchedAt: string \| null;$/m,
      /^ {2}replies\?: ReplyDto\[\];$/m,
      /^ {2}meta\?: Record<string, string>;$/m,
      /^ {2}\/\*\* @deprecated \*\/\n {2}legacyCode\?: string \| null;$/m,
      /^ {2}"content-type"\?: string;$/m,
      /^export type HzEvent = LeaseUpdated \| ReplyDelivered;$/m,
      /^ {2}kind: "lease\.updated";$/m,
      /^export type AudienceKind = "USER" \| "STAFF";$/m,
      /^export type PageOfLetters = PageInfo & \{\n {2}items: LetterDto\[\];\n\};$/m,
      /^ {2}fields\?: FieldError\[\] \| null;$/m,
      /^ {2}type: "ADVICE" \| "COMFORT" \| "JUST_BEING_HEARD" \| "SIMILAR_EXPERIENCES";$/m,
      /^ {2}extra\?: unknown;\n {2}\[key: string\]: unknown;$/m,
      /^export type Tags = string\[\];$/m
    ];
    for (const pattern of expectations) assert.match(ts, pattern);
  });

  test("C# output", () => {
    const cs = renderApiCSharp(api);
    assert.ok(cs.startsWith(`// ${GENERATED_BY}\n// <auto-generated />\n`));
    const expectations: RegExp[] = [
      /^#nullable enable$/m,
      /^namespace Hz46\.Core\.Generated;$/m,
      /^\[JsonConverter\(typeof\(LetterStatusJsonConverter\)\)\]\npublic enum LetterStatus$/m,
      /^ {4}RoutedToSupport,\n {4}\/\/\/ <summary>A value this build does not know: a newer server sent it\. Writing it throws\.<\/summary>\n {4}Unrecognized = -1\n\}$/m,
      /^ {4}\("ROUTED_TO_SUPPORT", LetterStatus\.RoutedToSupport\)\);$/m,
      /^public sealed record LetterDto$/m,
      /^ {4}\[JsonPropertyName\("id"\)\]\n {4}public required string Id \{ get; init; \}$/m,
      /^ {4}public required LetterStatus Status \{ get; init; \}$/m,
      /^ {4}\[JsonPropertyName\("riskLevel"\)\]\n {4}\[JsonIgnore\(Condition = JsonIgnoreCondition\.WhenWritingNull\)\]\n {4}public RiskLevel\? RiskLevel \{ get; init; \}$/m,
      /^ {4}public string\? Excerpt \{ get; init; \}$/m,
      /^ {4}public required IReadOnlyList<string> Tags \{ get; init; \}$/m,
      /^ {4}public required DateTimeOffset CreatedAt \{ get; init; \}$/m,
      /^ {4}public required DateTimeOffset\? DispatchedAt \{ get; init; \}$/m,
      /^ {4}public required int ReplyCount \{ get; init; \}$/m,
      /^ {4}public double\? TrustScore \{ get; init; \}$/m,
      /^ {4}public IReadOnlyList<ReplyDto>\? Replies \{ get; init; \}$/m,
      /^ {4}public IReadOnlyDictionary<string, string>\? Meta \{ get; init; \}$/m,
      /^ {4}\/\/\/ <remarks>Deprecated\.<\/remarks>$/m,
      /^ {4}\[JsonPropertyName\("content-type"\)\]\n {4}\[JsonIgnore\(Condition = JsonIgnoreCondition\.WhenWritingNull\)\]\n {4}public string\? ContentType \{ get; init; \}$/m,
      /^ {4}public required long RemainingSeconds \{ get; init; \}$/m,
      /^ {4}public required LeaseUpdatedKind Kind \{ get; init; \}$/m,
      /^public enum ReplyDtoType$/m,
      /^ {4}\("JUST_BEING_HEARD", ReplyDtoType\.JustBeingHeard\),$/m,
      /^public enum AudienceKind$/m,
      /^ {4}\/\/\/ <remarks>JSON shape: oneOf\/anyOf: LeaseUpdated \| ReplyDelivered\.<\/remarks>\n {4}\[JsonPropertyName\("event"\)\]\n {4}public required JsonElement Event \{ get; init; \}$/m,
      /^ {4}public IReadOnlyList<string>\? Tags \{ get; init; \}$/m,
      /^public sealed record PageOfLetters\n\{\n {4}\[JsonPropertyName\("page"\)\]\n {4}public required int Page \{ get; init; \}$/m,
      /^ {4}public required IReadOnlyList<LetterDto> Items \{ get; init; \}$/m,
      /^ {4}\[JsonExtensionData\]\n {4}public Dictionary<string, JsonElement>\? AdditionalProperties \{ get; init; \}$/m,
      /^ {4}public SettingsPatchTheme\? Theme \{ get; init; \}$/m,
      /^ {4}public JsonElement\? Extra \{ get; init; \}$/m
    ];
    for (const pattern of expectations) assert.match(cs, pattern);
    assert.doesNotMatch(cs, /record (Tags|HzEvent)\b/, "aliases and non-enum unions are not declared");
    // Balanced braces: a cheap structural sanity check of the emitted C#.
    assert.equal((cs.match(/\{/g) ?? []).length, (cs.match(/\}/g) ?? []).length);
  });

  test("missing $ref targets are errors", () => {
    const broken = readApiDocument(
      JSON.stringify({ openapi: "3.1.0", components: { schemas: { A: { type: "object", properties: { b: { $ref: "#/components/schemas/B" } } } } } }),
      []
    ) as ApiDocument;
    assert.match(errorMessages(validateApiDocument(broken)).join("\n"), /components\.schemas\.A\.b: \$ref to missing schema "B"/);
  });

  describe("client defaults (x-hz-client-defaults)", () => {
    const docWith = (schemas: Record<string, unknown>): ApiDocument =>
      readApiDocument(JSON.stringify({ openapi: "3.1.0", components: { schemas } }), []) as ApiDocument;
    const marked = (properties: Record<string, unknown>, extra: Record<string, unknown> = {}): Record<string, unknown> => ({
      type: "object",
      "x-hz-client-defaults": true,
      properties,
      ...extra
    });

    test("unmarked schemas emit no defaults, even when every property declares one", () => {
      const doc = docWith({
        Plain: { type: "object", properties: { a: { type: "integer", default: 1 } } },
        Off: marked({ a: { type: "integer", default: 1 } }, { "x-hz-client-defaults": false })
      });
      assert.deepEqual(validateApiDocument(doc), []);
      for (const source of [renderApiTypeScript(doc), renderApiCSharp(doc), renderApiTypeScript(api), renderApiCSharp(api)]) {
        assert.doesNotMatch(source, /export const \w+Defaults|public static \w+ Defaults/);
      }
    });

    test("every problem with a marked schema is a validation error", () => {
      const doc = docWith({
        BadMarker: marked({ a: { type: "boolean", default: true } }, { "x-hz-client-defaults": "yes" }),
        Clash: marked({ defaults: { type: "boolean", default: true } }),
        NoDefault: marked({ a: { type: "integer" } }),
        NotAnObject: { type: "string", "x-hz-client-defaults": true },
        Taken: marked({ a: { type: "number", default: 1 } }),
        TakenDefaults: { type: "object", properties: { b: { type: "string" } } },
        Unsupported: marked({
          a: { type: "array", items: { type: "string" }, default: [] },
          b: { type: "string", format: "date-time", default: "2026-11-04T00:00:00Z" },
          c: { type: ["integer", "null"], default: null }
        }),
        WrongType: marked({
          a: { type: "integer", default: "40" },
          b: { type: "integer", format: "int32", default: 2147483648 },
          c: { type: "integer", format: "uint64", default: -1 }
        })
      });
      const file = "shared/openapi/openapi.v1.json";
      assert.deepEqual(errorMessages(validateApiDocument(doc)), [
        `${file}: components.schemas.BadMarker: x-hz-client-defaults must be true or false`,
        `${file}: components.schemas.Clash.defaults: clashes with the C# member Defaults (x-hz-client-defaults)`,
        `${file}: components.schemas.NoDefault.a: declares no default (x-hz-client-defaults)`,
        `${file}: components.schemas.NotAnObject: x-hz-client-defaults needs a non-nullable object schema with properties`,
        `${file}: components.schemas.Unsupported.a: defaults are not supported for array properties (x-hz-client-defaults)`,
        `${file}: components.schemas.Unsupported.b: defaults are not supported for format date-time (x-hz-client-defaults)`,
        `${file}: components.schemas.Unsupported.c: default null is not an integer (x-hz-client-defaults)`,
        `${file}: components.schemas.WrongType.a: default "40" is not an integer (x-hz-client-defaults)`,
        `${file}: components.schemas.WrongType.b: default 2147483648 does not fit a C# int (x-hz-client-defaults)`,
        `${file}: components.schemas.WrongType.c: default -1 is negative (x-hz-client-defaults)`,
        `${file}: components.schemas.Taken: the TypeScript constant TakenDefaults (x-hz-client-defaults) is taken by a schema`
      ]);
    });

    test("C# escapes the line separators that JSON.stringify keeps raw", () => {
      const separators = String.fromCharCode(0x85, 0x2028, 0x2029);
      const doc = docWith({ Copy: marked({ text: { type: "string", default: `a${separators}b` } }, { required: ["text"] }) });
      assert.deepEqual(validateApiDocument(doc), []);
      const cs = renderApiCSharp(doc);
      const escaped = ["0085", "2028", "2029"].map((hex) => `${"\\"}u${hex}`).join("");
      assert.ok(cs.includes(`    public string Text { get; init; } = "a${escaped}b";\n`), cs);
      assert.ok(![...separators].some((separator) => cs.includes(separator)));
      assert.ok(renderApiTypeScript(doc).includes(`  text: ${JSON.stringify(`a${separators}b`)}\n`));
    });
  });

  test("TypeScript names are unique, keep exact identifiers and avoid reserved names (order-independent)", () => {
    const names = ["a.b", "a_b", "Record", "Readonly", "string", "9lives", "Ok", "Page<T>"];
    const first = assignTsNames(names);
    const second = assignTsNames([...names].reverse());
    assert.deepEqual([...first.byName.entries()].sort(), [...second.byName.entries()].sort());
    assert.equal(first.byName.get("a_b"), "a_b", "an exact identifier keeps its name");
    assert.equal(first.byName.get("a.b"), "a_b2");
    assert.equal(first.byName.get("Record"), "Record2", "the generated file references the global Record<K, V>");
    assert.equal(first.byName.get("Readonly"), "Readonly2", "client defaults reference the global Readonly<T>");
    assert.equal(first.byName.get("string"), "string2", "predefined type names are reserved (TS2457)");
    assert.equal(first.byName.get("9lives"), "_9lives");
    assert.equal(first.byName.get("Ok"), "Ok");
    assert.equal(first.byName.get("Page<T>"), "Page_T_");
    assert.equal(new Set(first.byName.values()).size, names.length);
    assert.equal(first.renamed.length, 4, first.renamed.join("\n"));
  });

  describe("edge cases (openapi-edge.fixture.json)", () => {
    const edge = loadApi("openapi-edge.fixture.json");
    const ts = renderApiTypeScript(edge);
    const cs = renderApiCSharp(edge);

    test("name clashes are resolved and reported as warnings", () => {
      const issues = validateApiDocument(edge);
      assert.deepEqual(errorMessages(issues), []);
      assert.deepEqual(warningMessages(issues), [
        'TypeScript name clash resolved: "Record" -> Record2 (Record is reserved)',
        'TypeScript name clash resolved: "a.b" -> a_b2 (a_b is taken)',
        'TypeScript name clash resolved: "string" -> string2 (string is reserved)',
        'C# name clash resolved: "a_b" -> AB2 (AB is taken)'
      ]);
    });

    test("TypeScript: parentheses follow the schema, not quotes or brackets inside doc comments", () => {
      const expectations: RegExp[] = [
        /^ {2}entries: \(\{\n {4}\/\*\* The author's public handle \("quoted", <angled>, \[boxed\], \{braced\}, a \| b & c\)\. \*\/\n {4}handle\?: string;\n {4}\/\*\*\n {5}\* It's the first letter's date\.\n {5}\* @format date-time\n {5}\*\/\n {4}since\?: string;\n {2}\} \| null\)\[\];$/m,
        /^ {2}status: NullableStatus;$/m,
        /^ {2}statuses: NullableStatus\[\];$/m,
        /^ {2}moods\?: \(Mood \| number\)\[\];$/m,
        /^ {2}both\?: \(a_b2 \| a_b\) & NullableOwner;$/m,
        /^ {2}dotted: a_b2;$/m,
        /^ {2}plain: a_b;$/m,
        /^ {2}record: Record2;$/m,
        /^ {2}word: string2;$/m,
        /^ {2}meta: Record<string, string>;$/m,
        /^export type NullableStatus = "OPEN" \| "CLOSED" \| null;$/m,
        /^export type NullableOwner = \{\n {2}id: string;\n\} \| null;$/m,
        /^export interface a_b2 \{$/m,
        /^export interface a_b \{$/m,
        /^export interface Record2 \{$/m,
        /^export type string2 = "S";\nexport const string2Values = \["S"\] as const;$/m
      ];
      for (const pattern of expectations) assert.match(ts, pattern);
    });

    test("TypeScript: no duplicate declarations in either fixture", () => {
      for (const source of [ts, renderApiTypeScript(api)]) {
        const { types, values } = tsDeclarations(source);
        assert.deepEqual(duplicatesOf(types), []);
        assert.deepEqual(duplicatesOf(values), []);
      }
    });

    test("x-hz-client-defaults: both languages embed every property default", () => {
      assert.match(
        ts,
        /^export interface Limits \{\n[\s\S]*?\n\}\n\/\*\* The `default` of every `Limits` property \(`x-hz-client-defaults`\)\. \*\/\nexport const LimitsDefaults: Readonly<Limits> = \{\n {2}maxItems: 4000,\n {2}small: -3,\n {2}huge: 9007199254740991,\n {2}ratio: 0\.5,\n {2}share: 1e-7,\n {2}label: "say \\"hi\\" \\\\ there",\n {2}enabled: false,\n {2}"optional-flag": true\n\};$/m
      );
      assert.match(
        cs,
        /^public sealed record Limits\n\{\n {4}\[JsonPropertyName\("maxItems"\)\]\n {4}public long MaxItems \{ get; init; \} = 4000;\n\n {4}\[JsonPropertyName\("small"\)\]\n {4}public int Small \{ get; init; \} = -3;\n\n {4}\[JsonPropertyName\("huge"\)\]\n {4}public ulong Huge \{ get; init; \} = 9007199254740991;\n\n {4}\[JsonPropertyName\("ratio"\)\]\n {4}public float Ratio \{ get; init; \} = 0\.5f;\n\n {4}\[JsonPropertyName\("share"\)\]\n {4}public double Share \{ get; init; \} = 1e-7;\n\n {4}\[JsonPropertyName\("label"\)\]\n {4}public string Label \{ get; init; \} = "say \\"hi\\" \\\\ there";\n\n {4}\[JsonPropertyName\("enabled"\)\]\n {4}public bool Enabled \{ get; init; \} = false;\n\n {4}\[JsonPropertyName\("optional-flag"\)\]\n {4}public bool OptionalFlag \{ get; init; \} = true;\n\n {4}\/\/\/ <summary>The <c>default<\/c> of every property \(<c>x-hz-client-defaults<\/c>\)\.<\/summary>\n {4}public static Limits Defaults \{ get; \} = new\(\);\n\}$/m
      );
    });

    test("C#: a $ref to a nullable component is nullable at the use site", () => {
      const expectations: RegExp[] = [
        /^ {4}public required IReadOnlyList<FeedEntriesItem\?> Entries \{ get; init; \}$/m,
        /^ {4}public required NullableStatus\? Status \{ get; init; \}$/m,
        /^ {4}public required IReadOnlyList<NullableStatus\?> Statuses \{ get; init; \}$/m,
        /^ {4}public required NullableOwner\? Owner \{ get; init; \}$/m,
        /^ {4}public required FeedKind\? Kind \{ get; init; \}$/m,
        /^ {4}public required AB Dotted \{ get; init; \}$/m,
        /^ {4}public required AB2 Plain \{ get; init; \}$/m,
        /^public enum NullableStatus\n\{\n {4}Open,\n {4}Closed,\n {4}\/\/\/ <summary>[^\n]+<\/summary>\n {4}Unrecognized = -1\n\}$/m
      ];
      for (const pattern of expectations) assert.match(cs, pattern);
    });
  });

  test("generated TypeScript parses and its value exports evaluate (Node type stripping)", () => {
    const dir = mkdtempSync(join(tmpdir(), "hz-contracts-ts-"));
    try {
      writeFileSync(join(dir, "edge.gen.mts"), renderApiTypeScript(loadApi("openapi-edge.fixture.json")));
      writeFileSync(join(dir, "main.gen.mts"), renderApiTypeScript(api));
      writeFileSync(join(dir, "probe.mts"), EDGE_TS_PROBE);
      const run = spawnSync(process.execPath, [join(dir, "probe.mts")], { encoding: "utf8" });
      assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`);
      assert.equal(run.stdout.trim(), "OK");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  const tsc = findTypeScriptCompiler();
  test("generated TypeScript type-checks with the web workspace compiler", { skip: tsc ? false : "typescript is not installed (npm install)" }, () => {
    const dir = mkdtempSync(join(tmpdir(), "hz-contracts-tsc-"));
    try {
      writeFileSync(join(dir, "edge.gen.mts"), renderApiTypeScript(loadApi("openapi-edge.fixture.json")));
      writeFileSync(join(dir, "main.gen.mts"), renderApiTypeScript(api));
      writeFileSync(join(dir, "probe.mts"), EDGE_TS_PROBE);
      const args = ["--noEmit", "--strict", "--skipLibCheck", "--target", "es2022", "--module", "nodenext", "--allowImportingTsExtensions", join(dir, "probe.mts")];
      const compiler = tsc as string;
      const isScript = /\.[cm]?js$/.test(compiler) || readFileSync(compiler, "utf8").startsWith("#!/usr/bin/env node");
      const run = isScript
        ? spawnSync(process.execPath, [compiler, ...args], { encoding: "utf8" })
        : spawnSync(compiler, args, { encoding: "utf8" });
      assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  const dotnet = findDotnet();
  test(
    "generated C# compiles warning-free on net11.0, round-trips JSON (incl. LocaleKeys and the WinUI Strings) and reads older and newer servers",
    { skip: dotnet ? false : "no .NET 11 SDK found (set DOTNET_ROOT)", timeout: 300_000 },
    () => {
      const keys = [
        ...Object.keys(readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale("ko_KR")))),
        "equals",
        "get.hash.code",
        "get.type",
        "to.string",
        "reference.equals",
        "memberwise.clone",
        "finalize",
        "strings",
        "get",
        "property.changed"
      ];
      const reference = readJson<LocaleMap>(join(DEFAULT_ROOT, PATHS.locale("ko_KR")));
      const identifiers = buildCSharpIdentifierMap(keys);
      const edgeCs = renderApiCSharp(loadApi("openapi-edge.fixture.json")).replace(
        /^namespace Hz46\.Core\.Generated;$/m,
        "namespace Hz46.Core.Generated.Edge;"
      );
      const compatCs = renderApiCSharp(loadApi("openapi-compat.fixture.json"), OLDER_SERVER_BASELINE).replace(
        /^namespace Hz46\.Core\.Generated;$/m,
        "namespace Hz46.Core.Generated.Compat;"
      );
      const buildDefaults = buildOutputs(DEFAULT_ROOT).files.find((entry) => entry.path === PATHS.mauiBuildDefaults);
      assert.ok(buildDefaults, "BuildDefaults.g.cs must be generated");
      const result = runCSharpProbe(dotnet as string, {
        "ApiModels.g.cs": renderApiCSharp(api),
        "EdgeModels.g.cs": edgeCs,
        "CompatModels.g.cs": compatCs,
        "LocaleKeys.g.cs": renderCSharpLocaleKeys(keys, reference, "ko_KR", identifiers),
        "Strings.g.cs": renderWinUiStrings(keys, reference, "ko_KR", identifiers),
        "Strings.cs": WINUI_STRINGS_HALF,
        "UnsealText.g.cs": renderUnsealText(
          [...keys, "unseal.get", "unseal.format", "unseal.to.string"],
          reference,
          "ko_KR",
          buildUnsealIdentifierMap([...keys, "unseal.get", "unseal.format", "unseal.to.string"])
        ),
        "UnsealText.cs": UNSEAL_TEXT_HALF,
        "BuildDefaults.g.cs": buildDefaults.content,
        "Program.cs": EDGE_CS_PROBE
      });
      assert.ok(result.ok, result.output);
      assert.match(result.output, /^OK$/m);
    }
  );
});

/** The hand-written half of the WinUI Strings class as apps/native/winui shapes it (Get, PropertyChanged), on a plain lookup. */
const WINUI_STRINGS_HALF = `using System;
using System.ComponentModel;

namespace Hz46.WinUI.Localization;

public sealed partial class Strings : INotifyPropertyChanged
{
    private readonly Func<string, string> _lookup;

    public Strings(Func<string, string> lookup, Action<Action> onLocaleChanged)
    {
        _lookup = lookup;
        onLocaleChanged(() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty)));
    }

    public event PropertyChangedEventHandler? PropertyChanged;

    private string Get(string key) => _lookup(key);
}
`;

/** The hand-written half of the key-PC app's UnsealText as apps/native/unseal shapes it (Get, Format, PropertyChanged). */
const UNSEAL_TEXT_HALF = `using System;
using System.ComponentModel;

namespace Hz46.Unseal.Core.Localization;

public sealed partial class UnsealText : INotifyPropertyChanged
{
    private readonly Func<string, string> _lookup;

    public UnsealText(Func<string, string> lookup) => _lookup = lookup;

    public event PropertyChangedEventHandler? PropertyChanged;

    public string Get(string key) => _lookup(key);

    public string Format(string key, params (string Name, string Value)[] values)
    {
        var text = Get(key);
        foreach (var (name, value) in values) text = text.Replace("{" + name + "}", value, StringComparison.Ordinal);
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));
        return text;
    }
}
`;

/** Type-level and runtime probe of the edge fixture's TypeScript (also imports the main fixture's output). */
const EDGE_TS_PROBE = `import { LimitsDefaults, MoodValues, NullableStatusValues, string2Values } from "./edge.gen.mts";
import type { Feed, Limits, NullableOwner } from "./edge.gen.mts";
import { LetterStatusValues } from "./main.gen.mts";

const limits: Readonly<Limits> = LimitsDefaults;
const label = "say " + String.fromCharCode(34) + "hi" + String.fromCharCode(34) + " " + String.fromCharCode(92) + " there";
if (limits.maxItems !== 4000 || limits.small !== -3 || limits.huge !== Number.MAX_SAFE_INTEGER) throw new Error("integer defaults");
if (limits.ratio !== 0.5 || limits.share !== 1e-7 || limits.label !== label) throw new Error("number and string defaults");
if (limits.enabled !== false || limits["optional-flag"] !== true) throw new Error("boolean defaults");

const owner: NullableOwner = null;
const feed: Feed = {
  entries: [null, { handle: "x", since: "2026-11-02T00:00:00Z" }],
  status: null,
  statuses: ["OPEN", null],
  owner,
  kind: "CALM",
  moods: ["HEAVY", 3],
  both: { x: 1, id: "o" },
  dotted: { x: 1 },
  plain: { y: "y" },
  record: { z: true },
  word: "S",
  meta: { a: "b" }
};
const values = JSON.stringify([MoodValues, NullableStatusValues, string2Values, LetterStatusValues.length]);
if (values !== '[["CALM","HEAVY"],["OPEN","CLOSED"],["S"],5]') throw new Error(\`unexpected values \${values}\`);
if (feed.entries.length !== 2) throw new Error("entries");
console.log("OK");
`;

/**
 * Deserializes edge-case JSON into the generated records (a null for a nullable component used to throw), and older
 * and newer servers' responses into the compatibility fixture's records, also through a source-generated context like
 * the MAUI HzJsonContext (System.Text.Json enforces C# required members either way).
 */
const EDGE_CS_PROBE = `using System;
using System.Linq;
using System.Text.Json;
using System.Text.Json.Serialization;
using Hz46.Core.Localization;
using Compat = Hz46.Core.Generated.Compat;
using Edge = Hz46.Core.Generated.Edge;

[JsonSourceGenerationOptions(JsonSerializerDefaults.Web)]
[JsonSerializable(typeof(Compat.NoteResponse))]
[JsonSerializable(typeof(Compat.NoteCreated))]
[JsonSerializable(typeof(Compat.NoteRequest))]
[JsonSerializable(typeof(Compat.MoodUpdate))]
internal sealed partial class CompatJson : JsonSerializerContext;

internal static class Program
{
    private static int failures;

    private static void Check(bool condition, string what)
    {
        if (condition) return;
        Console.Error.WriteLine("FAIL " + what);
        failures++;
    }

    private static void Throws(Action action, string what)
    {
        try
        {
            action();
        }
        catch (JsonException)
        {
            return;
        }
        Check(false, what + " (no JsonException)");
    }

    /// <summary>An older server's response lacks the properties that are newer than the compatibility baseline.</summary>
    private static void OlderServers()
    {
        const string older = """
            {"id":"n1","note":{"text":"hi"},"createdAt":"2026-11-04T00:00:00Z","author":{"handle":"h"}}
            """;
        var parsed = new[] { JsonSerializer.Deserialize<Compat.NoteResponse>(older)!, JsonSerializer.Deserialize(older, CompatJson.Default.NoteResponse)! };
        foreach (var note in parsed)
        {
            Check(note.Id == "n1" && note.Note.Text == "hi" && note.Author.Handle == "h", "the baseline properties of an older response");
            Check(note.Pinned is null && note.Mood is null && note.Tags is null && note.Words is null, "newer properties are absent");
            Check(note.Author.Since is null && note.Note.EditedAt is null, "newer properties of nested objects are absent");
        }
        var created = JsonSerializer.Deserialize("""{"noteId":"n1"}""", CompatJson.Default.NoteCreated)!;
        Check(created.NoteId == "n1" && created.At is null, "an older server's event");

        const string current = """
            {"id":"n1","note":{"text":"hi","editedAt":null},"createdAt":"2026-11-04T00:00:00Z",
             "author":{"handle":"h","since":"2026-11-01T00:00:00Z"},"pinned":true,"mood":"HEAVY","tags":["a"],"words":3}
            """;
        var full = JsonSerializer.Deserialize(current, CompatJson.Default.NoteResponse)!;
        Check(full.Pinned == true && full.Mood == Compat.Mood.Heavy && full.Tags?.Count == 1 && full.Words == 3, "the current response");
        Check(full.Author.Since == new DateTimeOffset(2026, 11, 1, 0, 0, 0, TimeSpan.Zero), "the current nested object");

        Throws(() => JsonSerializer.Deserialize("""{"note":{"text":"hi"},"createdAt":"2026-11-04T00:00:00Z","author":{"handle":"h"}}""",
            CompatJson.Default.NoteResponse), "a baseline property stays required");
        Throws(() => JsonSerializer.Deserialize("""{"id":"n1","note":{},"createdAt":"2026-11-04T00:00:00Z","author":{"handle":"h"}}""",
            CompatJson.Default.NoteResponse), "a baseline property of a nested component stays required");
        Throws(() => JsonSerializer.Deserialize("""{"body":"b","mood":"CALM"}""", CompatJson.Default.NoteRequest), "request bodies keep every required property");
        Throws(() => JsonSerializer.Deserialize("""{"note":null}""", CompatJson.Default.MoodUpdate), "a schema shared with requests stays required");
        var request = new Compat.NoteRequest { Body = "b", Mood = Compat.Mood.Calm, Pinned = false };
        Check(JsonSerializer.Serialize(request, CompatJson.Default.NoteRequest) == """{"body":"b","mood":"CALM","pinned":false}""", "request serialization");
    }

    /// <summary>A newer server's response carries enum values this build does not know: they read as Unrecognized.</summary>
    private static void NewerServers()
    {
        const string newer = """
            {"id":"n1","note":{"text":"hi","editedAt":null},"createdAt":"2026-11-04T00:00:00Z",
             "author":{"handle":"h","since":"2026-11-01T00:00:00Z"},"pinned":true,"mood":"ELATED","tags":[],"words":1,
             "format":"RICH","history":["CALM","ELATED","HEAVY"]}
            """;
        var parsed = new[] { JsonSerializer.Deserialize<Compat.NoteResponse>(newer)!, JsonSerializer.Deserialize(newer, CompatJson.Default.NoteResponse)! };
        foreach (var note in parsed)
        {
            Check(note.Mood == Compat.Mood.Unrecognized && note.Format == Compat.NoteResponseFormat.Unrecognized, "unknown values read as Unrecognized");
            Check(note.History?.SequenceEqual(new[] { Compat.Mood.Calm, Compat.Mood.Unrecognized, Compat.Mood.Heavy }) == true, "unknown array items");
            Check(note.Id == "n1" && note.Words == 1 && note.Author.Handle == "h", "the rest of the response");
        }
        var known = JsonSerializer.Deserialize("""{"mood":"\\u0048EAVY","note":null}""", CompatJson.Default.MoodUpdate)!;
        Check(known.Mood == Compat.Mood.Heavy, "an escaped known name");
        var statuses = JsonSerializer.Deserialize<Edge.NullableStatus?[]>("""["OPEN",null,"PAUSED"]""")!;
        Check(statuses.SequenceEqual(new Edge.NullableStatus?[] { Edge.NullableStatus.Open, null, Edge.NullableStatus.Unrecognized }), "nullable open enums");

        Throws(() => JsonSerializer.Serialize(new Compat.MoodUpdate { Mood = Compat.Mood.Unrecognized }, CompatJson.Default.MoodUpdate), "Unrecognized is never written");
        Throws(() => JsonSerializer.Serialize(new Compat.MoodUpdate { Mood = (Compat.Mood)7 }), "a value without a wire name is never written");
        Throws(() => JsonSerializer.Deserialize("""{"mood":3}""", CompatJson.Default.MoodUpdate), "a number is not a name");
        Throws(() => JsonSerializer.Deserialize("""{"mood":null}""", CompatJson.Default.MoodUpdate), "null is not a name");
        Throws(() => JsonSerializer.Deserialize("""{"body":"b","mood":"CALM","pinned":false,"visibility":"FRIENDS"}""", CompatJson.Default.NoteRequest),
            "an enum that only requests use stays strict");
        Throws(() => JsonSerializer.Deserialize("""{"body":"b","mood":"CALM","pinned":false,"format":"RICH"}""", CompatJson.Default.NoteRequest),
            "an inline enum of a request body stays strict");
        Check(!Enum.GetNames<Compat.Visibility>().Contains("Unrecognized"), "an enum that only requests use has no Unrecognized member");
        var request = new Compat.NoteRequest
        {
            Body = "b", Mood = Compat.Mood.Heavy, Pinned = true, Visibility = Compat.Visibility.Shared, Format = Compat.NoteRequestFormat.Markdown,
        };
        Check(JsonSerializer.Serialize(request, CompatJson.Default.NoteRequest) == """{"body":"b","mood":"HEAVY","pinned":true,"visibility":"SHARED","format":"MARKDOWN"}""",
            "known values are written by name");
    }

    private static int Main()
    {
        OlderServers();
        NewerServers();
        const string json = """
            {"entries":[null,{"handle":"x","since":"2026-11-02T00:00:00Z"}],"status":null,"statuses":["OPEN",null],
             "owner":null,"kind":"CALM","moods":["HEAVY",3],"dotted":{"x":1},"plain":{"y":"y"},"record":{"z":true},
             "word":"S","meta":{"a":"b"}}
            """;
        var feed = JsonSerializer.Deserialize<Edge.Feed>(json)!;
        Check(feed.Entries.Count == 2 && feed.Entries[0] is null && feed.Entries[1]?.Handle == "x", "nullable inline items");
        Check(feed.Status is null, "null for a $ref to a nullable enum");
        Check(feed.Statuses.SequenceEqual(new Edge.NullableStatus?[] { Edge.NullableStatus.Open, null }), "nullable enum items");
        Check(feed.Owner is null, "null for a $ref to a nullable object");
        Check(feed.Kind == Edge.FeedKind.Calm, "merged enum");
        Check(feed.Dotted.X == 1 && feed.Plain.Y == "y" && feed.Record.Z == true && feed.Word == Edge.String.S, "renamed types");
        var again = JsonSerializer.Deserialize<Edge.Feed>(JsonSerializer.Serialize(feed))!;
        Check(again.Status is null && again.Owner is null && again.Kind == Edge.FeedKind.Calm && again.Entries[0] is null, "round trip");
        var filled = JsonSerializer.Deserialize<Edge.Feed>(
            json.Replace("\\"status\\":null", "\\"status\\":\\"CLOSED\\"").Replace("\\"owner\\":null", "\\"owner\\":{\\"id\\":\\"o\\"}"))!;
        Check(filled.Status == Edge.NullableStatus.Closed && filled.Owner?.Id == "o", "non-null values");
        var limits = Edge.Limits.Defaults;
        var label = string.Concat("say ", (char)34, "hi", (char)34, " ", (char)92, " there");
        Check(limits.MaxItems == 4000 && limits.Small == -3 && limits.Huge == 9007199254740991UL, "integer defaults");
        Check(limits.Ratio == 0.5f && limits.Share == 1e-7 && limits.Label == label, "number and string defaults");
        Check(!limits.Enabled && limits.OptionalFlag == true, "boolean defaults");
        var limitsJson = JsonSerializer.Serialize(limits);
        Check(!limitsJson.Contains("efaults"), "the static defaults are not serialized: " + limitsJson);
        Check(JsonSerializer.Deserialize<Edge.Limits>(limitsJson) == limits, "defaults round-trip");
        Check(JsonSerializer.Deserialize<Edge.Limits>("{}") == limits, "a property an older server omits keeps its default");
        Check(Hz46.Core.Generated.BuildDefaults.LeaseDurationMinutes > 0 && Hz46.Core.Generated.BuildDefaults.MigrationCodePrefix.Length > 0, "build defaults");
        Check(LocaleKeys.Equals_2 == "equals" && LocaleKeys.GetHashCode_2 == "get.hash.code" && LocaleKeys.ToString_2 == "to.string", "reserved members");
        Check(LocaleKeys.All.Count == LocaleKeys.Count, "LocaleKeys.All");
        Action? localeChanged = null;
        var strings = new Hz46.WinUI.Localization.Strings(key => "<" + key + ">", raise => localeChanged = raise);
        var notified = 0;
        strings.PropertyChanged += (_, e) => notified += e.PropertyName == string.Empty ? 1 : 0;
        localeChanged?.Invoke();
        Check(strings.WriteTitle == "<write.title>" && strings.Equals_2 == "<equals>" && strings.Get_2 == "<get>", "WinUI Strings read through Get");
        Check(strings.Strings_2 == "<strings>" && strings.PropertyChanged_2 == "<property.changed>", "WinUI Strings: reserved names");
        Check(notified == 1, "WinUI Strings: one change for every property");
        Console.WriteLine(failures == 0 ? "OK" : "FAILED");
        return failures == 0 ? 0 : 1;
    }
}
`;

describe("compatibility baseline (MAUI also reads older servers)", () => {
  const compat = loadApi("openapi-compat.fixture.json");
  const cs = renderApiCSharp(compat, OLDER_SERVER_BASELINE);
  const sortedEntries = (baseline: CompatBaseline): Record<string, string[]> =>
    Object.fromEntries([...baseline].map(([key, names]) => [key, [...names].sort()]));

  test("the baseline lists the required properties of every object responses carry, not of request bodies", () => {
    const full = buildCompatBaseline(compat);
    assert.deepEqual(sortedEntries(full), {
      MoodUpdate: ["mood"],
      Note: ["editedAt", "text"],
      NoteCreated: ["at", "noteId"],
      NoteResponse: ["author", "createdAt", "id", "mood", "note", "pinned", "tags", "words"],
      "NoteResponse/properties/author": ["handle", "since"],
      Problem: ["code", "fields"]
    });
    const text = renderCompatBaseline(full);
    assert.match(text, /^\{\n {2}"\$comment": "[^"\n]+",\n {2}"required": \{\n {4}"MoodUpdate": \[\n {6}"mood"\n {4}\],\n {4}"Note": \[\n {6}"editedAt",\n {6}"text"\n {4}\],\n/);
    assert.ok(text.endsWith('\n    "Problem": [\n      "code",\n      "fields"\n    ]\n  }\n}\n'), text);
    assert.equal(renderCompatBaseline(readCompatBaseline(text, []) as CompatBaseline), text, "canonical text round-trips");
    assert.equal(renderCompatBaseline(new Map()), `{\n  "$comment": ${JSON.stringify(JSON.parse(text).$comment)},\n  "required": {}\n}\n`);
    assert.equal(renderApiCSharp(compat, full), renderApiCSharp(compat), "with the current document as baseline nothing is optional");
  });

  test("C#: response properties newer than the baseline are optional, the others stay required", () => {
    const remark = "    /// <remarks>Not in shared/openapi/compat-baseline.json: older servers may omit it, so it is optional here.</remarks>\n";
    const relaxed = (json: string, declaration: string): RegExp =>
      new RegExp(`^${escapeRegExp(`${remark}    [JsonPropertyName("${json}")]\n    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]\n    public ${declaration} { get; init; }`)}$`, "m");
    const expectations: RegExp[] = [
      // Listed in the baseline: required as before.
      /^public sealed record NoteResponse\n\{\n {4}\[JsonPropertyName\("id"\)\]\n {4}public required string Id \{ get; init; \}$/m,
      /^ {4}public required Note Note \{ get; init; \}$/m,
      /^ {4}public required DateTimeOffset CreatedAt \{ get; init; \}$/m,
      /^ {4}public required NoteResponseAuthor Author \{ get; init; \}$/m,
      /^ {4}public required string Handle \{ get; init; \}$/m,
      /^ {4}public required string Text \{ get; init; \}$/m,
      /^ {4}public required string NoteId \{ get; init; \}$/m,
      /^public sealed record Problem\n\{\n {4}\[JsonPropertyName\("code"\)\]\n {4}public required string Code \{ get; init; \}\n\n {4}\[JsonPropertyName\("fields"\)\]\n {4}public required IReadOnlyList<string> Fields \{ get; init; \}\n\}$/m,
      // Newer than the baseline: optional, also in inline objects, nested components and unreferenced (SSE) objects.
      relaxed("pinned", "bool? Pinned"),
      relaxed("mood", "Mood? Mood"),
      relaxed("tags", "IReadOnlyList<string>? Tags"),
      relaxed("words", "int? Words"),
      relaxed("since", "DateTimeOffset? Since"),
      relaxed("editedAt", "DateTimeOffset? EditedAt"),
      relaxed("at", "DateTimeOffset? At"),
      // Request bodies keep every required property (also through components.requestBodies), and so does a schema
      // that requests and responses share.
      /^public sealed record NoteRequest\n\{\n {4}\[JsonPropertyName\("body"\)\]\n {4}public required string Body \{ get; init; \}\n\n {4}\[JsonPropertyName\("mood"\)\]\n {4}public required Mood Mood \{ get; init; \}\n\n {4}\[JsonPropertyName\("pinned"\)\]\n {4}public required bool Pinned \{ get; init; \}$/m,
      /^public sealed record MoodUpdate\n\{\n {4}\[JsonPropertyName\("mood"\)\]\n {4}public required Mood Mood \{ get; init; \}$/m
    ];
    for (const pattern of expectations) assert.match(cs, pattern);
    assert.equal(cs.split(remark).length - 1, 7, "exactly the seven newer properties are optional");
    // The web client always talks to its own server: its types follow the document.
    assert.match(renderApiTypeScript(compat), /^export interface NoteResponse \{\n[\s\S]*?\n {2}pinned: boolean;\n {2}mood: Mood;\n/m);
  });

  test("C#: a property with a client default (x-hz-client-defaults) keeps its default instead of becoming optional", () => {
    const edge = loadApi("openapi-edge.fixture.json");
    const limits = (source: string): string => /^public sealed record Limits\n\{\n[\s\S]*?\n\}$/m.exec(source)?.[0] ?? "";
    const relaxedEverywhere = renderApiCSharp(edge, new Map());
    assert.match(relaxedEverywhere, /^ {4}public IReadOnlyList<FeedEntriesItem\?>\? Entries \{ get; init; \}$/m, "an empty baseline relaxes Feed");
    assert.match(limits(relaxedEverywhere), /^ {4}public long MaxItems \{ get; init; \} = 4000;$/m);
    assert.equal(limits(relaxedEverywhere), limits(renderApiCSharp(edge)));
  });

  test("validation: a shared request/response schema must list every required property; stale entries are warnings", () => {
    assert.deepEqual(validateApiDocument(compat, OLDER_SERVER_BASELINE), []);
    const file = "shared/openapi/openapi.v1.json";

    const shared = new Map(OLDER_SERVER_BASELINE);
    shared.set("MoodUpdate", new Set());
    assert.deepEqual(errorMessages(validateApiDocument(compat, shared)), [
      `${file}: components.schemas.MoodUpdate.mood: required by a schema that requests and responses share, but not in ` +
        "shared/openapi/compat-baseline.json, so older servers omit it from responses; split the schema, or list the " +
        "property once every supported server sends it"
    ]);

    const stale = new Map(OLDER_SERVER_BASELINE);
    stale.set("Note", new Set(["text", "removed"]));
    stale.set("Gone", new Set(["x"]));
    stale.set("NoteRequest", new Set(["body"]));
    const issues = validateApiDocument(compat, stale);
    assert.deepEqual(errorMessages(issues), []);
    assert.ok(issues.every((issue) => issue.file === "shared/openapi/compat-baseline.json"));
    assert.deepEqual(warningMessages(issues).sort(), [
      `"Gone" is not a response object of ${file}; remove the entry`,
      `"NoteRequest" is not a response object of ${file}; remove the entry`,
      `Note.removed is no longer a required property of ${file}: MAUI builds generated while it was required fail on ` +
        "a server that omits it. Remove the entry to accept that"
    ]);
  });

  test("a malformed baseline is an error; a BOM and duplicate names are tolerated", () => {
    const cases: Array<[string, RegExp]> = [
      ["{", /invalid JSON/],
      ["[]", /top-level value must be an object/],
      ['{"required":{},"extra":1}', /unexpected key\(s\) "extra" \(only "\$comment" and "required"\)/],
      ['{"$comment":1,"required":{}}', /"\$comment" must be a string/],
      ['{"required":[]}', /"required" must map response objects to arrays of property names/],
      ['{"required":{"A":"x","B":[1],"C":[]}}', /required\["A"\], required\["B"\] must be an array of property names/]
    ];
    for (const [json, pattern] of cases) {
      const issues: Issue[] = [];
      assert.equal(readCompatBaseline(json, issues), null, json);
      assert.match(errorMessages(issues).join("\n"), pattern, json);
      assert.ok(issues.every((issue) => issue.file === "shared/openapi/compat-baseline.json"));
    }
    const issues: Issue[] = [];
    const parsed = readCompatBaseline(`${String.fromCharCode(0xfeff)}{"required":{"A":["y","x","y"]}}`, issues);
    assert.deepEqual(issues, []);
    assert.deepEqual(sortedEntries(parsed as CompatBaseline), { A: ["x", "y"] });
  });

  test("CLI: a missing baseline fails, --raise-compat-baseline writes it, a hand edit relaxes only the C# models", () => {
    const root = makeTempRoot({ openapi: true });
    try {
      const baselinePath = join(root, PATHS.compatBaseline);
      unlinkSync(baselinePath);
      const missing = runCli(["--root", root]);
      assert.equal(missing.status, 1, missing.output);
      assert.match(missing.output, /ERROR shared\/openapi\/compat-baseline\.json: file not found \(`npm run codegen -- --raise-compat-baseline` creates it\)/);
      assert.match(missing.output, /nothing was generated/);

      const refused = runCli(["--check", "--raise-compat-baseline", "--root", root]);
      assert.equal(refused.status, 2, refused.output);
      assert.match(refused.output, /--raise-compat-baseline writes a file and cannot be combined with --check/);

      const raised = runCli(["--raise-compat-baseline", "--root", root]);
      assert.equal(raised.status, 0, raised.output);
      assert.match(raised.output, /raised {5}shared\/openapi\/compat-baseline\.json \(\d+ required properties of \d+ response objects\)/);
      assert.equal(readFileSync(baselinePath, "utf8"), renderCompatBaseline(buildCompatBaseline(loadApi("openapi.fixture.json"))));
      assert.equal(runCli(["--check", "--root", root]).status, 0);

      // Servers still deployed lack LetterDto.replyCount: take it out of the baseline by hand (4-space JSON).
      const models = join(root, PATHS.mauiApiModels);
      const types = readFileSync(join(root, PATHS.webApiTypes), "utf8");
      assert.match(readFileSync(models, "utf8"), /^ {4}public required int ReplyCount \{ get; init; \}$/m);
      const edited = readJson<{ required: Record<string, string[]> }>(baselinePath);
      edited.required.LetterDto = edited.required.LetterDto.filter((name) => name !== "replyCount");
      writeFileSync(baselinePath, JSON.stringify(edited, null, 4));
      const stale = runCli(["--check", "--root", root]);
      assert.equal(stale.status, 1, stale.output);
      assert.match(stale.output, /stale {4}apps\/native\/core\/Generated\/ApiModels\.g\.cs/);
      assert.match(stale.output, /noncanonical {2}shared\/openapi\/compat-baseline\.json/);
      assert.doesNotMatch(stale.output, /types\.gen\.ts/, "the web types do not depend on the baseline");

      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      assert.match(write.output, /formatted {2}shared\/openapi\/compat-baseline\.json/);
      assert.match(readFileSync(models, "utf8"), /^ {4}public int\? ReplyCount \{ get; init; \}$/m);
      assert.equal(readFileSync(join(root, PATHS.webApiTypes), "utf8"), types);
      assert.doesNotMatch(readFileSync(baselinePath, "utf8"), /"replyCount"/);
      assert.equal(runCli(["--check", "--root", root]).status, 0);

      // Raising the baseline makes it required again.
      assert.equal(runCli(["--raise-compat-baseline", "--root", root]).status, 0);
      assert.match(readFileSync(models, "utf8"), /^ {4}public required int ReplyCount \{ get; init; \}$/m);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("the committed baseline only lists required response properties of the committed document", () => {
    const issues: Issue[] = [];
    const baseline = readCompatBaseline(readFileSync(join(DEFAULT_ROOT, PATHS.compatBaseline), "utf8"), issues);
    const api = readApiDocument(readFileSync(join(DEFAULT_ROOT, PATHS.openapi), "utf8"), issues);
    assert.ok(baseline && api);
    assert.deepEqual(issues, []);
    assert.deepEqual(
      validateApiDocument(api, baseline).filter((issue) => issue.file === PATHS.compatBaseline),
      [],
      "remove stale entries from shared/openapi/compat-baseline.json"
    );
  });
});

describe("open enums (MAUI also reads newer servers)", () => {
  const compat = loadApi("openapi-compat.fixture.json");
  const cs = renderApiCSharp(compat, OLDER_SERVER_BASELINE);
  const summary = "    /// <summary>A value this build does not know: a newer server sent it. Writing it throws.</summary>";
  const docWith = (schemas: Record<string, unknown>, paths: Record<string, unknown> = {}): ApiDocument =>
    readApiDocument(JSON.stringify({ openapi: "3.1.0", paths, components: { schemas } }), []) as ApiDocument;

  test("C#: an enum that responses carry reads unknown names as Unrecognized, one that only requests use stays strict", () => {
    const blocks = [
      // Shared by a request and a response (MoodUpdate), and the items of a response array (NoteResponse.history).
      [
        "[JsonConverter(typeof(MoodJsonConverter))]",
        "public enum Mood",
        "{",
        "    Calm,",
        "    Heavy,",
        summary,
        "    Unrecognized = -1",
        "}",
        "",
        '/// <summary>The wire names of <see cref="Mood"/> (<see cref="OpenEnumConverter{TEnum}"/>).</summary>',
        "public sealed class MoodJsonConverter() : OpenEnumConverter<Mood>(Mood.Unrecognized,",
        '    ("CALM", Mood.Calm),',
        '    ("HEAVY", Mood.Heavy));'
      ],
      ['    [JsonPropertyName("history")]', "    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]", "    public IReadOnlyList<Mood>? History { get; init; }"],
      // An inline enum follows the schema that owns it.
      ["/// An inline enum of a response.", "/// </summary>", "[JsonConverter(typeof(NoteResponseFormatJsonConverter))]", "public enum NoteResponseFormat"],
      ["/// An inline enum of a request body.", "/// </summary>", "[JsonConverter(typeof(JsonStringEnumConverter<NoteRequestFormat>))]", "public enum NoteRequestFormat"],
      [
        "/// Only request bodies use it.",
        "/// </summary>",
        "[JsonConverter(typeof(JsonStringEnumConverter<Visibility>))]",
        "public enum Visibility",
        "{",
        '    [JsonStringEnumMemberName("PRIVATE")]',
        "    Private,",
        '    [JsonStringEnumMemberName("SHARED")]',
        "    Shared",
        "}"
      ]
    ];
    for (const block of blocks) assert.ok(cs.includes(block.join("\n")), block.join("\n"));
    assert.equal(cs.split(summary).length - 1, 2, "Mood and NoteResponseFormat are open");
    assert.equal(cs.split("public abstract class OpenEnumConverter<TEnum>").length - 1, 1, "one converter base class");
    assert.ok(cs.trimEnd().endsWith("        writer.WriteStringValue(name);\n    }\n}"), "after the declarations");
    // The web client always talks to its own server: its types follow the document.
    assert.doesNotMatch(renderApiTypeScript(compat), /Unrecognized/);
  });

  test("C#: without an open enum there is no converter base class", () => {
    const requestOnly = docWith(
      { Body: { type: "object", properties: { kind: { $ref: "#/components/schemas/Kind" } } }, Kind: { type: "string", enum: ["A"] } },
      {
        "/x": {
          post: {
            requestBody: { content: { "application/json": { schema: { $ref: "#/components/schemas/Body" } } } },
            responses: { "204": { description: "No content." } }
          }
        }
      }
    );
    const source = renderApiCSharp(requestOnly);
    assert.match(source, /^\[JsonConverter\(typeof\(JsonStringEnumConverter<Kind>\)\)\]$/m);
    assert.doesNotMatch(source, /OpenEnumConverter|Unrecognized/);
  });

  test("C#: the Unrecognized member, the converter and its base class avoid clashes", () => {
    const record = { type: "object", properties: { x: { type: "string" } } };
    const clashing = docWith({ OpenEnumConverter: record, Weird: { type: "string", enum: ["UNRECOGNIZED", 'q"uote'] }, WeirdJsonConverter: record });
    const source = renderApiCSharp(clashing);
    const enumBlock = ["[JsonConverter(typeof(WeirdJsonConverter2))]", "public enum Weird", "{", "    Unrecognized,", "    QUote,", summary, "    Unrecognized2 = -1", "}"];
    assert.ok(source.includes(enumBlock.join("\n")), source);
    assert.ok(
      source.includes('public sealed class WeirdJsonConverter2() : OpenEnumConverter<Weird>(Weird.Unrecognized2,\n    ("UNRECOGNIZED", Weird.Unrecognized),\n    ("q\\"uote", Weird.QUote));'),
      source
    );
    assert.match(source, /^public sealed record WeirdJsonConverter$/m);
    assert.match(source, /^public sealed record OpenEnumConverter2$/m);
    assert.deepEqual(warningMessages(validateApiDocument(clashing)), [
      'C# name clash resolved: "OpenEnumConverter" -> OpenEnumConverter2 (OpenEnumConverter is reserved)'
    ]);
  });
});

describe("settings.toml -> BUILD_DEFAULTS", () => {
  const SAMPLE = [
    "# comment",
    "[brand]",
    'name = "46Hz" # trailing comment',
    "title = 'Literal # not a comment'",
    'tagline = "Quote \\" and \\u00e9 escape"',
    "",
    "[i18n]",
    'default_locale = "en_US"',
    'default_theme = "dark"',
    "",
    "[session]",
    'migration_code_prefix = "46HZ-"',
    "",
    "[resonance]",
    "default_max_replies = 7",
    "expanded_max_replies = 1_5",
    "",
    "[claiming]",
    "lease_duration_minutes = 11",
    "",
    "[compliance]",
    "origin_retention_months = 6",
    "",
    "[ai]",
    "temperature = 0.7",
    "list = [1, 2, \"x\"]",
    "",
    "[security.admin_login]",
    "max_requests = 5",
    "",
    "[support_resources]",
    "enable_china_support_info = true",
    ""
  ].join("\n");

  test("the TOML subset parses tables, dotted headers, strings, numbers, booleans, arrays and comments", () => {
    const issues: Issue[] = [];
    const table = parseToml(SAMPLE, "settings.toml", issues);
    assert.deepEqual(errorMessages(issues), []);
    assert.ok(table);
    assert.deepEqual(table.brand, { name: "46Hz", title: "Literal # not a comment", tagline: 'Quote " and \u00e9 escape' });
    assert.deepEqual(table.resonance, { default_max_replies: 7, expanded_max_replies: 15 });
    assert.deepEqual(table.ai, { temperature: 0.7, list: [1, 2, "x"] });
    assert.deepEqual(table.security, { admin_login: { max_requests: 5 } });
    assert.equal((table.support_resources as Record<string, unknown>).enable_china_support_info, true);
  });

  test("unsupported or malformed TOML is reported with line numbers", () => {
    const issues: Issue[] = [];
    const bad = ["[a]", "x = 1", "x = 2", "y = '''multi", "[[arr]]", "z = 2026-01-01", "w = \"open", "v = 1 junk"].join("\n");
    assert.equal(parseToml(bad, "settings.toml", issues), null);
    const errors = errorMessages(issues).join("\n");
    assert.match(errors, /settings\.toml: line 3: duplicate key x/);
    assert.match(errors, /line 4: y: multi-line strings are not supported/);
    assert.match(errors, /line 5: arrays of tables are not supported/);
    assert.match(errors, /line 6: z: unsupported value "2026-01-01"/);
    assert.match(errors, /line 7: w: unterminated string/);
    assert.match(errors, /line 8: v: unexpected text after the value/);
  });

  test("defaults are extracted and validated", () => {
    const issues: Issue[] = [];
    const defaults = buildDefaultsFromSettings(parseToml(SAMPLE, "s", issues) as TomlTable, "s", LOCALE_IDS, issues);
    assert.deepEqual(errorMessages(issues), []);
    assert.deepEqual(defaults, {
      brand: { name: "46Hz", title: "Literal # not a comment", tagline: 'Quote " and \u00e9 escape' },
      i18n: { defaultLocale: "en_US", supportedLocales: ["ko_KR", "en_US", "zh_CN"] },
      theme: { defaultTheme: "dark", supportedThemes: ["system", "light", "dark"] },
      resonance: { defaultMaxReplies: 7, expandedMaxReplies: 15 },
      claiming: { leaseDurationMinutes: 11 },
      session: { migrationCodePrefix: "46HZ-" },
      privacy: { originRetentionMonths: 6 },
      support: { enableChinaSupportInfo: true }
    });

    const broken = SAMPLE.replace('"en_US"', '"fr_FR"')
      .replace('"dark"', '"dim"')
      .replace('name = "46Hz"', 'name = ""')
      .replace("lease_duration_minutes = 11", "lease_duration_minutes = 0")
      .replace("origin_retention_months = 6", "origin_retention_months = 13")
      .replace("enable_china_support_info = true", 'enable_china_support_info = "yes"')
      .replace("expanded_max_replies = 1_5", "expanded_max_replies = 3");
    const brokenIssues: Issue[] = [];
    const result = buildDefaultsFromSettings(parseToml(broken, "s", brokenIssues) as TomlTable, "s", LOCALE_IDS, brokenIssues);
    assert.equal(result, null);
    assert.deepEqual(errorMessages(brokenIssues), [
      "s: brand.name must be a non-empty string",
      "s: i18n.default_locale must be one of ko_KR | en_US | zh_CN",
      "s: i18n.default_theme must be one of system | light | dark",
      "s: claiming.lease_duration_minutes must be an integer 1..1440",
      "s: compliance.origin_retention_months must be an integer 3..12",
      "s: support_resources.enable_china_support_info must be true or false"
    ]);
    const inverted: Issue[] = [];
    buildDefaultsFromSettings(
      parseToml(SAMPLE.replace("expanded_max_replies = 1_5", "expanded_max_replies = 3"), "s", inverted) as TomlTable,
      "s",
      LOCALE_IDS,
      inverted
    );
    assert.deepEqual(errorMessages(inverted), ["s: resonance.expanded_max_replies must be >= resonance.default_max_replies"]);
  });

  test("the real settings.toml renders a self-contained module that evaluates to its values", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    assert.deepEqual(errorMessages(result.issues), []);
    const file = result.files.find((entry) => entry.path === PATHS.webConfigDefaults);
    assert.ok(file, "defaults.gen.ts must be generated");
    assert.ok(file.content.startsWith(`// ${GENERATED_BY}\n`));
    assert.doesNotMatch(file.content, /^import /m, "the generated module must not import anything");
    const dir = mkdtempSync(join(tmpdir(), "hz-contracts-defaults-"));
    try {
      writeFileSync(join(dir, "defaults.gen.mts"), file.content);
      writeFileSync(
        join(dir, "probe.mts"),
        'import { BUILD_DEFAULTS } from "./defaults.gen.mts";\nconsole.log(JSON.stringify(BUILD_DEFAULTS));\n'
      );
      const run = spawnSync(process.execPath, [join(dir, "probe.mts")], { encoding: "utf8" });
      assert.equal(run.status, 0, `${run.stdout}\n${run.stderr}`);
      const issues: Issue[] = [];
      const expected = buildDefaultsFromSettings(
        parseToml(readFileSync(join(DEFAULT_ROOT, PATHS.settings), "utf8"), PATHS.settings, issues) as TomlTable,
        PATHS.settings,
        LOCALE_IDS,
        issues
      );
      assert.deepEqual(JSON.parse(run.stdout), expected);
      assert.equal(renderWebConfigDefaults(expected as BuildDefaults, PATHS.settings), file.content.replace(/\n$/, "\n"));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  test("MAUI BuildDefaults carries the same values as C# constants", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    const file = result.files.find((entry) => entry.path === PATHS.mauiBuildDefaults);
    assert.ok(file, "BuildDefaults.g.cs must be generated");
    assert.ok(file.content.startsWith(`// ${GENERATED_BY}\n// <auto-generated />\n`));
    const issues: Issue[] = [];
    const defaults = buildDefaultsFromSettings(
      parseToml(readFileSync(join(DEFAULT_ROOT, PATHS.settings), "utf8"), PATHS.settings, issues) as TomlTable,
      PATHS.settings,
      LOCALE_IDS,
      issues
    ) as BuildDefaults;
    const expectations: RegExp[] = [
      /^namespace Hz46\.Core\.Generated;$/m,
      /^public static class BuildDefaults$/m,
      new RegExp(`^ {4}public const int LeaseDurationMinutes = ${defaults.claiming.leaseDurationMinutes};$`, "m"),
      new RegExp(`^ {4}public const int DefaultMaxReplies = ${defaults.resonance.defaultMaxReplies};$`, "m"),
      new RegExp(`^ {4}public const string MigrationCodePrefix = "${defaults.session.migrationCodePrefix}";$`, "m"),
      new RegExp(`^ {4}public const int OriginRetentionMonths = ${defaults.privacy.originRetentionMonths};$`, "m"),
      new RegExp(`^ {4}public const string DefaultLocale = "${defaults.i18n.defaultLocale}";$`, "m"),
      new RegExp(`^ {4}public const bool EnableChinaSupportInfo = ${defaults.support.enableChinaSupportInfo};$`, "m")
    ];
    for (const pattern of expectations) assert.match(file.content, pattern);

    // Text is a C# string literal: quotes, backslashes and the line separators C# forbids are escaped.
    const separator = String.fromCharCode(0x2028);
    const tricky = renderMauiBuildDefaults(
      { ...defaults, brand: { ...defaults.brand, tagline: `say "hi" \\ ${separator} now` } },
      PATHS.settings
    );
    const escaped = `say \\"hi\\" \\\\ ${"\\"}u2028 now`;
    assert.ok(tricky.includes(`    public const string BrandTagline = "${escaped}";\n`), tricky);
    assert.ok(!tricky.includes(separator));
  });

  test("--check reports defaults.gen.ts as stale after settings.toml changes; invalid settings fail the run", () => {
    const root = makeTempRoot({ openapi: false });
    try {
      assert.equal(runCli(["--root", root]).status, 0);
      const settingsPath = join(root, PATHS.settings);
      const original = readFileSync(settingsPath, "utf8");
      writeFileSync(settingsPath, original.replace(/lease_duration_minutes = \d+/, "lease_duration_minutes = 12"));
      const stale = runCli(["--check", "--root", root]);
      assert.equal(stale.status, 1, stale.output);
      assert.match(stale.output, /stale {4}apps\/web\/lib\/config\/defaults\.gen\.ts/);
      assert.match(stale.output, /stale {4}apps\/native\/core\/Generated\/BuildDefaults\.g\.cs/);
      assert.equal(runCli(["--root", root]).status, 0);
      assert.match(readFileSync(join(root, PATHS.webConfigDefaults), "utf8"), /leaseDurationMinutes: 12 /);
      assert.match(readFileSync(join(root, PATHS.mauiBuildDefaults), "utf8"), /LeaseDurationMinutes = 12;/);

      writeFileSync(settingsPath, original.replace(/default_locale = "ko_KR"/, 'default_locale = "ja_JP"'));
      const invalid = runCli(["--root", root]);
      assert.equal(invalid.status, 1);
      assert.match(invalid.output, /ERROR settings\.toml: i18n\.default_locale must be one of ko_KR \| en_US \| zh_CN/);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("CLI", () => {
  test("write, then --check passes; tampering and deletion are reported; CRLF is tolerated", () => {
    const root = makeTempRoot({ openapi: true });
    try {
      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      const check = runCli(["--check", "--root", root]);
      assert.equal(check.status, 0, check.output);
      assert.match(check.output, /all 19 generated files are up to date/);

      const outputs = [
        ...LOCALE_IDS.map((id) => PATHS.webLocale(id)),
        PATHS.webKeys,
        PATHS.webI18nTypes,
        PATHS.webEndonyms,
        PATHS.webDefaultDictionary,
        PATHS.webTokensCss,
        PATHS.webApiTypes,
        PATHS.webConfigDefaults,
        PATHS.mauiColors,
        PATHS.androidM3Colors("light"),
        PATHS.androidM3Colors("dark"),
        PATHS.mauiLocaleKeys,
        PATHS.mauiApiModels,
        PATHS.mauiBuildDefaults,
        PATHS.winuiTokens,
        PATHS.winuiStrings
      ];
      for (const path of outputs) {
        const content = readFileSync(join(root, path), "utf8");
        assert.ok(content.split("\n")[0].includes(GENERATED_BY), `${path} must start with the generated header`);
        assert.ok(!content.includes("\r"), `${path} must use LF`);
        assert.ok(content.endsWith("\n") && !content.endsWith("\n\n"), `${path} must end with exactly one newline`);
      }

      const css = join(root, PATHS.webTokensCss);
      writeFileSync(css, readFileSync(css, "utf8").replace(/\r?\n/g, "\r\n"));
      assert.equal(runCli(["--check", "--root", root]).status, 0, "CRLF checkouts (git autocrlf) still pass");

      const keys = join(root, PATHS.webKeys);
      writeFileSync(keys, readFileSync(keys, "utf8") + "// hand edit\n");
      unlinkSync(join(root, PATHS.mauiColors));
      const stale = runCli(["--check", "--root", root]);
      assert.equal(stale.status, 1);
      assert.match(stale.output, /stale {4}apps\/web\/lib\/i18n\/keys\.gen\.ts/);
      assert.match(stale.output, /missing {2}apps\/native\/maui\/Resources\/Styles\/Colors\.g\.xaml/);

      assert.equal(runCli(["--root", root]).status, 0);
      assert.equal(runCli(["--check", "--root", root]).status, 0, "a write repairs everything");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("without openapi.v1.json the API step is skipped with a note", () => {
    const root = makeTempRoot({ openapi: false });
    try {
      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      assert.ok(write.output.includes(OPENAPI_MISSING_NOTE));
      assert.equal(existsSync(join(root, PATHS.webApiTypes)), false);
      assert.equal(existsSync(join(root, PATHS.mauiApiModels)), false);
      assert.equal(runCli(["--check", "--root", root]).status, 0);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("invalid locales fail with a report and write nothing", () => {
    const root = makeTempRoot({ openapi: false });
    try {
      cpSync(join(fixtures, "locales-invalid"), join(root, "shared", "locales"), { recursive: true });
      const result = runCli(["--root", root]);
      assert.equal(result.status, 1);
      assert.match(result.output, /ERROR shared\/locales\/zh_CN\.json: "common\.total": placeholders \{total\} differ from ko_KR \{count, total\}/);
      assert.match(result.output, /nothing was generated/);
      assert.equal(existsSync(join(root, PATHS.webKeys)), false);
      assert.equal(runCli(["--check", "--root", root]).status, 1);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("output is deterministic", () => {
    const first = buildOutputs(DEFAULT_ROOT);
    const second = buildOutputs(DEFAULT_ROOT);
    assert.deepEqual(errorMessages(first.issues), []);
    assert.deepEqual(first.files, second.files);
  });

  test("separate processes produce byte-identical output when schema and key order are permuted", () => {
    const original = makeTempRoot({ openapi: true });
    const permuted = makeTempRoot({ openapi: false });
    try {
      const doc = readJson<unknown>(join(fixtures, "openapi.fixture.json"));
      mkdirSync(join(permuted, "shared", "openapi"), { recursive: true });
      const shuffled = permuteOpenApi(doc) as Record<string, unknown>;
      writeFileSync(join(permuted, PATHS.openapi), JSON.stringify(shuffled, null, 2));
      assert.notEqual(Object.keys(((shuffled.components as Record<string, Record<string, unknown>>).schemas))[0], "AudienceKind");
      // The baseline too: reversed keys and names, one line; the write re-formats it.
      const baseline = readJson<{ $comment: string; required: Record<string, string[]> }>(join(original, PATHS.compatBaseline));
      const reversed = Object.fromEntries(Object.entries(baseline.required).reverse().map(([key, names]) => [key, [...names].reverse()]));
      writeFileSync(join(permuted, PATHS.compatBaseline), JSON.stringify({ required: reversed, $comment: baseline.$comment }));
      for (const root of [original, permuted]) {
        const write = runCli(["--root", root]);
        assert.equal(write.status, 0, write.output);
      }
      for (const path of [...OUTPUTS.locales, ...OUTPUTS.tokens, ...OUTPUTS.openapi, ...OUTPUTS.settings, PATHS.compatBaseline]) {
        assert.equal(readFileSync(join(permuted, path), "utf8"), readFileSync(join(original, path), "utf8"), path);
      }
    } finally {
      rmSync(original, { recursive: true, force: true });
      rmSync(permuted, { recursive: true, force: true });
    }
  });

  test("API outputs left behind without openapi.v1.json are orphaned: --check fails, a write removes them", () => {
    const root = makeTempRoot({ openapi: true });
    try {
      assert.equal(runCli(["--root", root]).status, 0);
      unlinkSync(join(root, PATHS.openapi));
      const types = join(root, PATHS.webApiTypes);
      writeFileSync(types, readFileSync(types, "utf8") + "export type HandEdited = 1;\n");
      const check = runCli(["--check", "--root", root]);
      assert.equal(check.status, 1, check.output);
      assert.match(check.output, /orphaned apps\/web\/lib\/api\/types\.gen\.ts \(its source is absent\)/);
      assert.match(check.output, /orphaned apps\/native\/core\/Generated\/ApiModels\.g\.cs \(its source is absent\)/);

      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      assert.match(write.output, /removed {4}apps\/web\/lib\/api\/types\.gen\.ts/);
      assert.equal(existsSync(types), false);
      assert.equal(existsSync(join(root, PATHS.mauiApiModels)), false);
      const clean = runCli(["--check", "--root", root]);
      assert.equal(clean.status, 0, clean.output);
      assert.match(clean.output, /all 17 generated files are up to date \(2 skipped: source absent\)/);

      // A file without the generated header is never deleted.
      writeFileSync(types, "export type Mine = 1;\n");
      const refused = runCli(["--root", root]);
      assert.equal(refused.status, 1);
      assert.match(refused.output, /types\.gen\.ts is orphaned \(its source is absent\) but has no generated header/);
      assert.equal(readFileSync(types, "utf8"), "export type Mine = 1;\n");
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  test("non-canonical locale JSON fails --check and a write re-formats it", () => {
    const root = makeTempRoot({ openapi: false });
    try {
      assert.equal(runCli(["--root", root]).status, 0);
      const en = join(root, PATHS.locale("en_US"));
      // The canonical text, whatever line endings the checkout copied (a CRLF checkout counts as canonical).
      const canonical = canonicalLocaleJson(JSON.parse(readFileSync(en, "utf8")) as LocaleMap);
      writeFileSync(en, JSON.stringify(JSON.parse(canonical), null, 4));
      const ko = join(root, PATHS.locale("ko_KR"));
      writeFileSync(ko, readFileSync(ko, "utf8").replace(/\r?\n/g, "\r\n"));

      const check = runCli(["--check", "--root", root]);
      assert.equal(check.status, 1, check.output);
      assert.match(check.output, /noncanonical {2}shared\/locales\/en_US\.json/);
      assert.doesNotMatch(check.output, /ko_KR\.json/, "CRLF checkouts are canonical");

      const write = runCli(["--root", root]);
      assert.equal(write.status, 0, write.output);
      assert.match(write.output, /formatted {2}shared\/locales\/en_US\.json/);
      assert.equal(readFileSync(en, "utf8"), canonical);
      assert.equal(runCli(["--check", "--root", root]).status, 0);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

describe("repository", () => {
  test("checked-in generated files are current and no source needs re-formatting (the codegen:check gate)", () => {
    const result = buildOutputs(DEFAULT_ROOT);
    assert.deepEqual(errorMessages(result.issues), []);
    const status = compareWithDisk(DEFAULT_ROOT, result.files, result.obsolete);
    const hint = "run `npm run codegen`";
    assert.deepEqual(status.missing, [], hint);
    assert.deepEqual(status.stale, [], hint);
    assert.deepEqual(status.orphaned, [], hint);
    assert.deepEqual(status.stray, [], hint);
    assert.deepEqual(result.formatted.map((file) => file.path), [], hint);
  });
});

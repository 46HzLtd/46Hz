// Locale contract: validation of shared/locales/*.json and code generation for web (TS) and MAUI (C#).
import { GENERATED_BY, compareOrdinal, oneLine, pascalCase, uniqueName, xmlEscape } from "./text.ts";
import type { Issue } from "./text.ts";

export type { Issue } from "./text.ts";

/** Locale files in canonical order. The first one is the reference locale for keys and placeholders. */
export const LOCALE_IDS = ["ko_KR", "en_US", "zh_CN"] as const;
export type LocaleId = (typeof LOCALE_IDS)[number];
export const REFERENCE_LOCALE: LocaleId = "ko_KR";

/** Export names used by apps/web/locales/*.ts (kept from v0.2.2 so existing imports keep working). */
export const WEB_EXPORT_NAMES: Record<LocaleId, string> = {
  ko_KR: "koKR",
  en_US: "enUS",
  zh_CN: "zhCN"
};

export type LocaleMap = Record<string, string>;

export interface LocaleSource {
  /** Locale id, e.g. "ko_KR". */
  id: string;
  /** Raw JSON text of shared/locales/<id>.json. */
  text: string;
}

/** A locale file whose content is valid but whose text is not in the canonical format. */
export interface NonCanonicalLocale {
  id: string;
  /** The canonical text (what `npm run codegen` writes back). */
  canonical: string;
}

export interface LocaleValidation {
  maps: Map<string, LocaleMap>;
  /** Keys of the reference locale in ordinal order (only meaningful when there are no errors). */
  keys: string[];
  issues: Issue[];
  /**
   * Files that need re-formatting to the mandated 2-space JSON + trailing newline. sync-contracts rewrites them in
   * write mode and fails in --check mode.
   */
  nonCanonical: NonCanonicalLocale[];
}

const KEY_PATTERN = /^[A-Za-z][A-Za-z0-9_-]*(\.[A-Za-z0-9_-]+)*$/;
const PLACEHOLDER_PATTERN = /\{([A-Za-z0-9_]+)\}/g;

/** Sorted unique `{name}` placeholder names in a template. */
export function placeholdersOf(template: string): string[] {
  const names = new Set<string>();
  for (const match of template.matchAll(PLACEHOLDER_PATTERN)) names.add(match[1]);
  return [...names].sort(compareOrdinal);
}

/**
 * Lists top-level object keys exactly as written (including duplicates, which JSON.parse silently merges).
 * Minimal scanner: tracks strings and nesting depth only.
 */
export function scanTopLevelKeys(json: string): string[] {
  const keys: string[] = [];
  let depth = 0;
  let index = 0;
  let expectKey = false;
  while (index < json.length) {
    const char = json[index];
    if (char === '"') {
      let end = index + 1;
      while (end < json.length && json[end] !== '"') end += json[end] === "\\" ? 2 : 1;
      const literal = json.slice(index, end + 1);
      if (depth === 1 && expectKey) {
        try {
          keys.push(JSON.parse(literal) as string);
        } catch {
          keys.push(literal);
        }
        expectKey = false;
      }
      index = end + 1;
      continue;
    }
    if (char === "{" || char === "[") {
      depth += 1;
      expectKey = depth === 1 && char === "{";
    } else if (char === "}" || char === "]") {
      depth -= 1;
    } else if (char === "," && depth === 1) {
      expectKey = true;
    }
    index += 1;
  }
  return keys;
}

function fileOf(id: string): string {
  return `shared/locales/${id}.json`;
}

function formatList(values: string[]): string {
  return values.length === 0 ? "{}" : `{${values.join(", ")}}`;
}

function capped(items: string[], max = 15): string[] {
  return items.length > max ? [...items.slice(0, max), `… and ${items.length - max} more`] : items;
}

/** Parses one locale file and reports per-file problems (JSON shape, ordering, duplicates, empties, key syntax). */
function parseLocale(source: LocaleSource, issues: Issue[], nonCanonical: NonCanonicalLocale[]): LocaleMap | null {
  const file = fileOf(source.id);
  const text = source.text.replace(/^﻿/, "");
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    issues.push({ severity: "error", file, message: `invalid JSON: ${(error as Error).message}` });
    return null;
  }
  if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
    issues.push({ severity: "error", file, message: "top-level value must be a flat object of strings" });
    return null;
  }

  const map: LocaleMap = {};
  for (const [key, value] of Object.entries(parsed as Record<string, unknown>)) {
    if (typeof value !== "string") {
      issues.push({ severity: "error", file, message: `"${key}": value must be a string (got ${Array.isArray(value) ? "array" : typeof value})` });
      continue;
    }
    if (value.trim().length === 0) {
      issues.push({ severity: "error", file, message: `"${key}": empty value` });
    }
    if (!KEY_PATTERN.test(key)) {
      issues.push({ severity: "error", file, message: `"${key}": invalid key (expected dotted segments of [A-Za-z0-9_-], starting with a letter)` });
    }
    const stray = value.replace(PLACEHOLDER_PATTERN, "");
    if (/[{}]/.test(stray)) {
      issues.push({ severity: "warning", file, message: `"${key}": contains a "{" or "}" that is not a {placeholder}` });
    }
    map[key] = value;
  }

  const written = scanTopLevelKeys(text);
  const seen = new Set<string>();
  const duplicates = new Set<string>();
  for (const key of written) {
    if (seen.has(key)) duplicates.add(key);
    seen.add(key);
  }
  for (const key of [...duplicates].sort(compareOrdinal)) {
    issues.push({ severity: "error", file, message: `"${key}": duplicate key` });
  }

  const unsorted: string[] = [];
  for (let i = 1; i < written.length; i += 1) {
    if (compareOrdinal(written[i - 1], written[i]) > 0) {
      unsorted.push(`"${written[i]}" must come before "${written[i - 1]}"`);
    }
  }
  for (const message of capped(unsorted, 10)) {
    issues.push({ severity: "error", file, message: `keys not sorted (ordinal): ${message}` });
  }

  // Formatting (2-space JSON.stringify + trailing newline; CRLF and a BOM are tolerated). Only a pure re-format is
  // offered: sorting and duplicate problems are errors above and must be fixed by hand.
  const canonical = canonicalLocaleJson(map);
  if (text.replace(/\r\n?/g, "\n") !== canonical && unsorted.length === 0 && duplicates.size === 0) {
    nonCanonical.push({ id: source.id, canonical });
  }
  return map;
}

/** Canonical text of a locale file: keys in ordinal order, 2-space JSON.stringify, trailing newline. */
export function canonicalLocaleJson(map: LocaleMap): string {
  return JSON.stringify(Object.fromEntries(Object.entries(map).sort(([a], [b]) => compareOrdinal(a, b))), null, 2) + "\n";
}

/**
 * Validates locale parity: identical key sets, identical placeholder sets per key, ordinal key order,
 * no empty values, no duplicates. The first source is the reference locale.
 */
export function validateLocales(sources: LocaleSource[]): LocaleValidation {
  const issues: Issue[] = [];
  const nonCanonical: NonCanonicalLocale[] = [];
  const maps = new Map<string, LocaleMap>();
  for (const source of sources) {
    const map = parseLocale(source, issues, nonCanonical);
    if (map) maps.set(source.id, map);
  }
  if (maps.size !== sources.length || sources.length === 0) {
    return { maps, keys: [], issues, nonCanonical };
  }

  const ids = sources.map((source) => source.id);
  const reference = ids[0];
  const union = new Set<string>();
  for (const map of maps.values()) for (const key of Object.keys(map)) union.add(key);
  const allKeys = [...union].sort(compareOrdinal);

  for (const id of ids) {
    const map = maps.get(id) as LocaleMap;
    const missing = allKeys.filter((key) => !(key in map));
    for (const line of capped(missing.map((key) => {
      const presentIn = ids.filter((other) => other !== id && key in (maps.get(other) as LocaleMap));
      return `missing key "${key}" (present in ${presentIn.join(", ")})`;
    }))) {
      issues.push({ severity: "error", file: fileOf(id), message: line });
    }
  }

  const referenceMap = maps.get(reference) as LocaleMap;
  for (const id of ids.slice(1)) {
    const map = maps.get(id) as LocaleMap;
    const mismatches: string[] = [];
    for (const key of allKeys) {
      if (!(key in map) || !(key in referenceMap)) continue;
      const expected = placeholdersOf(referenceMap[key]);
      const actual = placeholdersOf(map[key]);
      if (expected.join("\u0000") !== actual.join("\u0000")) {
        mismatches.push(`"${key}": placeholders ${formatList(actual)} differ from ${reference} ${formatList(expected)}`);
      }
    }
    for (const line of capped(mismatches, 25)) {
      issues.push({ severity: "error", file: fileOf(id), message: line });
    }
  }

  return { maps, keys: Object.keys(referenceMap).sort(compareOrdinal), issues, nonCanonical };
}

// ---------------------------------------------------------------------------------------------
// Web (TypeScript) outputs
// ---------------------------------------------------------------------------------------------

/** apps/web/locales/<id>.ts — same export name and `Translations` typing as the v0.2.2 hand-written files. */
export function renderWebLocale(id: string, exportName: string, map: LocaleMap): string {
  const keys = Object.keys(map).sort(compareOrdinal);
  const lines = [
    `// ${GENERATED_BY}`,
    `// Source: shared/locales/${id}.json (${keys.length} keys). Edit the JSON, then run \`npm run codegen\`.`,
    `import type { Translations } from "@/lib/i18n/types";`,
    "",
    `export const ${exportName}: Translations = {`,
    ...keys.map((key, index) => `  ${JSON.stringify(key)}: ${JSON.stringify(map[key])}${index === keys.length - 1 ? "" : ","}`),
    "};",
    ""
  ];
  return lines.join("\n");
}

/** The key that names each locale in its own language: the endonym is read from that locale's own file. */
export const ENDONYM_KEYS: Record<LocaleId, string> = {
  ko_KR: "common.langKo",
  en_US: "common.langEn",
  zh_CN: "common.langZh"
};

/**
 * apps/web/lib/i18n/endonyms.gen.ts — each locale's name in its own language, for the language pickers. A small map, so
 * the client never imports a whole dictionary just to label a locale.
 */
export function renderWebEndonyms(maps: ReadonlyMap<string, LocaleMap>): string {
  const lines = [
    `// ${GENERATED_BY}`,
    `// Source: ${LOCALE_IDS.map((id) => `"${ENDONYM_KEYS[id]}" of shared/locales/${id}.json`).join(", ")}.`,
    'import type { StandardLocale } from "./types";',
    "",
    "/** Each supported locale labelled in its own language (labels are not translated). */",
    "export const LOCALE_ENDONYMS: Record<StandardLocale, string> = {",
    ...LOCALE_IDS.map((id, index) => {
      const label = maps.get(id)?.[ENDONYM_KEYS[id]] ?? id;
      return `  ${id}: ${JSON.stringify(label)}${index === LOCALE_IDS.length - 1 ? "" : ","}`;
    }),
    "};",
    ""
  ];
  return lines.join("\n");
}

/**
 * apps/web/locales/default.gen.ts — the dictionary of the build's default locale (settings.toml i18n.default_locale),
 * the only one client code bundles statically; apps/web/lib/i18n/dictionaries.ts loads the others with import().
 */
export function renderWebDefaultDictionary(defaultLocale: string, exportName: string, settingsSource: string): string {
  const lines = [
    `// ${GENERATED_BY}`,
    `// Source: ${settingsSource} (i18n.default_locale = ${JSON.stringify(defaultLocale)}). Change the setting, then run \`npm run codegen\`.`,
    "// The build's default locale: the only dictionary the client bundles statically (lib/i18n/dictionaries.ts).",
    `export { ${exportName} as defaultDictionary } from "./${defaultLocale}";`,
    ""
  ];
  return lines.join("\n");
}

/** apps/web/lib/i18n/keys.gen.ts — the TranslationKey union and Translations record. */
export function renderWebKeys(keys: string[], referenceId: string): string {
  const lines = [
    `// ${GENERATED_BY}`,
    `// Source: shared/locales/${referenceId}.json (${keys.length} keys).`,
    "",
    "export type TranslationKey =",
    ...keys.map((key, index) => `  | ${JSON.stringify(key)}${index === keys.length - 1 ? ";" : ""}`),
    "",
    "export type Translations = Record<TranslationKey, string>;",
    ""
  ];
  return lines.join("\n");
}

/**
 * apps/web/lib/i18n/types.ts — v0.2.2 hand-declared the 789-key union here. It is now generated:
 * the non-key exports are reproduced byte-for-byte and the key types are re-exported from keys.gen.ts.
 */
export function renderWebI18nTypes(localeIds: readonly string[]): string {
  const lines = [
    `// ${GENERATED_BY}`,
    "// Locale metadata comes from LOCALE_IDS in shared/scripts/lib/locales.ts; keys come from ./keys.gen.ts.",
    `export const locales = [${localeIds.map((id) => JSON.stringify(id)).join(", ")}] as const;`,
    "",
    "export type StandardLocale = (typeof locales)[number];",
    'export type Locale = StandardLocale | "debug";',
    "",
    "export type LocaleOption = {",
    "  value: Locale;",
    "  label: string;",
    "};",
    "",
    'export type { TranslationKey, Translations } from "./keys.gen";',
    ""
  ];
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// MAUI (C#) outputs
// ---------------------------------------------------------------------------------------------

/**
 * Deterministic PascalCase identifier for a dotted key: split on non-alphanumerics, ALL-CAPS words are
 * capitalized, camelCase humps are kept, a leading digit gets a "_" prefix.
 * "account.createHelp" -> "AccountCreateHelp", "replyType.JUST_BEING_HEARD" -> "ReplyTypeJustBeingHeard".
 */
export function toCSharpIdentifier(key: string): string {
  const base = pascalCase(key) || "Key";
  return /^[0-9]/.test(base) ? `_${base}` : base;
}

/**
 * Identifiers a LocaleKeys constant must not take: members LocaleKeys declares itself, the class name (CS0542), and
 * members inherited from System.Object, which a same-named constant would hide (CS0108, an error under
 * TreatWarningsAsErrors). The WinUI Strings class (Strings.g.cs) gives every constant a property of the same name, so
 * the class name Strings and the members of its hand-written half (Strings.cs: Get, PropertyChanged) are reserved too.
 */
export const CS_LOCALE_KEYS_RESERVED: readonly string[] = [
  "Count",
  "All",
  "LocaleKeys",
  "Equals",
  "GetHashCode",
  "GetType",
  "ToString",
  "ReferenceEquals",
  "MemberwiseClone",
  "Finalize",
  "Strings",
  "Get",
  "PropertyChanged"
];

export interface IdentifierMap {
  /** key -> unique identifier */
  byKey: Map<string, string>;
  /** Human-readable notes for keys that needed a numeric suffix. */
  collisions: string[];
}

/**
 * Collision-free identifier assignment. Keys are processed in ordinal order; when two keys map to the same
 * base identifier the ordinal-first key keeps it and later keys get "_2", "_3", ... (base identifiers never
 * contain "_" after the first character, so suffixed names cannot collide with base names).
 */
export function buildCSharpIdentifierMap(keys: string[]): IdentifierMap {
  return buildIdentifierMap(keys, CS_LOCALE_KEYS_RESERVED, (key) => key);
}

/** {@link buildCSharpIdentifierMap} over `name(key)` instead of the key, with its own reserved names. */
function buildIdentifierMap(keys: string[], reserved: readonly string[], name: (key: string) => string): IdentifierMap {
  const byKey = new Map<string, string>();
  const owners = new Map<string, string>();
  const taken = new Set<string>(reserved);
  const collisions: string[] = [];
  for (const key of [...keys].sort(compareOrdinal)) {
    const base = toCSharpIdentifier(name(key));
    const unique = uniqueName(base, taken, "_");
    if (unique !== base) {
      collisions.push(`"${key}" -> ${unique} (${base} is taken${owners.has(base) ? ` by "${owners.get(base)}"` : " (reserved)"})`);
    } else {
      owners.set(base, key);
    }
    byKey.set(key, unique);
  }
  return { byKey, collisions };
}

/** apps/native/core/Localization/LocaleKeys.g.cs */
export function renderCSharpLocaleKeys(keys: string[], reference: LocaleMap, referenceId: string, identifiers: IdentifierMap): string {
  const sorted = [...keys].sort(compareOrdinal);
  const lines = [
    `// ${GENERATED_BY}`,
    "// <auto-generated />",
    `// Source: shared/locales/${referenceId}.json (${sorted.length} keys, 100% parity across all locales).`,
    "#nullable enable",
    "",
    "using System.Collections.Generic;",
    "",
    "namespace Hz46.Core.Localization;",
    "",
    "/// <summary>",
    "/// Compile-time constants for every localization key in <c>shared/locales/*.json</c>.",
    `/// Identifiers are PascalCase forms of the dotted keys; doc comments show the ${referenceId} text.`,
    "/// </summary>",
    "public static class LocaleKeys",
    "{",
    "    /// <summary>Number of keys (identical in every locale).</summary>",
    `    public const int Count = ${sorted.length};`,
    ""
  ];
  for (const key of sorted) {
    lines.push(`    ${referenceSummary(reference, key)}`);
    lines.push(`    public const string ${identifiers.byKey.get(key)} = ${JSON.stringify(key)};`);
    lines.push("");
  }
  lines.push("    /// <summary>All keys in ordinal order.</summary>");
  lines.push("    public static IReadOnlyList<string> All { get; } =");
  lines.push("    [");
  sorted.forEach((key, index) => {
    lines.push(`        ${identifiers.byKey.get(key)}${index === sorted.length - 1 ? "" : ","}`);
  });
  lines.push("    ];");
  lines.push("}");
  lines.push("");
  return lines.join("\n");
}

/** The XML doc summary of a key: its reference-locale text on one line. */
function referenceSummary(reference: LocaleMap, key: string): string {
  return `/// <summary>${xmlEscape(oneLine(reference[key] ?? key))}</summary>`;
}

// ---------------------------------------------------------------------------------------------
// WinUI (C#) output
// ---------------------------------------------------------------------------------------------

/**
 * apps/native/winui/Localization/Strings.g.cs: the generated half of the WinUI app's bindable Strings class,
 * one property per LocaleKeys constant under the same name (both come from `identifiers`, so they cannot drift). The
 * hand-written half, Strings.cs, holds the constructor, Get and the change notification.
 */
export function renderWinUiStrings(keys: string[], reference: LocaleMap, referenceId: string, identifiers: IdentifierMap): string {
  const sorted = [...keys].sort(compareOrdinal);
  const lines = [
    `// ${GENERATED_BY}`,
    "// <auto-generated />",
    `// Source: shared/locales/${referenceId}.json (${sorted.length} keys): one property per LocaleKeys constant, under the`,
    "// same name. Strings.cs holds the constructor, Get and the change notification.",
    "#nullable enable",
    "",
    "using Hz46.Core.Localization;",
    "",
    "namespace Hz46.WinUI.Localization;",
    "",
    "public sealed partial class Strings",
    "{"
  ];
  sorted.forEach((key, index) => {
    const name = identifiers.byKey.get(key);
    if (index > 0) lines.push("");
    lines.push(`    ${referenceSummary(reference, key)}`);
    lines.push(`    public string ${name} => Get(LocaleKeys.${name});`);
  });
  lines.push("}");
  lines.push("");
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// Key-PC app (C#) output
// ---------------------------------------------------------------------------------------------

/** The key-PC app (apps/native/unseal) reads only the keys under this prefix through its generated class. */
export const UNSEAL_KEY_PREFIX = "unseal.";

/**
 * Identifiers the key-PC app's generated members must not take: members of System.Object (CS0108), the two class
 * names (CS0542) and the members UnsealKeys declares and the hand-written half of UnsealText (UnsealText.cs) holds.
 */
export const CS_UNSEAL_RESERVED: readonly string[] = [
  "Equals",
  "GetHashCode",
  "GetType",
  "ToString",
  "ReferenceEquals",
  "MemberwiseClone",
  "Finalize",
  "UnsealKeys",
  "UnsealText",
  "Count",
  "All",
  "Get",
  "Has",
  "Format",
  "ForCode",
  "LanguageName",
  "Locale",
  "LocaleFor",
  "SetLocale",
  "DefaultLocale",
  "SupportedLocales",
  "FromDictionaries",
  "Culture",
  "PropertyChanged",
  "LocaleChanged"
];

/** The `unseal.*` keys of `keys`, named without the prefix ("unseal.home.title" -> HomeTitle). */
export function buildUnsealIdentifierMap(keys: string[]): IdentifierMap {
  const own = keys.filter((key) => key.startsWith(UNSEAL_KEY_PREFIX));
  return buildIdentifierMap(own, CS_UNSEAL_RESERVED, (key) => key.slice(UNSEAL_KEY_PREFIX.length));
}

/**
 * apps/native/unseal/Core/Localization/UnsealText.g.cs: the key-PC app's `unseal.*` keys as constants (UnsealKeys)
 * and as bindable properties of its text service (the generated half of UnsealText). The hand-written half,
 * UnsealText.cs, holds the lookup over the embedded locale files, Format and the change notification. The app embeds
 * the whole locale files, so other keys (disclosureDoc.ground.*, common.lang*) are read by name.
 */
export function renderUnsealText(keys: string[], reference: LocaleMap, referenceId: string, identifiers: IdentifierMap): string {
  const sorted = keys.filter((key) => key.startsWith(UNSEAL_KEY_PREFIX)).sort(compareOrdinal);
  const lines = [
    `// ${GENERATED_BY}`,
    "// <auto-generated />",
    `// Source: shared/locales/${referenceId}.json (${sorted.length} keys under ${UNSEAL_KEY_PREFIX}): their constants (UnsealKeys) and`,
    "// bindable properties (UnsealText). UnsealText.cs holds the lookup, Format and the change notification.",
    "#nullable enable",
    "",
    "using System.Collections.Generic;",
    "",
    "namespace Hz46.Unseal.Core.Localization;",
    "",
    `/// <summary>The key-PC app's locale keys (<c>${UNSEAL_KEY_PREFIX}*</c> in <c>shared/locales</c>), named without the prefix.</summary>`,
    "public static class UnsealKeys",
    "{",
    "    /// <summary>Number of keys.</summary>",
    `    public const int Count = ${sorted.length};`,
    ""
  ];
  for (const key of sorted) {
    lines.push(`    ${referenceSummary(reference, key)}`);
    lines.push(`    public const string ${identifiers.byKey.get(key)} = ${JSON.stringify(key)};`);
    lines.push("");
  }
  lines.push("    /// <summary>All keys in ordinal order.</summary>");
  lines.push("    public static IReadOnlyList<string> All { get; } =");
  lines.push("    [");
  sorted.forEach((key, index) => {
    lines.push(`        ${identifiers.byKey.get(key)}${index === sorted.length - 1 ? "" : ","}`);
  });
  lines.push("    ];");
  lines.push("}");
  lines.push("");
  lines.push("public sealed partial class UnsealText");
  lines.push("{");
  sorted.forEach((key, index) => {
    const name = identifiers.byKey.get(key);
    if (index > 0) lines.push("");
    lines.push(`    ${referenceSummary(reference, key)}`);
    lines.push(`    public string ${name} => Get(UnsealKeys.${name});`);
  });
  lines.push("}");
  lines.push("");
  return lines.join("\n");
}

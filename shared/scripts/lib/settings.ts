// settings.toml -> apps/web/lib/config/defaults.gen.ts (BUILD_DEFAULTS) and
// apps/native/core/Generated/BuildDefaults.g.cs (Hz46.Core.Generated.BuildDefaults).
//
// The clients use these build-time defaults until GET /api/v1/config/public answers (MAUI also while offline); the
// Rust server's live settings (factory -> settings.toml -> override JSON -> database) always win at runtime. Only the
// values a first paint needs are exported: brand, default locale/theme, resonance caps, lease minutes, the
// migration-code prefix, the origin retention months and the China support flag.
//
// Zero dependencies; erasable TypeScript only. The TOML reader implements the subset settings.toml uses (tables,
// bare/dotted keys, basic and literal strings, integers, floats, booleans, single-line arrays, comments) and reports
// anything else as an error instead of guessing.
import { GENERATED_BY, csString } from "./text.ts";
import type { Issue } from "./text.ts";

export type TomlValue = string | number | boolean | TomlValue[] | TomlTable;
export interface TomlTable {
  [key: string]: TomlValue;
}

/** Theme preferences the clients understand (hz-core `settings::THEMES`). */
export const THEME_IDS = ["system", "light", "dark"] as const;

function isTable(value: TomlValue | undefined): value is TomlTable {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Splits `a.b."c d"` into key segments (bare or quoted); null when malformed. */
function splitKey(raw: string): string[] | null {
  const parts: string[] = [];
  let rest = raw.trim();
  while (rest.length > 0) {
    let part: string;
    if (rest.startsWith('"') || rest.startsWith("'")) {
      const quote = rest[0];
      const end = rest.indexOf(quote, 1);
      if (end < 0) return null;
      part = rest.slice(1, end);
      rest = rest.slice(end + 1).trim();
    } else {
      const match = /^[A-Za-z0-9_-]+/.exec(rest);
      if (!match) return null;
      part = match[0];
      rest = rest.slice(part.length).trim();
    }
    parts.push(part);
    if (rest.length === 0) break;
    if (!rest.startsWith(".")) return null;
    rest = rest.slice(1).trim();
    if (rest.length === 0) return null;
  }
  return parts.length > 0 ? parts : null;
}

/** Reads one value starting at `text[index]`; returns the value and the index after it. */
function readValue(text: string, start: number): { value: TomlValue; end: number } | { error: string } {
  let index = start;
  const char = text[index];
  if (char === '"') {
    if (text.startsWith('"""', index)) return { error: "multi-line strings are not supported" };
    let out = "";
    index += 1;
    while (index < text.length) {
      const c = text[index];
      if (c === '"') return { value: out, end: index + 1 };
      if (c === "\\") {
        const next = text[index + 1];
        const simple: Record<string, string> = { '"': '"', "\\": "\\", n: "\n", t: "\t", r: "\r", b: "\b", f: "\f" };
        if (next !== undefined && next in simple) {
          out += simple[next];
          index += 2;
          continue;
        }
        if (next === "u" || next === "U") {
          const length = next === "u" ? 4 : 8;
          const hex = text.slice(index + 2, index + 2 + length);
          if (!new RegExp(`^[0-9A-Fa-f]{${length}}$`).test(hex)) return { error: `invalid \\${next} escape` };
          out += String.fromCodePoint(Number.parseInt(hex, 16));
          index += 2 + length;
          continue;
        }
        return { error: `invalid escape \\${next ?? ""}` };
      }
      out += c;
      index += 1;
    }
    return { error: "unterminated string" };
  }
  if (char === "'") {
    if (text.startsWith("'''", index)) return { error: "multi-line strings are not supported" };
    const end = text.indexOf("'", index + 1);
    if (end < 0) return { error: "unterminated string" };
    return { value: text.slice(index + 1, end), end: end + 1 };
  }
  if (char === "[") {
    const items: TomlValue[] = [];
    index += 1;
    for (;;) {
      while (text[index] === " " || text[index] === "\t") index += 1;
      if (text[index] === "]") return { value: items, end: index + 1 };
      if (index >= text.length) return { error: "unterminated array (multi-line arrays are not supported)" };
      const item = readValue(text, index);
      if ("error" in item) return item;
      items.push(item.value);
      index = item.end;
      while (text[index] === " " || text[index] === "\t") index += 1;
      if (text[index] === ",") index += 1;
      else if (text[index] !== "]") return { error: "expected , or ] in array" };
    }
  }
  const token = /^[^\s,\]#]+/.exec(text.slice(index));
  if (!token) return { error: "missing value" };
  const raw = token[0];
  const end = index + raw.length;
  if (raw === "true" || raw === "false") return { value: raw === "true", end };
  if (/^[+-]?(0|[1-9](_?[0-9])*)$/.test(raw)) {
    const value = Number(raw.replace(/_/g, ""));
    if (!Number.isSafeInteger(value)) return { error: `integer ${raw} is out of range` };
    return { value, end };
  }
  if (/^[+-]?(0|[1-9](_?[0-9])*)(\.[0-9](_?[0-9])*)?([eE][+-]?[0-9](_?[0-9])*)?$/.test(raw)) {
    return { value: Number(raw.replace(/_/g, "")), end };
  }
  return { error: `unsupported value ${JSON.stringify(raw)} (dates, inline tables and bare words are not supported)` };
}

/** Parses the settings.toml subset. Problems are pushed to `issues` (file = `file`); the result is null on errors. */
export function parseToml(text: string, file: string, issues: Issue[]): TomlTable | null {
  const root: TomlTable = {};
  let current: TomlTable = root;
  let failed = false;
  const fail = (line: number, message: string): void => {
    issues.push({ severity: "error", file, message: `line ${line}: ${message}` });
    failed = true;
  };
  const lines = text.replace(/^﻿/, "").split(/\r?\n/);
  lines.forEach((source, offset) => {
    const lineNo = offset + 1;
    const line = source.trim();
    if (line.length === 0 || line.startsWith("#")) return;
    if (line.startsWith("[[")) {
      fail(lineNo, "arrays of tables are not supported");
      return;
    }
    if (line.startsWith("[")) {
      const close = line.indexOf("]");
      const after = close < 0 ? "" : line.slice(close + 1).trim();
      const path = close < 0 ? null : splitKey(line.slice(1, close));
      if (!path || (after.length > 0 && !after.startsWith("#"))) {
        fail(lineNo, `malformed table header ${JSON.stringify(line)}`);
        return;
      }
      let table = root;
      for (const segment of path) {
        const existing = table[segment];
        if (existing === undefined) table[segment] = {};
        else if (!isTable(existing)) {
          fail(lineNo, `[${path.join(".")}] redefines the value ${JSON.stringify(segment)}`);
          return;
        }
        table = table[segment] as TomlTable;
      }
      current = table;
      return;
    }
    const eq = line.indexOf("=");
    const keyPath = eq < 0 ? null : splitKey(line.slice(0, eq));
    if (!keyPath) {
      fail(lineNo, `expected key = value, got ${JSON.stringify(line)}`);
      return;
    }
    const valueText = line.slice(eq + 1).trimStart();
    const parsed = readValue(valueText, 0);
    if ("error" in parsed) {
      fail(lineNo, `${keyPath.join(".")}: ${parsed.error}`);
      return;
    }
    const trailing = valueText.slice(parsed.end).trim();
    if (trailing.length > 0 && !trailing.startsWith("#")) {
      fail(lineNo, `${keyPath.join(".")}: unexpected text after the value: ${JSON.stringify(trailing)}`);
      return;
    }
    let table = current;
    for (const segment of keyPath.slice(0, -1)) {
      const existing = table[segment];
      if (existing === undefined) table[segment] = {};
      else if (!isTable(existing)) {
        fail(lineNo, `${keyPath.join(".")}: ${JSON.stringify(segment)} is not a table`);
        return;
      }
      table = table[segment] as TomlTable;
    }
    const leaf = keyPath[keyPath.length - 1];
    if (leaf in table) {
      fail(lineNo, `duplicate key ${keyPath.join(".")}`);
      return;
    }
    table[leaf] = parsed.value;
  });
  return failed ? null : root;
}

export interface BuildDefaults {
  brand: { name: string; title: string; tagline: string };
  i18n: { defaultLocale: string; supportedLocales: string[] };
  theme: { defaultTheme: string; supportedThemes: string[] };
  resonance: { defaultMaxReplies: number; expandedMaxReplies: number };
  claiming: { leaseDurationMinutes: number };
  session: { migrationCodePrefix: string };
  privacy: { originRetentionMonths: number };
  support: { enableChinaSupportInfo: boolean };
}

function lookup(table: TomlTable, path: string): TomlValue | undefined {
  let value: TomlValue | undefined = table;
  for (const segment of path.split(".")) {
    if (!isTable(value)) return undefined;
    value = value[segment];
  }
  return value;
}

/**
 * Extracts and validates BUILD_DEFAULTS from parsed settings. Bounds mirror hz-core `settings::validate` where the
 * web relies on them (caps, lease, origin retention); anything invalid is an error so a broken settings.toml never ships
 * to the UI.
 */
export function buildDefaultsFromSettings(
  settings: TomlTable,
  file: string,
  localeIds: readonly string[],
  issues: Issue[]
): BuildDefaults | null {
  let failed = false;
  const error = (message: string): void => {
    issues.push({ severity: "error", file, message });
    failed = true;
  };
  const text = (path: string, max: number): string => {
    const value = lookup(settings, path);
    if (typeof value !== "string" || value.trim().length === 0) {
      error(`${path} must be a non-empty string`);
      return "";
    }
    if (value.length > max) error(`${path} must be at most ${max} characters`);
    return value;
  };
  const integer = (path: string, min: number, max: number): number => {
    const value = lookup(settings, path);
    if (typeof value !== "number" || !Number.isInteger(value) || value < min || value > max) {
      error(`${path} must be an integer ${min}..${max}`);
      return min;
    }
    return value;
  };
  const oneOf = (path: string, allowed: readonly string[]): string => {
    const value = lookup(settings, path);
    if (typeof value !== "string" || !allowed.includes(value)) {
      error(`${path} must be one of ${allowed.join(" | ")}`);
      return allowed[0];
    }
    return value;
  };
  const flag = (path: string): boolean => {
    const value = lookup(settings, path);
    if (typeof value !== "boolean") {
      error(`${path} must be true or false`);
      return false;
    }
    return value;
  };

  const defaults: BuildDefaults = {
    brand: { name: text("brand.name", 40), title: text("brand.title", 80), tagline: text("brand.tagline", 160) },
    i18n: { defaultLocale: oneOf("i18n.default_locale", localeIds), supportedLocales: [...localeIds] },
    theme: { defaultTheme: oneOf("i18n.default_theme", THEME_IDS), supportedThemes: [...THEME_IDS] },
    resonance: {
      defaultMaxReplies: integer("resonance.default_max_replies", 1, 30),
      expandedMaxReplies: integer("resonance.expanded_max_replies", 2, 50)
    },
    claiming: { leaseDurationMinutes: integer("claiming.lease_duration_minutes", 1, 1440) },
    session: { migrationCodePrefix: text("session.migration_code_prefix", 16) },
    privacy: { originRetentionMonths: integer("compliance.origin_retention_months", 3, 12) },
    support: { enableChinaSupportInfo: flag("support_resources.enable_china_support_info") }
  };
  if (!failed && defaults.resonance.expandedMaxReplies < defaults.resonance.defaultMaxReplies) {
    error("resonance.expanded_max_replies must be >= resonance.default_max_replies");
  }
  return failed ? null : defaults;
}

const literal = (value: string): string => JSON.stringify(value);
const union = (values: readonly string[]): string => values.map(literal).join(" | ");
const list = (values: readonly string[]): string => `[${values.map(literal).join(", ")}]`;

/** apps/web/lib/config/defaults.gen.ts */
export function renderWebConfigDefaults(defaults: BuildDefaults, source: string): string {
  const locales = defaults.i18n.supportedLocales;
  const themes = defaults.theme.supportedThemes;
  return [
    `// ${GENERATED_BY}`,
    `// Source: ${source}. Build-time defaults the web client renders until GET /api/v1/config/public answers;`,
    "// the server's live settings always win at runtime.",
    "",
    `export type BuildLocale = ${union(locales)};`,
    `export type BuildTheme = ${union(themes)};`,
    "",
    "export interface BuildDefaults {",
    "  readonly brand: { readonly name: string; readonly title: string; readonly tagline: string };",
    "  readonly i18n: { readonly defaultLocale: BuildLocale; readonly supportedLocales: readonly BuildLocale[] };",
    "  readonly theme: { readonly defaultTheme: BuildTheme; readonly supportedThemes: readonly BuildTheme[] };",
    "  readonly resonance: { readonly defaultMaxReplies: number; readonly expandedMaxReplies: number };",
    "  readonly claiming: { readonly leaseDurationMinutes: number };",
    "  readonly session: { readonly migrationCodePrefix: string };",
    "  readonly privacy: { readonly originRetentionMonths: number };",
    "  readonly support: { readonly enableChinaSupportInfo: boolean };",
    "}",
    "",
    "export const BUILD_DEFAULTS: BuildDefaults = {",
    "  brand: {",
    `    name: ${literal(defaults.brand.name)},`,
    `    title: ${literal(defaults.brand.title)},`,
    `    tagline: ${literal(defaults.brand.tagline)}`,
    "  },",
    `  i18n: { defaultLocale: ${literal(defaults.i18n.defaultLocale)}, supportedLocales: ${list(locales)} },`,
    `  theme: { defaultTheme: ${literal(defaults.theme.defaultTheme)}, supportedThemes: ${list(themes)} },`,
    `  resonance: { defaultMaxReplies: ${defaults.resonance.defaultMaxReplies}, expandedMaxReplies: ${defaults.resonance.expandedMaxReplies} },`,
    `  claiming: { leaseDurationMinutes: ${defaults.claiming.leaseDurationMinutes} },`,
    `  session: { migrationCodePrefix: ${literal(defaults.session.migrationCodePrefix)} },`,
    `  privacy: { originRetentionMonths: ${defaults.privacy.originRetentionMonths} },`,
    `  support: { enableChinaSupportInfo: ${defaults.support.enableChinaSupportInfo} }`,
    "};",
    ""
  ].join("\n");
}

/** apps/native/core/Generated/BuildDefaults.g.cs: the scalar values of BUILD_DEFAULTS as C# constants. */
export function renderMauiBuildDefaults(defaults: BuildDefaults, source: string): string {
  const constant = (type: string, name: string, value: string): string => `    public const ${type} ${name} = ${value};`;
  return [
    `// ${GENERATED_BY}`,
    "// <auto-generated />",
    `// Source: ${source}. Build-time defaults the MAUI client uses until GET /api/v1/config/public answers (and while`,
    "// offline); the server's live settings always win at runtime. Same values as the web's BUILD_DEFAULTS.",
    "#nullable enable",
    "",
    "namespace Hz46.Core.Generated;",
    "",
    "public static class BuildDefaults",
    "{",
    constant("string", "BrandName", csString(defaults.brand.name)),
    constant("string", "BrandTitle", csString(defaults.brand.title)),
    constant("string", "BrandTagline", csString(defaults.brand.tagline)),
    constant("string", "DefaultLocale", csString(defaults.i18n.defaultLocale)),
    constant("string", "DefaultTheme", csString(defaults.theme.defaultTheme)),
    constant("int", "DefaultMaxReplies", String(defaults.resonance.defaultMaxReplies)),
    constant("int", "ExpandedMaxReplies", String(defaults.resonance.expandedMaxReplies)),
    constant("int", "LeaseDurationMinutes", String(defaults.claiming.leaseDurationMinutes)),
    constant("string", "MigrationCodePrefix", csString(defaults.session.migrationCodePrefix)),
    constant("int", "OriginRetentionMonths", String(defaults.privacy.originRetentionMonths)),
    constant("bool", "EnableChinaSupportInfo", String(defaults.support.enableChinaSupportInfo)),
    "}",
    ""
  ].join("\n");
}

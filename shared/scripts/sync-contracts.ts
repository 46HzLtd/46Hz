#!/usr/bin/env node
// 46Hz contract sync — compiles the shared single source of truth into platform files.
//
//   node shared/scripts/sync-contracts.ts            validate + write generated files
//   node shared/scripts/sync-contracts.ts --check    validate + regenerate in memory; exit 1 if any file is
//                                                    stale/missing/orphaned or a locale JSON or the
//                                                    compatibility baseline is not canonical
//   node shared/scripts/sync-contracts.ts --root <dir>   operate on another checkout (used by tests)
//   node shared/scripts/sync-contracts.ts --raise-compat-baseline   first rewrite shared/openapi/compat-baseline.json
//                                                    from the current API document (every supported server sends it)
//
// Runs directly on Node >= 24 via type stripping (erasable TypeScript only). Its one dependency is the root
// devDependency @material/material-color-utilities (HCT color science of the WinUI accent ramp): `npm install` first.
import { closeSync, existsSync, mkdirSync, openSync, readFileSync, readSync, readdirSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join, posix, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
  ENDONYM_KEYS,
  LOCALE_IDS,
  REFERENCE_LOCALE,
  WEB_EXPORT_NAMES,
  buildCSharpIdentifierMap,
  buildUnsealIdentifierMap,
  renderCSharpLocaleKeys,
  renderUnsealText,
  renderWebDefaultDictionary,
  renderWebEndonyms,
  renderWebI18nTypes,
  renderWebKeys,
  renderWebLocale,
  renderWinUiStrings,
  validateLocales
} from "./lib/locales.ts";
import type { LocaleMap, LocaleSource } from "./lib/locales.ts";
import {
  measuredContrastPairs,
  measuredInkContrast,
  renderAndroidM3ColorsXml,
  renderMauiColorsXaml,
  renderTokensCss,
  renderWinUiTokensXaml,
  validateTokens,
  winUiAccentSummary
} from "./lib/tokens.ts";
import type { TokenTree } from "./lib/tokens.ts";
import {
  COMPAT_BASELINE_FILE,
  buildCompatBaseline,
  readApiDocument,
  readCompatBaseline,
  renderApiCSharp,
  renderApiTypeScript,
  renderCompatBaseline,
  validateApiDocument
} from "./lib/openapi.ts";
import type { CompatBaseline } from "./lib/openapi.ts";
import { buildDefaultsFromSettings, parseToml, renderMauiBuildDefaults, renderWebConfigDefaults } from "./lib/settings.ts";
import { GENERATED_BY, compareOrdinal, finalizeText, formatIssues, hasErrors, toLf } from "./lib/text.ts";
import type { Issue } from "./lib/text.ts";

/** Repo-relative (POSIX) paths of every contract source and generated output. */
export const PATHS = {
  locale: (id: string): string => `shared/locales/${id}.json`,
  tokens: "shared/tokens/design-tokens.json",
  openapi: "shared/openapi/openapi.v1.json",
  compatBaseline: COMPAT_BASELINE_FILE,
  settings: "settings.toml",
  webLocale: (id: string): string => `apps/web/locales/${id}.ts`,
  webKeys: "apps/web/lib/i18n/keys.gen.ts",
  webI18nTypes: "apps/web/lib/i18n/types.ts",
  webEndonyms: "apps/web/lib/i18n/endonyms.gen.ts",
  webDefaultDictionary: "apps/web/locales/default.gen.ts",
  webTokensCss: "apps/web/app/tokens.gen.css",
  webApiTypes: "apps/web/lib/api/types.gen.ts",
  webConfigDefaults: "apps/web/lib/config/defaults.gen.ts",
  mauiColors: "apps/native/maui/Resources/Styles/Colors.g.xaml",
  androidM3Colors: (mode: "light" | "dark"): string =>
    `apps/native/maui/Platforms/Android/Resources/${mode === "light" ? "values" : "values-night"}/hz_m3_colors.xml`,
  mauiLocaleKeys: "apps/native/core/Localization/LocaleKeys.g.cs",
  mauiApiModels: "apps/native/core/Generated/ApiModels.g.cs",
  mauiBuildDefaults: "apps/native/core/Generated/BuildDefaults.g.cs",
  winuiTokens: "apps/native/winui/Themes/Tokens.g.xaml",
  winuiStrings: "apps/native/winui/Localization/Strings.g.cs",
  unsealText: "apps/native/unseal/Core/Localization/UnsealText.g.cs"
} as const;

/** Every generated output, grouped by the contract source it is rendered from. */
export const OUTPUTS = {
  locales: [
    ...LOCALE_IDS.map((id) => PATHS.webLocale(id)),
    PATHS.webKeys,
    PATHS.webI18nTypes,
    PATHS.webEndonyms,
    PATHS.mauiLocaleKeys,
    PATHS.winuiStrings,
    PATHS.unsealText
  ],
  tokens: [PATHS.webTokensCss, PATHS.mauiColors, PATHS.androidM3Colors("light"), PATHS.androidM3Colors("dark"), PATHS.winuiTokens],
  openapi: [PATHS.webApiTypes, PATHS.mauiApiModels],
  settings: [PATHS.webConfigDefaults, PATHS.webDefaultDictionary, PATHS.mauiBuildDefaults]
} as const;

export const OPENAPI_MISSING_NOTE = "openapi.v1.json not found — skipping API type generation";

/** Why a generated file next to the outputs is orphaned although its folder still holds outputs. */
const STRAY_REASON = "generated, but no output has this path";

/** The command that rewrites the compatibility baseline from the current API document. */
const RAISE_HINT = "`npm run codegen -- --raise-compat-baseline`";

export interface GeneratedFile {
  /** Repo-relative POSIX path. */
  path: string;
  /** Final content: LF newlines, single trailing newline. */
  content: string;
}

export interface BuildResult {
  files: GeneratedFile[];
  issues: Issue[];
  notes: string[];
  /**
   * Outputs whose source is absent (the API outputs while openapi.v1.json does not exist). Any of them still on
   * disk is orphaned: --check fails, write mode removes it.
   */
  obsolete: string[];
  /**
   * Contract sources whose text is not canonical (locale JSON, the compatibility baseline), with their canonical
   * content (write mode re-formats them).
   */
  formatted: GeneratedFile[];
}

/** Repository root (two levels above this file). */
export const DEFAULT_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");

function readSource(root: string, path: string, issues: Issue[]): string | null {
  const absolute = join(root, path);
  if (!existsSync(absolute)) {
    issues.push({ severity: "error", file: path, message: "file not found" });
    return null;
  }
  return readFileSync(absolute, "utf8");
}

/** Validates every contract and renders all outputs in memory (nothing is written). */
export function buildOutputs(root: string): BuildResult {
  const issues: Issue[] = [];
  const notes: string[] = [];
  const files: GeneratedFile[] = [];
  const obsolete: string[] = [];
  const formatted: GeneratedFile[] = [];
  const add = (path: string, content: string): void => {
    files.push({ path, content: finalizeText(content) });
  };

  // 1. Locales
  const sources: LocaleSource[] = [];
  for (const id of LOCALE_IDS) {
    const text = readSource(root, PATHS.locale(id), issues);
    if (text !== null) sources.push({ id, text });
  }
  const locales = sources.length === LOCALE_IDS.length ? validateLocales(sources) : null;
  if (locales) {
    issues.push(...locales.issues);
    for (const entry of locales.nonCanonical) formatted.push({ path: PATHS.locale(entry.id), content: entry.canonical });
  }

  // 2. Tokens
  let tokens: TokenTree | null = null;
  const tokensText = readSource(root, PATHS.tokens, issues);
  if (tokensText !== null) {
    try {
      const parsed = JSON.parse(tokensText.replace(/^﻿/, "")) as unknown;
      const tokenIssues = validateTokens(parsed);
      issues.push(...tokenIssues);
      if (!hasErrors(tokenIssues)) tokens = parsed as TokenTree;
    } catch (error) {
      issues.push({ severity: "error", file: PATHS.tokens, message: `invalid JSON: ${(error as Error).message}` });
    }
  }

  // 3. OpenAPI (optional until hz-server emits it) and the compatibility baseline of the MAUI models
  const openapiPath = join(root, PATHS.openapi);
  const api = existsSync(openapiPath) ? readApiDocument(readFileSync(openapiPath, "utf8"), issues) : null;
  if (!existsSync(openapiPath)) {
    notes.push(OPENAPI_MISSING_NOTE);
    obsolete.push(...OUTPUTS.openapi);
  }
  let baseline: CompatBaseline | null = null;
  if (api) {
    const baselinePath = join(root, PATHS.compatBaseline);
    if (existsSync(baselinePath)) {
      // CRLF and a BOM are tolerated, as for locale JSON.
      const text = readFileSync(baselinePath, "utf8");
      baseline = readCompatBaseline(text, issues);
      const canonical = baseline ? renderCompatBaseline(baseline) : null;
      if (canonical !== null && toLf(text.charCodeAt(0) === 0xfeff ? text.slice(1) : text) !== canonical) {
        formatted.push({ path: PATHS.compatBaseline, content: canonical });
      }
    } else {
      issues.push({ severity: "error", file: PATHS.compatBaseline, message: `file not found (${RAISE_HINT} creates it)` });
    }
    issues.push(...validateApiDocument(api, baseline ?? undefined));
  }

  // 4. settings.toml (build-time web defaults)
  const settingsText = readSource(root, PATHS.settings, issues);
  const settingsTable = settingsText === null ? null : parseToml(settingsText, PATHS.settings, issues);
  const buildDefaults = settingsTable ? buildDefaultsFromSettings(settingsTable, PATHS.settings, LOCALE_IDS, issues) : null;

  if (hasErrors(issues) || !locales || !tokens || !buildDefaults) return { files: [], issues, notes, obsolete, formatted };

  // Locale outputs
  const reference = locales.maps.get(REFERENCE_LOCALE) as LocaleMap;
  for (const id of LOCALE_IDS) {
    add(PATHS.webLocale(id), renderWebLocale(id, WEB_EXPORT_NAMES[id], locales.maps.get(id) as LocaleMap));
  }
  add(PATHS.webKeys, renderWebKeys(locales.keys, REFERENCE_LOCALE));
  add(PATHS.webI18nTypes, renderWebI18nTypes(LOCALE_IDS));
  for (const id of LOCALE_IDS) {
    if (!(ENDONYM_KEYS[id] in (locales.maps.get(id) ?? {}))) {
      issues.push({ severity: "error", file: PATHS.locale(id), message: `"${ENDONYM_KEYS[id]}" (the locale's own name) is missing` });
    }
  }
  add(PATHS.webEndonyms, renderWebEndonyms(locales.maps));
  const identifiers = buildCSharpIdentifierMap(locales.keys);
  for (const collision of identifiers.collisions) {
    issues.push({ severity: "warning", file: PATHS.locale(REFERENCE_LOCALE), message: `C# identifier collision resolved: ${collision}` });
  }
  add(PATHS.mauiLocaleKeys, renderCSharpLocaleKeys(locales.keys, reference, REFERENCE_LOCALE, identifiers));
  add(PATHS.winuiStrings, renderWinUiStrings(locales.keys, reference, REFERENCE_LOCALE, identifiers));
  const unsealIdentifiers = buildUnsealIdentifierMap(locales.keys);
  for (const collision of unsealIdentifiers.collisions) {
    issues.push({ severity: "warning", file: PATHS.locale(REFERENCE_LOCALE), message: `C# identifier collision resolved (key-PC app): ${collision}` });
  }
  add(PATHS.unsealText, renderUnsealText(locales.keys, reference, REFERENCE_LOCALE, unsealIdentifiers));
  notes.push(`locales: ${locales.keys.length} keys x ${LOCALE_IDS.length} locales, parity OK`);

  // Token outputs
  add(PATHS.webTokensCss, renderTokensCss(tokens));
  add(PATHS.mauiColors, renderMauiColorsXaml(tokens));
  add(PATHS.androidM3Colors("light"), renderAndroidM3ColorsXml(tokens, "light"));
  add(PATHS.androidM3Colors("dark"), renderAndroidM3ColorsXml(tokens, "dark"));
  add(PATHS.winuiTokens, renderWinUiTokensXaml(tokens));
  const contrast = measuredInkContrast(tokens);
  notes.push(`tokens: ink/background contrast light ${contrast.light}:1, dark ${contrast.dark}:1`);
  const pairs = measuredContrastPairs(tokens);
  if (pairs.length > 0) {
    const lowest = pairs.reduce((min, pair) => (pair.ratio < min.ratio ? pair : min));
    notes.push(`tokens: ${pairs.length} contrast pairs checked, lowest ${lowest.ratio.toFixed(2)}:1 (${lowest.mode} ${lowest.label})`);
  }
  const accent = winUiAccentSummary(tokens);
  if (accent) notes.push(`tokens: ${accent}`);

  // API outputs
  if (api && baseline) {
    add(PATHS.webApiTypes, renderApiTypeScript(api));
    add(PATHS.mauiApiModels, renderApiCSharp(api, baseline));
    notes.push(`openapi: ${api.names.length} schemas, compatibility baseline of ${baseline.size} response objects`);
  }

  // Settings outputs
  add(PATHS.webConfigDefaults, renderWebConfigDefaults(buildDefaults, PATHS.settings));
  const defaultLocale = buildDefaults.i18n.defaultLocale as (typeof LOCALE_IDS)[number];
  add(PATHS.webDefaultDictionary, renderWebDefaultDictionary(defaultLocale, WEB_EXPORT_NAMES[defaultLocale], PATHS.settings));
  add(PATHS.mauiBuildDefaults, renderMauiBuildDefaults(buildDefaults, PATHS.settings));
  notes.push(`settings: BUILD_DEFAULTS (${buildDefaults.i18n.defaultLocale}, theme ${buildDefaults.theme.defaultTheme})`);
  return { files, issues, notes, obsolete, formatted };
}

export interface FileStatus {
  missing: string[];
  stale: string[];
  upToDate: string[];
  /** Obsolete outputs (source absent) that still exist on disk. */
  orphaned: string[];
  /**
   * Files in a folder of the outputs that carry the generated header but are no output (left behind when an output
   * was renamed or retired). Orphaned too: --check fails, write mode removes them.
   */
  stray: string[];
}

/** Compares rendered outputs with disk (CRLF on disk is treated as LF, so git autocrlf checkouts pass). */
export function compareWithDisk(root: string, files: GeneratedFile[], obsolete: readonly string[] = []): FileStatus {
  const status: FileStatus = { missing: [], stale: [], upToDate: [], orphaned: [], stray: [] };
  for (const file of files) {
    const absolute = join(root, file.path);
    if (!existsSync(absolute)) status.missing.push(file.path);
    else if (toLf(readFileSync(absolute, "utf8")) !== file.content) status.stale.push(file.path);
    else status.upToDate.push(file.path);
  }
  for (const path of obsolete) {
    if (existsSync(join(root, path))) status.orphaned.push(path);
  }
  // Case-insensitive: on Windows and macOS an output whose name differs in case on disk is that output, not a stray.
  const known = new Set([...files.map((file) => file.path), ...obsolete].map((path) => path.toLowerCase()));
  const folders = [...new Set(files.map((file) => posix.dirname(file.path)))].sort(compareOrdinal);
  for (const folder of folders) {
    const absolute = join(root, folder);
    if (!existsSync(absolute)) continue;
    for (const entry of readdirSync(absolute, { withFileTypes: true })) {
      const path = `${folder}/${entry.name}`;
      if (entry.isFile() && !known.has(path.toLowerCase()) && carriesGeneratedHeader(join(absolute, entry.name))) status.stray.push(path);
    }
  }
  status.stray.sort(compareOrdinal);
  return status;
}

/** True when the file on disk starts with the generated-file header (so the generator may delete it). */
function carriesGeneratedHeader(absolute: string): boolean {
  // The header is the first line: read the start of the file only (an output folder may hold large files too). A
  // file that cannot be read is never taken for a generated one.
  const head = Buffer.alloc(512);
  let length = 0;
  try {
    const fd = openSync(absolute, "r");
    try {
      length = readSync(fd, head, 0, head.length, 0);
    } finally {
      closeSync(fd);
    }
  } catch {
    return false;
  }
  const firstLine = head.toString("utf8", 0, length).split(/\r?\n/, 1)[0] ?? "";
  return firstLine.includes(GENERATED_BY);
}

interface CliOptions {
  check: boolean;
  help: boolean;
  raiseCompatBaseline: boolean;
  root: string;
}

function parseArgs(argv: string[]): CliOptions {
  const options: CliOptions = { check: false, help: false, raiseCompatBaseline: false, root: DEFAULT_ROOT };
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--check") options.check = true;
    else if (arg === "--help" || arg === "-h") options.help = true;
    else if (arg === "--raise-compat-baseline") options.raiseCompatBaseline = true;
    else if (arg === "--root") options.root = resolve(argv[++i] ?? ".");
    else if (arg.startsWith("--root=")) options.root = resolve(arg.slice("--root=".length));
    else throw new Error(`unknown argument ${JSON.stringify(arg)} (try --help)`);
  }
  if (options.check && options.raiseCompatBaseline) throw new Error("--raise-compat-baseline writes a file and cannot be combined with --check");
  return options;
}

const HELP = `Usage: node shared/scripts/sync-contracts.ts [--check | --raise-compat-baseline] [--root <dir>]

Validates shared/locales/*.json, shared/tokens/design-tokens.json, settings.toml and (when
present) shared/openapi/openapi.v1.json with its compatibility baseline
shared/openapi/compat-baseline.json, then writes the generated web, MAUI and WinUI files,
re-formats non-canonical locale JSON and baseline, and removes generated files whose source is
absent or that no output writes any more (generated header, in a folder of the outputs).

  --check                  regenerate in memory only; exit 1 listing stale, missing or orphaned
                           generated files and non-canonical sources (nothing is written)
  --raise-compat-baseline  first rewrite the compatibility baseline from the current API document:
                           every response property it requires becomes required in the MAUI models,
                           so do this only once every supported server sends the current document
  --root <dir>             repository root (default: ${DEFAULT_ROOT})`;

/** `--raise-compat-baseline`: the baseline in which every supported server sends the current API document. */
function raiseCompatBaseline(root: string): number {
  const openapiPath = join(root, PATHS.openapi);
  if (!existsSync(openapiPath)) {
    console.error(`sync-contracts: ${PATHS.openapi} not found — there is no API document to raise the baseline to.`);
    return 1;
  }
  const issues: Issue[] = [];
  const api = readApiDocument(readFileSync(openapiPath, "utf8"), issues);
  if (api) issues.push(...validateApiDocument(api));
  if (!api || hasErrors(issues)) {
    console.error(formatIssues("Contract validation", issues));
    console.error(`sync-contracts: validation failed — ${PATHS.compatBaseline} was not changed.`);
    return 1;
  }
  const baseline = buildCompatBaseline(api);
  writeFileSync(join(root, PATHS.compatBaseline), renderCompatBaseline(baseline), "utf8");
  const properties = [...baseline.values()].reduce((sum, names) => sum + names.size, 0);
  console.log(`  raised     ${PATHS.compatBaseline} (${properties} required properties of ${baseline.size} response objects)`);
  return 0;
}

/** CLI entry point; returns the process exit code. */
export function main(argv: string[]): number {
  let options: CliOptions;
  try {
    options = parseArgs(argv);
  } catch (error) {
    console.error(`sync-contracts: ${(error as Error).message}`);
    return 2;
  }
  if (options.help) {
    console.log(HELP);
    return 0;
  }
  if (options.raiseCompatBaseline) {
    const raised = raiseCompatBaseline(options.root);
    if (raised !== 0) return raised;
  }

  const result = buildOutputs(options.root);
  for (const note of result.notes) console.log(`sync-contracts: ${note}`);
  if (result.issues.length > 0) {
    const report = formatIssues("Contract validation", result.issues);
    if (hasErrors(result.issues)) console.error(report);
    else console.warn(report);
  }
  if (hasErrors(result.issues)) {
    console.error("sync-contracts: validation failed — nothing was generated.");
    return 1;
  }

  const status = compareWithDisk(options.root, result.files, result.obsolete);
  const orphans = status.orphaned.length + status.stray.length;
  if (options.check) {
    const problems = status.missing.length + status.stale.length + orphans + result.formatted.length;
    if (problems > 0) {
      console.error(
        `sync-contracts --check: ${status.stale.length} stale, ${status.missing.length} missing, ` +
          `${orphans} orphaned generated file(s), ${result.formatted.length} non-canonical source(s):`
      );
      for (const path of status.missing) console.error(`  missing  ${path}`);
      for (const path of status.stale) console.error(`  stale    ${path}`);
      for (const path of status.orphaned) console.error(`  orphaned ${path} (its source is absent)`);
      for (const path of status.stray) console.error(`  orphaned ${path} (${STRAY_REASON})`);
      for (const file of result.formatted) console.error(`  noncanonical  ${file.path} (expected 2-space JSON + trailing newline)`);
      console.error("Run `npm run codegen` and commit the result.");
      return 1;
    }
    const skipped = result.obsolete.length > 0 ? ` (${result.obsolete.length} skipped: source absent)` : "";
    console.log(`sync-contracts --check: all ${result.files.length} generated files are up to date${skipped}.`);
    return 0;
  }

  let exitCode = 0;
  for (const file of result.formatted) {
    writeFileSync(join(options.root, file.path), file.content, "utf8");
    console.log(`  formatted  ${file.path}`);
  }
  const pending = new Set([...status.missing, ...status.stale]);
  for (const file of result.files) {
    if (!pending.has(file.path)) continue;
    const absolute = join(options.root, file.path);
    mkdirSync(dirname(absolute), { recursive: true });
    writeFileSync(absolute, file.content, "utf8");
    console.log(`  wrote      ${file.path}`);
  }
  for (const path of status.upToDate) console.log(`  unchanged  ${path}`);
  let removed = 0;
  for (const path of status.orphaned) {
    const absolute = join(options.root, path);
    if (carriesGeneratedHeader(absolute)) {
      unlinkSync(absolute);
      removed += 1;
      console.log(`  removed    ${path} (its source is absent)`);
    } else {
      console.error(`sync-contracts: ${path} is orphaned (its source is absent) but has no generated header; remove it by hand.`);
      exitCode = 1;
    }
  }
  // Strays carry the generated header by definition.
  for (const path of status.stray) {
    unlinkSync(join(options.root, path));
    removed += 1;
    console.log(`  removed    ${path} (${STRAY_REASON})`);
  }
  console.log(`sync-contracts: ${pending.size} written, ${status.upToDate.length} unchanged, ${removed} removed.`);
  return exitCode;
}

const entry = process.argv[1];
const isMain =
  (import.meta as { main?: boolean }).main ??
  (entry !== undefined && pathToFileURL(resolve(entry)).href === import.meta.url);
if (isMain) process.exitCode = main(process.argv.slice(2));

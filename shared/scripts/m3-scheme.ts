// Material 3 color roles of the design tokens.
//
//   node shared/scripts/m3-scheme.ts           rewrite color.{light,dark}.md* in shared/tokens/design-tokens.json
//   node shared/scripts/m3-scheme.ts --check   exit 1 when the md* tokens differ from what the brand anchors give
//
// The md* tokens (mdPrimary, mdOnPrimary, mdSurfaceContainerLow, ...) are the Material 3 roles of the native
// Android app. They are derived, never hand-edited: Google's material-color-utilities (the color science behind
// Material Theme Builder and Android dynamic color) builds a TONAL_SPOT scheme at standard contrast from the brand
// anchors already in the token file, so every on-color meets the Material 3 contrast pairs:
//   primary    color.light.accent (Botanical Sage) in light, color.dark.accent (Grounding Teal) in dark
//   secondary  the accent hue at chroma 16
//   tertiary   warm clay (TERTIARY below): it complements the sage and the paper
//   neutral    color.light.background (Warm Stone paper) in light, color.dark.background (Midnight Slate) in dark
//   error      color.light.danger (soft rose)
// After rewriting the tokens run `npm run codegen` (Colors.g.xaml, tokens.gen.css, the Android color resources).
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { Hct, MaterialDynamicColors, SchemeTonalSpot, TonalPalette, argbFromHex, hexFromArgb } from "@material/material-color-utilities";
import { parseColor, toCssHex } from "./lib/tokens.ts";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const TOKENS = join(ROOT, "shared", "tokens", "design-tokens.json");

/** Warm clay tertiary (HCT hue / chroma). */
const TERTIARY = { hue: 52, chroma: 26 };

/** Material 3 roles, in output order. Token name: "md" + PascalCase(role). */
export const M3_ROLES = [
  "primary", "onPrimary", "primaryContainer", "onPrimaryContainer", "inversePrimary",
  "primaryFixed", "primaryFixedDim", "onPrimaryFixed", "onPrimaryFixedVariant",
  "secondary", "onSecondary", "secondaryContainer", "onSecondaryContainer",
  "secondaryFixed", "secondaryFixedDim", "onSecondaryFixed", "onSecondaryFixedVariant",
  "tertiary", "onTertiary", "tertiaryContainer", "onTertiaryContainer",
  "tertiaryFixed", "tertiaryFixedDim", "onTertiaryFixed", "onTertiaryFixedVariant",
  "error", "onError", "errorContainer", "onErrorContainer",
  "background", "onBackground", "surface", "onSurface", "surfaceVariant", "onSurfaceVariant",
  "surfaceDim", "surfaceBright", "surfaceContainerLowest", "surfaceContainerLow", "surfaceContainer",
  "surfaceContainerHigh", "surfaceContainerHighest", "inverseSurface", "inverseOnSurface",
  "outline", "outlineVariant", "scrim", "shadow", "surfaceTint"
] as const;

type Mode = "light" | "dark";
type Tree = Record<string, Record<string, Record<string, Record<string, unknown>>>>;

export const tokenName = (role: string): string => `md${role[0].toUpperCase()}${role.slice(1)}`;

function anchorHex(tree: Tree, mode: Mode, name: string): string {
  const value = tree.color?.[mode]?.[name]?.$value;
  const color = typeof value === "string" ? parseColor(value) : null;
  if (!color) throw new Error(`color.${mode}.${name}: missing or not a color`);
  return toCssHex({ ...color, a: 1 }).slice(0, 7);
}

/** The md* role values of one mode, from the brand anchors. */
export function deriveRoles(tree: Tree, mode: Mode): Record<string, string> {
  const isDark = mode === "dark";
  const accent = Hct.fromInt(argbFromHex(anchorHex(tree, mode, "accent")));
  const neutral = Hct.fromInt(argbFromHex(anchorHex(tree, mode, "background")));
  const danger = Hct.fromInt(argbFromHex(anchorHex(tree, "light", "danger")));
  const scheme = new SchemeTonalSpot(accent, isDark, 0) as unknown as Record<string, unknown>;
  // The scheme's palettes are plain fields: replace the defaults with the brand palettes.
  scheme.primaryPalette = TonalPalette.fromHueAndChroma(accent.hue, Math.max(accent.chroma, 32));
  scheme.secondaryPalette = TonalPalette.fromHueAndChroma(accent.hue, 16);
  scheme.tertiaryPalette = TonalPalette.fromHueAndChroma(TERTIARY.hue, TERTIARY.chroma);
  scheme.neutralPalette = TonalPalette.fromHueAndChroma(neutral.hue, isDark ? 6 : 4);
  scheme.neutralVariantPalette = TonalPalette.fromHueAndChroma(neutral.hue, isDark ? 10 : 8);
  scheme.errorPalette = TonalPalette.fromHueAndChroma(danger.hue, Math.max(danger.chroma, 60));
  const colors = MaterialDynamicColors as unknown as Record<string, { getArgb(s: unknown): number }>;
  const roles: Record<string, string> = {};
  for (const role of M3_ROLES) roles[tokenName(role)] = hexFromArgb(colors[role].getArgb(scheme)).toUpperCase();
  return roles;
}

/** Index of the brace that closes the object opened at `open` (strings and escapes respected). */
function closingBrace(text: string, open: number): number {
  let depth = 0;
  let inString = false;
  for (let i = open; i < text.length; i += 1) {
    const c = text[i];
    if (inString) {
      if (c === "\\") i += 1;
      else if (c === '"') inString = false;
    } else if (c === '"') inString = true;
    else if (c === "{") depth += 1;
    else if (c === "}" && --depth === 0) return i;
  }
  throw new Error("unbalanced braces in design-tokens.json");
}

const MD_LINE = /^ {6}"md[A-Z][A-Za-z]*": /;
const NOTE = "Material 3 role: derived by shared/scripts/m3-scheme.ts from the brand anchors; never edit by hand.";

/** The token file with the md* lines of both modes replaced (everything else byte-for-byte unchanged). */
export function rewriteTokens(text: string, tree: Tree): string {
  let out = text;
  for (const mode of ["light", "dark"] as const) {
    const colorOpen = out.indexOf('\n  "color": {');
    const modeOpen = out.indexOf(`\n    "${mode}": {`, colorOpen);
    if (colorOpen < 0 || modeOpen < 0) throw new Error(`color.${mode} not found`);
    const open = out.indexOf("{", modeOpen);
    const close = closingBrace(out, open);
    const lines = out.slice(open, close + 1).split("\n").filter((line) => !MD_LINE.test(line));
    const last = lines.length - 2; // the line before the closing "    }"
    if (!lines[last].trimEnd().endsWith(",")) lines[last] = `${lines[last].trimEnd()},`;
    const roles = Object.entries(deriveRoles(tree, mode));
    const md = roles.map(([name, hex], index) => {
      const note = index === 0 ? `, "$description": ${JSON.stringify(NOTE)}` : "";
      return `      "${name}": { "$value": "${hex}"${note} }${index < roles.length - 1 ? "," : ""}`;
    });
    lines.splice(lines.length - 1, 0, ...md);
    out = out.slice(0, open) + lines.join("\n") + out.slice(close + 1);
  }
  return out;
}

export function main(argv: string[]): number {
  const text = readFileSync(TOKENS, "utf8").replace(/\r\n/g, "\n");
  const next = rewriteTokens(text, JSON.parse(text) as Tree);
  if (argv.includes("--check")) {
    if (next !== text) {
      console.error("m3-scheme --check: the md* tokens differ from the brand anchors; run `npm run tokens:m3`.");
      return 1;
    }
    console.log("m3-scheme --check: the md* tokens match the brand anchors.");
    return 0;
  }
  if (next === text) console.log("m3-scheme: md* tokens already up to date.");
  else {
    writeFileSync(TOKENS, next);
    console.log(`m3-scheme: wrote ${M3_ROLES.length} roles x 2 modes; now run \`npm run codegen\`.`);
  }
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}

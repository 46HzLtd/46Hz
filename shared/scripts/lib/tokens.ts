// Design-token contract: validation of shared/tokens/design-tokens.json and generation of
// apps/web/app/tokens.gen.css (CSS custom properties), the MAUI Colors.g.xaml ResourceDictionary, the Android
// color resources of the Material 3 roles (values/ and values-night/hz_m3_colors.xml) and the WinUI Tokens.g.xaml
// theme resources. The WinUI accent ramp uses the HCT color science of @material/material-color-utilities (the root
// devDependency shared/scripts/m3-scheme.ts derives the md* roles with).
import { Contrast, Hct, TonalPalette } from "@material/material-color-utilities";
import { GENERATED_BY, formatNumber, kebabCase, pascalCase, xmlCommentSafe, xmlEscape } from "./text.ts";
import type { Issue } from "./text.ts";

const TOKENS_FILE = "shared/tokens/design-tokens.json";
const EXT = "kr.46hz";

export type TokenTree = Record<string, unknown>;

export interface Token {
  path: string[];
  type: string;
  value: unknown;
  description?: string;
  /** `$extensions["kr.46hz"]` of the token. */
  ext: Record<string, unknown>;
  /** True when the token or an ancestor group sets `$extensions["kr.46hz"].css = false`. */
  skipCss: boolean;
}

/** Color modes and their CSS selectors, mirroring apps/web/app/globals.css (html.theme-*) plus [data-theme]. */
export const MODES = ["light", "dark"] as const;
export type Mode = (typeof MODES)[number];
export const THEME_SELECTORS = {
  light: [":root", "html.theme-light", ':root[data-theme="light"]'],
  dark: ["html.theme-dark", ':root[data-theme="dark"]'],
  systemDark: ["html.theme-system", ':root[data-theme="system"]']
} as const;

/** Color keys every mode must define (platform UIs rely on them). */
export const REQUIRED_COLOR_KEYS = [
  "background",
  "surface",
  "surfacePaper",
  "ink",
  "inkMuted",
  "muted",
  "border",
  "inputBorder",
  "accent",
  "accentInk",
  "warning",
  "warningText",
  "danger",
  "dangerInk",
  "success",
  "focusRing",
  "exit",
  "exitInk",
  "exitBeacon"
] as const;

const KNOWN_TYPES = new Set([
  "color",
  "dimension",
  "fontFamily",
  "fontWeight",
  "number",
  "duration",
  "cubicBezier",
  "shadow",
  "boolean",
  "string"
]);

const GENERIC_FONT_FAMILIES = new Set([
  "serif",
  "sans-serif",
  "monospace",
  "cursive",
  "fantasy",
  "system-ui",
  "ui-serif",
  "ui-sans-serif",
  "ui-monospace",
  "ui-rounded",
  "emoji",
  "math",
  "fangsong",
  "-apple-system",
  "BlinkMacSystemFont"
]);

// ---------------------------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------------------------

export interface Hsl {
  /** Hue in degrees. */
  h: number;
  /** Saturation in percent (0..100). */
  s: number;
  /** Lightness in percent (0..100). */
  l: number;
}

export interface Color {
  /** sRGB channels 0..255 (may be fractional for hsl() sources). */
  r: number;
  g: number;
  b: number;
  /** Alpha 0..1. */
  a: number;
  /** The exact HSL numbers when the source was written as hsl(); null for hex/rgb sources. */
  sourceHsl: Hsl | null;
}

function parseAlpha(raw: string | undefined): number {
  if (raw === undefined) return 1;
  const value = raw.endsWith("%") ? Number(raw.slice(0, -1)) / 100 : Number(raw);
  return Math.min(1, Math.max(0, value));
}

export function hslToRgb(hsl: Hsl): { r: number; g: number; b: number } {
  const hue = ((hsl.h % 360) + 360) % 360;
  const saturation = hsl.s / 100;
  const lightness = hsl.l / 100;
  const chroma = saturation * Math.min(lightness, 1 - lightness);
  const channel = (n: number): number => {
    const k = (n + hue / 30) % 12;
    return (lightness - chroma * Math.max(-1, Math.min(k - 3, 9 - k, 1))) * 255;
  };
  return { r: channel(0), g: channel(8), b: channel(4) };
}

export function rgbToHsl(r: number, g: number, b: number): Hsl {
  const red = r / 255;
  const green = g / 255;
  const blue = b / 255;
  const max = Math.max(red, green, blue);
  const min = Math.min(red, green, blue);
  const lightness = (max + min) / 2;
  const delta = max - min;
  if (delta === 0) return { h: 0, s: 0, l: lightness * 100 };
  const saturation = delta / (1 - Math.abs(2 * lightness - 1));
  let hue: number;
  if (max === red) hue = ((green - blue) / delta) % 6;
  else if (max === green) hue = (blue - red) / delta + 2;
  else hue = (red - green) / delta + 4;
  hue *= 60;
  if (hue < 0) hue += 360;
  return { h: hue, s: saturation * 100, l: lightness * 100 };
}

/** Parses `#RGB[A]`, `#RRGGBB[AA]`, `hsl()/hsla()` and `rgb()/rgba()` (comma or space syntax). */
export function parseColor(input: string): Color | null {
  const text = input.trim();
  const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(text);
  if (hex) {
    let digits = hex[1];
    if (digits.length <= 4) digits = digits.split("").map((d) => d + d).join("");
    const r = parseInt(digits.slice(0, 2), 16);
    const g = parseInt(digits.slice(2, 4), 16);
    const b = parseInt(digits.slice(4, 6), 16);
    const a = digits.length === 8 ? parseInt(digits.slice(6, 8), 16) / 255 : 1;
    return { r, g, b, a, sourceHsl: null };
  }
  const hsl = /^hsla?\(\s*(-?[\d.]+)(?:deg)?\s*(?:,\s*|\s+)([\d.]+)%\s*(?:,\s*|\s+)([\d.]+)%\s*(?:[,/]\s*([\d.]+%?)\s*)?\)$/i.exec(text);
  if (hsl) {
    const source = { h: Number(hsl[1]), s: Number(hsl[2]), l: Number(hsl[3]) };
    if (![source.h, source.s, source.l].every(Number.isFinite) || source.s > 100 || source.l > 100) return null;
    return { ...hslToRgb(source), a: parseAlpha(hsl[4]), sourceHsl: source };
  }
  const rgb = /^rgba?\(\s*([\d.]+)\s*(?:,\s*|\s+)([\d.]+)\s*(?:,\s*|\s+)([\d.]+)\s*(?:[,/]\s*([\d.]+%?)\s*)?\)$/i.exec(text);
  if (rgb) {
    const channels = [Number(rgb[1]), Number(rgb[2]), Number(rgb[3])];
    if (!channels.every((c) => Number.isFinite(c) && c <= 255)) return null;
    return { r: channels[0], g: channels[1], b: channels[2], a: parseAlpha(rgb[4]), sourceHsl: null };
  }
  return null;
}

function byte(value: number): number {
  return Math.min(255, Math.max(0, Math.round(value)));
}

function hex2(value: number): string {
  return byte(value).toString(16).toUpperCase().padStart(2, "0");
}

/** "#RRGGBB" or "#RRGGBBAA" (CSS order) when translucent. */
export function toCssHex(color: Color): string {
  const alpha = color.a < 1 ? hex2(color.a * 255) : "";
  return `#${hex2(color.r)}${hex2(color.g)}${hex2(color.b)}${alpha}`;
}

/** "#RRGGBB" or "#AARRGGBB" (.NET MAUI / XAML order) when translucent. */
export function toMauiHex(color: Color): string {
  const alpha = color.a < 1 ? hex2(color.a * 255) : "";
  return `#${alpha}${hex2(color.r)}${hex2(color.g)}${hex2(color.b)}`;
}

/** "#AARRGGBB" always (the WinUI resources spell the alpha of opaque colors too). */
export function toXamlArgbHex(color: Color): string {
  return `#${hex2(color.a * 255)}${hex2(color.r)}${hex2(color.g)}${hex2(color.b)}`;
}

/**
 * HSL channel triplet for `hsl(var(--x))` / `hsl(var(--x) / 0.4)` consumers ("38 26% 96%", "168 38% 34% / 0.4").
 * hsl() sources are reproduced exactly; hex/rgb sources use the fewest decimals that round-trip to the same bytes.
 */
export function toCssHslChannels(color: Color): string {
  let hsl = color.sourceHsl;
  if (!hsl) {
    const target = [byte(color.r), byte(color.g), byte(color.b)];
    const exact = rgbToHsl(target[0], target[1], target[2]);
    hsl = exact;
    for (let digits = 1; digits <= 4; digits += 1) {
      const rounded = {
        h: Number(formatNumber(exact.h, digits)),
        s: Number(formatNumber(exact.s, digits)),
        l: Number(formatNumber(exact.l, digits))
      };
      const back = hslToRgb(rounded);
      if (byte(back.r) === target[0] && byte(back.g) === target[1] && byte(back.b) === target[2]) {
        hsl = rounded;
        break;
      }
    }
  }
  const channels = `${formatNumber(hsl.h)} ${formatNumber(hsl.s)}% ${formatNumber(hsl.l)}%`;
  return color.a < 1 ? `${channels} / ${formatNumber(color.a, 3)}` : channels;
}

function relativeLuminance(color: Color): number {
  const linear = (channel: number): number => {
    const c = byte(channel) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b);
}

/** WCAG 2.x contrast ratio between two opaque colors. */
export function contrastRatio(a: Color, b: Color): number {
  const la = relativeLuminance(a);
  const lb = relativeLuminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

/** `color` at `alpha` over an opaque `backdrop`, blended in sRGB as browsers paint `hsl(var(--x) / alpha)`. */
export function composite(color: Color, alpha: number, backdrop: Color): Color {
  const mix = (top: number, bottom: number): number => top * alpha + bottom * (1 - alpha);
  return { r: mix(color.r, backdrop.r), g: mix(color.g, backdrop.g), b: mix(color.b, backdrop.b), a: 1, sourceHsl: null };
}

/**
 * A contrast the generator measures in both modes: `fg` on `bg`, or on a tinted fill (`tint` at `alpha` over `bg`, as
 * the web paints `bg-accent/15`). `min` names the accessibility.contrast floor it must meet.
 */
export interface ContrastPair {
  fg: string;
  bg: string;
  tint?: { color: string; alpha: number };
  min: "text" | "nonText" | "inkOnSurface";
}

/**
 * Text colors on the page, the surface and their own tints (the strongest tint the web puts behind such text), the ink
 * of every fill, and the non-text boundaries (control borders and the focus indicator).
 */
export const CONTRAST_PAIRS: readonly ContrastPair[] = [
  { fg: "ink", bg: "surface", min: "inkOnSurface" },
  { fg: "ink", bg: "letterSheet", min: "inkOnSurface" },
  { fg: "inkMuted", bg: "letterSheet", min: "text" },
  { fg: "inkMuted", bg: "background", min: "text" },
  { fg: "inkMuted", bg: "surface", min: "text" },
  { fg: "accent", bg: "background", min: "text" },
  { fg: "accent", bg: "surface", min: "text" },
  { fg: "accent", bg: "background", tint: { color: "accent", alpha: 0.15 }, min: "text" },
  { fg: "accent", bg: "surface", tint: { color: "accent", alpha: 0.15 }, min: "text" },
  { fg: "danger", bg: "background", min: "text" },
  { fg: "danger", bg: "surface", min: "text" },
  { fg: "danger", bg: "background", tint: { color: "danger", alpha: 0.1 }, min: "text" },
  { fg: "danger", bg: "surface", tint: { color: "danger", alpha: 0.1 }, min: "text" },
  { fg: "warningText", bg: "background", min: "text" },
  { fg: "warningText", bg: "surface", min: "text" },
  { fg: "warningText", bg: "background", tint: { color: "warning", alpha: 0.1 }, min: "text" },
  { fg: "warningText", bg: "surface", tint: { color: "warning", alpha: 0.1 }, min: "text" },
  { fg: "success", bg: "background", min: "text" },
  { fg: "success", bg: "surface", min: "text" },
  { fg: "success", bg: "background", tint: { color: "success", alpha: 0.15 }, min: "text" },
  { fg: "success", bg: "surface", tint: { color: "success", alpha: 0.15 }, min: "text" },
  { fg: "accentInk", bg: "accent", min: "text" },
  { fg: "dangerInk", bg: "danger", min: "text" },
  { fg: "exitInk", bg: "exit", min: "text" },
  { fg: "inputBorder", bg: "background", min: "nonText" },
  { fg: "inputBorder", bg: "surface", min: "nonText" },
  { fg: "inputBorder", bg: "surfacePaper", min: "nonText" },
  { fg: "focusRing", bg: "background", min: "nonText" },
  { fg: "focusRing", bg: "surface", min: "nonText" },
  { fg: "focusRing", bg: "surfacePaper", min: "nonText" }
];

/** Readable label of a pair: "accent/surface" or "accent on accent at 15% over surface". */
export function contrastPairLabel(pair: ContrastPair): string {
  return pair.tint ? `${pair.fg} on ${pair.tint.color} at ${Math.round(pair.tint.alpha * 100)}% over ${pair.bg}` : `${pair.fg}/${pair.bg}`;
}

// ---------------------------------------------------------------------------------------------
// Token tree
// ---------------------------------------------------------------------------------------------

function isObject(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function extOf(node: Record<string, unknown>): Record<string, unknown> {
  const extensions = node.$extensions;
  if (isObject(extensions) && isObject(extensions[EXT])) return extensions[EXT];
  return {};
}

/** Flattens the tree in document order. `$type` is inherited from the nearest group (W3C DTCG rule). */
export function collectTokens(tree: TokenTree): Token[] {
  const tokens: Token[] = [];
  const walk = (node: Record<string, unknown>, path: string[], inheritedType: string | undefined, skipCss: boolean): void => {
    const ext = extOf(node);
    const skip = skipCss || ext.css === false;
    const type = typeof node.$type === "string" ? node.$type : inheritedType;
    if ("$value" in node) {
      tokens.push({
        path,
        type: type ?? "",
        value: node.$value,
        description: typeof node.$description === "string" ? node.$description : undefined,
        ext,
        skipCss: skip
      });
      return;
    }
    for (const [key, child] of Object.entries(node)) {
      if (key.startsWith("$")) continue;
      if (isObject(child)) walk(child, [...path, key], type, skip);
    }
  };
  walk(tree, [], undefined, false);
  return tokens;
}

function getNode(tree: TokenTree, path: string[]): unknown {
  let node: unknown = tree;
  for (const segment of path) {
    if (!isObject(node)) return undefined;
    node = node[segment];
  }
  return node;
}

function colorGroup(tree: TokenTree, mode: Mode): Record<string, unknown> {
  const group = getNode(tree, ["color", mode]);
  return isObject(group) ? group : {};
}

/** Color token names of a mode in document order. */
export function colorNames(tree: TokenTree, mode: Mode): string[] {
  return Object.keys(colorGroup(tree, mode)).filter((key) => !key.startsWith("$") && isObject(colorGroup(tree, mode)[key]));
}

function colorToken(tree: TokenTree, mode: Mode, name: string): Record<string, unknown> | null {
  const node = colorGroup(tree, mode)[name];
  return isObject(node) ? node : null;
}

function colorOf(tree: TokenTree, mode: Mode, name: string): Color | null {
  const node = colorToken(tree, mode, name);
  return node && typeof node.$value === "string" ? parseColor(node.$value) : null;
}

/** CSS variable of a color token: `$extensions["kr.46hz"].cssVar`, else `--<kebab-name>`. */
export function colorCssVar(tree: TokenTree, name: string): string {
  for (const mode of MODES) {
    const node = colorToken(tree, mode, name);
    const cssVar = node ? extOf(node).cssVar : undefined;
    if (typeof cssVar === "string") return cssVar;
  }
  return `--${kebabCase(name)}`;
}

/** CSS variable for a non-color token: `--hz-` + kebab path ("typography" segment dropped). */
export function tokenCssVar(path: string[]): string {
  const segments = path[0] === "typography" ? path.slice(1) : path;
  return `--hz-${segments.map(kebabCase).join("-")}`;
}

function cssFontFamily(families: unknown): string {
  return (Array.isArray(families) ? families : [families])
    .map((family) => String(family))
    .map((family) => (GENERIC_FONT_FAMILIES.has(family) ? family : JSON.stringify(family)))
    .join(", ");
}

/** Formats a non-color token value for CSS; null when the token has no CSS form (booleans). */
export function cssValue(token: Token): string | null {
  const unit = typeof token.ext.cssUnit === "string" ? token.ext.cssUnit : "";
  switch (token.type) {
    case "boolean":
      return null;
    case "fontFamily": {
      // next/font/local registers self-hosted faces under a hashed family name exposed as a CSS variable
      // (cssFontVar, e.g. --font-ui); the literal family name only matches a locally installed font. Self-hosted faces
      // that take over a few characters (cssLeadingFontVars, e.g. the Chinese face, limited by its unicode-range to
      // Han and Chinese punctuation) come before it. A face whose unicode-range leaves out U+0020 is never the first
      // available font, so the brand face still sets the line metrics, and the browser fetches it only for text that
      // has one of its characters.
      const stack = cssFontFamily(token.value);
      const vars = [...(Array.isArray(token.ext.cssLeadingFontVars) ? token.ext.cssLeadingFontVars : []), token.ext.cssFontVar]
        .filter((name): name is string => typeof name === "string")
        .map((name) => `var(${name})`);
      return vars.length > 0 ? `${vars.join(", ")}, ${stack}` : stack;
    }
    case "fontWeight":
    case "number":
      return `${formatNumber(Number(token.value), 4)}${unit}`;
    case "cubicBezier":
      return `cubic-bezier(${(token.value as number[]).map((n) => formatNumber(n, 4)).join(", ")})`;
    case "color": {
      const color = parseColor(String(token.value));
      return color ? toCssHex(color) : String(token.value);
    }
    default:
      return String(token.value);
  }
}

// ---------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------

const DIMENSION = /^(0|-?\d+(\.\d+)?(px|rem|em|%))$/;
const DURATION = /^\d+(\.\d+)?(ms|s)$/;
const CSS_CUSTOM_PROPERTY = /^--[a-z][a-z0-9]*(-[a-z0-9]+)*$/;
const FONT_FILE = /^[^\\/]+\.(otf|ttf|woff2?)$/i;

/** Non-color tokens emitted into the base `:root` block and the reduced-motion block, as [cssVar, token] pairs. */
function cssTokenDeclarations(tree: TokenTree): { base: Array<[string, Token]>; reduced: Array<[string, Token]> } {
  const tokens = collectTokens(tree);
  const isReduced = (token: Token): boolean => token.path[0] === "motion" && token.path[1] === "reducedMotion";
  const base: Array<[string, Token]> = [];
  const reduced: Array<[string, Token]> = [];
  for (const token of tokens) {
    // Booleans are the only tokens without a CSS form (cssValue returns null).
    if (token.path[0] === "color" || token.skipCss || token.type === "boolean") continue;
    if (isReduced(token)) reduced.push([tokenCssVar(["motion", ...token.path.slice(2)]), token]);
    else base.push([tokenCssVar(token.path), token]);
  }
  return { base, reduced };
}

/** Color tokens that are translucent in at least one mode (their CSS var carries "/ alpha"). */
export function translucentColorNames(tree: TokenTree): string[] {
  return colorNames(tree, "light").filter((name) =>
    MODES.some((mode) => {
      const color = colorOf(tree, mode, name);
      return color !== null && color.a < 1;
    })
  );
}

function validateTokenShape(token: Token, issues: Issue[]): void {
  const where = token.path.join(".");
  const fail = (message: string): void => {
    issues.push({ severity: "error", file: TOKENS_FILE, message: `${where}: ${message}` });
  };
  if (!KNOWN_TYPES.has(token.type)) {
    fail(`unknown or missing $type "${token.type}" (known: ${[...KNOWN_TYPES].join(", ")})`);
    return;
  }
  const value = token.value;
  switch (token.type) {
    case "color":
      if (typeof value !== "string" || !parseColor(value)) fail(`invalid color ${JSON.stringify(value)}`);
      break;
    case "dimension":
      if (typeof value !== "string" || !DIMENSION.test(value)) fail(`invalid dimension ${JSON.stringify(value)} (e.g. "1rem", "44px")`);
      break;
    case "duration":
      if (typeof value !== "string" || !DURATION.test(value)) fail(`invalid duration ${JSON.stringify(value)} (e.g. "280ms")`);
      break;
    case "fontWeight":
      if (typeof value !== "number" || value < 1 || value > 1000) fail(`invalid font weight ${JSON.stringify(value)}`);
      break;
    case "number":
      if (typeof value !== "number" || !Number.isFinite(value)) fail(`invalid number ${JSON.stringify(value)}`);
      break;
    case "cubicBezier":
      if (
        !Array.isArray(value) ||
        value.length !== 4 ||
        !value.every((n) => typeof n === "number" && Number.isFinite(n)) ||
        value[0] < 0 || value[0] > 1 || value[2] < 0 || value[2] > 1
      ) {
        fail(`invalid cubicBezier ${JSON.stringify(value)} (expected [x1, y1, x2, y2] with x in 0..1)`);
      }
      break;
    case "fontFamily":
      if (!Array.isArray(value) || value.length === 0 || !value.every((f) => typeof f === "string" && f.trim().length > 0)) {
        fail("fontFamily must be a non-empty array of family names");
      }
      break;
    case "boolean":
      if (typeof value !== "boolean") fail(`invalid boolean ${JSON.stringify(value)}`);
      break;
    default:
      if (typeof value !== "string" || value.trim().length === 0) fail(`invalid ${token.type} ${JSON.stringify(value)}`);
  }
}

/** Structural + accessibility validation of the canonical token file. */
export function validateTokens(tree: unknown): Issue[] {
  const issues: Issue[] = [];
  const error = (message: string): void => {
    issues.push({ severity: "error", file: TOKENS_FILE, message });
  };
  if (!isObject(tree)) {
    error("top-level value must be an object");
    return issues;
  }

  for (const token of collectTokens(tree)) validateTokenShape(token, issues);

  const light = colorNames(tree, "light");
  const dark = colorNames(tree, "dark");
  if (light.length === 0 || dark.length === 0) error('missing "color.light" and/or "color.dark" groups');
  for (const name of light.filter((n) => !dark.includes(n))) error(`color.dark.${name}: missing (defined in color.light)`);
  for (const name of dark.filter((n) => !light.includes(n))) error(`color.light.${name}: missing (defined in color.dark)`);
  for (const name of REQUIRED_COLOR_KEYS) {
    if (!light.includes(name) && !dark.includes(name)) error(`color.{light,dark}.${name}: required color token missing`);
  }
  for (const token of collectTokens(tree)) {
    if (token.path[0] === "color" && token.type !== "color") error(`${token.path.join(".")}: $type must be "color"`);
    if (token.path[0] === "color" && token.path.length !== 3) error(`${token.path.join(".")}: color tokens must live at color.<light|dark>.<name>`);
  }
  const cssVars = new Map<string, string>();
  for (const name of light) {
    const cssVar = colorCssVar(tree, name);
    if (!/^--[a-z][a-z0-9-]*$/.test(cssVar)) error(`color.*.${name}: invalid cssVar "${cssVar}"`);
    if (cssVars.has(cssVar)) error(`color.*.${name}: cssVar "${cssVar}" already used by "${cssVars.get(cssVar)}"`);
    cssVars.set(cssVar, name);
  }

  // Every emitted CSS custom property shares one namespace (the light colors and the --hz-* tokens are both declared
  // on :root): a duplicate would silently override the earlier declaration.
  const owners = new Map<string, string>();
  for (const [cssVar, name] of cssVars) owners.set(cssVar, `color.*.${name}`);
  const declarations = cssTokenDeclarations(tree);
  for (const [cssVar, token] of declarations.base) {
    const where = token.path.join(".");
    if (!CSS_CUSTOM_PROPERTY.test(cssVar)) error(`${where}: CSS variable "${cssVar}" is not a valid custom property name`);
    const owner = owners.get(cssVar);
    if (owner !== undefined) error(`${where}: CSS variable "${cssVar}" is also emitted for ${owner}`);
    else owners.set(cssVar, where);
  }
  const reducedOwners = new Map<string, string>();
  for (const [cssVar, token] of declarations.reduced) {
    const where = token.path.join(".");
    const owner = reducedOwners.get(cssVar);
    if (owner !== undefined) error(`${where}: CSS variable "${cssVar}" is also emitted for ${owner}`);
    else reducedOwners.set(cssVar, where);
    if (!owners.has(cssVar)) error(`${where}: CSS variable "${cssVar}" does not override any emitted variable`);
  }

  // XAML keys of a ResourceDictionary must be unique (a duplicate x:Key fails when MAUI loads it).
  const xamlKeys = new Map<string, string>();
  for (const mode of MODES) {
    for (const name of colorNames(tree, mode)) {
      const key = mauiColorKey(name, mode);
      for (const candidate of [key, `${key}Brush`]) {
        const owner = xamlKeys.get(candidate);
        if (owner !== undefined) {
          error(`color.${mode}.${name}: XAML key "${candidate}" is also emitted for ${owner}`);
          break;
        }
        xamlKeys.set(candidate, `color.${mode}.${name}`);
      }
    }
  }

  // Font families: the next/font CSS variable, the self-hosted fallbacks after it and the weight -> file map ("faces").
  const weights = collectTokens(tree)
    .filter((token) => token.path[0] === "typography" && token.path[1] === "fontWeight" && typeof token.value === "number")
    .map((token) => [token.path.join("."), token.value as number] as const);
  const familyVars = new Set(
    collectTokens(tree)
      .filter((token) => token.type === "fontFamily" && typeof token.ext.cssFontVar === "string")
      .map((token) => token.ext.cssFontVar as string)
  );
  for (const token of collectTokens(tree)) {
    const where = token.path.join(".");
    const fontVar = token.ext.cssFontVar;
    if (fontVar !== undefined && (token.type !== "fontFamily" || typeof fontVar !== "string" || !CSS_CUSTOM_PROPERTY.test(fontVar))) {
      error(`${where}: cssFontVar must be a CSS custom property name (e.g. "--font-ui") on a fontFamily token`);
    }
    const leading = token.ext.cssLeadingFontVars;
    if (leading !== undefined) {
      if (token.type !== "fontFamily" || !Array.isArray(leading) || leading.length === 0) {
        error(`${where}: cssLeadingFontVars must be a non-empty array on a fontFamily token`);
      } else {
        for (const entry of leading) {
          if (typeof entry !== "string" || !familyVars.has(entry) || entry === fontVar) {
            error(`${where}: cssLeadingFontVars entry ${JSON.stringify(entry)} must be another font family's cssFontVar`);
          }
        }
      }
    }
    const faces = token.ext.faces;
    if (faces === undefined) continue;
    if (token.type !== "fontFamily" || !isObject(faces) || Object.keys(faces).length === 0) {
      error(`${where}: faces must be a non-empty { "<weight>": "<file>" } map on a fontFamily token`);
      continue;
    }
    const faceWeights: number[] = [];
    for (const [weight, file] of Object.entries(faces)) {
      const numeric = Number(weight);
      if (!/^\d+$/.test(weight) || numeric < 1 || numeric > 1000) error(`${where}: faces weight "${weight}" must be an integer 1..1000`);
      else faceWeights.push(numeric);
      if (typeof file !== "string" || !FONT_FILE.test(file)) error(`${where}: faces["${weight}"] must be a font file name (.otf/.ttf/.woff/.woff2)`);
    }
    if (faceWeights.length === 0) continue;
    const min = Math.min(...faceWeights);
    const max = Math.max(...faceWeights);
    for (const [weightToken, value] of weights) {
      if (value >= min && value <= max && !faceWeights.includes(value)) {
        error(`${where}: ${weightToken} (${value}) is inside this family's weight range ${min}..${max} but has no face`);
      }
    }
  }

  for (const family of ["ui", "letter", "chinese"]) {
    if (!isObject(getNode(tree, ["typography", "fontFamily", family]))) error(`typography.fontFamily.${family}: required`);
  }
  const touch = getNode(tree, ["accessibility", "touchTargetMin", "$value"]);
  if (typeof touch !== "number" || touch < 44) error("accessibility.touchTargetMin: must be a number >= 44 (KWCAG 2.2 / WCAG 2.5.5)");

  // Accessibility: measured contrast must meet the stated ratios.
  const stated = (name: string, floor: number): number => {
    const value = getNode(tree, ["accessibility", "contrast", name, "$value"]);
    return Math.max(floor, typeof value === "number" ? value : floor);
  };
  const minimums = { text: stated("textMinimum", 4.5), nonText: stated("nonTextMinimum", 3), inkOnSurface: 7 };
  for (const mode of MODES) {
    const ink = colorOf(tree, mode, "ink");
    const background = colorOf(tree, mode, "background");
    if (ink && background) {
      const measured = contrastRatio(ink, background);
      const required = stated(mode, 7);
      if (measured + 1e-9 < required) {
        error(`color.${mode}: ink/background contrast ${measured.toFixed(2)}:1 is below the required ${required}:1`);
      }
    }
    // A focus indicator or control boundary is drawn at full opacity: its contrast is its own, not the backdrop's.
    for (const name of ["focusRing", "inputBorder"]) {
      const color = colorOf(tree, mode, name);
      if (color && color.a < 1) error(`color.${mode}.${name}: must be opaque (a boundary drawn at full opacity, at least ${minimums.nonText}:1)`);
    }
    for (const pair of CONTRAST_PAIRS) {
      const measured = measurePair(tree, mode, pair);
      const min = minimums[pair.min];
      if (measured !== null && measured + 1e-9 < min) {
        error(`color.${mode}: ${contrastPairLabel(pair)} contrast ${measured.toFixed(2)}:1 is below ${min}:1`);
      }
    }
  }

  // Reduced-motion overrides must shadow an existing motion token.
  const reduced = getNode(tree, ["motion", "reducedMotion"]);
  if (isObject(reduced)) {
    for (const token of collectTokens(reduced)) {
      const target = getNode(tree, ["motion", ...token.path]);
      if (!isObject(target) || !("$value" in target)) {
        error(`motion.reducedMotion.${token.path.join(".")}: overrides unknown token motion.${token.path.join(".")}`);
      }
    }
  }

  validateWinUi(tree, error);
  return issues;
}

/** The contrast of one pair in one mode; null while a color is missing or translucent (validation reports that). */
function measurePair(tree: TokenTree, mode: Mode, pair: ContrastPair): number | null {
  const fg = colorOf(tree, mode, pair.fg);
  const bg = colorOf(tree, mode, pair.bg);
  if (!fg || !bg || fg.a !== 1 || bg.a !== 1) return null;
  if (!pair.tint) return contrastRatio(fg, bg);
  const tint = colorOf(tree, mode, pair.tint.color);
  return tint && tint.a === 1 ? contrastRatio(fg, composite(tint, pair.tint.alpha, bg)) : null;
}

/** Every pair of CONTRAST_PAIRS measured in each mode (opaque colors only), for logs and reports. */
export function measuredContrastPairs(tree: TokenTree): Array<{ mode: Mode; label: string; ratio: number }> {
  const result: Array<{ mode: Mode; label: string; ratio: number }> = [];
  for (const mode of MODES) {
    for (const pair of CONTRAST_PAIRS) {
      const ratio = measurePair(tree, mode, pair);
      if (ratio !== null) result.push({ mode, label: contrastPairLabel(pair), ratio });
    }
  }
  return result;
}

/** Measured contrast summary, e.g. for logs: { light: 13.8, dark: 15.6 }. */
export function measuredInkContrast(tree: TokenTree): Record<Mode, number | null> {
  const result = { light: null, dark: null } as Record<Mode, number | null>;
  for (const mode of MODES) {
    const ink = colorOf(tree, mode, "ink");
    const background = colorOf(tree, mode, "background");
    result[mode] = ink && background ? Math.round(contrastRatio(ink, background) * 10) / 10 : null;
  }
  return result;
}

// ---------------------------------------------------------------------------------------------
// CSS output
// ---------------------------------------------------------------------------------------------

function colorDeclarations(tree: TokenTree, mode: Mode, indent: string): string[] {
  const lines: string[] = [];
  for (const name of colorNames(tree, mode)) {
    const color = colorOf(tree, mode, name);
    if (!color) continue;
    lines.push(`${indent}${colorCssVar(tree, name)}: ${toCssHslChannels(color)}; /* ${toCssHex(color)} */`);
  }
  return lines;
}

function modeLabel(tree: TokenTree, mode: Mode): string {
  const description = getNode(tree, ["color", mode, "$description"]);
  return (typeof description === "string" ? description : mode).replace(/\*\//g, "* /");
}

/** apps/web/app/tokens.gen.css */
export function renderTokensCss(tree: TokenTree): string {
  const { base, reduced } = cssTokenDeclarations(tree);
  const translucent = translucentColorNames(tree).map((name) => colorCssVar(tree, name));

  const lines: string[] = [
    `/* ${GENERATED_BY} */`,
    "/* Source: shared/tokens/design-tokens.json. Edit the JSON, then run `npm run codegen`.",
    " * Opaque colors are bare HSL channel triplets, consumed as hsl(var(--name)) or hsl(var(--name) / 0.4).",
    ...(translucent.length > 0
      ? [
          " * Translucent colors carry their own alpha (\"H S% L% / A\") and must be consumed as hsl(var(--name)) only;",
          " * appending \"/ alpha\" makes the declaration invalid (use color-mix() or relative color syntax instead):",
          ` * ${translucent.join(", ")}.`
        ]
      : []),
    " * Theme selectors mirror apps/web/app/globals.css (html.theme-light|dark|system) plus [data-theme] equivalents.",
    " * Non-color tokens are namespaced --hz-* so they never clobber Tailwind v4 theme variables. */",
    ""
  ];

  const declarations: string[] = [];
  for (const [cssVar, token] of base) declarations.push(`  ${cssVar}: ${cssValue(token)};`);
  if (declarations.length > 0) lines.push(":root {", ...declarations, "}", "");

  lines.push(`${THEME_SELECTORS.light.join(",\n")} {`, `  /* ${modeLabel(tree, "light")} */`, ...colorDeclarations(tree, "light", "  "), "}", "");
  lines.push(`${THEME_SELECTORS.dark.join(",\n")} {`, `  /* ${modeLabel(tree, "dark")} */`, ...colorDeclarations(tree, "dark", "  "), "}", "");
  lines.push(
    "@media (prefers-color-scheme: dark) {",
    `  ${THEME_SELECTORS.systemDark.join(",\n  ")} {`,
    `    /* ${modeLabel(tree, "dark")} (system) */`,
    ...colorDeclarations(tree, "dark", "    "),
    "  }",
    "}",
    ""
  );

  const reducedDeclarations: string[] = [];
  for (const [cssVar, token] of reduced) reducedDeclarations.push(`    ${cssVar}: ${cssValue(token)};`);
  if (reducedDeclarations.length > 0) {
    lines.push("@media (prefers-reduced-motion: reduce) {", "  :root {", ...reducedDeclarations, "  }", "}", "");
  }
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// MAUI output
// ---------------------------------------------------------------------------------------------

/** XAML resource key of a color: PascalCase token name + "Light" / "Dark". */
export function mauiColorKey(name: string, mode: Mode): string {
  return `${pascalCase(name)}${mode === "light" ? "Light" : "Dark"}`;
}

/** apps/native/maui/Resources/Styles/Colors.g.xaml */
export function renderMauiColorsXaml(tree: TokenTree): string {
  const lines: string[] = [
    `<!-- ${GENERATED_BY} -->`,
    "<!-- Source: shared/tokens/design-tokens.json. Edit the JSON, then run `npm run codegen`.",
    "     Use with {AppThemeBinding Light={StaticResource BackgroundLight}, Dark={StaticResource BackgroundDark}}.",
    "     Translucent colors use the XAML #AARRGGBB order. -->",
    '<?xaml-comp compile="true" ?>',
    '<ResourceDictionary xmlns="http://schemas.microsoft.com/dotnet/2021/maui"',
    '                    xmlns:x="http://schemas.microsoft.com/winfx/2009/xaml">',
    ""
  ];
  const keys: string[] = [];
  for (const mode of MODES) {
    lines.push(`    <!-- ${xmlCommentSafe(modeLabel(tree, mode))} (${mode}) -->`);
    for (const name of colorNames(tree, mode)) {
      const color = colorOf(tree, mode, name);
      if (!color) continue;
      const key = mauiColorKey(name, mode);
      keys.push(key);
      lines.push(`    <Color x:Key="${xmlEscape(key)}">${toMauiHex(color)}</Color>`);
    }
    lines.push("");
  }
  lines.push("    <!-- Brushes -->");
  for (const key of keys) {
    lines.push(`    <SolidColorBrush x:Key="${xmlEscape(key)}Brush" Color="{StaticResource ${xmlEscape(key)}}" />`);
  }
  lines.push("</ResourceDictionary>", "");
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// Android output (Material 3 roles)
// ---------------------------------------------------------------------------------------------

/** True for the Material 3 role tokens (mdPrimary, mdOnSurface, ...), derived by shared/scripts/m3-scheme.ts. */
export function isMaterialRole(name: string): boolean {
  return /^md[A-Z]/.test(name);
}

/** Android color resource name of a Material 3 role: mdSurfaceContainerLow -> hz_md_surface_container_low. */
export function androidColorName(name: string): string {
  return `hz_${kebabCase(name).replace(/-/g, "_")}`;
}

/** apps/native/maui/Platforms/Android/Resources/values{,-night}/hz_m3_colors.xml */
export function renderAndroidM3ColorsXml(tree: TokenTree, mode: Mode): string {
  const lines: string[] = [
    `<!-- ${GENERATED_BY} -->`,
    "<!-- Source: shared/tokens/design-tokens.json (color.light|dark.md*, derived by shared/scripts/m3-scheme.ts).",
    `     Material 3 roles of the Android theme (Platforms/Android/Resources/values/themes.xml), ${mode} mode. -->`,
    "<resources>"
  ];
  for (const name of colorNames(tree, mode).filter(isMaterialRole)) {
    const color = colorOf(tree, mode, name);
    if (!color) continue;
    lines.push(`    <color name="${androidColorName(name)}">${toMauiHex(color)}</color>`);
  }
  lines.push("</resources>", "");
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// WinUI output (apps/native/winui Tokens.g.xaml)
// ---------------------------------------------------------------------------------------------

/** WCAG 2.x / KWCAG 2.2 AA body text: the floor of accessibility.contrast.textMinimum in the WinUI checks. */
const TEXT_CONTRAST_MIN = 4.5;

/** px per rem: the token file's rem values are relative to a 16px root. */
const REM_PX = 16;

/** x:Key of the theme dictionaries of Tokens.g.xaml. */
export const WINUI_THEMES = ["Light", "Dark", "HighContrast"] as const;
export type WinUiTheme = (typeof WINUI_THEMES)[number];

export interface WinUiBrush {
  key: string;
  /** Color role the brush paints with in Light and Dark. */
  role: string;
  /** System color it takes in high contrast. */
  highContrast: string;
  /** Usage note written above the brush. */
  note?: string;
}

/**
 * Purpose-named brushes of the WinUI app. High contrast follows the pairs of the Windows contrast themes: WindowText on
 * Window, HighlightText on Highlight, ButtonText on ButtonFace (EXIT is a button there and keeps its label).
 */
export const WINUI_BRUSHES: readonly WinUiBrush[] = [
  { key: "HzPageBackgroundBrush", role: "background", highContrast: "SystemColorWindowColor" },
  { key: "HzCardBackgroundBrush", role: "surface", highContrast: "SystemColorWindowColor" },
  { key: "HzStationeryBrush", role: "surfacePaper", highContrast: "SystemColorWindowColor" },
  { key: "HzChipFillBrush", role: "muted", highContrast: "SystemColorWindowColor" },
  { key: "HzTextPrimaryBrush", role: "ink", highContrast: "SystemColorWindowTextColor" },
  { key: "HzTextSecondaryBrush", role: "inkMuted", highContrast: "SystemColorWindowTextColor" },
  { key: "HzAccentBrush", role: "accent", highContrast: "SystemColorHighlightColor" },
  { key: "HzTextOnAccentBrush", role: "accentInk", highContrast: "SystemColorHighlightTextColor" },
  { key: "HzDangerBrush", role: "danger", highContrast: "SystemColorWindowTextColor" },
  { key: "HzSuccessBrush", role: "success", highContrast: "SystemColorWindowTextColor" },
  { key: "HzFocusRingBrush", role: "focusRing", highContrast: "SystemColorHighlightColor" },
  { key: "HzExitFillBrush", role: "exit", highContrast: "SystemColorButtonFaceColor" },
  {
    key: "HzExitStrokeBrush",
    role: "exit",
    highContrast: "SystemColorWindowTextColor",
    note: "EXIT outlines on the page (cards, the breathing ring): the fill's ButtonFace would vanish on Window."
  },
  { key: "HzExitTextBrush", role: "exitInk", highContrast: "SystemColorButtonTextColor" },
  { key: "HzExitBeaconBrush", role: "exitBeacon", highContrast: "SystemColorButtonTextColor" },
  {
    key: "HzDecorativeStrokeBrush",
    role: "border",
    highContrast: "SystemColorWindowTextColor",
    note: "Decorative card outlines only (below 3:1): control borders keep the Fluent stroke brushes."
  }
];

/** The SystemAccentColor resources WinUI builds its accent brushes on, darkest first. */
export const WINUI_ACCENT_RAMP = [
  "SystemAccentColorDark3",
  "SystemAccentColorDark2",
  "SystemAccentColorDark1",
  "SystemAccentColor",
  "SystemAccentColorLight1",
  "SystemAccentColorLight2",
  "SystemAccentColorLight3"
] as const;
export type WinUiAccentKey = (typeof WINUI_ACCENT_RAMP)[number];

interface WinUiDimensionGroup {
  /** x:Key prefix: the key is the prefix + PascalCase(token name). */
  prefix: string;
  /** Token group. */
  path: readonly string[];
  /** The tokens of the group the app uses (its XAML refers to these keys). */
  names: readonly string[];
  element: "x:Double" | "CornerRadius";
  /** A font size must be positive; radii and spacing may be 0. */
  positive: boolean;
  label: string;
}

/** Theme-independent dimensions in px (= DIP), after HzTouchTargetMin. */
const WINUI_DIMENSIONS: readonly WinUiDimensionGroup[] = [
  {
    prefix: "HzFontSize",
    path: ["typography", "fontSize"],
    names: ["xs", "sm", "base", "lg", "xl", "2xl", "3xl", "4xl"],
    element: "x:Double",
    positive: true,
    label: "Font sizes"
  },
  {
    prefix: "HzRadius",
    path: ["radius"],
    names: ["sm", "md", "lg", "xl", "2xl", "card", "paper"],
    element: "CornerRadius",
    positive: false,
    label: "Corner radii"
  },
  {
    prefix: "HzSpacing",
    path: ["spacing"],
    names: ["unit", "xs", "sm", "md", "lg", "xl", "2xl"],
    element: "x:Double",
    positive: false,
    label: "Spacing"
  }
];

/** WinUI resource key of a color token: inkMuted -> HzInkMutedColor. */
export function winUiColorKey(name: string): string {
  return `Hz${pascalCase(name)}Color`;
}

/** px of a "<n>px", "<n>rem" or "0" dimension, else null. */
function dimensionPx(value: unknown): number | null {
  if (value === "0") return 0;
  const match = typeof value === "string" ? /^(-?\d+(?:\.\d+)?)(px|rem)$/.exec(value) : null;
  return match ? Number(match[1]) * (match[2] === "rem" ? REM_PX : 1) : null;
}

function argbOf(color: Color): number {
  return ((0xff << 24) | (byte(color.r) << 16) | (byte(color.g) << 8) | byte(color.b)) >>> 0;
}

function colorFromArgb(argb: number): Color {
  return { r: (argb >>> 16) & 0xff, g: (argb >>> 8) & 0xff, b: argb & 0xff, a: 1, sourceHsl: null };
}

/** Text contrast the WinUI checks require: accessibility.contrast.textMinimum, never below WCAG AA. */
function winUiTextMinimum(tree: TokenTree): number {
  const stated = getNode(tree, ["accessibility", "contrast", "textMinimum", "$value"]);
  return Math.max(TEXT_CONTRAST_MIN, typeof stated === "number" ? stated : TEXT_CONTRAST_MIN);
}

export interface WinUiAccentStep {
  key: WinUiAccentKey;
  color: Color;
  /** HCT tone (CIE L*) of the 8-bit color. */
  tone: number;
}

/**
 * The WinUI accent ramp: SystemAccentColor and its Light1-3 / Dark1-3 steps, one ramp for both themes. WinUI fills
 * accent controls with Dark1 in the light theme and Light2 in the dark theme (AccentFillColorDefault), so those two are
 * exactly color.light.accent and color.dark.accent. The other steps come from the accents' HCT tonal palettes:
 *   - Light1 is the tonal midpoint of the two accents, and the same half step continues outward to Dark2, Dark3 and
 *     Light3. Dark2 (Light) and Light3 (Dark) draw accent text such as links.
 *   - SystemAccentColor carries white text in both themes (selected text: TextOnAccentFillColorSelectedText is white),
 *     so it takes the lightest tone that keeps white text at the text minimum, at most halfway from Dark1 to Light1.
 *   - Hue and chroma are the light accent's below it and the dark accent's above it, and blend linearly by tone in
 *     between.
 * Null while an accent is missing or not a color (validateTokens reports that).
 */
export function winUiAccentRamp(tree: TokenTree): WinUiAccentStep[] | null {
  const lightAccent = colorOf(tree, "light", "accent");
  const darkAccent = colorOf(tree, "dark", "accent");
  if (!lightAccent || !darkAccent) return null;
  const low = Hct.fromInt(argbOf(lightAccent));
  const high = Hct.fromInt(argbOf(darkAccent));
  const span = high.tone - low.tone;
  const half = span / 2;
  const light1 = low.tone + half;
  const whiteText = Contrast.darker(100, winUiTextMinimum(tree));
  const accent = Math.min(whiteText < 0 ? Number.POSITIVE_INFINITY : whiteText, (low.tone + light1) / 2);
  const hueTurn = ((high.hue - low.hue + 540) % 360) - 180;
  const derived = (tone: number): Color => {
    const f = span > 0 ? Math.min(1, Math.max(0, (tone - low.tone) / span)) : tone <= low.tone ? 0 : 1;
    const palette = TonalPalette.fromHueAndChroma((low.hue + hueTurn * f + 360) % 360, low.chroma + (high.chroma - low.chroma) * f);
    return colorFromArgb(palette.tone(tone));
  };
  const steps: Array<[WinUiAccentKey, Color]> = [
    ["SystemAccentColorDark3", derived(low.tone - 2 * half)],
    ["SystemAccentColorDark2", derived(low.tone - half)],
    ["SystemAccentColorDark1", lightAccent],
    ["SystemAccentColor", derived(accent)],
    ["SystemAccentColorLight1", derived(light1)],
    ["SystemAccentColorLight2", darkAccent],
    ["SystemAccentColorLight3", derived(high.tone + half)]
  ];
  return steps.map(([key, color]) => ({ key, color, tone: Hct.fromInt(argbOf(color)).tone }));
}

export interface WinUiContrastCheck {
  /** What is measured, e.g. "accent text SystemAccentColorDark2 on color.light.background". */
  label: string;
  ratio: number;
  min: number;
}

/**
 * Text contrast of the accent ramp where WinUI draws text with it: white (Light) and black (Dark) text on the accent
 * fills (TextOnAccentFillColorPrimary), accent text (AccentTextFillColorPrimary: Dark2 in Light, Light3 in Dark) on the
 * opaque surfaces text sits on, and white selected text on SystemAccentColor in both themes.
 */
export function winUiAccentContrast(tree: TokenTree, ramp: readonly WinUiAccentStep[]): WinUiContrastCheck[] {
  const min = winUiTextMinimum(tree);
  const white: Color = { r: 255, g: 255, b: 255, a: 1, sourceHsl: null };
  const black: Color = { r: 0, g: 0, b: 0, a: 1, sourceHsl: null };
  const step = (key: WinUiAccentKey): Color | undefined => ramp.find((entry) => entry.key === key)?.color;
  const checks: WinUiContrastCheck[] = [];
  const measure = (label: string, fg: Color | undefined, bg: Color | undefined | null): void => {
    if (fg && bg && fg.a === 1 && bg.a === 1) checks.push({ label, ratio: contrastRatio(fg, bg), min });
  };
  measure("white text on SystemAccentColorDark1, the accent fill of Light", white, step("SystemAccentColorDark1"));
  measure("black text on SystemAccentColorLight2, the accent fill of Dark", black, step("SystemAccentColorLight2"));
  for (const [mode, key] of [["light", "SystemAccentColorDark2"], ["dark", "SystemAccentColorLight3"]] as const) {
    for (const surface of ["background", "surface", "surfacePaper"]) {
      measure(`accent text ${key} on color.${mode}.${surface}`, step(key), colorOf(tree, mode, surface));
    }
  }
  measure("white selected text on SystemAccentColor", white, step("SystemAccentColor"));
  return checks;
}

interface XamlResource {
  key: string;
  /** The element, e.g. `<Color x:Key="HzInkColor">#FF222834</Color>`. */
  xaml: string;
  /** What the key is emitted for (duplicate reports). */
  source: string;
  /** Comment written above the element. */
  note?: string;
}

interface XamlGroup {
  comment: string;
  resources: XamlResource[];
}

interface WinUiDictionary {
  themes: Array<{ name: WinUiTheme; groups: XamlGroup[] }>;
  /** Theme-independent resources (outside the theme dictionaries). */
  shared: XamlGroup[];
}

/** Every resource of Tokens.g.xaml, the one model behind its rendering and its key validation. */
function winUiDictionary(tree: TokenTree): WinUiDictionary {
  const ramp = winUiAccentRamp(tree) ?? [];
  const themes: WinUiDictionary["themes"] = [];
  for (const mode of MODES) {
    const colors: XamlResource[] = [];
    for (const name of colorNames(tree, mode).filter((candidate) => !isMaterialRole(candidate))) {
      const color = colorOf(tree, mode, name);
      if (!color) continue;
      const key = winUiColorKey(name);
      colors.push({ key, xaml: `<Color x:Key="${xmlEscape(key)}">${toXamlArgbHex(color)}</Color>`, source: `color.${mode}.${name}` });
    }
    const brushes: XamlResource[] = WINUI_BRUSHES.filter((brush) => colorOf(tree, mode, brush.role)).map((brush) => ({
      key: brush.key,
      xaml: `<SolidColorBrush x:Key="${brush.key}" Color="{StaticResource ${xmlEscape(winUiColorKey(brush.role))}}" />`,
      source: `the WinUI brush of color.${mode}.${brush.role}`,
      note: brush.note
    }));
    const accent: XamlResource[] = ramp.map((step) => ({
      key: step.key,
      xaml: `<Color x:Key="${step.key}">${toXamlArgbHex(step.color)}</Color>`,
      source: "the WinUI accent ramp"
    }));
    themes.push({
      name: mode === "light" ? "Light" : "Dark",
      groups: [
        { comment: `${modeLabel(tree, mode)}: color.${mode} without the Material 3 md* roles`, resources: colors },
        { comment: "Purpose-named brushes", resources: brushes },
        { comment: "Accent ramp, the same in Light and Dark: Dark1 is color.light.accent, Light2 color.dark.accent", resources: accent }
      ]
    });
  }
  themes.push({
    name: "HighContrast",
    groups: [
      {
        comment: "Purpose-named brushes on system colors; the system accent stays",
        resources: WINUI_BRUSHES.map((brush) => ({
          key: brush.key,
          xaml: `<SolidColorBrush x:Key="${brush.key}" Color="{ThemeResource ${brush.highContrast}}" />`,
          source: "the high-contrast WinUI brushes"
        }))
      }
    ]
  });

  const shared: XamlGroup[] = [];
  const touch = getNode(tree, ["accessibility", "touchTargetMin", "$value"]);
  if (typeof touch === "number") {
    shared.push({
      comment: "Touch target (accessibility.touchTargetMin, px)",
      resources: [{ key: "HzTouchTargetMin", xaml: `<x:Double x:Key="HzTouchTargetMin">${formatNumber(touch, 4)}</x:Double>`, source: "accessibility.touchTargetMin" }]
    });
  }
  for (const group of WINUI_DIMENSIONS) {
    const resources: XamlResource[] = [];
    for (const name of group.names) {
      const px = dimensionPx(getNode(tree, [...group.path, name, "$value"]));
      if (px === null) continue;
      const key = `${group.prefix}${pascalCase(name)}`;
      resources.push({ key, xaml: `<${group.element} x:Key="${key}">${formatNumber(px, 4)}</${group.element}>`, source: [...group.path, name].join(".") });
    }
    if (resources.length > 0) shared.push({ comment: `${group.label} (${group.path.join(".")}, px)`, resources });
  }
  return { themes, shared };
}

/** WinUI checks of validateTokens: unique keys, the dimensions the app uses, and an opaque, ordered, legible ramp. */
function validateWinUi(tree: TokenTree, error: (message: string) => void): void {
  // A theme dictionary sees its own keys and the theme-independent ones: a duplicate shadows the other resource.
  const dictionary = winUiDictionary(tree);
  const claim = (owners: Map<string, string>, resource: XamlResource, scope: string): void => {
    const owner = owners.get(resource.key);
    if (owner !== undefined) error(`${resource.source}: WinUI key "${resource.key}" (${scope}) is also emitted for ${owner}`);
    else owners.set(resource.key, resource.source);
  };
  const shared = new Map<string, string>();
  for (const group of dictionary.shared) for (const resource of group.resources) claim(shared, resource, "theme-independent");
  for (const theme of dictionary.themes) {
    const owners = new Map(shared);
    for (const group of theme.groups) for (const resource of group.resources) claim(owners, resource, theme.name);
  }

  for (const group of WINUI_DIMENSIONS) {
    for (const name of group.names) {
      const px = dimensionPx(getNode(tree, [...group.path, name, "$value"]));
      if (px === null || px < 0 || (group.positive && px === 0)) {
        const kind = group.positive ? "a positive" : "a non-negative";
        error(`${[...group.path, name].join(".")}: the WinUI resource ${group.prefix}${pascalCase(name)} needs ${kind} px or rem dimension`);
      }
    }
  }

  const ramp = winUiAccentRamp(tree);
  if (!ramp) return;
  for (const mode of MODES) {
    const accent = colorOf(tree, mode, "accent");
    const step = mode === "light" ? "SystemAccentColorDark1" : "SystemAccentColorLight2";
    if (accent && accent.a < 1) error(`color.${mode}.accent: must be opaque (it is ${step} of the WinUI accent ramp)`);
  }
  for (let i = 1; i < ramp.length; i += 1) {
    const darker = ramp[i - 1];
    const lighter = ramp[i];
    if (lighter.tone <= darker.tone) {
      error(
        `WinUI accent ramp: ${lighter.key} ${toCssHex(lighter.color)} (tone ${formatNumber(lighter.tone, 1)}) must be lighter than ` +
          `${darker.key} ${toCssHex(darker.color)} (tone ${formatNumber(darker.tone, 1)}); Dark1 is color.light.accent, Light2 color.dark.accent`
      );
    }
  }
  for (const check of winUiAccentContrast(tree, ramp)) {
    if (check.ratio + 1e-9 < check.min) error(`WinUI accent ramp: ${check.label} is ${check.ratio.toFixed(2)}:1, below ${check.min}:1`);
  }
}

/** Log summary of the accent ramp, e.g. for sync-contracts notes; null while it cannot be derived. */
export function winUiAccentSummary(tree: TokenTree): string | null {
  const ramp = winUiAccentRamp(tree);
  if (!ramp) return null;
  const checks = winUiAccentContrast(tree, ramp);
  const lowest = checks.reduce<WinUiContrastCheck | null>((min, check) => (min === null || check.ratio < min.ratio ? check : min), null);
  const hexes = ramp.map((step) => toCssHex(step.color)).join(" ");
  return `WinUI accent ramp ${hexes} (Dark3 to Light3)${lowest ? `, lowest text contrast ${lowest.ratio.toFixed(2)}:1 (${lowest.label})` : ""}`;
}

/** apps/native/winui/Themes/Tokens.g.xaml */
export function renderWinUiTokensXaml(tree: TokenTree): string {
  const dictionary = winUiDictionary(tree);
  const lines: string[] = [
    `<!-- ${GENERATED_BY} -->`,
    "<!-- Source: shared/tokens/design-tokens.json. Edit the JSON, then run `npm run codegen`.",
    "     WinUI 3 theme resources of apps/native/winui, merged after XamlControlsResources. Use the purpose-named brushes",
    "     ({ThemeResource HzCardBackgroundBrush}); colors use the XAML #AARRGGBB order.",
    "     Light and Dark hold a Hz*Color per brand color, the brushes and the accent ramp. WinUI fills accent controls",
    "     with SystemAccentColorDark1 in Light and SystemAccentColorLight2 in Dark, so those two are exactly the light and",
    "     the dark accent; the other steps come from the accents' HCT tonal palettes (shared/scripts/lib/tokens.ts).",
    "     HighContrast maps every brush to a system color and keeps the system accent. -->",
    '<ResourceDictionary xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation"',
    '                    xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">',
    "    <ResourceDictionary.ThemeDictionaries>"
  ];
  dictionary.themes.forEach((theme, themeIndex) => {
    if (themeIndex > 0) lines.push("");
    lines.push(`        <ResourceDictionary x:Key="${theme.name}">`);
    theme.groups
      .filter((group) => group.resources.length > 0)
      .forEach((group, groupIndex) => {
        if (groupIndex > 0) lines.push("");
        lines.push(`            <!-- ${xmlCommentSafe(group.comment)} -->`);
        for (const resource of group.resources) {
          if (resource.note) lines.push(`            <!-- ${xmlCommentSafe(resource.note)} -->`);
          lines.push(`            ${resource.xaml}`);
        }
      });
    lines.push("        </ResourceDictionary>");
  });
  lines.push("    </ResourceDictionary.ThemeDictionaries>");
  for (const group of dictionary.shared) {
    lines.push("", `    <!-- ${xmlCommentSafe(group.comment)} -->`);
    for (const resource of group.resources) lines.push(`    ${resource.xaml}`);
  }
  lines.push("</ResourceDictionary>", "");
  return lines.join("\n");
}

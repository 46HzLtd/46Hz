// OpenAPI contract: components.schemas of shared/openapi/openapi.v1.json -> TypeScript types (apps/web)
// and C# records/enums (apps/native/core). Supports OpenAPI 3.0 and 3.1 (JSON Schema 2020-12) nullability forms.
import { GENERATED_BY, compareOrdinal, csString, pascalCase, toLf, uniqueName, xmlEscape } from "./text.ts";
import type { Issue } from "./text.ts";

const SOURCE_FILE = "shared/openapi/openapi.v1.json";
const REF_PREFIX = "#/components/schemas/";

type SchemaObject = Record<string, unknown>;

/** Normalized schema shape shared by both emitters. */
type Core =
  | { kind: "any" }
  | { kind: "never" }
  | { kind: "null" }
  | { kind: "ref"; name: string }
  | { kind: "string"; format?: string }
  | { kind: "integer"; format?: string }
  | { kind: "number"; format?: string }
  | { kind: "boolean" }
  | { kind: "enum"; values: Array<string | number | boolean> }
  | { kind: "array"; items: Ir }
  | { kind: "tuple"; items: Ir[] }
  | { kind: "map"; values: Ir }
  | { kind: "object"; properties: Property[]; additional: Ir | null }
  | { kind: "union"; members: Ir[] }
  | { kind: "intersection"; members: Ir[] };

interface Ir {
  core: Core;
  nullable: boolean;
  description?: string;
  deprecated?: boolean;
}

interface Property {
  name: string;
  ir: Ir;
  required: boolean;
}

export interface ApiDocument {
  /** Parsed openapi.v1.json */
  doc: Record<string, unknown>;
  schemas: Record<string, unknown>;
  names: string[];
  title: string;
}

function isObject(value: unknown): value is SchemaObject {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined;
}

/** RFC 6901: decodes one JSON pointer segment. */
function decodeSegment(segment: string): string {
  return segment.replace(/~1/g, "/").replace(/~0/g, "~");
}

/** RFC 6901: encodes one JSON pointer segment. */
function encodeSegment(segment: string): string {
  return segment.replace(/~/g, "~0").replace(/\//g, "~1");
}

function refName(ref: string): string | null {
  if (!ref.startsWith(REF_PREFIX)) return null;
  return decodeSegment(ref.slice(REF_PREFIX.length));
}

/** Loads and sanity-checks the document. */
export function readApiDocument(json: string, issues: Issue[]): ApiDocument | null {
  let doc: unknown;
  try {
    doc = JSON.parse(json);
  } catch (error) {
    issues.push({ severity: "error", file: SOURCE_FILE, message: `invalid JSON: ${(error as Error).message}` });
    return null;
  }
  if (!isObject(doc)) {
    issues.push({ severity: "error", file: SOURCE_FILE, message: "top-level value must be an object" });
    return null;
  }
  if (typeof doc.openapi !== "string" || !/^3\.[01]\./.test(doc.openapi)) {
    issues.push({ severity: "warning", file: SOURCE_FILE, message: `unexpected "openapi" version ${JSON.stringify(doc.openapi)} (expected 3.0.x or 3.1.x)` });
  }
  const components = isObject(doc.components) ? doc.components : {};
  const schemas = isObject(components.schemas) ? components.schemas : {};
  const info = isObject(doc.info) ? doc.info : {};
  const title = [text(info.title), text(info.version)].filter(Boolean).join(" ");
  return { doc, schemas, names: Object.keys(schemas).sort(compareOrdinal), title };
}

// ---------------------------------------------------------------------------------------------
// Normalization
// ---------------------------------------------------------------------------------------------

const ANY: Core = { kind: "any" };

function hasObjectFeatures(schema: SchemaObject): boolean {
  return isObject(schema.properties) || "additionalProperties" in schema || Array.isArray(schema.required);
}

class Normalizer {
  readonly issues: Issue[];
  readonly schemas: Record<string, unknown>;

  constructor(schemas: Record<string, unknown>, issues: Issue[]) {
    this.schemas = schemas;
    this.issues = issues;
  }

  toIr(schema: unknown, where: string): Ir {
    if (schema === undefined || schema === true) return { core: ANY, nullable: false };
    if (schema === false) return { core: { kind: "never" }, nullable: false };
    if (!isObject(schema)) return { core: ANY, nullable: false };

    const description = text(schema.description);
    const deprecated = schema.deprecated === true ? true : undefined;
    const meta = { description, deprecated };
    let nullable = schema.nullable === true;

    if (typeof schema.$ref === "string") {
      const name = refName(schema.$ref);
      if (name === null) {
        this.issues.push({ severity: "warning", file: SOURCE_FILE, message: `${where}: unsupported $ref ${JSON.stringify(schema.$ref)} (typed as unknown)` });
        return { ...meta, core: ANY, nullable };
      }
      if (!(name in this.schemas)) {
        this.issues.push({ severity: "error", file: SOURCE_FILE, message: `${where}: $ref to missing schema "${name}"` });
        return { ...meta, core: ANY, nullable };
      }
      return { ...meta, core: { kind: "ref", name }, nullable };
    }

    if ("const" in schema) {
      if (schema.const === null) return { ...meta, core: { kind: "null" }, nullable: true };
      const value = schema.const;
      if (typeof value === "string" || typeof value === "number" || typeof value === "boolean") {
        return { ...meta, core: { kind: "enum", values: [value] }, nullable };
      }
      return { ...meta, core: ANY, nullable };
    }

    if (Array.isArray(schema.enum)) {
      const values = schema.enum.filter((value): value is string | number | boolean =>
        typeof value === "string" || typeof value === "number" || typeof value === "boolean"
      );
      if (schema.enum.includes(null)) nullable = true;
      if (values.length === 0) return { ...meta, core: { kind: "null" }, nullable: true };
      return { ...meta, core: { kind: "enum", values }, nullable };
    }

    for (const keyword of ["oneOf", "anyOf"] as const) {
      const list = schema[keyword];
      if (!Array.isArray(list)) continue;
      let members = list.map((member, index) => this.toIr(member, `${where}.${keyword}[${index}]`));
      if (members.some((member) => member.core.kind === "null")) nullable = true;
      members = members.filter((member) => member.core.kind !== "null");
      if (members.some((member) => member.nullable)) {
        nullable = true;
        members = members.map((member) => ({ ...member, nullable: false }));
      }
      if (members.length === 0) return { ...meta, core: { kind: "null" }, nullable: true };
      if (members.length === 1) {
        const only = members[0];
        return { ...only, description: description ?? only.description, deprecated: deprecated ?? only.deprecated, nullable };
      }
      return { ...meta, core: { kind: "union", members }, nullable };
    }

    if (Array.isArray(schema.allOf)) {
      const members = schema.allOf.map((member, index) => this.toIr(member, `${where}.allOf[${index}]`));
      const rest: SchemaObject = { ...schema };
      delete rest.allOf;
      if (hasObjectFeatures(rest)) members.push(this.toIr({ ...rest, description: undefined }, `${where}`));
      if (members.length === 1) {
        const only = members[0];
        return { ...only, description: description ?? only.description, deprecated: deprecated ?? only.deprecated, nullable: nullable || only.nullable };
      }
      return { ...meta, core: { kind: "intersection", members }, nullable };
    }

    let type: unknown = schema.type;
    if (Array.isArray(type)) {
      const types = type.filter((t) => t !== "null");
      if (types.length !== type.length) nullable = true;
      if (types.length === 0) return { ...meta, core: { kind: "null" }, nullable: true };
      if (types.length > 1) {
        const members = types.map((t) => this.toIr({ ...schema, type: t, nullable: false, description: undefined }, where));
        return { ...meta, core: { kind: "union", members }, nullable };
      }
      type = types[0];
    }

    const format = text(schema.format);
    switch (type) {
      case "string":
        return { ...meta, core: { kind: "string", format }, nullable };
      case "integer":
        return { ...meta, core: { kind: "integer", format }, nullable };
      case "number":
        return { ...meta, core: { kind: "number", format }, nullable };
      case "boolean":
        return { ...meta, core: { kind: "boolean" }, nullable };
      case "null":
        return { ...meta, core: { kind: "null" }, nullable: true };
      case "array": {
        if (Array.isArray(schema.prefixItems)) {
          const items = schema.prefixItems.map((item, index) => this.toIr(item, `${where}.prefixItems[${index}]`));
          return { ...meta, core: { kind: "tuple", items }, nullable };
        }
        return { ...meta, core: { kind: "array", items: this.toIr(schema.items, `${where}.items`) }, nullable };
      }
      default:
        break;
    }
    if (type === "object" || hasObjectFeatures(schema)) {
      const properties: Property[] = [];
      const required = new Set(Array.isArray(schema.required) ? schema.required.filter((r) => typeof r === "string") : []);
      if (isObject(schema.properties)) {
        for (const [name, propertySchema] of Object.entries(schema.properties)) {
          properties.push({ name, ir: this.toIr(propertySchema, `${where}.${name}`), required: required.has(name) });
        }
      }
      const additionalSchema = schema.additionalProperties;
      const additional =
        additionalSchema === undefined || additionalSchema === false
          ? null
          : this.toIr(additionalSchema, `${where}.additionalProperties`);
      if (properties.length === 0) {
        return { ...meta, core: { kind: "map", values: additional ?? { core: ANY, nullable: false } }, nullable };
      }
      return { ...meta, core: { kind: "object", properties, additional }, nullable };
    }
    return { ...meta, core: ANY, nullable };
  }
}

function normalizeAll(api: ApiDocument, issues: Issue[]): Map<string, Ir> {
  const normalizer = new Normalizer(api.schemas, issues);
  const irs = new Map<string, Ir>();
  for (const name of api.names) irs.set(name, normalizer.toIr(api.schemas[name], `components.schemas.${name}`));
  return irs;
}

// ---------------------------------------------------------------------------------------------
// Client defaults
// ---------------------------------------------------------------------------------------------

/**
 * Schema extension (set by hz-server `openapi::CLIENT_DEFAULT_SCHEMAS`): every property of the object schema declares a
 * `default`, and the generated clients embed those values as their fallback until the server answers
 * (`export const <Name>Defaults` in TypeScript, `public static <Name> Defaults` in C#).
 */
export const CLIENT_DEFAULTS_EXTENSION = "x-hz-client-defaults";

/** Name of the static C# property that holds the defaults. */
const CS_DEFAULTS_MEMBER = "Defaults";

type DefaultValue = string | number | boolean;

interface ClientDefault {
  property: Property;
  value: DefaultValue;
}

/** C# type of a string schema by `format`. */
function csStringType(format: string | undefined): string {
  switch (format) {
    case "date-time":
      return "DateTimeOffset";
    case "date":
      return "DateOnly";
    case "time":
      return "TimeOnly";
    case "uuid":
      return "Guid";
    case "byte":
      return "byte[]";
    default:
      return "string";
  }
}

/** C# type of an integer schema by `format`. */
function csIntegerType(format: string | undefined): "int" | "long" | "ulong" {
  switch (format) {
    case "int8":
    case "int16":
    case "int32":
    case "uint8":
    case "uint16":
      return "int";
    case "uint64":
      return "ulong";
    default:
      return "long";
  }
}

/** Why `value` cannot be the client default of a property shaped `ir` (both emitters need a literal), or null. */
function defaultProblem(ir: Ir, value: unknown): string | null {
  if (value === undefined) return "declares no default";
  const shown = JSON.stringify(value);
  const core = ir.core;
  switch (core.kind) {
    case "integer": {
      if (typeof value !== "number" || !Number.isSafeInteger(value)) return `default ${shown} is not an integer`;
      const type = csIntegerType(core.format);
      if (type === "int" && (value < -2147483648 || value > 2147483647)) return `default ${shown} does not fit a C# int`;
      if (type === "ulong" && value < 0) return `default ${shown} is negative`;
      return null;
    }
    case "number":
      return typeof value === "number" && Number.isFinite(value) ? null : `default ${shown} is not a finite number`;
    case "boolean":
      return typeof value === "boolean" ? null : `default ${shown} is not a boolean`;
    case "string":
      if (csStringType(core.format) !== "string") return `defaults are not supported for format ${core.format}`;
      return typeof value === "string" ? null : `default ${shown} is not a string`;
    default:
      return `defaults are not supported for ${core.kind} properties`;
  }
}

/**
 * The property defaults of every schema marked with CLIENT_DEFAULTS_EXTENSION, keyed by schema name. Problems are
 * pushed to `issues` as errors and the schema is left out.
 */
function collectClientDefaults(api: ApiDocument, irs: Map<string, Ir>, issues: Issue[]): Map<string, ClientDefault[]> {
  const result = new Map<string, ClientDefault[]>();
  for (const name of api.names) {
    const schema = api.schemas[name];
    if (!isObject(schema) || !(CLIENT_DEFAULTS_EXTENSION in schema)) continue;
    const where = `components.schemas.${name}`;
    const problems: string[] = [];
    const marker = schema[CLIENT_DEFAULTS_EXTENSION];
    const ir = irs.get(name) as Ir;
    if (typeof marker !== "boolean") problems.push(`${where}: ${CLIENT_DEFAULTS_EXTENSION} must be true or false`);
    else if (!marker) continue;
    else if (ir.core.kind !== "object" || ir.nullable) {
      problems.push(`${where}: ${CLIENT_DEFAULTS_EXTENSION} needs a non-nullable object schema with properties`);
    } else if (csIdentifier(name, "Schema") === CS_DEFAULTS_MEMBER) {
      problems.push(`${where}: ${CLIENT_DEFAULTS_EXTENSION} cannot mark a schema named like its C# member ${CS_DEFAULTS_MEMBER}`);
    }
    const values: ClientDefault[] = [];
    if (problems.length === 0 && ir.core.kind === "object") {
      const declared = isObject(schema.properties) ? schema.properties : {};
      for (const property of ir.core.properties) {
        const raw = declared[property.name];
        const value = isObject(raw) ? raw.default : undefined;
        const problem = defaultProblem(property.ir, value);
        if (problem) problems.push(`${where}.${property.name}: ${problem} (${CLIENT_DEFAULTS_EXTENSION})`);
        else if (csIdentifier(property.name, "Value") === CS_DEFAULTS_MEMBER) {
          problems.push(`${where}.${property.name}: clashes with the C# member ${CS_DEFAULTS_MEMBER} (${CLIENT_DEFAULTS_EXTENSION})`);
        } else values.push({ property, value: value as DefaultValue });
      }
    }
    for (const message of problems) issues.push({ severity: "error", file: SOURCE_FILE, message });
    if (problems.length === 0) result.set(name, values);
  }
  return result;
}

// ---------------------------------------------------------------------------------------------
// Compatibility baseline (MAUI also reads older servers)
// ---------------------------------------------------------------------------------------------

/**
 * The required properties of the response objects that every supported hz-server sends. MAUI builds pick servers from
 * the indexer list, and those are deployed independently of client releases, so the C# models keep only these
 * properties `required` (System.Text.Json enforces it). Any other property the document requires of a response object
 * is emitted as optional (`T?`) in C#, so a newer MAUI build still reads an older server's response. Request bodies keep
 * every `required`; a schema that requests and responses share must list every required property. TypeScript is not
 * affected: the web client always talks to its own server.
 */
export const COMPAT_BASELINE_FILE = "shared/openapi/compat-baseline.json";

const COMPAT_BASELINE_COMMENT =
  "Required response properties that every supported hz-server sends. The MAUI models keep these required and make " +
  "every other response property optional, because a MAUI build also reads older servers. Remove an entry while " +
  "deployed servers lack it; run `npm run codegen -- --raise-compat-baseline` once every supported server sends the " +
  "current document. See shared/README.md.";

/**
 * Response object -> the property names every supported server sends. Keys are component names, or for an inline object
 * the path below its component (`Name/properties/author`, `/items`, `/additionalProperties`), with RFC 6901 escaping.
 */
export type CompatBaseline = ReadonlyMap<string, ReadonlySet<string>>;

/** How the operations of the document use a component schema. */
type SchemaSide = "request" | "response" | "both";

const HTTP_METHODS = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];

/** Adds the name of every component schema that a `$ref` inside `node` points to. */
function collectSchemaRefs(node: unknown, out: Set<string>): void {
  if (Array.isArray(node)) {
    for (const item of node) collectSchemaRefs(item, out);
    return;
  }
  if (!isObject(node)) return;
  if (typeof node.$ref === "string") {
    const name = refName(node.$ref);
    if (name !== null) out.add(name);
  }
  for (const value of Object.values(node)) collectSchemaRefs(value, out);
}

/** `node`, or the `components.<section>` entry that its `$ref` points to. */
function followComponent(api: ApiDocument, node: unknown, section: "requestBodies" | "responses"): unknown {
  const prefix = `#/components/${section}/`;
  if (!isObject(node) || typeof node.$ref !== "string" || !node.$ref.startsWith(prefix)) return node;
  const components = isObject(api.doc.components) ? api.doc.components : {};
  const entries = isObject(components[section]) ? components[section] : {};
  return entries[decodeSegment(node.$ref.slice(prefix.length))];
}

/**
 * Whether request bodies, responses or both reach each component schema (through `$ref`s). A schema that no operation
 * reaches counts as a response: hz-server documents its SSE events that way.
 */
function schemaSides(api: ApiDocument): Map<string, SchemaSide> {
  const requestRoots = new Set<string>();
  const responseRoots = new Set<string>();
  const paths = isObject(api.doc.paths) ? api.doc.paths : {};
  for (const item of Object.values(paths)) {
    if (!isObject(item)) continue;
    for (const method of HTTP_METHODS) {
      const operation = item[method];
      if (!isObject(operation)) continue;
      collectSchemaRefs(followComponent(api, operation.requestBody, "requestBodies"), requestRoots);
      const responses = isObject(operation.responses) ? operation.responses : {};
      for (const response of Object.values(responses)) collectSchemaRefs(followComponent(api, response, "responses"), responseRoots);
    }
  }
  const reachable = (roots: Set<string>): Set<string> => {
    const seen = new Set<string>();
    const stack = [...roots];
    while (stack.length > 0) {
      const name = stack.pop() as string;
      if (seen.has(name) || !(name in api.schemas)) continue;
      seen.add(name);
      const next = new Set<string>();
      collectSchemaRefs(api.schemas[name], next);
      stack.push(...next);
    }
    return seen;
  };
  const requests = reachable(requestRoots);
  const responses = reachable(responseRoots);
  const sides = new Map<string, SchemaSide>();
  for (const name of api.names) {
    sides.set(name, requests.has(name) ? (responses.has(name) ? "both" : "request") : "response");
  }
  return sides;
}

/**
 * Parses COMPAT_BASELINE_FILE. A malformed file is an error (null); duplicate names are dropped, which makes the file
 * non-canonical (renderCompatBaseline) rather than invalid.
 */
export function readCompatBaseline(json: string, issues: Issue[]): CompatBaseline | null {
  const fail = (message: string): null => {
    issues.push({ severity: "error", file: COMPAT_BASELINE_FILE, message });
    return null;
  };
  let parsed: unknown;
  try {
    parsed = JSON.parse(json.charCodeAt(0) === 0xfeff ? json.slice(1) : json);
  } catch (error) {
    return fail(`invalid JSON: ${(error as Error).message}`);
  }
  if (!isObject(parsed)) return fail("top-level value must be an object");
  const unknown = Object.keys(parsed).filter((key) => key !== "$comment" && key !== "required");
  if (unknown.length > 0) return fail(`unexpected key(s) ${unknown.map((key) => JSON.stringify(key)).join(", ")} (only "$comment" and "required")`);
  if ("$comment" in parsed && typeof parsed.$comment !== "string") return fail('"$comment" must be a string');
  if (!isObject(parsed.required)) return fail('"required" must map response objects to arrays of property names');
  const baseline = new Map<string, ReadonlySet<string>>();
  const invalid: string[] = [];
  for (const [key, names] of Object.entries(parsed.required)) {
    if (Array.isArray(names) && names.every((name) => typeof name === "string")) baseline.set(key, new Set(names as string[]));
    else invalid.push(JSON.stringify(key));
  }
  if (invalid.length > 0) return fail(`required[${invalid.join("], required[")}] must be an array of property names`);
  return baseline;
}

/** Canonical COMPAT_BASELINE_FILE text: keys and names in ordinal order, 2-space JSON, trailing newline. */
export function renderCompatBaseline(baseline: CompatBaseline): string {
  const keys = [...baseline.keys()].sort(compareOrdinal);
  const entries = keys.map((key, index) => {
    const names = [...(baseline.get(key) as ReadonlySet<string>)].sort(compareOrdinal);
    const list = names.length === 0 ? "[]" : `[\n${names.map((name) => `      ${JSON.stringify(name)}`).join(",\n")}\n    ]`;
    return `    ${JSON.stringify(key)}: ${list}${index < keys.length - 1 ? "," : ""}`;
  });
  const required = entries.length === 0 ? "{}" : `{\n${entries.join("\n")}\n  }`;
  return `{\n  "$comment": ${JSON.stringify(COMPAT_BASELINE_COMMENT)},\n  "required": ${required}\n}\n`;
}

/**
 * Reports unsupported or broken schema constructs (missing $ref targets are errors) and, as warnings, schema
 * names that had to be renamed in the TypeScript or C# output because they clash after sanitizing. With a
 * compatibility `baseline`, also reports its problems (see compatIssues).
 */
export function validateApiDocument(api: ApiDocument, baseline?: CompatBaseline): Issue[] {
  const issues: Issue[] = [];
  const irs = normalizeAll(api, issues);
  if (hasErrorIssues(issues)) return issues;
  const tsNames = assignTsNames(api.names);
  for (const rename of tsNames.renamed) {
    issues.push({ severity: "warning", file: SOURCE_FILE, message: `TypeScript name clash resolved: ${rename}` });
  }
  const exported = new Set(tsNames.byName.values());
  for (const name of collectClientDefaults(api, irs, issues).keys()) {
    const constName = `${tsNames.byName.get(name) as string}Defaults`;
    if (exported.has(constName)) {
      issues.push({
        severity: "error",
        file: SOURCE_FILE,
        message: `components.schemas.${name}: the TypeScript constant ${constName} (${CLIENT_DEFAULTS_EXTENSION}) is taken by a schema`
      });
    }
  }
  const emitter = new CSharpEmitter(irs);
  emitter.assignNames(api.names);
  for (const rename of emitter.renamed) {
    issues.push({ severity: "warning", file: SOURCE_FILE, message: `C# name clash resolved: ${rename}` });
  }
  if (baseline) issues.push(...compatIssues(api, irs, baseline));
  return issues;
}

function hasErrorIssues(issues: Issue[]): boolean {
  return issues.some((issue) => issue.severity === "error");
}

// ---------------------------------------------------------------------------------------------
// TypeScript
// ---------------------------------------------------------------------------------------------

const TS_IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

/**
 * Names a generated `export type` / `export interface` must not take: predefined type names (TS2457), reserved
 * words of strict-mode module code, and the global types the generated file itself references (`Record`,
 * `Readonly`).
 */
const TS_RESERVED_NAMES = new Set([
  "any", "bigint", "boolean", "never", "null", "number", "object", "string", "symbol", "undefined", "unknown", "void",
  "await", "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum",
  "export", "extends", "false", "finally", "for", "function", "if", "implements", "import", "in", "instanceof",
  "interface", "let", "new", "package", "private", "protected", "public", "return", "static", "super", "switch", "this",
  "throw", "true", "try", "typeof", "var", "while", "with", "yield",
  "Record", "Readonly"
]);

function tsTypeName(name: string): string {
  const cleaned = name.replace(/[^A-Za-z0-9_$]/g, "_");
  return /^[0-9]/.test(cleaned) ? `_${cleaned}` : cleaned;
}

export interface TsNameAssignment {
  /** schema name -> exported TypeScript identifier */
  byName: Map<string, string>;
  /** Human-readable notes for schemas whose sanitized name clashed and got a numeric suffix. */
  renamed: string[];
}

/**
 * Collision-free TypeScript names. Schemas whose name already is a valid, unreserved identifier keep it; the others
 * are sanitized (non-identifier characters -> "_") in ordinal order and get 2, 3, ... on a clash.
 */
export function assignTsNames(names: string[]): TsNameAssignment {
  const taken = new Set<string>(TS_RESERVED_NAMES);
  const byName = new Map<string, string>();
  const renamed: string[] = [];
  const exact = names.filter((name) => TS_IDENTIFIER.test(name) && !TS_RESERVED_NAMES.has(name));
  for (const name of exact) {
    taken.add(name);
    byName.set(name, name);
  }
  for (const name of [...names].sort(compareOrdinal)) {
    if (byName.has(name)) continue;
    const base = tsTypeName(name);
    const unique = uniqueName(base, taken);
    if (unique !== base) renamed.push(`"${name}" -> ${unique} (${base} is ${TS_RESERVED_NAMES.has(base) ? "reserved" : "taken"})`);
    byName.set(name, unique);
  }
  return { byName, renamed };
}

/**
 * The operator at the top level of tsType(ir), decided from the IR (never by scanning rendered text, which contains
 * JSDoc comments): `T | null`, multi-value enums and unions render `|`; intersections render `&`.
 */
function tsTopLevelOperator(ir: Ir): "|" | "&" | null {
  const core = ir.core;
  if (ir.nullable && core.kind !== "null" && core.kind !== "any") return "|";
  switch (core.kind) {
    case "enum":
      return core.values.length > 1 ? "|" : null;
    case "union":
      return core.members.length > 1 ? "|" : null;
    case "intersection":
      return core.members.length > 1 ? "&" : null;
    default:
      return null;
  }
}

function jsDoc(indent: string, ir: Ir, format?: string): string[] {
  const lines: string[] = [];
  if (ir.description) lines.push(...toLf(ir.description).split("\n").map((line) => line.trimEnd()));
  if (format) lines.push(`@format ${format}`);
  if (ir.deprecated) lines.push("@deprecated");
  if (lines.length === 0) return [];
  const safe = lines.map((line) => line.replace(/\*\//g, "*\\/"));
  if (safe.length === 1) return [`${indent}/** ${safe[0]} */`];
  return [`${indent}/**`, ...safe.map((line) => (line ? `${indent} * ${line}` : `${indent} *`)), `${indent} */`];
}

function formatOf(ir: Ir): string | undefined {
  const core = ir.core;
  return core.kind === "string" || core.kind === "integer" || core.kind === "number" ? core.format : undefined;
}

/** schema name -> exported TypeScript identifier (see assignTsNames). */
type TsNames = Map<string, string>;

function tsCore(core: Core, indent: string, names: TsNames): string {
  switch (core.kind) {
    case "any":
      return "unknown";
    case "never":
      return "never";
    case "null":
      return "null";
    case "ref":
      return names.get(core.name) ?? tsTypeName(core.name);
    case "string":
      return "string";
    case "integer":
    case "number":
      return "number";
    case "boolean":
      return "boolean";
    case "enum":
      return core.values.map((value) => JSON.stringify(value)).join(" | ");
    case "array": {
      const item = tsType(core.items, indent, names);
      return tsTopLevelOperator(core.items) ? `(${item})[]` : `${item}[]`;
    }
    case "tuple":
      return `[${core.items.map((item) => tsType(item, indent, names)).join(", ")}]`;
    case "map":
      return `Record<string, ${tsType(core.values, indent, names)}>`;
    case "object":
      return `{\n${tsObjectBody(core.properties, core.additional, `${indent}  `, names)}\n${indent}}`;
    case "union":
      return [...new Set(core.members.map((member) => tsType(member, indent, names)))].join(" | ");
    case "intersection":
      // `&` binds tighter than `|`, so only union-shaped members need parentheses.
      return core.members
        .map((member) => {
          const type = tsType(member, indent, names);
          return tsTopLevelOperator(member) === "|" ? `(${type})` : type;
        })
        .join(" & ");
  }
}

function tsType(ir: Ir, indent: string, names: TsNames): string {
  const base = tsCore(ir.core, indent, names);
  if (!ir.nullable || ir.core.kind === "null" || ir.core.kind === "any") return base;
  return `${base} | null`;
}

function tsKey(name: string): string {
  return TS_IDENTIFIER.test(name) ? name : JSON.stringify(name);
}

function tsObjectBody(properties: Property[], additional: Ir | null, indent: string, names: TsNames): string {
  const lines: string[] = [];
  for (const property of properties) {
    lines.push(...jsDoc(indent, property.ir, formatOf(property.ir)));
    lines.push(`${indent}${tsKey(property.name)}${property.required ? "" : "?"}: ${tsType(property.ir, indent, names)};`);
  }
  if (additional) lines.push(`${indent}[key: string]: unknown;`);
  return lines.join("\n");
}

/** `export const <Type>Defaults` of a schema marked with CLIENT_DEFAULTS_EXTENSION. */
function tsClientDefaults(typeName: string, values: ClientDefault[]): string[] {
  return [
    `/** The \`default\` of every \`${typeName}\` property (\`${CLIENT_DEFAULTS_EXTENSION}\`). */`,
    `export const ${typeName}Defaults: Readonly<${typeName}> = {`,
    ...values.map(({ property, value }, index) => `  ${tsKey(property.name)}: ${JSON.stringify(value)}${index < values.length - 1 ? "," : ""}`),
    "};"
  ];
}

/** apps/web/lib/api/types.gen.ts */
export function renderApiTypeScript(api: ApiDocument): string {
  const irs = normalizeAll(api, []);
  const names = assignTsNames(api.names).byName;
  const exported = new Set(names.values());
  const defaults = collectClientDefaults(api, irs, []);
  const lines = [
    `// ${GENERATED_BY}`,
    `// Source: ${SOURCE_FILE}${api.title ? ` (${api.title})` : ""}: ${api.names.length} schemas from components.schemas.`,
    ""
  ];
  for (const name of api.names) {
    const ir = irs.get(name) as Ir;
    const typeName = names.get(name) as string;
    lines.push(...jsDoc("", ir));
    const core = ir.core;
    if (core.kind === "object" && !ir.nullable) {
      lines.push(`export interface ${typeName} {`);
      const body = tsObjectBody(core.properties, core.additional, "  ", names);
      if (body) lines.push(body);
      lines.push("}");
      const values = defaults.get(name);
      if (values) lines.push(...tsClientDefaults(typeName, values));
      lines.push("");
      continue;
    }
    lines.push(`export type ${typeName} = ${tsType(ir, "", names)};`);
    if (core.kind === "enum" && core.values.every((value) => typeof value === "string")) {
      // Values live in the value namespace; the const is skipped (not renamed) when a schema already owns the name.
      const constName = `${typeName}Values`;
      if (!exported.has(constName)) {
        lines.push(`export const ${constName} = [${core.values.map((value) => JSON.stringify(value)).join(", ")}] as const;`);
      }
    }
    lines.push("");
  }
  return lines.join("\n");
}

// ---------------------------------------------------------------------------------------------
// C#
// ---------------------------------------------------------------------------------------------

/** Record members that cannot be used as property names. */
const CS_RESERVED_MEMBERS = new Set([
  "EqualityContract",
  "Equals",
  "GetHashCode",
  "ToString",
  "PrintMembers",
  "Deconstruct",
  "GetType",
  "MemberwiseClone",
  "Finalize",
  "ReferenceEquals",
  "Clone"
]);

const CS_VALUE_TYPES = new Set(["bool", "int", "long", "ulong", "float", "double", "DateTimeOffset", "DateOnly", "TimeOnly", "Guid", "JsonElement"]);

function csIdentifier(input: string, fallback: string): string {
  const base = pascalCase(input) || fallback;
  return /^[0-9]/.test(base) ? `${fallback}${base}` : base;
}

interface CsType {
  type: string;
  valueType: boolean;
  nullable: boolean;
  note?: string;
}

/** Type names the generated file uses; schemas with these names get a numeric suffix. */
const CS_RESERVED_TYPES = [
  "JsonElement",
  "DateTimeOffset",
  "DateOnly",
  "TimeOnly",
  "Guid",
  "IReadOnlyList",
  "IReadOnlyDictionary",
  "Dictionary",
  "JsonConverter",
  "JsonStringEnumConverter",
  "JsonStringEnumMemberName",
  "JsonPropertyName",
  "JsonIgnore",
  "JsonIgnoreCondition",
  "JsonExtensionData",
  "OpenEnumConverter"
];

/** How the C# emitter keeps MAUI compatible with servers deployed apart from it. */
interface CompatOptions {
  /** How operations use each component: decides which records the baseline relaxes and which enums are open. */
  sides: Map<string, SchemaSide>;
  /** The compatibility baseline (COMPAT_BASELINE_FILE); null relaxes nothing (also while the baseline is collected). */
  baseline: CompatBaseline | null;
}

/** A declared C# record: its baseline key, how operations use it and its required property names. */
interface CompatRecord {
  key: string;
  side: SchemaSide;
  required: string[];
}

/** `<remarks>` of a response property that the document requires but the compatibility baseline does not list. */
const CS_COMPAT_REMARK = `Not in ${COMPAT_BASELINE_FILE}: older servers may omit it, so it is optional here.`;

/** The member that an open enum reads for a wire name this build does not know (CSharpEmitter.enumDeclaration). */
const CS_UNRECOGNIZED_MEMBER = "Unrecognized";

/** `<summary>` of an open enum's CS_UNRECOGNIZED_MEMBER. */
const CS_UNRECOGNIZED_SUMMARY = "A value this build does not know: a newer server sent it. Writing it throws.";

/** Base class of the open enums' converters, emitted once after the declarations. */
const CS_OPEN_ENUM_CONVERTER = "OpenEnumConverter";

/** CS_OPEN_ENUM_CONVERTER. Its names are fully qualified: a schema named `Type` must not shadow System.Type here. */
const CS_OPEN_ENUM_CONVERTER_SOURCE = [
  "/// <summary>",
  "/// Reads and writes an open enum (one that responses carry) by its wire names. A name this build does not know reads",
  "/// as the enum's <c>Unrecognized</c> member instead of failing the whole response: MAUI talks to independently",
  "/// deployed servers, and a newer one may send a value that did not exist when this build was generated. Writing",
  "/// <c>Unrecognized</c>, or any other value without a wire name, throws, so it never reaches a server.",
  "/// </summary>",
  `public abstract class ${CS_OPEN_ENUM_CONVERTER}<TEnum> : global::System.Text.Json.Serialization.JsonConverter<TEnum>`,
  "    where TEnum : struct, global::System.Enum",
  "{",
  "    private readonly TEnum _unrecognized;",
  "    private readonly global::System.Collections.Generic.Dictionary<string, TEnum> _values = new(global::System.StringComparer.Ordinal);",
  "    private readonly global::System.Collections.Generic.Dictionary<TEnum, string> _names = new();",
  "",
  `    protected ${CS_OPEN_ENUM_CONVERTER}(TEnum unrecognized, params (string Name, TEnum Value)[] members)`,
  "    {",
  "        _unrecognized = unrecognized;",
  "        foreach (var (name, value) in members)",
  "        {",
  "            _values.Add(name, value);",
  "            _names.Add(value, name);",
  "        }",
  "    }",
  "",
  "    /// <inheritdoc />",
  "    public override TEnum Read(ref global::System.Text.Json.Utf8JsonReader reader, global::System.Type typeToConvert,",
  "        global::System.Text.Json.JsonSerializerOptions options)",
  "    {",
  "        if (reader.TokenType != global::System.Text.Json.JsonTokenType.String)",
  "        {",
  '            throw new global::System.Text.Json.JsonException($"{typeof(TEnum).Name} must be a JSON string, not {reader.TokenType}.");',
  "        }",
  "        return _values.TryGetValue(reader.GetString()!, out var value) ? value : _unrecognized;",
  "    }",
  "",
  "    /// <inheritdoc />",
  "    public override void Write(global::System.Text.Json.Utf8JsonWriter writer, TEnum value,",
  "        global::System.Text.Json.JsonSerializerOptions options)",
  "    {",
  "        if (!_names.TryGetValue(value, out var name))",
  "        {",
  '            throw new global::System.Text.Json.JsonException($"{typeof(TEnum).Name}.{value} has no wire name, so it is never sent to a server.");',
  "        }",
  "        writer.WriteStringValue(name);",
  "    }",
  "}"
];

class CSharpEmitter {
  readonly irs: Map<string, Ir>;
  /** schema name -> C# type name for schemas that become a C# declaration */
  readonly names = new Map<string, string>();
  readonly enums = new Set<string>();
  readonly taken = new Set<string>(CS_RESERVED_TYPES);
  /** Every record declared so far, in declaration order. */
  readonly records: CompatRecord[] = [];
  /** How many open enums (enumDeclaration) were declared so far: they need CS_OPEN_ENUM_CONVERTER_SOURCE. */
  openEnums = 0;
  private readonly compat: CompatOptions | null;
  private readonly resolving = new Set<string>();
  private readonly aliasCache = new Map<string, CsType>();
  private pending: string[][] = [];

  constructor(irs: Map<string, Ir>, compat: CompatOptions | null = null) {
    this.irs = irs;
    this.compat = compat;
  }

  /** Whether a component becomes its own C# declaration (record or enum) rather than an inlined alias. */
  private declarationKind(ir: Ir): "record" | "enum" | null {
    const core = ir.core;
    if (core.kind === "object") return "record";
    if (core.kind === "enum" && core.values.every((v) => typeof v === "string")) return "enum";
    if (core.kind === "union" && this.stringEnumValues(core.members) !== null) return "enum";
    if (core.kind === "intersection" && this.mergedProperties(core.members) !== null) return "record";
    return null;
  }

  /** Collects string values when every member is a string enum/const (or a ref to one); else null. */
  private stringEnumValues(members: Ir[]): string[] | null {
    const values: string[] = [];
    for (const member of members) {
      let core = member.core;
      if (core.kind === "ref") core = (this.irs.get(core.name) as Ir).core;
      if (core.kind !== "enum" || !core.values.every((v) => typeof v === "string")) return null;
      for (const value of core.values as string[]) if (!values.includes(value)) values.push(value);
    }
    return values;
  }

  /** Flattens allOf members into one property list when all resolve to objects; else null. */
  private mergedProperties(members: Ir[], seen = new Set<string>()): { properties: Property[]; additional: Ir | null } | null {
    const properties: Property[] = [];
    let additional: Ir | null = null;
    for (const member of members) {
      let core = member.core;
      if (core.kind === "ref") {
        if (seen.has(core.name)) return null;
        seen.add(core.name);
        core = (this.irs.get(core.name) as Ir).core;
      }
      let part: { properties: Property[]; additional: Ir | null } | null = null;
      if (core.kind === "object") part = { properties: core.properties, additional: core.additional };
      else if (core.kind === "intersection") part = this.mergedProperties(core.members, seen);
      else if (core.kind === "map") part = { properties: [], additional: core.values };
      if (!part) return null;
      for (const property of part.properties) {
        const index = properties.findIndex((existing) => existing.name === property.name);
        if (index >= 0) properties[index] = { ...property, required: property.required || properties[index].required };
        else properties.push(property);
      }
      additional = additional ?? part.additional;
    }
    return { properties, additional };
  }

  /** Notes for components whose C# name needed a numeric suffix (clash with another schema or a reserved type). */
  readonly renamed: string[] = [];

  assignNames(names: string[]): void {
    for (const name of names) {
      const ir = this.irs.get(name) as Ir;
      const kind = this.declarationKind(ir);
      if (!kind) continue;
      const base = csIdentifier(name, "Schema");
      const typeName = uniqueName(base, this.taken);
      if (typeName !== base) {
        this.renamed.push(`"${name}" -> ${typeName} (${base} is ${CS_RESERVED_TYPES.includes(base) ? "reserved" : "taken"})`);
      }
      this.names.set(name, typeName);
      if (kind === "enum") this.enums.add(name);
    }
  }

  /**
   * Whether JSON null is a valid value of `ir` once $refs are followed: the schema itself is nullable, it references
   * a nullable component, or it is a union with such a member. Declared components (records/enums) cannot carry
   * nullability in their declaration, so every use site needs it.
   */
  private acceptsNull(ir: Ir, seen = new Set<string>()): boolean {
    if (ir.nullable) return true;
    const core = ir.core;
    if (core.kind === "ref") {
      if (seen.has(core.name)) return false;
      seen.add(core.name);
      return this.acceptsNull(this.irs.get(core.name) as Ir, seen);
    }
    if (core.kind === "union") return core.members.some((member) => this.acceptsNull(member, seen));
    return false;
  }

  private nestedName(hint: string): string {
    return uniqueName(hint, this.taken);
  }

  /** `hint` names nested declarations; `key` is the compatibility baseline key of a nested record (CompatBaseline). */
  resolve(ir: Ir, hint: string, key: string): CsType {
    const result = this.resolveCore(ir, hint, key);
    return { ...result, nullable: result.nullable || ir.nullable };
  }

  private resolveCore(ir: Ir, hint: string, key: string): CsType {
    const core = ir.core;
    const plain = (type: string, note?: string): CsType => ({ type, valueType: CS_VALUE_TYPES.has(type), nullable: false, note });
    switch (core.kind) {
      case "any":
      case "never":
        return plain("JsonElement");
      case "null":
        return { ...plain("JsonElement"), nullable: true };
      case "ref": {
        const declared = this.names.get(core.name);
        if (declared) {
          return { type: declared, valueType: this.enums.has(core.name), nullable: this.acceptsNull(this.irs.get(core.name) as Ir) };
        }
        // Aliases (primitives, arrays, maps, non-enum unions) are inlined; cache so nested types are emitted once.
        const cached = this.aliasCache.get(core.name);
        if (cached) return cached;
        if (this.resolving.has(core.name)) return plain("JsonElement", `recursive alias ${core.name}`);
        this.resolving.add(core.name);
        try {
          const resolved = this.resolve(this.irs.get(core.name) as Ir, csIdentifier(core.name, "Schema"), encodeSegment(core.name));
          this.aliasCache.set(core.name, resolved);
          return resolved;
        } finally {
          this.resolving.delete(core.name);
        }
      }
      case "string":
        return plain(csStringType(core.format));
      case "integer":
        return plain(csIntegerType(core.format));
      case "number":
        return plain(core.format === "float" ? "float" : "double");
      case "boolean":
        return plain("bool");
      case "enum": {
        if (core.values.every((v) => typeof v === "string")) {
          const name = this.nestedName(hint);
          this.pending.push(this.enumDeclaration(name, key, core.values as string[], ir.description));
          return { type: name, valueType: true, nullable: false };
        }
        if (core.values.every((v) => typeof v === "number" && Number.isInteger(v))) return plain("long");
        if (core.values.every((v) => typeof v === "number")) return plain("double");
        if (core.values.every((v) => typeof v === "boolean")) return plain("bool");
        return plain("JsonElement", `mixed enum ${core.values.map((v) => JSON.stringify(v)).join(" | ")}`);
      }
      case "array": {
        const item = this.resolve(core.items, `${hint}Item`, `${key}/items`);
        return { type: `IReadOnlyList<${item.type}${item.nullable ? "?" : ""}>`, valueType: false, nullable: false, note: item.note };
      }
      case "tuple":
        return plain("JsonElement", "tuple (prefixItems)");
      case "map": {
        const value = this.resolve(core.values, `${hint}Value`, `${key}/additionalProperties`);
        return { type: `IReadOnlyDictionary<string, ${value.type}${value.nullable ? "?" : ""}>`, valueType: false, nullable: false, note: value.note };
      }
      case "object": {
        const name = this.nestedName(hint);
        this.pending.push(this.recordDeclaration(name, key, core.properties, core.additional, ir.description));
        return { type: name, valueType: false, nullable: false };
      }
      case "union": {
        const values = this.stringEnumValues(core.members);
        if (values) {
          const name = this.nestedName(hint);
          this.pending.push(this.enumDeclaration(name, key, values, ir.description));
          return { type: name, valueType: true, nullable: core.members.some((member) => this.acceptsNull(member)) };
        }
        const labels = core.members.map((member) => (member.core.kind === "ref" ? member.core.name : member.core.kind));
        return plain("JsonElement", `oneOf/anyOf: ${labels.join(" | ")}`);
      }
      case "intersection": {
        const merged = this.mergedProperties(core.members);
        if (merged) {
          const name = this.nestedName(hint);
          this.pending.push(this.recordDeclaration(name, key, merged.properties, merged.additional, ir.description));
          return { type: name, valueType: false, nullable: false };
        }
        return plain("JsonElement", "allOf of non-object schemas");
      }
    }
  }

  private summary(indent: string, description: string | undefined, extra: string[] = []): string[] {
    const lines: string[] = [];
    if (description) {
      lines.push(`${indent}/// <summary>`);
      for (const line of toLf(description).split("\n")) lines.push(`${indent}/// ${xmlEscape(line.trimEnd())}`.trimEnd());
      lines.push(`${indent}/// </summary>`);
    }
    for (const remark of extra) lines.push(`${indent}/// <remarks>${xmlEscape(remark)}</remarks>`);
    return lines;
  }

  /** How operations use the component that owns `key` (its first segment); "response" without side information. */
  private sideOf(key: string): SchemaSide {
    return this.compat?.sides.get(decodeSegment(key.split("/", 1)[0])) ?? "response";
  }

  /**
   * A string enum, declared at `key` (a CompatBaseline-style path whose component decides how operations use it). One
   * that responses carry is open: MAUI also reads newer servers, so a wire name this build does not know reads as an
   * extra CS_UNRECOGNIZED_MEMBER instead of failing the whole response, and writing that member throws
   * (CS_OPEN_ENUM_CONVERTER_SOURCE). An enum that only request bodies use keeps JsonStringEnumConverter, which rejects
   * unknown names.
   */
  enumDeclaration(name: string, key: string, values: string[], description?: string): string[] {
    const members = new Set<string>();
    const named = [...new Set(values)].map((value) => ({ value, member: uniqueName(csIdentifier(value, "Value"), members) }));
    const lines = [...this.summary("", description)];
    if (this.sideOf(key) === "request") {
      lines.push(`[JsonConverter(typeof(JsonStringEnumConverter<${name}>))]`, `public enum ${name}`, "{");
      named.forEach(({ value, member }, index) => {
        lines.push(`    [JsonStringEnumMemberName(${csString(value)})]`);
        lines.push(`    ${member}${index === named.length - 1 ? "" : ","}`);
      });
      lines.push("}");
      return lines;
    }
    this.openEnums += 1;
    const unrecognized = uniqueName(CS_UNRECOGNIZED_MEMBER, members);
    const converter = uniqueName(`${name}JsonConverter`, this.taken);
    lines.push(`[JsonConverter(typeof(${converter}))]`, `public enum ${name}`, "{");
    for (const { member } of named) lines.push(`    ${member},`);
    lines.push(`    /// <summary>${xmlEscape(CS_UNRECOGNIZED_SUMMARY)}</summary>`, `    ${unrecognized} = -1`, "}", "");
    lines.push(`/// <summary>The wire names of <see cref="${name}"/> (<see cref="${CS_OPEN_ENUM_CONVERTER}{TEnum}"/>).</summary>`);
    const head = `public sealed class ${converter}() : ${CS_OPEN_ENUM_CONVERTER}<${name}>(${name}.${unrecognized}`;
    if (named.length === 0) {
      lines.push(`${head});`);
      return lines;
    }
    lines.push(`${head},`);
    named.forEach(({ value, member }, index) => {
      lines.push(`    (${csString(value)}, ${name}.${member})${index === named.length - 1 ? ");" : ","}`);
    });
    return lines;
  }

  /** `key` is the record's compatibility baseline key (CompatBaseline). */
  recordDeclaration(
    name: string,
    key: string,
    properties: Property[],
    additional: Ir | null,
    description?: string,
    defaults?: ClientDefault[]
  ): string[] {
    const lines = [...this.summary("", description)];
    lines.push(`public sealed record ${name}`, "{");
    const members = new Set<string>([name]);
    const body: string[][] = [];
    const defaultOf = new Map((defaults ?? []).map(({ property, value }) => [property.name, value]));
    // The component that owns the record (the first segment of its key) decides how operations use it.
    const side = this.sideOf(key);
    this.records.push({ key, side, required: properties.filter((property) => property.required).map((property) => property.name) });
    const baseline = side === "response" ? this.compat?.baseline : null;
    for (const property of properties) {
      let member = csIdentifier(property.name, "Value");
      if (member === name || CS_RESERVED_MEMBERS.has(member)) member = `${member}Value`;
      member = uniqueName(member, members);
      const resolved = this.resolve(
        property.ir,
        `${name}${csIdentifier(property.name, "Value")}`,
        `${key}/properties/${encodeSegment(property.name)}`
      );
      const value = defaultOf.get(property.name);
      // A response property newer than the baseline (without a client default): older servers may not send it yet.
      const relaxed = value === undefined && property.required && baseline != null && !(baseline.get(key)?.has(property.name) ?? false);
      const block = [...this.summary("    ", property.ir.description, [
        ...(property.ir.deprecated ? ["Deprecated."] : []),
        ...(resolved.note ? [`JSON shape: ${resolved.note}.`] : []),
        ...(relaxed ? [CS_COMPAT_REMARK] : [])
      ])];
      block.push(`    [JsonPropertyName(${JSON.stringify(property.name)})]`);
      if (value !== undefined) {
        // Client default: an older server may not send the property yet, so it is never `required` (System.Text.Json
        // enforces that) and starts out as the default.
        const type = `${resolved.type}${resolved.nullable ? "?" : ""}`;
        block.push(`    public ${type} ${member} { get; init; } = ${csLiteral(value, resolved.type)};`);
      } else {
        const required = property.required && !relaxed;
        const nullable = resolved.nullable || !required;
        if (!required) block.push("    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]");
        block.push(`    public ${required ? "required " : ""}${resolved.type}${nullable ? "?" : ""} ${member} { get; init; }`);
      }
      body.push(block);
    }
    if (additional) {
      const member = uniqueName("AdditionalProperties", members);
      body.push([
        "    /// <summary>Properties not declared by the schema (additionalProperties).</summary>",
        "    [JsonExtensionData]",
        `    public Dictionary<string, JsonElement>? ${member} { get; init; }`
      ]);
    }
    if (defaults) {
      // Static, so System.Text.Json never serializes it; collectClientDefaults rejects a clashing member name.
      const member = uniqueName(CS_DEFAULTS_MEMBER, members);
      body.push([
        `    /// <summary>The <c>default</c> of every property (<c>${CLIENT_DEFAULTS_EXTENSION}</c>).</summary>`,
        `    public static ${name} ${member} { get; } = new();`
      ]);
    }
    body.forEach((block, index) => {
      if (index > 0) lines.push("");
      lines.push(...block);
    });
    lines.push("}");
    return lines;
  }

  /** Emits the declaration of one component plus any nested declarations it required. */
  declare(schemaName: string, defaults?: ClientDefault[]): string[][] {
    const typeName = this.names.get(schemaName);
    if (!typeName) return [];
    const ir = this.irs.get(schemaName) as Ir;
    this.pending = [];
    const core = ir.core;
    let main: string[];
    const key = encodeSegment(schemaName);
    if (core.kind === "object") {
      main = this.recordDeclaration(typeName, key, core.properties, core.additional, ir.description, defaults);
    } else if (core.kind === "intersection") {
      const merged = this.mergedProperties(core.members) as { properties: Property[]; additional: Ir | null };
      main = this.recordDeclaration(typeName, key, merged.properties, merged.additional, ir.description);
    } else if (core.kind === "enum") {
      main = this.enumDeclaration(typeName, key, core.values as string[], ir.description);
    } else {
      main = this.enumDeclaration(typeName, key, this.stringEnumValues((core as { members: Ir[] }).members) as string[], ir.description);
    }
    return [main, ...this.pending];
  }
}

/** C# literal of a client default (`defaultProblem` already checked that it fits `type`). */
function csLiteral(value: DefaultValue, type: string): string {
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "string") return csString(value);
  return type === "float" ? `${value}f` : String(value);
}

/** Every C# record the document produces, with its baseline key, side and required properties. */
function declaredRecords(api: ApiDocument, irs: Map<string, Ir>): CompatRecord[] {
  const emitter = new CSharpEmitter(irs, { sides: schemaSides(api), baseline: null });
  emitter.assignNames(api.names);
  for (const name of api.names) emitter.declare(name);
  return emitter.records;
}

/**
 * The baseline in which every supported server sends the current document: the required properties of every object
 * that responses carry (`npm run codegen -- --raise-compat-baseline`). Objects without required properties are left out.
 */
export function buildCompatBaseline(api: ApiDocument): CompatBaseline {
  const baseline = new Map<string, ReadonlySet<string>>();
  for (const record of declaredRecords(api, normalizeAll(api, []))) {
    if (record.side !== "request" && record.required.length > 0) baseline.set(record.key, new Set(record.required));
  }
  return baseline;
}

/**
 * Problems of a compatibility baseline against the document. A required property of a schema that requests and
 * responses share must be listed (it cannot become optional for older servers without loosening the request): an error.
 * An entry that no longer names a required response property is a warning, since MAUI builds generated while it was
 * required fail on a server that omits it.
 */
function compatIssues(api: ApiDocument, irs: Map<string, Ir>, baseline: CompatBaseline): Issue[] {
  const issues: Issue[] = [];
  const records = declaredRecords(api, irs);
  for (const record of records) {
    if (record.side !== "both") continue;
    for (const name of record.required) {
      if (baseline.get(record.key)?.has(name)) continue;
      issues.push({
        severity: "error",
        file: SOURCE_FILE,
        message:
          `components.schemas.${record.key}.${name}: required by a schema that requests and responses share, but not in ` +
          `${COMPAT_BASELINE_FILE}, so older servers omit it from responses; split the schema, or list the property ` +
          "once every supported server sends it"
      });
    }
  }
  const byKey = new Map(records.filter((record) => record.side !== "request").map((record) => [record.key, record]));
  for (const [key, names] of baseline) {
    const record = byKey.get(key);
    if (!record) {
      issues.push({ severity: "warning", file: COMPAT_BASELINE_FILE, message: `${JSON.stringify(key)} is not a response object of ${SOURCE_FILE}; remove the entry` });
      continue;
    }
    for (const name of names) {
      if (record.required.includes(name)) continue;
      issues.push({
        severity: "warning",
        file: COMPAT_BASELINE_FILE,
        message:
          `${key}.${name} is no longer a required property of ${SOURCE_FILE}: MAUI builds generated while it was ` +
          "required fail on a server that omits it. Remove the entry to accept that"
      });
    }
  }
  return issues;
}

/**
 * apps/native/core/Generated/ApiModels.g.cs. With a compatibility `baseline`, a response property that the
 * document requires but the baseline does not list is optional (see COMPAT_BASELINE_FILE). An enum that responses
 * carry is open: a value this build does not know reads as its `Unrecognized` member (CSharpEmitter.enumDeclaration).
 */
export function renderApiCSharp(api: ApiDocument, baseline?: CompatBaseline): string {
  const irs = normalizeAll(api, []);
  const emitter = new CSharpEmitter(irs, { sides: schemaSides(api), baseline: baseline ?? null });
  emitter.assignNames(api.names);
  const defaults = collectClientDefaults(api, irs, []);
  const declarations: string[][] = [];
  for (const name of api.names) declarations.push(...emitter.declare(name, defaults.get(name)));
  if (emitter.openEnums > 0) declarations.push(CS_OPEN_ENUM_CONVERTER_SOURCE);
  const lines = [
    `// ${GENERATED_BY}`,
    "// <auto-generated />",
    `// Source: ${SOURCE_FILE}${api.title ? ` (${api.title})` : ""}: ${api.names.length} schemas from components.schemas.`,
    "#nullable enable",
    "",
    "using System;",
    "using System.Collections.Generic;",
    "using System.Text.Json;",
    "using System.Text.Json.Serialization;",
    "",
    "namespace Hz46.Core.Generated;",
    ""
  ];
  declarations.forEach((declaration) => {
    lines.push(...declaration, "");
  });
  return lines.join("\n");
}

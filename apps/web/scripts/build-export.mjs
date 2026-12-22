#!/usr/bin/env node
// Static export build (NEXT_BUILD_MODE=export -> apps/web/out), Windows-safe without cross-env.
// hz-server embeds apps/web/out when built with `--features embed-web`.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { createRequire } from "node:module";
import { dirname, extname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { brotliCompress, constants as zlib, gzip } from "node:zlib";

const webRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(join(webRoot, "package.json"));
const nextBin = require.resolve("next/dist/bin/next");

const sortLex = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

/**
 * Normalizes an RFC 1952 gzip buffer's MTIME (bytes 4..7 -> 0) and OS byte (byte 9 -> 0x03 Unix)
 * so precompressed `.gz` variants are byte-for-byte identical across operating systems and build times.
 */
export function normalizeGzipHeader(buf) {
  if (!buf || buf.length < 10 || buf[0] !== 0x1f || buf[1] !== 0x8b) return buf;
  const out = Buffer.from(buf);
  out[4] = 0;
  out[5] = 0;
  out[6] = 0;
  out[7] = 0;
  out[9] = 0x03;
  return out;
}

/** Resolves `SOURCE_DATE_EPOCH` from env, else the git HEAD commit timestamp, else 0. */
export function resolveExportEpoch(repoDir = resolve(webRoot, "../.."), env = process.env) {
  const raw = env.SOURCE_DATE_EPOCH?.trim();
  if (raw !== undefined && raw !== "" && /^\d+$/.test(raw)) return Number(raw);
  const git = spawnSync("git", ["log", "-1", "--format=%ct", "HEAD"], { cwd: repoDir, encoding: "utf8" });
  if (git.status === 0 && /^\d+$/.test(git.stdout.trim())) return Number(git.stdout.trim());
  return 0;
}

/** Normalizes every file's atime/mtime under `outDir` to `epochSec` so `rust-embed` embeds deterministic metadata. */
export function normalizeExportMtimes(outDir, epochSec) {
  if (!existsSync(outDir)) return 0;
  const stamp = new Date(Math.max(0, epochSec) * 1000);
  let touched = 0;
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => sortLex(a.name, b.name))) {
      const full = join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.isFile()) {
        utimesSync(full, stamp, stamp);
        touched += 1;
      }
    }
  };
  walk(outDir);
  return touched;
}

/** The marker tag `next/font` emits; React streams it before or after the viewport metadata depending on timing. */
const SIZE_ADJUST_META = '<meta name="next-size-adjust" content=""/>';

/**
 * Moves every `<meta name="next-size-adjust" content=""/>` to just before the first `<title>` (else before `</head>`),
 * so prerendered pages are byte-identical from build to build. Returns the HTML unchanged when the tag is absent.
 */
export function canonicalizeHeadOrder(html) {
  if (!html.includes(SIZE_ADJUST_META)) return html;
  const count = html.split(SIZE_ADJUST_META).length - 1;
  const stripped = html.split(SIZE_ADJUST_META).join("");
  const insert = SIZE_ADJUST_META.repeat(count);
  const title = stripped.indexOf("<title");
  const head = stripped.indexOf("</head>");
  const at = title >= 0 && (head < 0 || title < head) ? title : head;
  if (at < 0) return html;
  return stripped.slice(0, at) + insert + stripped.slice(at);
}

/** Applies `canonicalizeHeadOrder` to every `.html` file under `outDir`. Returns the number of files rewritten. */
export function canonicalizeExportHtml(outDir) {
  if (!existsSync(outDir)) return 0;
  let rewritten = 0;
  const walk = (dir) => {
    for (const name of readdirSync(dir).sort(sortLex)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) walk(full);
      else if (name.endsWith(".html")) {
        const before = readFileSync(full, "utf8");
        const after = canonicalizeHeadOrder(before);
        if (after !== before) {
          writeFileSync(full, after);
          rewritten += 1;
        }
      }
    }
  };
  walk(outDir);
  return rewritten;
}

/**
 * The export writes per-segment prefetch payloads nested (`admin/settings/__next.admin/settings/__PAGE__.txt`) while
 * the client router requests them flat (`admin/settings/__next.admin.settings.__PAGE__.txt`), so a plain static host
 * answers 404 to every prefetch. Add the flat names next to the nested files. Returns the number of files added.
 */
export function flattenSegmentPayloads(outDir) {
  let added = 0;
  const walk = (dir) => {
    for (const name of readdirSync(dir).sort(sortLex)) {
      const full = join(dir, name);
      if (!statSync(full).isDirectory()) continue;
      if (name.startsWith("__next.")) {
        const visit = (inner) => {
          for (const entry of readdirSync(inner).sort(sortLex)) {
            const path = join(inner, entry);
            if (statSync(path).isDirectory()) visit(path);
            else if (entry.endsWith(".txt")) {
              const flat = join(dir, `${name}.${relative(full, path).split(sep).join(".")}`);
              if (!existsSync(flat)) {
                copyFileSync(path, flat);
                added += 1;
              }
            }
          }
        };
        visit(full);
      } else {
        walk(full);
      }
    }
  };
  if (existsSync(outDir)) walk(outDir);
  return added;
}

/**
 * The store of precompressed variants that hz-server serves (crates/hz-server/src/web.rs, `PRECOMPRESSED_DIR`): one
 * `<sha256 hex of the file>.br` / `.gz` per distinct file content. hz-server hashes the file it is about to serve and
 * looks its variants up by that hash, so a variant can never stand for other bytes than its own.
 */
export const PRECOMPRESSED_DIR = "_precompressed";
/** Text assets and the uncompressed font formats; images and WOFF/WOFF2 are compressed already. */
const COMPRESSIBLE = new Set([".html", ".txt", ".js", ".mjs", ".css", ".svg", ".json", ".webmanifest", ".xml", ".map", ".ico", ".otf", ".ttf"]);
/** Smaller files gain nothing worth a lookup. */
const MIN_BYTES = 1024;
/** A variant is kept only when it saves at least this share of the file. */
const MIN_SAVING = 0.05;

const brotliAsync = promisify(brotliCompress);
const gzipAsync = promisify(gzip);

/**
 * Compresses the export once at build time (brotli at its highest quality, gzip at level 9) into `PRECOMPRESSED_DIR`,
 * so hz-server spends no CPU per request on it and gets the best ratios. Rewrites the whole store each run. Returns
 * what it did: files considered, variants written, and the identity and brotli byte totals.
 */
export async function precompressExport(outDir) {
  const summary = { files: 0, variants: 0, identityBytes: 0, brotliBytes: 0 };
  if (!existsSync(outDir)) return summary;
  const store = join(outDir, PRECOMPRESSED_DIR);
  rmSync(store, { recursive: true, force: true });
  const files = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir).sort(sortLex)) {
      const full = join(dir, name);
      if (statSync(full).isDirectory()) walk(full);
      else if (COMPRESSIBLE.has(extname(name).toLowerCase())) files.push(full);
    }
  };
  walk(outDir);
  mkdirSync(store, { recursive: true });
  const seen = new Set();
  const jobs = [];
  for (const file of files) {
    const data = readFileSync(file);
    if (data.length < MIN_BYTES) continue;
    const digest = createHash("sha256").update(data).digest("hex");
    if (seen.has(digest)) continue;
    seen.add(digest);
    const font = /\.(otf|ttf)$/i.test(file);
    jobs.push({ data, digest, font });
  }
  const compressOne = async ({ data, digest, font }) => {
    const [br, gz] = await Promise.all([
      brotliAsync(data, {
        params: {
          [zlib.BROTLI_PARAM_QUALITY]: zlib.BROTLI_MAX_QUALITY,
          [zlib.BROTLI_PARAM_MODE]: font ? zlib.BROTLI_MODE_GENERIC : zlib.BROTLI_MODE_TEXT,
          [zlib.BROTLI_PARAM_SIZE_HINT]: data.length
        }
      }),
      // Fonts get brotli only: every browser that loads them over https accepts it, and gzip copies of megabytes of
      // fonts would only grow the server binary. Text keeps gzip for plain-http development and older clients.
      font ? Promise.resolve(null) : gzipAsync(data, { level: 9 }).then(normalizeGzipHeader)
    ]);
    const limit = data.length * (1 - MIN_SAVING);
    summary.files += 1;
    summary.identityBytes += data.length;
    summary.brotliBytes += br.length < limit ? br.length : data.length;
    for (const [variant, ext] of [
      [br, "br"],
      [gz, "gz"]
    ]) {
      if (variant && variant.length < limit) {
        writeFileSync(join(store, `${digest}.${ext}`), variant);
        summary.variants += 1;
      }
    }
  };
  // The zlib work runs on libuv's thread pool: a few files at a time keep it busy without holding every result.
  const lanes = Math.max(2, Math.min(8, availableParallelism()));
  let next = 0;
  await Promise.all(
    Array.from({ length: lanes }, async () => {
      while (next < jobs.length) await compressOne(jobs[next++]);
    })
  );
  return summary;
}

const isMain = Boolean(process.argv[1]) && resolve(process.argv[1]).toLowerCase() === fileURLToPath(import.meta.url).toLowerCase();
if (isMain) {
  const result = spawnSync(process.execPath, [nextBin, "build", ...process.argv.slice(2)], {
    cwd: webRoot,
    stdio: "inherit",
    env: { ...process.env, NEXT_BUILD_MODE: "export" }
  });

  if (result.error) {
    console.error(`build-export: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status === 0) {
    const outDir = join(webRoot, "out");
    const added = flattenSegmentPayloads(outDir);
    console.log(`build-export: ${added} flat segment prefetch payload(s) added to out/`);
    const canonical = canonicalizeExportHtml(outDir);
    console.log(`build-export: head order canonicalized in ${canonical} HTML file(s)`);
    // Last: the variants stand for the final bytes of every file.
    try {
      const packed = await precompressExport(outDir);
      const mb = (bytes) => (bytes / 1_048_576).toFixed(2);
      console.log(
        `build-export: ${packed.variants} precompressed variant(s) of ${packed.files} file(s) in out/${PRECOMPRESSED_DIR}/ ` +
          `(${mb(packed.identityBytes)} MB -> ${mb(packed.brotliBytes)} MB with brotli)`
      );
      const epoch = resolveExportEpoch();
      normalizeExportMtimes(outDir, epoch);
    } catch (error) {
      console.error(`build-export: precompression failed: ${error instanceof Error ? error.message : String(error)}`);
      process.exit(1);
    }
  }
  process.exit(result.status ?? 1);
}

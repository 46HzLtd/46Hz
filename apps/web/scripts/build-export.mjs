#!/usr/bin/env node
// Static export build (NEXT_BUILD_MODE=export -> apps/web/out), Windows-safe without cross-env.
// hz-server embeds apps/web/out when built with `--features embed-web`.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { createRequire } from "node:module";
import { dirname, extname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { brotliCompress, constants as zlib, gzip } from "node:zlib";

const webRoot = join(dirname(fileURLToPath(import.meta.url)), "..");
const require = createRequire(join(webRoot, "package.json"));
const nextBin = require.resolve("next/dist/bin/next");

/**
 * The export writes per-segment prefetch payloads nested (`admin/settings/__next.admin/settings/__PAGE__.txt`) while
 * the client router requests them flat (`admin/settings/__next.admin.settings.__PAGE__.txt`), so a plain static host
 * answers 404 to every prefetch. Add the flat names next to the nested files. Returns the number of files added.
 */
export function flattenSegmentPayloads(outDir) {
  let added = 0;
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const full = join(dir, name);
      if (!statSync(full).isDirectory()) continue;
      if (name.startsWith("__next.")) {
        const visit = (inner) => {
          for (const entry of readdirSync(inner)) {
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
    for (const name of readdirSync(dir)) {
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
      font ? Promise.resolve(null) : gzipAsync(data, { level: 9 })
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
    // Last: the variants stand for the final bytes of every file.
    try {
      const packed = await precompressExport(outDir);
      const mb = (bytes) => (bytes / 1_048_576).toFixed(2);
      console.log(
        `build-export: ${packed.variants} precompressed variant(s) of ${packed.files} file(s) in out/${PRECOMPRESSED_DIR}/ ` +
          `(${mb(packed.identityBytes)} MB -> ${mb(packed.brotliBytes)} MB with brotli)`
      );
    } catch (error) {
      console.error(`build-export: precompression failed: ${error instanceof Error ? error.message : String(error)}`);
      process.exit(1);
    }
  }
  process.exit(result.status ?? 1);
}

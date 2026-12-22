// The precompressed variants build-export.mjs writes for hz-server (out/_precompressed/<sha256>.br|gz).
import { afterEach, describe, expect, it } from "vitest";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { brotliDecompressSync, gunzipSync } from "node:zlib";
// @ts-expect-error -- plain ESM build script without type declarations
import { PRECOMPRESSED_DIR, precompressExport } from "../../scripts/build-export.mjs";

let dir = "";

afterEach(() => {
  if (dir) rmSync(dir, { recursive: true, force: true });
});

function file(path: string, body: string | Buffer) {
  mkdirSync(join(dir, path, ".."), { recursive: true });
  writeFileSync(join(dir, path), body);
}

const sha = (data: Buffer) => createHash("sha256").update(data).digest("hex");

describe("precompressExport (content-addressed brotli/gzip variants for hz-server)", () => {
  it("writes one variant pair per distinct compressible content, decoding back to the file", async () => {
    dir = mkdtempSync(join(tmpdir(), "46hz-precompress-"));
    const page = `<!doctype html><script>${"boot();".repeat(400)}</script>`;
    file("index.html", page);
    file("404/index.html", page); // same bytes: one pair
    file("_next/static/chunks/a.js", "console.log('chunk');".repeat(200));
    file("fonts/a.otf", Buffer.alloc(4096, 7)); // fonts: brotli only
    file("tiny.css", "body{}"); // below the size floor
    file("icon.png", Buffer.alloc(4096, 1)); // not compressible by type
    file(`${PRECOMPRESSED_DIR}/stale.br`, "old"); // replaced

    const summary = await precompressExport(dir);
    expect(summary.files).toBe(3);
    const store = join(dir, PRECOMPRESSED_DIR);
    const names = readdirSync(store).sort();
    expect(names).not.toContain("stale.br");
    const html = Buffer.from(page);
    expect(names).toContain(`${sha(html)}.br`);
    expect(names).toContain(`${sha(html)}.gz`);
    expect(brotliDecompressSync(readFileSync(join(store, `${sha(html)}.br`))).equals(html)).toBe(true);
    const gzBytes = readFileSync(join(store, `${sha(html)}.gz`));
    expect(gunzipSync(gzBytes).equals(html)).toBe(true);
    // RFC 1952 header normalized for reproducible builds: MTIME=0 (bytes 4..7), OS=Unix (byte 9 = 0x03).
    expect([...gzBytes.subarray(4, 8)]).toEqual([0, 0, 0, 0]);
    expect(gzBytes[9]).toBe(0x03);
    const font = Buffer.alloc(4096, 7);
    expect(names).toContain(`${sha(font)}.br`);
    expect(names).not.toContain(`${sha(font)}.gz`);
    expect(names).toHaveLength(5);
  });

  it("tolerates a missing out/ directory", async () => {
    expect(await precompressExport(join(tmpdir(), "46hz-does-not-exist-out"))).toMatchObject({ files: 0 });
    expect(existsSync(join(tmpdir(), "46hz-does-not-exist-out"))).toBe(false);
  });
});

// Unit tests for deterministic build, versioning, and archive helpers: node --test scripts/reproducible.test.ts
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import {
  ZIP_MIN_EPOCH,
  crc32,
  dosDateTime,
  fullBuildVersion,
  normalizeDirectoryMtimes,
  normalizeGzipHeader,
  remapFlagsForRust,
  reproducibleCargoEnv,
  resolveBuildNumber,
  resolveSourceDateEpoch,
  targetBaselineRustflags,
  writeDeterministicZip
} from "./lib/reproducible.ts";

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function sha256(path: string): string {
  return createHash("sha256").update(readFileSync(path)).digest("hex");
}

describe("reproducible build helpers", () => {
  it("resolves SOURCE_DATE_EPOCH from env or git HEAD and rejects invalid values", () => {
    assert.equal(resolveSourceDateEpoch(REPO_ROOT, { SOURCE_DATE_EPOCH: "1700000000" }), 1700000000);
    assert.equal(resolveSourceDateEpoch(REPO_ROOT, { SOURCE_DATE_EPOCH: " 0 \n" }), 0);
    assert.throws(() => resolveSourceDateEpoch(REPO_ROOT, { SOURCE_DATE_EPOCH: "-1" }));
    assert.throws(() => resolveSourceDateEpoch(REPO_ROOT, { SOURCE_DATE_EPOCH: "abc" }));
    const fromGit = resolveSourceDateEpoch(REPO_ROOT, {});
    assert.ok(Number.isInteger(fromGit) && fromGit > 1_700_000_000, `expected valid git commit epoch, got ${fromGit}`);
  });

  it("resolves monotonic build numbers and formats 4-part versions", () => {
    assert.equal(resolveBuildNumber(REPO_ROOT, "1.2.0", { HZ_BUILD_NUMBER: "7" }), 7);
    assert.equal(resolveBuildNumber(REPO_ROOT, "1.2.0", { HZ_BUILD_NUMBER: " 0 " }), 0);
    assert.throws(() => resolveBuildNumber(REPO_ROOT, "1.2.0", { HZ_BUILD_NUMBER: "-2" }));
    assert.throws(() => resolveBuildNumber(REPO_ROOT, "1.2.0", { HZ_BUILD_NUMBER: "1.2" }));
    // Non-existent tag falls back cleanly to 0.
    assert.equal(resolveBuildNumber(REPO_ROOT, "99.99.99", {}), 0);

    assert.equal(fullBuildVersion("1.2.0", 0), "1.2.0.0");
    assert.equal(fullBuildVersion("1.2.0", 3), "1.2.0.3");
    assert.equal(fullBuildVersion("1.3.0-rc.1", 2), "1.3.0.2-rc.1");
    assert.throws(() => fullBuildVersion("1.2.0", -1));
  });

  it("normalizes RFC 1952 gzip headers (MTIME=0, OS=Unix)", () => {
    const gz = gzipSync(Buffer.from("hello reproducible world".repeat(100)), { level: 9 });
    // Mutate MTIME and OS byte to simulate non-deterministic timestamps/OSes.
    gz[4] = 0x12;
    gz[5] = 0x34;
    gz[6] = 0x56;
    gz[7] = 0x78;
    gz[9] = 0x0b; // NTFS
    const normalized = normalizeGzipHeader(gz);
    assert.deepEqual([...normalized.subarray(4, 8)], [0, 0, 0, 0]);
    assert.equal(normalized[9], 0x03);
    assert.deepEqual(normalizeGzipHeader(normalized), normalized);
  });

  it("normalizes directory file mtimes recursively", () => {
    const dir = mkdtempSync(join(tmpdir(), "46hz-mtimes-"));
    try {
      mkdirSync(join(dir, "sub"), { recursive: true });
      const a = join(dir, "a.txt");
      const b = join(dir, "sub", "b.txt");
      writeFileSync(a, "a");
      writeFileSync(b, "b");
      const epoch = 1_750_000_000;
      const count = normalizeDirectoryMtimes(dir, epoch);
      assert.equal(count, 2);
      assert.equal(Math.floor(statSync(a).mtimeMs / 1000), epoch);
      assert.equal(Math.floor(statSync(b).mtimeMs / 1000), epoch);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("builds target baseline rustflags, path remaps, and reproducible Cargo env", () => {
    assert.deepEqual(targetBaselineRustflags("aarch64-pc-windows-gnullvm"), [
      "-C",
      "target-feature=+crt-static",
      "-C",
      "link-arg=-Wl,--no-insert-timestamp"
    ]);
    assert.deepEqual(targetBaselineRustflags("x86_64-unknown-linux-musl"), ["-C", "link-arg=--build-id=none"]);

    const flags = remapFlagsForRust({
      repoRoot: "C:\\work\\46Hz",
      targetDir: "C:\\work\\46Hz\\target-a",
      cargoHome: "C:\\cargo",
      rustcSysroot: "C:\\rust"
    });
    // targetDir comes before repoRoot so the longer prefix wins.
    const joined = flags.join(" ");
    assert.ok(joined.indexOf("C:\\work\\46Hz\\target-a=/46hz/target") < joined.indexOf("C:\\work\\46Hz=/46hz"));
    assert.ok(joined.includes("C:/work/46Hz=/46hz"), "remaps forward-slash Windows form too");

    const env = reproducibleCargoEnv({
      repoRoot: REPO_ROOT,
      triple: "aarch64-pc-windows-gnullvm",
      sourceDateEpoch: 1_750_000_000,
      buildNumber: 4,
      targetDir: join(REPO_ROOT, "target-check"),
      cargoHome: join(REPO_ROOT, ".fake-cargo"),
      rustcSysroot: join(REPO_ROOT, ".fake-sysroot"),
      env: { PATH: process.env.PATH, RUSTFLAGS: "-D warnings" }
    });
    assert.equal(env.RUSTFLAGS, undefined, "plain RUSTFLAGS cleared so CARGO_ENCODED_RUSTFLAGS applies");
    assert.equal(env.CARGO_INCREMENTAL, "0");
    assert.equal(env.SOURCE_DATE_EPOCH, "1750000000");
    assert.equal(env.HZ_BUILD_NUMBER, "4");
    const encoded = (env.CARGO_ENCODED_RUSTFLAGS ?? "").split("\x1f");
    assert.ok(encoded.includes("target-feature=+crt-static"));
    assert.ok(encoded.includes("link-arg=-Wl,--no-insert-timestamp"));
    assert.ok(encoded.includes("--remap-path-prefix"));
    assert.match(env.CFLAGS_aarch64_pc_windows_gnullvm ?? "", /-ffile-prefix-map=/);
  });

  it("computes standard IEEE CRC-32 and clamped DOS timestamps", () => {
    assert.equal(crc32(Buffer.from("123456789")), 0xcbf43926);
    assert.equal(crc32(Buffer.alloc(0)), 0x00000000);
    // Epoch before 1980 clamps to 1980-01-01 00:00:00.
    assert.deepEqual(dosDateTime(0), dosDateTime(ZIP_MIN_EPOCH));
    assert.deepEqual(dosDateTime(ZIP_MIN_EPOCH), { dosTime: 0, dosDate: (0 << 9) | (1 << 5) | 1 });
  });

  it("writes bit-for-bit identical ZIP archives across differing mtimes and extracts cleanly", () => {
    const work = mkdtempSync(join(tmpdir(), "46hz-zip-repro-"));
    try {
      const stageA = join(work, "a");
      const stageB = join(work, "b");
      for (const stage of [stageA, stageB]) {
        mkdirSync(join(stage, "pkg", "nested"), { recursive: true });
        writeFileSync(join(stage, "pkg", "hello.txt"), "Hello 46Hz!\n".repeat(50));
        writeFileSync(join(stage, "pkg", "tiny.bin"), Buffer.from([1, 2, 3]));
        writeFileSync(join(stage, "pkg", "nested", "한글-안내.txt"), "UTF-8 filename check\n");
      }
      // Give the two directories completely different file timestamps.
      utimesSync(join(stageA, "pkg", "hello.txt"), new Date("2020-01-02T03:04:05Z"), new Date("2020-01-02T03:04:05Z"));
      utimesSync(join(stageB, "pkg", "hello.txt"), new Date("2026-11-22T15:16:18Z"), new Date("2026-11-22T15:16:18Z"));

      const zipA = join(work, "a.zip");
      const zipB = join(work, "b.zip");
      const epoch = 1_760_000_000;
      writeDeterministicZip(stageA, ["pkg"], zipA, epoch);
      writeDeterministicZip(stageB, ["pkg"], zipB, epoch);
      assert.equal(sha256(zipA), sha256(zipB), "ZIP archives with identical content and epoch must be bit-for-bit identical");

      // Round-trip extract using the platform's archive tool (tar on Windows 10+/11, unzip/python3 on Unix).
      const extractDir = join(work, "extracted");
      mkdirSync(extractDir, { recursive: true });
      if (process.platform === "win32") {
        const tar = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
        const res = spawnSync(tar, ["-xf", zipA, "-C", extractDir], { encoding: "utf8" });
        assert.equal(res.status, 0, res.stderr);
      } else {
        const res = spawnSync("python3", ["-m", "zipfile", "-e", zipA, extractDir], { encoding: "utf8" });
        assert.equal(res.status, 0, res.stderr);
      }
      assert.ok(existsSync(join(extractDir, "pkg", "hello.txt")));
      assert.equal(readFileSync(join(extractDir, "pkg", "hello.txt"), "utf8"), "Hello 46Hz!\n".repeat(50));
      assert.deepEqual(readFileSync(join(extractDir, "pkg", "tiny.bin")), Buffer.from([1, 2, 3]));
      assert.equal(readFileSync(join(extractDir, "pkg", "nested", "한글-안내.txt"), "utf8"), "UTF-8 filename check\n");
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  });
});

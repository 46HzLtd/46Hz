// Pure, zero-dependency helpers for bit-for-bit reproducible builds across Windows and Linux:
//   - SOURCE_DATE_EPOCH resolution from the environment or git HEAD commit timestamp
//   - Monotonic 4-part build version resolution (`<base>.<commits-since-tag>`)
//   - Deterministic Cargo & C compiler environment (path remapping, linker timestamp zeroing)
//   - Deterministic RFC 1952 gzip header normalization (MTIME=0, OS=Unix)
//   - Recursive mtime normalization (so rust-embed and archivers see identical timestamps)
//   - Deterministic standard ZIP archive writer (sorted POSIX paths, fixed DOS mtime, deflate-9)
import { spawnSync } from "node:child_process";
import {
  mkdirSync,
  readdirSync,
  readFileSync,
  statSync,
  utimesSync,
  writeFileSync
} from "node:fs";
import { dirname, join, resolve } from "node:path";
import { deflateRawSync } from "node:zlib";

/** Earliest representable timestamp in the DOS ZIP header (1980-01-01T00:00:00Z). */
export const ZIP_MIN_EPOCH = 315_532_800;

/**
 * Resolves the build timestamp (Unix seconds) for reproducible builds:
 *   1. `env.SOURCE_DATE_EPOCH` when set to a non-negative integer string,
 *   2. otherwise the HEAD commit timestamp (`git log -1 --format=%ct HEAD`),
 *   3. otherwise `0`.
 */
export function resolveSourceDateEpoch(repoRoot: string, env: NodeJS.ProcessEnv = process.env): number {
  const raw = env.SOURCE_DATE_EPOCH?.trim();
  if (raw !== undefined && raw !== "") {
    if (!/^\d+$/.test(raw)) {
      throw new Error(`SOURCE_DATE_EPOCH must be a non-negative integer, got "${raw}"`);
    }
    return Number(raw);
  }
  const git = spawnSync("git", ["log", "-1", "--format=%ct", "HEAD"], {
    cwd: repoRoot,
    encoding: "utf8"
  });
  if (git.status === 0) {
    const parsed = git.stdout.trim();
    if (/^\d+$/.test(parsed)) return Number(parsed);
  }
  return 0;
}

/**
 * Resolves the monotonic build number (commits since tag `v<baseVersion>`):
 *   1. `env.HZ_BUILD_NUMBER` when set to a non-negative integer string,
 *   2. otherwise `git rev-list --count v<baseVersion>..HEAD`,
 *   3. otherwise `0` (exact tag, untagged branch, or no git checkout).
 */
export function resolveBuildNumber(
  repoRoot: string,
  baseVersion: string,
  env: NodeJS.ProcessEnv = process.env
): number {
  const raw = env.HZ_BUILD_NUMBER?.trim();
  if (raw !== undefined && raw !== "") {
    if (!/^\d+$/.test(raw)) {
      throw new Error(`HZ_BUILD_NUMBER must be a non-negative integer, got "${raw}"`);
    }
    return Number(raw);
  }
  const tag = `v${baseVersion.trim()}`;
  const git = spawnSync("git", ["rev-list", "--count", `${tag}..HEAD`], {
    cwd: repoRoot,
    encoding: "utf8"
  });
  if (git.status === 0) {
    const parsed = git.stdout.trim();
    if (/^\d+$/.test(parsed)) return Number(parsed);
  }
  return 0;
}

/** Formats a 3-part SemVer base (`1.2.0` or `1.3.0-rc.1`) with its monotonic build number (`1.2.0.3` / `1.3.0.3-rc.1`). */
export function fullBuildVersion(baseVersion: string, buildNumber: number): string {
  if (!Number.isInteger(buildNumber) || buildNumber < 0) {
    throw new Error(`buildNumber must be a non-negative integer, got ${buildNumber}`);
  }
  const trimmed = baseVersion.trim();
  const dash = trimmed.indexOf("-");
  if (dash > 0) {
    return `${trimmed.slice(0, dash)}.${buildNumber}${trimmed.slice(dash)}`;
  }
  return `${trimmed}.${buildNumber}`;
}

/**
 * Normalizes an RFC 1952 gzip buffer's MTIME (bytes 4..7 -> 0) and OS byte (byte 9 -> 0x03 Unix)
 * so gzip outputs are byte-for-byte identical across Windows, Linux, and macOS.
 */
export function normalizeGzipHeader(buf: Buffer): Buffer {
  if (buf.length < 10 || buf[0] !== 0x1f || buf[1] !== 0x8b) return buf;
  const out = Buffer.from(buf);
  out[4] = 0;
  out[5] = 0;
  out[6] = 0;
  out[7] = 0;
  out[9] = 0x03;
  return out;
}

/**
 * Sets both atime and mtime of every regular file under `rootDir` to `epochSec` (UTC) so
 * compile-time embedders (`rust-embed`) and external archivers observe identical timestamps.
 */
export function normalizeDirectoryMtimes(rootDir: string, epochSec: number): number {
  const stamp = new Date(Math.max(0, epochSec) * 1000);
  let touched = 0;
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
      const full = join(dir, entry.name);
      if (entry.isDirectory()) {
        walk(full);
      } else if (entry.isFile()) {
        utimesSync(full, stamp, stamp);
        touched += 1;
      }
    }
  };
  walk(rootDir);
  return touched;
}

/**
 * Builds `--remap-path-prefix` flags that strip local workspace, Cargo home, target directory,
 * and rustc sysroot paths from panic strings and crate metadata.
 */
export function remapFlagsForRust(opts: {
  repoRoot: string;
  targetDir?: string;
  cargoHome?: string;
  rustcSysroot?: string;
}): string[] {
  const pairs: Array<[string, string]> = [];
  const pushUnique = (from: string | undefined, to: string) => {
    if (!from || from.trim() === "") return;
    const cleaned = from.replace(/[\\/]+$/, "");
    if (!cleaned) return;
    if (!pairs.some(([existing]) => existing === cleaned)) {
      pairs.push([cleaned, to]);
    }
    // On Windows some proc-macros or C toolchains emit forward-slash paths; remap both forms.
    const slash = cleaned.replace(/\\/g, "/");
    if (slash !== cleaned && !pairs.some(([existing]) => existing === slash)) {
      pairs.push([slash, to]);
    }
  };
  // Remap more specific paths (targetDir inside repoRoot) before the shorter repoRoot prefix.
  pushUnique(opts.targetDir, "/46hz/target");
  pushUnique(opts.repoRoot, "/46hz");
  pushUnique(opts.cargoHome, "/cargo");
  pushUnique(opts.rustcSysroot, "/rustc");
  return pairs.flatMap(([from, to]) => ["--remap-path-prefix", `${from}=${to}`]);
}

/** Target-specific rustflags that must stay active when `CARGO_ENCODED_RUSTFLAGS` overrides `.cargo/config.toml`. */
export function targetBaselineRustflags(triple: string): string[] {
  if (triple.endsWith("-pc-windows-gnullvm")) {
    return ["-C", "target-feature=+crt-static", "-C", "link-arg=-Wl,--no-insert-timestamp"];
  }
  if (triple.endsWith("-unknown-linux-musl")) {
    return ["-C", "link-arg=--build-id=none"];
  }
  return [];
}

/**
 * Constructs a deterministic environment for `cargo build` (and bundled C builds via `cc`):
 *   - disables incremental compilation (`CARGO_INCREMENTAL=0`),
 *   - sets `SOURCE_DATE_EPOCH`,
 *   - encodes target baseline + `--remap-path-prefix` flags in `CARGO_ENCODED_RUSTFLAGS` (unit-separator
 *     delimited, safe with Windows paths containing spaces or backslashes),
 *   - adds `-ffile-prefix-map` to `CFLAGS_<triple_lower>` for bundled C crates (`ring`, `libsqlite3-sys`).
 */
export function reproducibleCargoEnv(opts: {
  repoRoot: string;
  triple: string;
  sourceDateEpoch: number;
  buildNumber?: number;
  targetDir?: string;
  cargoHome?: string;
  rustcSysroot?: string;
  env?: NodeJS.ProcessEnv;
}): NodeJS.ProcessEnv {
  const base: NodeJS.ProcessEnv = { ...(opts.env ?? process.env) };
  const cargoHome =
    opts.cargoHome ??
    base.CARGO_HOME ??
    (base.USERPROFILE ? join(base.USERPROFILE, ".cargo") : base.HOME ? join(base.HOME, ".cargo") : undefined);

  let sysroot = opts.rustcSysroot;
  if (sysroot === undefined) {
    const probe = spawnSync("rustc", ["--print", "sysroot"], { encoding: "utf8", env: base });
    if (probe.status === 0) sysroot = probe.stdout.trim();
  }

  const existingEncoded = base.CARGO_ENCODED_RUSTFLAGS
    ? base.CARGO_ENCODED_RUSTFLAGS.split("\x1f").filter((s) => s.length > 0)
    : [];
  const rustflags = [
    ...targetBaselineRustflags(opts.triple),
    ...remapFlagsForRust({
      repoRoot: resolve(opts.repoRoot),
      targetDir: opts.targetDir ? resolve(opts.targetDir) : undefined,
      cargoHome: cargoHome ? resolve(cargoHome) : undefined,
      rustcSysroot: sysroot ? resolve(sysroot) : undefined
    }),
    ...existingEncoded
  ];

  // Clear plain RUSTFLAGS so Cargo reads our unit-separator-encoded CARGO_ENCODED_RUSTFLAGS cleanly.
  delete base.RUSTFLAGS;
  base.CARGO_ENCODED_RUSTFLAGS = rustflags.join("\x1f");
  base.CARGO_INCREMENTAL = "0";
  base.SOURCE_DATE_EPOCH = String(opts.sourceDateEpoch);
  if (opts.buildNumber !== undefined) {
    base.HZ_BUILD_NUMBER = String(opts.buildNumber);
  }

  const lower = opts.triple.replace(/-/g, "_");
  const cflagsKey = `CFLAGS_${lower}`;
  const cMaps = [
    `-ffile-prefix-map=${resolve(opts.repoRoot).replace(/\\/g, "/")}=/46hz`,
    ...(cargoHome ? [`-ffile-prefix-map=${resolve(cargoHome).replace(/\\/g, "/")}=/cargo`] : [])
  ];
  const prevCflags = base[cflagsKey]?.trim();
  base[cflagsKey] = prevCflags ? `${prevCflags} ${cMaps.join(" ")}` : cMaps.join(" ");

  return base;
}

// ---- Deterministic standard ZIP writer (zero external dependencies) ----

const CRC32_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let i = 0; i < 256; i++) {
    let c = i;
    for (let k = 0; k < 8; k++) c = (c & 1) !== 0 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[i] = c >>> 0;
  }
  return table;
})();

export function crc32(buf: Uint8Array): number {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c = CRC32_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

/** Encodes a UTC Unix timestamp into MS-DOS time and date fields (clamped to 1980-01-01..2107-12-31). */
export function dosDateTime(epochSec: number): { dosTime: number; dosDate: number } {
  const clamped = Math.max(ZIP_MIN_EPOCH, Math.min(4_354_819_199, Math.floor(epochSec)));
  const d = new Date(clamped * 1000);
  const year = Math.max(1980, Math.min(2107, d.getUTCFullYear()));
  const month = d.getUTCMonth() + 1;
  const day = d.getUTCDate();
  const hours = d.getUTCHours();
  const minutes = d.getUTCMinutes();
  const seconds = Math.floor(d.getUTCSeconds() / 2);
  const dosTime = (hours << 11) | (minutes << 5) | seconds;
  const dosDate = ((year - 1980) << 9) | (month << 5) | day;
  return { dosTime, dosDate };
}

interface ZipEntry {
  readonly name: string;
  readonly isDir: boolean;
  readonly data: Buffer;
  readonly mode: number;
}

function collectZipEntries(baseDir: string, topEntries: readonly string[]): ZipEntry[] {
  const entries: ZipEntry[] = [];
  const sortedTop = [...topEntries].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));

  const walk = (diskPath: string, zipRel: string) => {
    const st = statSync(diskPath);
    if (st.isDirectory()) {
      const dirName = zipRel.endsWith("/") ? zipRel : `${zipRel}/`;
      entries.push({ name: dirName, isDir: true, data: Buffer.alloc(0), mode: 0o040755 });
      const children = readdirSync(diskPath).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
      for (const child of children) {
        walk(join(diskPath, child), `${dirName}${child}`);
      }
    } else if (st.isFile()) {
      const executable = /\.(exe|cmd|bat|ps1|sh)$/i.test(zipRel) || (st.mode & 0o111) !== 0;
      entries.push({
        name: zipRel,
        isDir: false,
        data: readFileSync(diskPath),
        mode: executable ? 0o100755 : 0o100644
      });
    }
  };

  for (const top of sortedTop) {
    const normalized = top.replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
    walk(join(baseDir, top), normalized);
  }
  return entries;
}

/**
 * Writes a deterministic standard ZIP archive (sorted POSIX `/` paths, fixed UTC DOS timestamp,
 * deflate level 9, UTF-8 filename flag, zero extra fields, deterministic Unix modes).
 * Two invocations over identical file contents always yield byte-identical `.zip` files.
 */
export function writeDeterministicZip(
  baseDir: string,
  topEntries: readonly string[],
  outZipPath: string,
  sourceDateEpoch: number
): void {
  const entries = collectZipEntries(baseDir, topEntries);
  const { dosTime, dosDate } = dosDateTime(sourceDateEpoch);
  const localParts: Buffer[] = [];
  const centralParts: Buffer[] = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBytes = Buffer.from(entry.name, "utf8");
    const uncompressed = entry.data;
    const rawCompressed = entry.isDir ? Buffer.alloc(0) : deflateRawSync(uncompressed, { level: 9 });
    const useDeflate = !entry.isDir && rawCompressed.length < uncompressed.length;
    const payload = useDeflate ? rawCompressed : uncompressed;
    const method = useDeflate ? 8 : 0;
    const checksum = entry.isDir ? 0 : crc32(uncompressed);

    if (uncompressed.length > 0xffffffff || payload.length > 0xffffffff || offset > 0xffffffff) {
      throw new Error(`ZIP64 threshold exceeded while packing ${entry.name}`);
    }

    // Local file header (30 bytes + filename)
    const local = Buffer.alloc(30 + nameBytes.length);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4); // version needed: 2.0
    local.writeUInt16LE(0x0800, 6); // general purpose bit 11: UTF-8 filename
    local.writeUInt16LE(method, 8);
    local.writeUInt16LE(dosTime, 10);
    local.writeUInt16LE(dosDate, 12);
    local.writeUInt32LE(checksum, 14);
    local.writeUInt32LE(payload.length, 18);
    local.writeUInt32LE(uncompressed.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    local.writeUInt16LE(0, 28); // extra field length
    nameBytes.copy(local, 30);

    localParts.push(local, payload);

    // Central directory header (46 bytes + filename)
    const central = Buffer.alloc(46 + nameBytes.length);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE((3 << 8) | 20, 4); // version made by: Unix (3), spec 2.0
    central.writeUInt16LE(20, 6); // version needed: 2.0
    central.writeUInt16LE(0x0800, 8); // UTF-8 filename
    central.writeUInt16LE(method, 10);
    central.writeUInt16LE(dosTime, 12);
    central.writeUInt16LE(dosDate, 14);
    central.writeUInt32LE(checksum, 16);
    central.writeUInt32LE(payload.length, 20);
    central.writeUInt32LE(uncompressed.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt16LE(0, 30); // extra length
    central.writeUInt16LE(0, 32); // comment length
    central.writeUInt16LE(0, 34); // disk number start
    central.writeUInt16LE(0, 36); // internal file attrs
    const dosAttr = entry.isDir ? 0x10 : 0;
    central.writeUInt32LE(((entry.mode << 16) | dosAttr) >>> 0, 38);
    central.writeUInt32LE(offset, 42);
    nameBytes.copy(central, 46);

    centralParts.push(central);
    offset += local.length + payload.length;
  }

  const centralBuf = Buffer.concat(centralParts);
  if (entries.length > 0xffff || centralBuf.length > 0xffffffff || offset > 0xffffffff) {
    throw new Error("ZIP64 central directory threshold exceeded");
  }

  // End of central directory record (22 bytes)
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  mkdirSync(dirname(outZipPath), { recursive: true });
  writeFileSync(outZipPath, Buffer.concat([...localParts, centralBuf, eocd]));
}

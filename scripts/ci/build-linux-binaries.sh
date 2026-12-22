#!/usr/bin/env bash
# Build the Linux release binaries as fully static executables: hz-server (with the static web export embedded)
# and hz-indexer, linked against musl libc, with no program interpreter and no shared libraries. One build per
# architecture runs on any Linux distribution and on Android (root shell, Termux or a chroot).
#
#   bash scripts/ci/build-linux-binaries.sh <target-triple> <out-dir>
#
#   <target-triple>  x86_64-unknown-linux-musl or aarch64-unknown-linux-musl
#   <out-dir>        created if missing; receives hz-server, hz-indexer and musl-COPYRIGHT (the license of the
#                    musl libc that both binaries contain)
#
# Used by .github/workflows/ci.yml (job linux-binaries) and .github/workflows/release.yml. Runs on any Linux host:
# - Both targets are cross-compiled the same way, with no QEMU in the build. clang compiles the C code (the bundled
#   SQLite, ring) against the musl headers, rust-lld links the musl libc that ships with the Rust target, and
#   llvm-ar comes from the rustup component llvm-tools. The headers come from the pinned musl release below
#   (SHA-256 checked) and are installed into $CARGO_TARGET_DIR/musl-<version>/<arch>, so a cached target/ skips
#   the download. clang, make, curl and readelf are installed with apt-get when missing (through sudo when not
#   root).
# - The web export (apps/web/out, read by rust-embed) is built first unless HZ_SKIP_WEB_EXPORT=1. Node.js and npm
#   must be on PATH. NEXT_PUBLIC_APP_URL and NEXT_PUBLIC_API_BASE_URL default to what docker/Dockerfile.server uses.
# - Each binary must then be static, and both are smoke-tested: scripts/verify_backend.ts runs end to end against
#   this hz-server, the embedded web UI must be served, and hz-indexer must serve a signed directory with a fresh
#   key. A binary for another architecture runs under qemu-user for the smoke test only.
# - Environment knobs: HZ_SKIP_WEB_EXPORT=1; HZ_SMOKE_TEST=auto (default: skip with a warning when the binaries
#   cannot run here), 1 (install qemu-user-static when needed; fail instead of skipping) or 0 (skip);
#   CARGO_TARGET_DIR (default ./target).
#
# At run time musl reads DNS servers from /etc/resolv.conf only. Android outside a chroot has no such file, so
# outbound host names (an AI provider) do not resolve there; loopback and IP addresses work.
set -euo pipefail

die() {
  echo "build-linux-binaries: $*" >&2
  exit 1
}

warn() {
  echo "build-linux-binaries: warning: $*" >&2
}

if [ "$#" -ne 2 ]; then
  echo "usage: build-linux-binaries.sh <target-triple> <out-dir>" >&2
  exit 2
fi
target=$1
out_arg=$2

case "$target" in
  x86_64-unknown-linux-musl)
    arch=x86_64; elf_machine='X86-64' ;;
  aarch64-unknown-linux-musl)
    arch=aarch64; elf_machine='AArch64' ;;
  *)
    echo "unsupported target '$target' (expected x86_64-unknown-linux-musl or aarch64-unknown-linux-musl)" >&2
    exit 2 ;;
esac

smoke=${HZ_SMOKE_TEST:-auto}
case "$smoke" in
  auto | 1 | 0) ;;
  *) die "HZ_SMOKE_TEST must be auto, 1 or 0, not '$smoke'" ;;
esac

[ "$(uname -s)" = "Linux" ] || die "this script builds Linux binaries and must run on Linux (use CI or a container)"

# The musl release whose headers the C code is compiled against. Keep it equal to the musl that the Rust
# *-linux-musl targets bundle; the script warns when they differ.
musl_version=1.2.5
musl_sha256=a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4

# Resolve the output directory before changing into the repository root, the target directory after.
mkdir -p "$out_arg"
out_dir=$(cd "$out_arg" && pwd)
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$repo_root"
mkdir -p "${CARGO_TARGET_DIR:-target}"
target_dir=$(cd "${CARGO_TARGET_DIR:-target}" && pwd)

# Background smoke-test process and temporary directories, cleaned up however the script ends.
musl_work=
smoke_pid=
smoke_work=
cleanup() {
  if [ -n "$smoke_pid" ]; then
    kill "$smoke_pid" 2>/dev/null || true
  fi
  if [ -n "$smoke_work" ]; then
    rm -rf "$smoke_work"
  fi
  if [ -n "$musl_work" ]; then
    rm -rf "$musl_work"
  fi
}
trap cleanup EXIT

as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  else
    sudo "$@"
  fi
}

apt_updated=0
apt_install() {
  echo "==> installing $*"
  if [ "$apt_updated" -eq 0 ]; then
    as_root apt-get update
    apt_updated=1
  fi
  as_root env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@"
}

echo "==> target $target, host $(uname -m), repository $repo_root"

# ---- toolchain: clang, make, curl, readelf; the Rust target and llvm-ar ----
packages=()
command -v clang >/dev/null 2>&1 || packages+=(clang)
command -v make >/dev/null 2>&1 || packages+=(make)
command -v curl >/dev/null 2>&1 || packages+=(curl ca-certificates)
command -v readelf >/dev/null 2>&1 || packages+=(binutils)
if [ "${#packages[@]}" -gt 0 ]; then
  apt_install "${packages[@]}"
fi

command -v cargo >/dev/null 2>&1 || die "cargo not found on PATH"
if command -v rustup >/dev/null 2>&1; then
  rustup target add "$target"
  rustup component add llvm-tools
fi
rustc --version
sysroot=$(rustc --print sysroot)
host_triple=$(rustc -vV | sed -n 's/^host: //p')
llvm_ar="$sysroot/lib/rustlib/$host_triple/bin/llvm-ar"
if [ ! -x "$llvm_ar" ]; then
  llvm_ar=$(command -v llvm-ar || true)
  [ -n "$llvm_ar" ] || die "llvm-ar not found: add the rustup component llvm-tools or install llvm"
fi

# ---- musl headers (upstream `make install-headers` needs no configure step when ARCH is given) ----
musl_root="$target_dir/musl-$musl_version"
musl_include="$musl_root/$arch/include"
if [ ! -f "$musl_root/$arch/.complete" ] || [ ! -f "$musl_root/COPYRIGHT" ]; then
  echo "==> installing the musl $musl_version headers for $arch"
  musl_work=$(mktemp -d)
  curl -fsSL --retry 5 --retry-all-errors -o "$musl_work/musl.tar.gz" \
    "https://musl.libc.org/releases/musl-$musl_version.tar.gz"
  echo "$musl_sha256  $musl_work/musl.tar.gz" | sha256sum -c --quiet - ||
    die "musl-$musl_version.tar.gz does not match its pinned SHA-256"
  tar -xzf "$musl_work/musl.tar.gz" -C "$musl_work"
  rm -rf "${musl_root:?}/$arch"
  make -s -C "$musl_work/musl-$musl_version" ARCH="$arch" prefix="$musl_root/$arch" install-headers
  install -m 0644 "$musl_work/musl-$musl_version/COPYRIGHT" "$musl_root/COPYRIGHT"
  touch "$musl_root/$arch/.complete"
  rm -rf "$musl_work"
  musl_work=
fi
if [ ! -f "$musl_include/stdio.h" ] || [ ! -f "$musl_include/bits/alltypes.h" ]; then
  die "the musl headers in $musl_include are incomplete (delete $musl_root and run again)"
fi
bundled_libc="$sysroot/lib/rustlib/$target/lib/self-contained/libc.a"
if [ ! -f "$bundled_libc" ]; then
  warn "no bundled musl at $bundled_libc, so its version cannot be compared with the headers"
elif ! LC_ALL=C grep -aqF -- "$musl_version" "$bundled_libc"; then
  warn "the musl bundled with Rust is not $musl_version: update musl_version and musl_sha256 in this script"
fi

resource_dir=$(clang -print-resource-dir)
for dir in "$musl_include" "$resource_dir/include"; do
  case "$dir" in
    *[[:space:]]*) die "'$dir' contains whitespace, which CFLAGS cannot carry (use a CARGO_TARGET_DIR without spaces)" ;;
  esac
done

# ---- reproducible build metadata (SOURCE_DATE_EPOCH, commit, monotonic build number) ----
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH=$(git log -1 --format=%ct HEAD 2>/dev/null || echo 0)
fi
export SOURCE_DATE_EPOCH
if [ -z "${HZ_BUILD_COMMIT+x}" ]; then
  if head_sha=$(git rev-parse HEAD 2>/dev/null); then
    export HZ_BUILD_COMMIT="$head_sha"
  fi
fi
if [ -z "${HZ_BUILD_NUMBER:-}" ]; then
  base_version=$(awk '/^\[workspace\.package\]/{in_sec=1;next} /^\[/{in_sec=0} in_sec && /^version[[:space:]]*=/{gsub(/"/,"",$3); print $3; exit}' Cargo.toml)
  if [ -n "$base_version" ] && count=$(git rev-list --count "v${base_version}..HEAD" 2>/dev/null); then
    HZ_BUILD_NUMBER="$count"
  else
    HZ_BUILD_NUMBER=0
  fi
fi
export HZ_BUILD_NUMBER
export CARGO_INCREMENTAL=0

# ---- static web export, embedded into hz-server by the embed-web feature ----
if [ "${HZ_SKIP_WEB_EXPORT:-0}" != "1" ]; then
  command -v npm >/dev/null 2>&1 || die "npm not found on PATH (needed for the web export; set HZ_SKIP_WEB_EXPORT=1 to reuse apps/web/out)"
  export NEXT_TELEMETRY_DISABLED=1
  export NEXT_PUBLIC_APP_URL="${NEXT_PUBLIC_APP_URL:-http://localhost:3000}"
  export NEXT_PUBLIC_API_BASE_URL="${NEXT_PUBLIC_API_BASE_URL:-}"
  echo "==> building the static web export"
  npm ci --workspace=apps/web --no-audit --no-fund
  npm run build:export --workspace=apps/web
fi
[ -f apps/web/out/index.html ] || die "apps/web/out/index.html is missing: the web export did not run or failed"

# ---- cross-compilation environment (cargo and the cc crate read these per target) ----
upper=$(echo "$target" | tr 'a-z-' 'A-Z_')
lower=$(echo "$target" | tr '-' '_')
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
export "CARGO_TARGET_${upper}_LINKER=rust-lld"
export "CC_${lower}=clang"
export "AR_${lower}=$llvm_ar"
# -nostdinc keeps the host's glibc headers out; clang's own headers (intrinsics, stdatomic.h) come after musl's.
# -ffile-prefix-map strips host workspace, Cargo home, musl header and clang paths from bundled C objects.
export "CFLAGS_${lower}=--target=${arch}-linux-musl -nostdinc -isystem $musl_include -isystem $resource_dir/include -ffile-prefix-map=$target_dir=/46hz/target -ffile-prefix-map=$repo_root=/46hz -ffile-prefix-map=$cargo_home=/cargo -ffile-prefix-map=$musl_include=/musl/include -ffile-prefix-map=$resource_dir=/clang"
# Unit-separator-delimited CARGO_ENCODED_RUSTFLAGS: strip ELF build-id and remap host paths for reproducible binaries.
us=$'\x1f'
repro_rustflags="-C${us}link-arg=--build-id=none${us}--remap-path-prefix${us}${target_dir}=/46hz/target${us}--remap-path-prefix${us}${repo_root}=/46hz${us}--remap-path-prefix${us}${cargo_home}=/cargo${us}--remap-path-prefix${us}${sysroot}=/rustc"
if [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
  export CARGO_ENCODED_RUSTFLAGS="${repro_rustflags}${us}${CARGO_ENCODED_RUSTFLAGS}"
else
  export CARGO_ENCODED_RUSTFLAGS="${repro_rustflags}"
fi
unset RUSTFLAGS

# ---- binaries (two invocations, like the Dockerfiles, so hz-indexer never inherits hz-server's features) ----
echo "==> cargo build hz-server (embed-web)"
cargo build --release --locked -p hz-server --features embed-web --target "$target"
echo "==> cargo build hz-indexer"
cargo build --release --locked -p hz-indexer --target "$target"

for bin in hz-server hz-indexer; do
  src="$target_dir/$target/release/$bin"
  [ -f "$src" ] || die "expected binary not found: $src"
  install -m 0755 "$src" "$out_dir/$bin"
done
install -m 0644 "$musl_root/COPYRIGHT" "$out_dir/musl-COPYRIGHT"

# ---- each binary must be static and built for the target architecture ----
for bin in hz-server hz-indexer; do
  file="$out_dir/$bin"
  # Captured first: grep -q on a pipe can stop readelf early, which pipefail would report as a failure.
  header=$(readelf -hW "$file")
  segments=$(readelf -lW "$file")
  dynamic=$(readelf -dW "$file" 2>&1 || true)
  grep -q "Machine:.*${elf_machine}" <<<"$header" || die "$bin is not a $elf_machine binary"
  if grep -q 'program interpreter' <<<"$segments"; then
    die "$bin requests a program interpreter, so it is not static"
  fi
  if grep -q '(NEEDED)' <<<"$dynamic"; then
    die "$bin needs shared libraries: $(grep '(NEEDED)' <<<"$dynamic" | sed 's/.*Shared library: //' | tr '\n' ' ')"
  fi
  echo "==> $bin: $elf_machine, static, $(wc -c <"$file") bytes"
done

# ---- smoke test: run what was built ----
runner=()
runnable=0
if [ "$(uname -m)" = "$arch" ]; then
  runnable=1
elif [ "$smoke" != "0" ]; then
  qemu=$(command -v "qemu-$arch-static" || command -v "qemu-$arch" || true)
  if [ -z "$qemu" ] && [ "$smoke" = "1" ]; then
    apt_install qemu-user-static
    qemu=$(command -v "qemu-$arch-static" || command -v "qemu-$arch" || true)
  fi
  if [ -n "$qemu" ]; then
    runner=("$qemu")
    runnable=1
  fi
fi

# A built binary runs as: "${target_cmd[@]}" [NAME=value...] "${runner[@]}" <binary> <args>. env -i passes only
# PATH and the given variables, so no HZ_* setting or AI key of the caller reaches it; env execs the binary (or
# qemu-user), so $! of a background run is the process itself.
target_cmd=(env -i "PATH=$PATH")

free_port() {
  node -e 'const s = require("node:net").createServer(); s.listen(0, "127.0.0.1", () => { console.log(s.address().port); s.close(); });'
}

# Stops the background process started last.
stop_background() {
  kill "$smoke_pid" 2>/dev/null || true
  wait "$smoke_pid" 2>/dev/null || true
  smoke_pid=
}

smoke_test() {
  local how server_version indexer_version server_bin timeout_ms port healthy page public_key keys
  smoke_work=$(mktemp -d)
  how=natively
  if [ "${#runner[@]}" -gt 0 ]; then
    how="under ${runner[0]##*/}"
  fi
  server_version=$("${target_cmd[@]}" "${runner[@]}" "$out_dir/hz-server" --version)
  indexer_version=$("${target_cmd[@]}" "${runner[@]}" "$out_dir/hz-indexer" --version)
  echo "==> smoke test of $server_version and $indexer_version, $how"

  # 1. The end-to-end backend check; it starts and stops the server itself.
  server_bin="$out_dir/hz-server"
  timeout_ms=15000
  if [ "${#runner[@]}" -gt 0 ]; then
    server_bin="$smoke_work/hz-server-under-qemu"
    # shellcheck disable=SC2016 # "$@" belongs to the wrapper
    printf '#!/bin/sh\nexec "%s" "%s" "$@"\n' "${runner[0]}" "$out_dir/hz-server" >"$server_bin"
    chmod 0755 "$server_bin"
    timeout_ms=60000
  fi
  echo "==> smoke test: scripts/verify_backend.ts against this hz-server"
  node scripts/verify_backend.ts --server-bin "$server_bin" --timeout-ms "$timeout_ms"

  # 2. The embedded web UI, and `hz-server healthcheck` as the phone kit and the container HEALTHCHECK use it.
  echo "==> smoke test: hz-server healthcheck and the embedded web UI"
  port=$(free_port)
  mkdir -p "$smoke_work/server"
  "${target_cmd[@]}" HZ_ENV=development "HZ_BIND=127.0.0.1:$port" HZ_SERVER_ID=smoke-test HZ_DB_ENGINE=embedded \
    "HZ_DATABASE_PATH=$smoke_work/server/46hz.db" "HZ_SETTINGS_PATH=$repo_root/settings.toml" \
    "HZ_SETTINGS_OVERRIDE_PATH=$smoke_work/server/settings.override.json" RUST_LOG=warn \
    "${runner[@]}" "$out_dir/hz-server" serve >"$smoke_work/server.log" 2>&1 &
  smoke_pid=$!
  healthy=0
  for _ in $(seq 1 60); do
    if "${target_cmd[@]}" "HZ_BIND=127.0.0.1:$port" "${runner[@]}" "$out_dir/hz-server" healthcheck --timeout-ms 2000 \
      >/dev/null 2>&1; then
      healthy=1
      break
    fi
    kill -0 "$smoke_pid" 2>/dev/null || break
    sleep 1
  done
  if [ "$healthy" -ne 1 ]; then
    cat "$smoke_work/server.log" >&2
    die "hz-server did not become healthy on 127.0.0.1:$port"
  fi
  page=$(curl -fsS --max-time 10 "http://127.0.0.1:$port/")
  stop_background
  grep -qi '<html' <<<"$page" || die "hz-server did not serve the embedded web UI at /"

  # 3. hz-indexer with a fresh signing key and one (unreachable) server.
  echo "==> smoke test: hz-indexer keygen, check-config and a signed directory"
  public_key=$("${target_cmd[@]}" "${runner[@]}" "$out_dir/hz-indexer" keygen "$smoke_work/indexer.pk8" \
    2>"$smoke_work/keygen.log") || {
    cat "$smoke_work/keygen.log" >&2
    die "hz-indexer keygen failed"
  }
  [ -n "$public_key" ] || die "hz-indexer keygen printed no public key"
  port=$(free_port)
  cat >"$smoke_work/servers.toml" <<'EOF'
[[server]]
id = "smoke-test"
url = "http://127.0.0.1:9"
region = "KR"

[server.name]
ko_KR = "smoke test"
EOF
  cat >"$smoke_work/indexer.toml" <<EOF
name = "46hz-smoke-test"
bind = "127.0.0.1:$port"
servers_file = "$smoke_work/servers.toml"
probe_interval_seconds = 1
probe_timeout_ms = 500
degraded_latency_ms = 250
signing_key_file = "$smoke_work/indexer.pk8"
EOF
  "${target_cmd[@]}" "${runner[@]}" "$out_dir/hz-indexer" --config "$smoke_work/indexer.toml" check-config
  "${target_cmd[@]}" HZ_INDEXER_LOG=warn "${runner[@]}" "$out_dir/hz-indexer" --config "$smoke_work/indexer.toml" serve \
    >"$smoke_work/indexer.log" 2>&1 &
  smoke_pid=$!
  # /api/v1/health answers 503 until the first probe round has produced a directory.
  healthy=0
  for _ in $(seq 1 60); do
    if curl -fsS --max-time 2 -o /dev/null "http://127.0.0.1:$port/api/v1/health" 2>/dev/null; then
      healthy=1
      break
    fi
    kill -0 "$smoke_pid" 2>/dev/null || break
    sleep 1
  done
  if [ "$healthy" -ne 1 ]; then
    cat "$smoke_work/indexer.log" >&2
    die "hz-indexer did not become ready on 127.0.0.1:$port"
  fi
  curl -fsS --max-time 10 -D "$smoke_work/servers.headers" -o "$smoke_work/servers.json" \
    "http://127.0.0.1:$port/api/v1/servers"
  keys=$(curl -fsS --max-time 10 "http://127.0.0.1:$port/api/v1/keys")
  stop_background
  grep -q '"smoke-test"' "$smoke_work/servers.json" ||
    die "hz-indexer did not list the test server: $(cat "$smoke_work/servers.json")"
  grep -qi '^x-hz-signature:' "$smoke_work/servers.headers" || die "hz-indexer did not sign its directory"
  grep -qF -- "$public_key" <<<"$keys" || die "hz-indexer does not publish the key it signs with: $keys"
  echo "==> smoke test passed"
}

if [ "$smoke" = "0" ]; then
  echo "==> smoke test skipped (HZ_SMOKE_TEST=0)"
elif [ "$runnable" -eq 1 ] && command -v node >/dev/null 2>&1; then
  smoke_test
elif [ "$smoke" = "1" ]; then
  die "the smoke test needs node and either an $arch host or qemu-user"
else
  warn "smoke test skipped: it needs node and either an $arch host or qemu-user (HZ_SMOKE_TEST=1 makes this an error)"
fi

ls -l "$out_dir"

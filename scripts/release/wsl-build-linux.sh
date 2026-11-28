#!/usr/bin/env bash
# Builds the release's Linux binaries (hz-server with the embedded web UI, hz-indexer) for x86_64 and aarch64 musl the
# way .github/workflows/release.yml does, inside WSL2, from a fresh clone of the Windows checkout at one commit.
# Each target is built, checked static and smoke-tested by scripts/ci/build-linux-binaries.sh (HZ_SMOKE_TEST=1;
# the foreign architecture runs under qemu-user).
#
# Usage (from PowerShell; see the 46hz-release skill):
#   wsl.exe -d <distro> -u root --exec bash -lc 'bash /mnt/c/Users/<you>/46Hz/scripts/release/wsl-build-linux.sh /mnt/c/Users/<you>/46Hz <ref>'
#
#   $1  the Windows checkout as seen from WSL (required)
#   $2  commit or tag to build (default HEAD)
#   $3  output root (default /root/release-out): binaries go to <out>/bin-<arch>
#   $4  clone directory (default /root/46Hz-release; deleted and re-cloned)
set -euo pipefail
repo=${1:?usage: wsl-build-linux.sh <checkout-in-wsl> [ref] [out-root] [clone-dir]}
ref=${2:-HEAD}
out_root=${3:-/root/release-out}
src=${4:-/root/46Hz-release}
export PATH="$HOME/.cargo/bin:$PATH"
rm -rf "$src"
git clone -q --no-hardlinks "$repo" "$src"
cd "$src"
git checkout -q "$ref"
echo "== building $(git rev-parse --short HEAD) $(git log -1 --format=%s)"
# Build caches outside the clone, so a rebuild from a new clone reuses them.
export CARGO_TARGET_DIR=/root/cargo-target
rm -rf "$out_root"
mkdir -p "$out_root"
for target in aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  arch=${target%%-*}
  echo "== $target"
  start=$(date +%s)
  HZ_SMOKE_TEST=1 bash scripts/ci/build-linux-binaries.sh "$target" "$out_root/bin-$arch"
  echo "== $target done in $(( $(date +%s) - start )) s"
done
ls -l "$out_root"/bin-*

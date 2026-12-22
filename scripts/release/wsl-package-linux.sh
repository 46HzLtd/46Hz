#!/usr/bin/env bash
# Packages the binaries wsl-build-linux.sh made into 46hz-<tag>-linux-<arch>.tar.gz exactly like release.yml's
# Package step (same file list, root-owned, sorted), from the same clone, and prints their SHA-256.
#
#   $1  tag, e.g. v1.0.1 (required)
#   $2  output root used by wsl-build-linux.sh (default /root/release-out): archives go to <out>/dist
#   $3  clone directory used by wsl-build-linux.sh (default /root/46Hz-release)
set -euo pipefail
tag=${1:?usage: wsl-package-linux.sh <tag> [out-root] [clone-dir]}
out_root=${2:-/root/release-out}
src=${3:-/root/46Hz-release}
cd "$src"
echo "== packaging $(git rev-parse --short HEAD) as $tag"
SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct HEAD)}
export SOURCE_DATE_EPOCH
rm -rf "$out_root/stage" "$out_root/dist"
mkdir -p "$out_root/dist"
for arch in x86_64 aarch64; do
  name="46hz-${tag}-linux-${arch}"
  stage="$out_root/stage/$name"
  bin="$out_root/bin-$arch"
  mkdir -p "$stage"
  install -m 0755 -t "$stage" "$bin/hz-server" "$bin/hz-indexer"
  cp LICENSE THIRD_PARTY_NOTICES.md settings.toml indexer.example.toml servers.example.toml \
    "$bin/musl-COPYRIGHT" apps/web/fonts/OFL-ResourceHanRounded.txt "$stage/"
  cp apps/web/fonts/LICENSE.txt "$stage/NAVER-FONTS-LICENSE.txt"
  tar --format=gnu --owner=0 --group=0 --numeric-owner --sort=name --mtime="@${SOURCE_DATE_EPOCH}" \
    -C "$out_root/stage" -cf - "$name" | gzip -9n > "$out_root/dist/${name}.tar.gz"
  tar -tzvf "$out_root/dist/${name}.tar.gz"
done
cd "$out_root/dist"
sha256sum -- *.tar.gz

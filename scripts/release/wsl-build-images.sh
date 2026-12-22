#!/usr/bin/env bash
# Builds the three release images (server, web, indexer) for linux/amd64 and linux/arm64 the way release.yml does,
# WITHOUT pushing (cache-only output), from the clone wsl-build-linux.sh made; then loads the arm64 server image
# once to check its user, entrypoint, healthcheck and the licence files it carries.
#
#   $1  version label for org.opencontainers.image.version (required, e.g. 1.0.1)
#   $2  clone directory (default /root/46Hz-release)
set -euo pipefail
version=${1:?usage: wsl-build-images.sh <version> [clone-dir]}
src=${2:-/root/46Hz-release}
cd "$src"
echo "== images from $(git rev-parse --short HEAD)"
base_ver=$(awk '/^\[workspace\.package\]/{in_sec=1;next} /^\[/{in_sec=0} in_sec && /^version[[:space:]]*=/{gsub(/"/,"",$3); print $3; exit}' Cargo.toml)
build_number=$(git rev-list --count "v${base_ver}..HEAD" 2>/dev/null || echo 0)
source_epoch=$(git log -1 --format=%ct HEAD 2>/dev/null || echo 0)
docker buildx inspect hz46 >/dev/null 2>&1 || docker buildx create --name hz46 --driver docker-container >/dev/null
docker buildx use hz46
docker buildx inspect --bootstrap >/dev/null
for spec in "server docker/Dockerfile.server server" "web docker/Dockerfile.web runner" "indexer docker/Dockerfile.indexer runtime"; do
  set -- $spec
  name=$1 file=$2 target=$3
  echo "== 46hz-$name ($file, target $target)"
  start=$(date +%s)
  docker buildx build --progress=plain --platform linux/amd64,linux/arm64 -f "$file" --target "$target" \
    --label "org.opencontainers.image.version=$version" \
    --build-arg "HZ_BUILD_COMMIT=$(git rev-parse HEAD)" \
    --build-arg "HZ_BUILD_NUMBER=$build_number" \
    --build-arg "SOURCE_DATE_EPOCH=$source_epoch" \
    --output type=cacheonly . > "/root/image-$name.log" 2>&1 \
    || { echo "== 46hz-$name FAILED"; tail -40 "/root/image-$name.log"; exit 1; }
  echo "== 46hz-$name built in $(( $(date +%s) - start )) s"
done
docker buildx build --platform linux/arm64 -f docker/Dockerfile.server --target server \
  --build-arg "HZ_BUILD_COMMIT=$(git rev-parse HEAD)" \
  --build-arg "HZ_BUILD_NUMBER=$build_number" \
  --build-arg "SOURCE_DATE_EPOCH=$source_epoch" \
  --load -t hz46-server:check . > /root/image-load.log 2>&1
docker image inspect hz46-server:check --format 'user={{.Config.User}} entrypoint={{.Config.Entrypoint}} cmd={{.Config.Cmd}} healthcheck={{.Config.Healthcheck}} size={{.Size}}'
# The image has no shell: copy the licence directory out of a created (never started) container.
cid=$(docker create hz46-server:check)
rm -rf /root/image-doc && docker cp "$cid:/usr/share/doc/46hz" /root/image-doc >/dev/null
docker rm "$cid" >/dev/null
for f in LICENSE THIRD_PARTY_NOTICES.md NAVER-FONTS-LICENSE.txt OFL-ResourceHanRounded.txt; do
  [ -s "/root/image-doc/$f" ] || { echo "== missing $f in the server image"; exit 1; }
done
echo "== the server image carries every licence file"

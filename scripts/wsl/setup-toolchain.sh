#!/usr/bin/env bash
# One-time (re-runnable) toolchain for building and checking 46Hz for Linux inside WSL2, as root:
#   - compilers and tools: build-essential, clang, lld, git, curl, jq, xz, unzip
#   - Docker Engine with buildx and compose (systemd service), for the image builds and the compose check
#   - qemu-user with binfmt registration, so the foreign-architecture musl binaries can be smoke-tested
#   - Node.js (latest release of the major in NODE_MAJOR, official tarball, SHA-256 checked)
#   - Rust stable (rustup, minimal profile) with both musl targets, llvm-tools and cargo-mutants
# The release scripts (scripts/release/wsl-*.sh) and the WSL CI runner (scripts/wsl/setup-ci-runner.sh) need it.
#
# Usage (from PowerShell; pick the distro with `wsl -l -v`):
#   wsl.exe -d <distro> -u root --exec bash /mnt/c/Users/<you>/46Hz/scripts/wsl/setup-toolchain.sh
#
#   NODE_MAJOR   Node.js major version (default 26, as .github/workflows/ci.yml NODE_VERSION)
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "run as root (wsl.exe -u root)"; exit 1; }
export DEBIAN_FRONTEND=noninteractive
NODE_MAJOR=${NODE_MAJOR:-26}

# A real package with an installation candidate (a virtual name such as qemu-user-static on 26.04 has none).
# The output is captured first: with pipefail, `apt-cache | grep -q` fails when grep exits before apt-cache is done.
has_package() {
  local policy
  policy=$(apt-cache policy "$1" 2>/dev/null) || return 1
  grep -q 'Candidate: [^(]' <<<"$policy"
}

echo "== apt packages"
apt-get update -q
apt-get install -y -q build-essential clang lld make curl ca-certificates binutils git pkg-config xz-utils unzip jq
# qemu-user-static became qemu-user + qemu-user-binfmt in newer releases.
if has_package qemu-user-static; then
  apt-get install -y -q qemu-user-static binfmt-support
else
  apt-get install -y -q qemu-user qemu-user-binfmt
fi
docker_packages=(docker.io)
for optional in docker-buildx docker-compose-v2; do
  if has_package "$optional"; then docker_packages+=("$optional"); else echo "   (no package $optional)"; fi
done
apt-get install -y -q "${docker_packages[@]}"
systemctl enable --now docker

echo "== Node.js $NODE_MAJOR (official tarball, SHA-256 checked)"
case "$(uname -m)" in
  aarch64) node_arch=arm64 ;;
  x86_64) node_arch=x64 ;;
  *) echo "unsupported architecture $(uname -m)"; exit 1 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
base="https://nodejs.org/dist/latest-v${NODE_MAJOR}.x"
curl -fsSL "$base/SHASUMS256.txt" -o "$tmp/SHASUMS256.txt"
node_file=$(grep -oE "node-v[0-9.]+-linux-${node_arch}\.tar\.xz" "$tmp/SHASUMS256.txt" | head -1)
[ -n "$node_file" ] || { echo "no linux-${node_arch} tarball listed at $base"; exit 1; }
wanted=${node_file#node-}; wanted=${wanted%%-linux-*}
if [ "$(node --version 2>/dev/null || true)" = "$wanted" ] && [ -x /opt/node/bin/node ]; then
  echo "   $wanted is already installed"
else
  curl -fsSL "$base/$node_file" -o "$tmp/$node_file"
  (cd "$tmp" && grep " ${node_file}\$" SHASUMS256.txt | sha256sum -c -)
  rm -rf /opt/node && mkdir -p /opt/node
  tar -xJf "$tmp/$node_file" -C /opt/node --strip-components=1
  for tool in node npm npx; do ln -sf "/opt/node/bin/$tool" "/usr/local/bin/$tool"; done
fi

echo "== Rust stable (rustup) with the musl targets and llvm-tools"
if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
  curl -fsSL https://sh.rustup.rs -o "$tmp/rustup-init.sh"
  sh "$tmp/rustup-init.sh" -y --profile minimal --default-toolchain stable
fi
"$HOME/.cargo/bin/rustup" toolchain install stable --profile minimal
"$HOME/.cargo/bin/rustup" default stable
"$HOME/.cargo/bin/rustup" target add aarch64-unknown-linux-musl x86_64-unknown-linux-musl
"$HOME/.cargo/bin/rustup" component add llvm-tools
"$HOME/.cargo/bin/cargo" install cargo-mutants --locked
# Non-login shells (wsl.exe --exec, the CI runner) find cargo, rustc and cargo-mutants too.
for tool in cargo rustc rustup cargo-mutants; do ln -sf "$HOME/.cargo/bin/$tool" "/usr/local/bin/$tool"; done

echo "== versions"
echo "arch    $(uname -m)"
echo "node    $(node --version)   npm $(npm --version)"
echo "rustc   $(rustc --version)"
echo "targets $(rustup target list --installed | tr '\n' ' ')"
echo "clang   $(clang --version | head -1)"
echo "docker  $(docker version --format '{{.Server.Version}}')   buildx $(docker buildx version 2>/dev/null | head -1)"
echo "compose $(docker compose version 2>/dev/null | head -1 || echo 'not installed')"
foreign=$([ "$(uname -m)" = aarch64 ] && echo x86_64 || echo aarch64)
if ls /proc/sys/fs/binfmt_misc/ 2>/dev/null | grep -qi "$foreign"; then
  echo "binfmt  qemu-$foreign registered"
else
  echo "binfmt  NO qemu-$foreign entry: the foreign-architecture smoke test will fail"; exit 1
fi

#!/usr/bin/env bash
# Installs and registers a GitHub Actions runner inside WSL2 for the Linux jobs of this repository's CI (Docker
# images, the compose check, the static Linux binaries), which otherwise need GitHub-hosted Linux runners.
# Run scripts/wsl/setup-toolchain.sh first. The runner runs as root inside the distro (a single-purpose WSL
# instance; RUNNER_ALLOW_RUNASROOT), in /root/actions-runner, and is started from Windows so that WSL stays up
# (scripts/wsl/README.md).
#
# Usage (from PowerShell; the registration token is short-lived and comes from
# `gh api -X POST repos/<owner>/<repo>/actions/runners/registration-token --jq .token`; pass it through the
# environment, never on a command line that is logged):
#   $env:HZ_RUNNER_TOKEN = <token>; $env:WSLENV = 'HZ_RUNNER_TOKEN'
#   wsl.exe -d <distro> -u root --exec bash /mnt/c/.../scripts/wsl/setup-ci-runner.sh <owner>/<repo> <version> <sha256>
#
#   $1  repository as <owner>/<repo> (a private copy: never register a runner on a public repository)
#   $2  runner version without the v, e.g. 2.338.2 (github.com/actions/runner/releases)
#   $3  SHA-256 of actions-runner-linux-<arch>-<version>.tar.gz from that release's notes
#   HZ_RUNNER_TOKEN   registration token (required unless the runner is already configured)
#   HZ_RUNNER_NAME    runner name (default <hostname>-WSL)
#   HZ_RUNNER_LABEL   extra label the workflows select (default hz46-wsl-<arch>)
set -euo pipefail
[ "$(id -u)" = 0 ] || { echo "run as root (wsl.exe -u root)"; exit 1; }
repo=${1:?usage: setup-ci-runner.sh <owner>/<repo> <version> <sha256>}
version=${2:?runner version, e.g. 2.338.2}
sha256=${3:?SHA-256 of the runner tarball}
case "$(uname -m)" in
  aarch64) arch=arm64 ;;
  x86_64) arch=x64 ;;
  *) echo "unsupported architecture $(uname -m)"; exit 1 ;;
esac
name=${HZ_RUNNER_NAME:-$(hostname | tr '[:lower:]' '[:upper:]')-WSL}
label=${HZ_RUNNER_LABEL:-hz46-wsl-$arch}
dir=/root/actions-runner
export RUNNER_ALLOW_RUNASROOT=1

mkdir -p "$dir"
cd "$dir"
if [ ! -x ./config.sh ] || [ "$(cat .hz46-runner-version 2>/dev/null)" != "$version" ]; then
  file="actions-runner-linux-${arch}-${version}.tar.gz"
  echo "== downloading $file"
  curl -fsSL -o "/tmp/$file" "https://github.com/actions/runner/releases/download/v${version}/${file}"
  echo "${sha256}  /tmp/$file" | sha256sum -c -
  tar -xzf "/tmp/$file" -C "$dir"
  rm -f "/tmp/$file"
  echo "$version" > .hz46-runner-version
fi

echo "== runner dependencies"
# The runner's own script knows the usual Debian/Ubuntu package names; a release it does not know yet still has
# them under newer names, so its failure is not fatal as long as the runner starts (checked below).
./bin/installdependencies.sh >/tmp/hz46-runner-deps.log 2>&1 || {
  echo "   installdependencies.sh failed (see /tmp/hz46-runner-deps.log); installing the libraries by name"
  DEBIAN_FRONTEND=noninteractive apt-get install -y -q libkrb5-3 zlib1g libssl3t64 2>/dev/null || true
  DEBIAN_FRONTEND=noninteractive apt-get install -y -q "$(apt-cache search --names-only '^libicu[0-9]+$' | sort -V | tail -1 | cut -d' ' -f1)"
}

if [ -f .runner ]; then
  echo "== already configured: $(jq -r '.agentName' .runner 2>/dev/null || echo '?')"
else
  [ -n "${HZ_RUNNER_TOKEN:-}" ] || { echo "HZ_RUNNER_TOKEN is not set"; exit 1; }
  echo "== registering $name (label $label) for $repo"
  ./config.sh --unattended --replace --url "https://github.com/$repo" --token "$HZ_RUNNER_TOKEN" \
    --name "$name" --labels "$label" --work _work >/tmp/hz46-runner-config.log 2>&1 \
    || { sed -e 's/--token [^ ]*/--token <hidden>/' /tmp/hz46-runner-config.log | tail -20; exit 1; }
fi
./bin/Runner.Listener --version
echo "== ready: start it from Windows with scripts/wsl/start-ci-runner.cmd"

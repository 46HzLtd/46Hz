#!/usr/bin/env bash
# Mutation tests for one crate, inside WSL2 (cargo-mutants does not build for the Windows on Arm gnullvm target):
# every mutant is a small change to the crate's code, and a mutant the tests do not notice ("missed") marks code the
# tests do not really check. Runs from a fresh clone of the Windows checkout at one commit, so uncommitted work and
# the Windows build folders are left alone. Slow (tens of minutes): an on-demand check, not a commit gate.
#
# Usage (from PowerShell; see scripts/wsl/README.md):
#   wsl.exe -d <distro> -u root --exec bash -lc 'bash /mnt/c/Users/<you>/46Hz/scripts/wsl/run-mutants.sh /mnt/c/Users/<you>/46Hz hz-seal'
#
#   $1  the Windows checkout as seen from WSL (required)
#   $2  the crate to mutate (required), for example hz-seal
#   $3  commit or tag (default HEAD)
#   $4  extra cargo-mutants arguments in one string (optional), for example '--file crates/hz-seal/src/origin.rs'
# Results: /root/mutants/<crate>/mutants.out (missed.txt, caught.txt, timeout.txt, unviable.txt, outcomes.json).
set -euo pipefail
repo=${1:?usage: run-mutants.sh <checkout-in-wsl> <crate> [ref] [extra cargo-mutants args]}
crate=${2:?the crate to mutate, for example hz-seal}
ref=${3:-HEAD}
extra=${4:-}
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo-mutants >/dev/null || { echo "cargo-mutants is not installed: cargo install cargo-mutants --locked" >&2; exit 2; }
src=/root/46Hz-mutants
out=/root/mutants/$crate
rm -rf "$src" "$out"
mkdir -p "$out/tmp"
# Keep cargo-mutants scratch directories off the small WSL /tmp tmpfs and omit debuginfo to bound disk/RAM use.
export TMPDIR="$out/tmp"
export CARGO_PROFILE_TEST_DEBUG=0
export CARGO_PROFILE_DEV_DEBUG=0
git clone -q --no-hardlinks "$repo" "$src"
cd "$src"
git checkout -q "$ref"
echo "== mutating $crate at $(git rev-parse --short HEAD)"
# cargo-mutants exits 2 when mutants were missed and 3 on timeouts: report, do not hide the summary.
status=0
# shellcheck disable=SC2086
cargo mutants --package "$crate" --jobs 2 --timeout-multiplier 3 --output "$out" $extra || status=$?
echo "== cargo-mutants exit $status"
for kind in missed timeout; do
  if [ -s "$out/mutants.out/$kind.txt" ]; then
    echo "== $kind: $(wc -l < "$out/mutants.out/$kind.txt")"
    cat "$out/mutants.out/$kind.txt"
  fi
done
exit "$status"

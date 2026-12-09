#!/bin/bash
# LucinaNet Linux x86_64 desktop build on an old-glibc base (LN-C068). Run on nezopt, as the build user (not root).
#   tools/release/build-linux-desktop.sh [OUT_DIR]      default OUT_DIR=$HOME/scratch/lucinanet/public-release/linux-build
# Builds `cargo build --release -p lucinanet-servo --features desktop,media` inside Debian 12 (glibc 2.36), offline.
# Mounts: source export (read-only, git archive of HEAD), ~/.cargo/registry and ~/.cargo/git (read-only), each local fork repo the
# Cargo.lock names (read-only, same absolute path), and ONE writable bind: OUT_DIR/target. Never --privileged, never a home bind.
#
# RELEASE PRECONDITION (LN-C111, comment only — this script does not run it): before the binary this builds is pushed
# publicly or installed, the nightly zero-network result for this commit must be GREEN:
#   tests/zero-network/release-check.sh "$HOME/scratch/lucinanet/nightly/zero-network.log" <commit>   # must exit 0
# A red or stale nightly blocks the push and the install. See docs/release-checklist.md.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/../.." && pwd)
# shellcheck source=tools/release/harness-guard.sh
. "$REPO/tools/release/harness-guard.sh"
# LN-C116: the shipped binary never has the `harness` feature. `--verify-binary <file>` runs only the refusal on a file.
FEATURES=desktop,media
refuse_harness_features build-linux-desktop "$FEATURES"
if [ "${1:-}" = --verify-binary ]; then refuse_harness_binary build-linux-desktop "${2:?--verify-binary needs a file}"; echo "build-linux-desktop: $2 is not a harness build"; exit 0; fi
OUT=${1:-$HOME/scratch/lucinanet/public-release/linux-build}
IMG=lucinanet-linux-desktop-build:debian12
SRC=$OUT/src
mkdir -p "$OUT/target" "$OUT/tmp" "$SRC"
if [ -z "$(ls -A "$SRC")" ]; then git -C "$REPO" archive HEAD | tar -x -C "$SRC"; fi
docker build -f "$REPO/tools/release/Dockerfile.linux-desktop" -t "$IMG" "$OUT/tmp"
# The fork repos the lock names, plus LucinaNet-fonts-rs and LucinaNet-swgl: the Servo fork reaches them by absolute path deps.
forks=$( { grep -o "git+file://[^?#\"]*" "$SRC/Cargo.lock" | sed "s|git+file://||"; printf '%s\n' /home/nez/Projects/Lucina/LucinaNet-fonts-rs /home/nez/Projects/Lucina/LucinaNet-swgl; } | sort -u)
binds=()
for f in $forks; do binds+=(-v "$f:$f:ro"); done
time docker run --rm --user "$(id -u):$(id -g)" \
  -v "$SRC:/src:ro" \
  -v "$HOME/.cargo/registry:$HOME/.cargo/registry:ro" -v "$HOME/.cargo/git:$HOME/.cargo/git:ro" \
  "${binds[@]}" \
  -v "$OUT/target:/target" \
  -e CARGO_HOME="$HOME/.cargo" -e CARGO_TARGET_DIR=/target -e RUSTUP_HOME=/opt/rustup -e HOME=/target/home \
  -e CC=clang -e CXX=clang++ -e PYTHON3=python3 -e CARGO_NET_OFFLINE=true \
  -w /src "$IMG" \
  cargo build --release --offline --locked -j "${JOBS:-6}" -p lucinanet-servo --features "$FEATURES"
refuse_harness_binary build-linux-desktop "$OUT/target/release/lucinanet-servo"
objdump -T "$OUT/target/release/lucinanet-servo" | grep GLIBC_ | sed "s/.*\(GLIBC_[0-9.]*\).*/\1/" | sort -Vu | tail -1

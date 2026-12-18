#!/bin/bash
# LucinaNet for the build host's desktop: x86_64, desktop window and media. PROFILE=probe (default) or juno.
# Full speed (owner 2026-12-15): no nice, -j 12 (every thread), cargo goes through the sccache rustc-wrapper in ~/.cargo/config.toml.
# A new worktree starts warm with: cargo-seed-target /home/user/scratch/lucinanet/target <its target dir>
[ -n "$LUCINANET_BUILD_LOCKED" ] || { exec 9>/tmp/lucinanet-servo-build.lock; flock 9; }
cd /home/user/Projects/Lucina/LucinaNet
export CARGO_TARGET_DIR=/home/user/scratch/lucinanet/target PYTHON3=python3 CC=clang CXX=clang++
# `media` installs crates/lucinanet-media as Servo's media backend: without it servo-media runs its
# dummy and a page says it cannot play the video. Same features as the Mac build, docs/mac-tree.md.
cargo build -j 12 --profile ${PROFILE:-probe} -p lucinanet-servo --features desktop,media

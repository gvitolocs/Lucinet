#!/bin/sh
# Puts the pinned Servo with our patches where crates/lucinanet expects it (outside this tree: Cargo would make it a workspace member).
# Run from the repo root. `servo/` is a gitignored clone with branch `lucinanet`; patches/servo is its export.
set -eu
pin=$(cat docs/servo-pin)
shared=/home/user/Projects/Lucina/LucinaNet-servo
if [ ! -d "$shared/.git" ]; then
  git init -q "$shared"
  git -C "$shared" remote add origin https://github.com/servo/servo.git
  git -C "$shared" fetch -q --depth 1 origin "$pin"
  git -C "$shared" checkout -q -b lucinanet FETCH_HEAD
  git -C "$shared" am -q "$PWD"/patches/servo/*.patch
fi

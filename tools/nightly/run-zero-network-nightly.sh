#!/usr/bin/env bash
# LN-C115: the LucinaNet nightly on nezopt - pinned main, built, then the zero-network test.
#
# This is the job the user-level timer lucinanet-zero-network.timer fires daily at 03:30 UTC. It is the
# scheduler entry LN-C111 left to the coordinator: one nightly run of
#     tests/zero-network/run.sh all --record $HOME/scratch/lucinanet/nightly/zero-network.log
# against the Linux desktop binary the nightly builds itself, so that
#     tests/zero-network/release-check.sh <log> <commit>
# has something to read and the release checklist (docs/release-checklist.md step 2) is enforceable.
#
# what one run does
#   1 gate  host load: 1-minute load above LOAD_MAX (default 30) -> append a SKIPPED line, exit 0.
#           The unit must not be failed by a busy host, and a SKIPPED night reads as not-PASS to
#           release-check.sh, so a skipped night blocks a release exactly like a red one.
#   2 prune  throwaway worktrees in $ROOT/work older than KEEP_DAYS nights (default 3), then gate on
#           free disk below FREE_MIN GiB (default 60, the bq long-job floor) -> SKIPPED, exit 0.
#           Pruning first means the space a stale worktree held is space this night can build with.
#   3 worktree: a throwaway, detached, clean worktree of the pinned main commit under
#           $ROOT/work/<sha> (created and removed by this script; the main checkout is never touched).
#   4 build: the desktop binary exactly as tests/zero-network/README.md says the nightly obtains it -
#           flock "$BUILD_LOCK" bq run --class long -- env JOBS=4 tools/release/build-linux-desktop.sh "$BUILD_OUT"
#           (env because bq execs its command instead of running a shell, so a bare "JOBS=4" prefix
#           would be taken for the program name; the README writes the same recipe in shell form).
#           Debian 12, --release --offline --locked -p lucinanet-servo --features desktop,media.
#           $BUILD_OUT/target is the cargo cache and is kept; $BUILD_OUT/src is the git-archive export
#           the build script only re-creates when empty, so it is cleared first: a stale export would
#           build yesterday's source.
#   5 seeder: cargo build --offline --locked -p lucinanet-historydb --example seed-profile into
#           $SEEDER_TARGET (kept, outside the worktree, so the worktree stays pristine and its removal
#           never takes a cargo target dir with it). run.sh gets it as LN_SEED_BIN.
#   6 test: tests/zero-network/run.sh all --record "$LOG"  (~2.5 min; the build above is ~10 min cold)
#   7 verify the record: exit 0 only when the NEWEST line is a PASS for this commit. run.sh's exit code
#           alone is not enough - an unwritten or mismatched line is an ERROR night, never a green unit.
#   8 cleanup, on every exit path: remove the throwaway worktree. The two cargo caches ($BUILD_OUT/target
#           and $SEEDER_TARGET) are kept for the next night and are never deleted by file age.
#
# record lines: PASS/FAIL/ERROR lines come from run.sh itself (its format, commit=, binary=, cases=).
# This script only appends the two lines run.sh cannot know about, in the same shape:
#   <UTC ISO> SKIPPED commit=<sha|unknown> binary=none cases=none reason=<why>      (exit 0)
#   <UTC ISO> ERROR   commit=<sha|unknown> binary=<sha16|none> cases=none reason=<why>  (exit 1)
# Nothing here ever writes a PASS line: a PASS is run.sh's to record or not to record.
#
# hygiene: TMPDIR=$HOME/scratch/tmp for everything this job makes; the only /tmp artifact is the build
# lock file $BUILD_LOCK (the host-wide name the RC recipe already uses, so manual builds are excluded
# too) plus the X socket Xvfb creates inside run.sh. No root, no network, no fetch: the pinned commit is
# the current value of main in $MAIN_REPO (origin/main if that remote ref exists).
#
# usage: run-zero-network-nightly.sh            (normally only systemd runs it)
# env hooks for tools/nightly/test-nightly.sh (leave unset in production): LUCINANET_NIGHTLY_REPO,
# _ROOT, _BQ, _BUILD_LOCK, _TMPDIR, _REF, _LOAD, _LOAD_MAX, _FREE_GIB, _FREE_MIN_GIB, _WORKTREE_KEEP_DAYS.
set -u

HOME_DIR=${HOME:?HOME must be set}
MAIN_REPO=${LUCINANET_NIGHTLY_REPO:-$HOME_DIR/Projects/Lucina/LucinaNet}
ROOT=${LUCINANET_NIGHTLY_ROOT:-$HOME_DIR/scratch/lucinanet/nightly}
BQ=${LUCINANET_NIGHTLY_BQ:-$HOME_DIR/.local/bin/bq}
BUILD_LOCK=${LUCINANET_NIGHTLY_BUILD_LOCK:-/tmp/lucinanet-servo-build.lock}
TMPD=${LUCINANET_NIGHTLY_TMPDIR:-$HOME_DIR/scratch/tmp}
LOAD_MAX=${LUCINANET_NIGHTLY_LOAD_MAX:-30}
FREE_MIN=${LUCINANET_NIGHTLY_FREE_MIN_GIB:-60}
KEEP_DAYS=${LUCINANET_NIGHTLY_WORKTREE_KEEP_DAYS:-3}
REF=${LUCINANET_NIGHTLY_REF:-}

WORK_ROOT=$ROOT/work
BUILD_OUT=$ROOT/build
SEEDER_TARGET=$ROOT/seeder-target
LOG=$ROOT/zero-network.log
BUILD_LOG=$ROOT/build.log

SHA=""
BINSHA=none
WT=""
WT_ADDED=0

export TMPDIR=$TMPD
mkdir -p "$TMPD" "$ROOT" "$WORK_ROOT" || exit 1

say() { printf '%s\n' "$*"; }
utc() { date -u +%Y-%m-%dT%H:%M:%SZ; }

# append_record <SKIPPED|ERROR> <reason> - the two lines run.sh cannot write. Reasons are kept
# space-free so the record stays one greppable line per run.
append_record() {
  local status=$1 reason=$2
  mkdir -p "$(dirname "$LOG")" 2>/dev/null || true
  printf '%s %s commit=%s binary=%s cases=none reason=%s\n' \
    "$(utc)" "$status" "${SHA:-unknown}" "$BINSHA" "$reason" >>"$LOG" \
    || say "nightly: WARN could not write the record $LOG"
}

# bail <reason>: an abort. ERROR in the record, non-zero exit, so `systemctl --user status` shows failed.
bail() {
  say "nightly: ERROR $1"
  append_record ERROR "$1"
  exit 1
}

remove_worktree() {
  local path=$1
  # never --force: a worktree this job left pristine removes cleanly, and one holding untracked files
  # (a hand-run cargo target dir) is not ours to delete.
  if git -C "$MAIN_REPO" worktree remove "$path" 2>&1; then
    say "nightly: removed the worktree $path"
  else
    say "nightly: WARN left $path in place - it holds files this job did not create (refusing to delete a possible cargo target dir); clean it with 'git -C $MAIN_REPO worktree remove --force $path'"
  fi
}

cleanup() {
  # only a worktree this run actually added; a half-created directory is the next night's leftover case
  if [ "$WT_ADDED" = 1 ] && [ -d "$WT" ]; then
    remove_worktree "$WT"
  fi
}
trap cleanup EXIT

# ---- 1 the load gate ------------------------------------------------------------------------------
load1=${LUCINANET_NIGHTLY_LOAD:-$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo 0)}
if awk -v l="$load1" -v m="$LOAD_MAX" 'BEGIN { exit !(l + 0 > m + 0) }'; then
  say "nightly: SKIPPED - 1-minute load $load1 is above the $LOAD_MAX ceiling"
  append_record SKIPPED "load1=$load1>$LOAD_MAX"
  exit 0
fi

# ---- 2 prune the older throwaway worktrees, then the disk floor --------------------------------
# pruning first matters: the space a 3-night-old worktree held is space this night can build with.
prune_worktrees() {
  local nowf keep d age
  nowf=$(date +%s)
  keep=$(( KEEP_DAYS * 86400 ))
  for d in "$WORK_ROOT"/*; do
    [ -d "$d" ] || continue
    age=$(stat -c %Y "$d" 2>/dev/null || echo "$nowf")
    [ $(( nowf - age )) -gt "$keep" ] || continue
    say "nightly: pruning the worktree $d ($(( (nowf - age) / 86400 )) days old)"
    remove_worktree "$d"
  done
  git -C "$MAIN_REPO" worktree prune || true
}
prune_worktrees

free_gib=${LUCINANET_NIGHTLY_FREE_GIB:-$(df -P --block-size=1 "$ROOT" 2>/dev/null | awk 'NR == 2 { print int($4 / 1073741824) }')}
[ -n "$free_gib" ] || bail "cannot-read-free-disk"
say "nightly: pinned main in $MAIN_REPO, host has ${free_gib} GiB free (floor ${FREE_MIN} GiB), load1 $load1"
if [ "$free_gib" -lt "$FREE_MIN" ]; then
  say "nightly: SKIPPED - ${free_gib} GiB free is below the ${FREE_MIN} GiB build floor"
  append_record SKIPPED "free-disk=${free_gib}GiB<${FREE_MIN}GiB"
  exit 0
fi

# ---- 3 the pinned main commit, as a throwaway worktree ------------------------------------------
[ -d "$MAIN_REPO/.git" ] || [ -f "$MAIN_REPO/.git" ] || bail "main-checkout-missing-at-$MAIN_REPO"
if [ -z "$REF" ]; then
  # a real remote-tracking main wins when the checkout has one; nezopt's LucinaNet has no remote, so
  # this falls through to the local main branch, which is what the coordinator pins.
  REF=$(git -C "$MAIN_REPO" rev-parse --verify -q refs/remotes/origin/main || true)
  [ -n "$REF" ] || REF=main
fi
SHA=$(git -C "$MAIN_REPO" rev-parse --verify -q "$REF^{commit}" 2>/dev/null || true)
[ -n "$SHA" ] || bail "cannot-resolve-$REF-in-$MAIN_REPO"
say "nightly: pinned commit $SHA ($REF)"

WT=$WORK_ROOT/$SHA
if [ -e "$WT" ]; then
  # a leftover from an interrupted night: remove it and re-add, so the tree under test is clean
  remove_worktree "$WT"
  if [ -e "$WT" ]; then bail "leftover-worktree-$WT-not-pristine"; fi
fi
git -C "$MAIN_REPO" worktree add --detach "$WT" "$SHA" >/dev/null || bail "git-worktree-add-failed-for-$SHA"
WT_ADDED=1

# ---- 4 the desktop binary, through bq on the long class -----------------------------------------
[ -x "$BQ" ] || bail "bq-missing-at-$BQ"
BIN=$BUILD_OUT/target/release/lucinanet-servo
# the git-archive export is only re-created by the build script when src/ is empty, and it archives the
# tree it lives in - clear it so a reused BUILD_OUT cannot build a previous night's source.
[ -n "$BUILD_OUT" ] || bail "empty-build-out-dir"
if [ -d "$BUILD_OUT" ]; then rm -rf "${BUILD_OUT:?}/src"; fi
mkdir -p "$BUILD_OUT"
say "nightly: building the desktop binary (log: $BUILD_LOG; ~10 min cold, cargo cache kept in $BUILD_OUT/target)"
if ! ( cd "$WT" && flock "$BUILD_LOCK" "$BQ" run --class long -- \
        env JOBS=4 "$WT/tools/release/build-linux-desktop.sh" "$BUILD_OUT" ) \
     >"$BUILD_LOG" 2>&1; then
  tail -n 25 "$BUILD_LOG" 2>/dev/null | sed 's/^/  build| /'
  bail "desktop-build-failed-see-$BUILD_LOG"
fi
[ -x "$BIN" ] || bail "build-succeeded-but-no-binary-at-$BIN"
BINSHA=$(sha256sum "$BIN" | cut -c1-16)
say "nightly: built $BIN (sha256 ${BINSHA}..., $(/usr/bin/stat -c%s "$BIN") bytes)"

# ---- 5 the profile seeder for the seeded case ----------------------------------------------------
SEEDER=$SEEDER_TARGET/debug/examples/seed-profile
say "nightly: building the profile seeder into $SEEDER_TARGET"
if ! ( cd "$WT" && flock "$BUILD_LOCK" "$BQ" run --class long -- \
        env CARGO_TARGET_DIR="$SEEDER_TARGET" cargo build --offline --locked -p lucinanet-historydb --example seed-profile ) \
     >>"$BUILD_LOG" 2>&1; then
  tail -n 25 "$BUILD_LOG" 2>/dev/null | sed 's/^/  build| /'
  bail "seeder-build-failed-see-$BUILD_LOG"
fi
[ -x "$SEEDER" ] || bail "seeder-built-but-missing-at-$SEEDER"

# ---- 6 the test itself ----------------------------------------------------------------------------
lines_before=$(wc -l <"$LOG" 2>/dev/null || echo 0)
say "nightly: tests/zero-network/run.sh all --record $LOG"
LUCINANET_BIN="$BIN" LN_SEED_BIN="$SEEDER" bash "$WT/tests/zero-network/run.sh" all --record "$LOG"
rc=$?
say "nightly: run.sh exited $rc"

# ---- 7 the record must actually say PASS for this commit ------------------------------------------
lines_after=$(wc -l <"$LOG" 2>/dev/null || echo 0)
[ "$lines_after" -gt "$lines_before" ] || bail "run.sh-recorded-nothing-to-$LOG"
last=$(awk 'NF {l=$0} END {print l}' "$LOG")
status=$(printf '%s' "$last" | awk '{print $2}')
rec_commit=$(printf '%s' "$last" | sed -n 's/.* commit=\([^ ]*\).*/\1/p')
if [ "$status" != PASS ] || [ "$rec_commit" != "$SHA" ]; then
  say "nightly: the newest record line is not a PASS of $SHA: $last"
  [ "$rc" = 0 ] || exit 1                     # run.sh already recorded FAIL/ERROR and said why
  bail "newest-record-line-is-$status-for-commit-$rec_commit"
fi
say "nightly: PASS $last"
[ "$rc" = 0 ] || bail "a-PASS-line-was-recorded-but-run.sh-exited-$rc"
exit 0

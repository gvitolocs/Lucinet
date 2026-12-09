#!/usr/bin/env bash
# LN-C115: prove the nightly wrapper (tools/nightly/run-zero-network-nightly.sh) and install.sh behave,
# with NO network, NO real build and NO change to the host's systemd. Everything heavy is stubbed:
#   - a throwaway git repo stands in for the LucinaNet main checkout (real git worktrees, so the
#     worktree add/remove path is exercised for real),
#   - a stub bq runs the fake build script that stands in for tools/release/build-linux-desktop.sh,
#   - a stub cargo builds the profile seeder,
#   - a fake tests/zero-network/run.sh writes the record line the mode asks for.
# The only real thing under test besides the wrapper is tests/zero-network/release-check.sh, which must
# read a SKIPPED night as not-PASS.
#
#   bash tools/nightly/test-nightly.sh          # exit 0 = every assertion held
#
# It never touches ~/.config/systemd/user except to read it (the install test uses a temp unit dir),
# and never calls a real systemctl, docker or cargo.
set -u

HERE=$(cd "$(dirname "$0")" && pwd)                                   # tools/nightly in the repo
NIGHTLY=$HERE/run-zero-network-nightly.sh
INSTALL=$HERE/install.sh
RELEASE_CHECK=$(cd "$HERE/../.." && pwd)/tests/zero-network/release-check.sh

SCRATCH=${TMPDIR:-$HOME/scratch/tmp}
mkdir -p "$SCRATCH"
WORK=$(mktemp -d "$SCRATCH/ln-nightly-test.$(date +%Y%m%dT%H%M%S).XXXXXX")
trap 'rm -rf "$WORK"' EXIT

fails=0
ok()  { printf 'ok   %s\n' "$1"; }
bad() { printf 'FAIL %s\n' "$1"; fails=$((fails + 1)); }
has() { printf '%s' "$1" | grep -qE "$2"; }

# ---- stubs on PATH -----------------------------------------------------------------------------
BIN=$WORK/bin; mkdir -p "$BIN"
cat >"$BIN/cargo" <<'STUB'
#!/usr/bin/env bash
# fake cargo: the seeder build. Honours CARGO_TARGET_DIR, creates the example binary.
set -u
if [ "${FAKE_CARGO_FAILS:-0}" = 1 ]; then echo "fake cargo: the seeder does not compile" >&2; exit 101; fi
tdir=${CARGO_TARGET_DIR:-$PWD/target}
mkdir -p "$tdir/debug/examples"
printf '#!/bin/sh\necho "seed-profile fake"\n' >"$tdir/debug/examples/seed-profile"
chmod +x "$tdir/debug/examples/seed-profile"
STUB
cat >"$BIN/bq" <<'STUB'
#!/usr/bin/env bash
# fake bq: skip "--class X --" and run the command with the inherited environment.
set -u
while [ $# -gt 0 ]; do
  case "$1" in
    --class) shift 2 ;;
    --) shift; break ;;
    *) shift ;;
  esac
done
[ $# -gt 0 ] || { echo "fake bq: nothing to run" >&2; exit 2; }
exec "$@"
STUB
cat >"$BIN/systemctl" <<'STUB'
#!/usr/bin/env bash
# fake systemctl: records the call, keeps the enabled/disabled state in a file, never acts.
set -u
printf '%s\n' "systemctl $*" >>"${SYSTEMCTL_STUB_LOG:?}"
state=${SYSTEMCTL_STUB_STATE:?}
case "$*" in
  *is-enabled*) [ -f "$state" ] && { printf 'enabled\n'; exit 0; } || { printf 'disabled\n'; exit 1; } ;;
  *enable*)     : >"$state"; exit 0 ;;
  *disable*)    rm -f "$state"; exit 0 ;;
  *list-timers*) printf 'fake next run: Fri 2026-11-22 03:34:11 UTC (1 day 11h left)\n'; exit 0 ;;
esac
exit 0
STUB
chmod +x "$BIN/cargo" "$BIN/bq" "$BIN/systemctl"
export PATH="$BIN:$PATH"

# ---- the throwaway "main checkout" ----------------------------------------------------------------------
REPO=$WORK/repo; mkdir -p "$REPO/tools/release" "$REPO/tests/zero-network"
cat >"$REPO/tools/release/build-linux-desktop.sh" <<'STUB'
#!/usr/bin/env bash
# fake tools/release/build-linux-desktop.sh: builds nothing, drops a fake binary at the real path.
set -u
OUT=${1:-}
REPO=$(cd "$(dirname "$0")/../.." && pwd)
printf 'fake build: repo=%s out=%s\n' "$REPO" "$OUT"
printf 'ran\n' >>"${FAKE_BUILD_LOG:?}"
if [ "${FAKE_BUILD_FAILS:-0}" = 1 ]; then echo "fake build: cargo exited 101" >&2; exit 101; fi
mkdir -p "$OUT/target/release"
printf '#!/bin/sh\necho "lucinanet-servo fake"\n' >"$OUT/target/release/lucinanet-servo"
chmod +x "$OUT/target/release/lucinanet-servo"
printf 'GLIBC_2.35\n'
STUB
cat >"$REPO/tests/zero-network/run.sh" <<'STUB'
#!/usr/bin/env bash
# fake zero-network run.sh: records the line the mode asks for, exit code to match.
set -u
REC=""
while [ $# -gt 0 ]; do
  case "$1" in
    --record) REC=$2; shift 2 ;;
    *) shift ;;
  esac
done
[ -n "$REC" ] || { echo "fake run.sh: no --record" >&2; exit 2; }
printf 'fake run.sh: bin=%s seed=%s\n' "${LUCINANET_BIN:-unset}" "${LN_SEED_BIN:-unset}"
ts=$(date -u +%Y-%m-%dT%H:%M:%SZ)
fmt='%s %s commit=%s binary=0123456789abcdef cases=fresh,seeded violations=0 controls=2/2 observer=strace seconds=138\n'
case "${FAKE_ZNET_MODE:-pass}" in
  pass)  printf "$fmt" "$ts" PASS "$FAKE_PASS_COMMIT" >>"$REC"; exit 0 ;;
  fail)  printf "$fmt" "$ts" FAIL "$FAKE_PASS_COMMIT" >>"$REC"; exit 1 ;;
  silent) exit 0 ;;                                    # exits 0 but records nothing
  wrong)  printf "$fmt" "$ts" PASS "ffffffffffffffffffffffffffffffffffffffff" >>"$REC"; exit 0 ;;
esac
STUB
printf '# LucinaNet\n' >"$REPO/README.md"
chmod +x "$REPO/tools/release/build-linux-desktop.sh" "$REPO/tests/zero-network/run.sh"
git -C "$REPO" init -q -b main
git -C "$REPO" config user.email t@t.invalid
git -C "$REPO" config user.name test
git -C "$REPO" add -A
git -C "$REPO" commit -qm 'the pinned main'
SHA=$(git -C "$REPO" rev-parse HEAD)
export FAKE_PASS_COMMIT=$SHA

# ---- harness ------------------------------------------------------------------------------------
ROOT=$WORK/nightly; LOG=$ROOT/zero-network.log
run_nightly() {                                  # echoes "exit:<rc>\n<stdout>"; sets REC_LAST
  local rc out
  out=$(env -u FAKE_BUILD_FAILS -u FAKE_CARGO_FAILS -u FAKE_ZNET_MODE \
        LUCINANET_NIGHTLY_REPO=$REPO \
        LUCINANET_NIGHTLY_ROOT=$ROOT \
        LUCINANET_NIGHTLY_BQ=$BIN/bq \
        LUCINANET_NIGHTLY_BUILD_LOCK=$WORK/build.lock \
        LUCINANET_NIGHTLY_TMPDIR=$WORK/tmp \
        FAKE_BUILD_LOG=${FAKE_BUILD_LOG:-$WORK/build-ran.txt} \
        "$@" bash "$NIGHTLY" 2>&1)
  rc=$?
  printf 'exit:%s\n%s\n' "$rc" "$out"
}
rec_last() { [ -f "$LOG" ] && awk 'NF {l=$0} END {print l}' "$LOG"; }

# 1 ── the load gate: a busy host skips, exits 0, records SKIPPED and never builds
: >"$WORK/build-ran.txt"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=99); rc=$(printf '%s' "$out" | head -1)
[ "$rc" = "exit:0" ] && ok "load gate exits 0 (no failed unit)" || bad "load gate should exit 0, got $rc: $out"
has "$(rec_last)" '^[0-9T:Z-]+ SKIPPED commit=' && ok "load gate records a SKIPPED line" || bad "no SKIPPED line recorded: $(rec_last)"
has "$(rec_last)" 'reason=load1=99' && ok "SKIPPED line says why (load1)" || bad "SKIPPED line lacks the reason: $(rec_last)"
[ ! -s "$WORK/build-ran.txt" ] && ok "load gate did not build" || bad "load gate ran the build anyway"
# ...and release-check.sh must read that night as not-PASS
if out=$(bash "$RELEASE_CHECK" "$LOG" "$SHA" 2>&1); then
  bad "release-check.sh said GREEN on a SKIPPED night: $out"
else
  has "$out" 'SKIPPED, not PASS' && ok "release-check.sh reads a SKIPPED night as not-PASS" || bad "release-check.sh failed but not on SKIPPED: $out"
fi

# 2 ── the disk floor: below it, skip the same way
: >"$WORK/build-ran.txt"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=12); rc=$(printf '%s' "$out" | head -1)
[ "$rc" = "exit:0" ] && ok "disk floor exits 0" || bad "disk floor should exit 0, got $rc: $out"
has "$(rec_last)" ' SKIPPED ' && ok "disk floor records SKIPPED" || bad "disk floor recorded: $(rec_last)"
has "$(rec_last)" 'free' && ok "SKIPPED line names the free-space reason" || bad "no free-space reason: $(rec_last)"
[ ! -s "$WORK/build-ran.txt" ] && ok "disk floor did not build" || bad "disk floor built anyway"

# 3 ── a failing build: ERROR recorded, exit non-zero, worktree gone
: >"$WORK/build-ran.txt"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 FAKE_BUILD_FAILS=1); rc=$(printf '%s' "$out" | head -1)
[ "$rc" != "exit:0" ] && ok "a failing build exits non-zero" || bad "a failing build must fail the unit, got: $out"
has "$(rec_last)" '^[0-9T:Z-]+ ERROR commit='"$SHA" && ok "a failing build records ERROR" || bad "no ERROR line: $(rec_last)"
has "$(rec_last)" 'reason=' && ok "the ERROR line carries the reason" || bad "ERROR without reason: $(rec_last)"
! has "$(cat "$LOG")" ' PASS ' && ok "a failed night recorded no PASS anywhere" || bad "PASS appeared on a failed night"
[ ! -e "$ROOT/work/$SHA" ] && ok "the worktree is removed after a failed build" || bad "worktree left behind after a failure"

# 4 ── the seeder fails to build: ERROR, not a silent skip
: >"$WORK/build-ran.txt"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 FAKE_CARGO_FAILS=1); rc=$(printf '%s' "$out" | head -1)
[ "$rc" != "exit:0" ] && ok "a failing seeder build exits non-zero" || bad "seeder failure should fail the unit: $out"
has "$(rec_last)" ' ERROR ' && ok "a failing seeder build records ERROR" || bad "no ERROR on seeder failure: $(rec_last)"

# 5 ── the happy path: run.sh PASSes, the wrapper exits 0, the worktree is gone
: >"$WORK/build-ran.txt"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200); rc=$(printf '%s' "$out" | head -1)
[ "$rc" = "exit:0" ] && ok "a PASS night exits 0" || bad "a PASS night should exit 0, got: $out"
has "$(rec_last)" '^[0-9T:Z-]+ PASS commit='"$SHA" && ok "the PASS line carries the pinned commit" || bad "bad PASS line: $(rec_last)"
has "$(cat "$ROOT/build.log")" 'fake build: repo='"$ROOT/work/$SHA" && ok "the build ran from the throwaway worktree" || bad "build did not run in the worktree: $(cat "$ROOT/build.log" 2>/dev/null)"
[ -s "$WORK/build-ran.txt" ] && ok "the build ran" || bad "the build never ran"
[ ! -e "$ROOT/work/$SHA" ] && ok "the worktree is removed after a PASS night" || bad "worktree left behind"
[ "$(git -C "$REPO" worktree list | wc -l)" = 1 ] && ok "no worktree is registered in the main checkout any more" || bad "worktrees still registered: $(git -C "$REPO" worktree list)"
[ -x "$ROOT/seeder-target/debug/examples/seed-profile" ] && ok "the seeder is cached outside the worktree" || bad "no cached seeder"
# the main checkout itself was never touched
[ "$(git -C "$REPO" status --porcelain | wc -l)" = 0 ] && ok "the main checkout is still clean" || bad "the main checkout was dirtied"

# 6 ── run.sh fails: the wrapper fails, FAIL recorded
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 FAKE_ZNET_MODE=fail); rc=$(printf '%s' "$out" | head -1)
[ "$rc" != "exit:0" ] && ok "a FAIL night exits non-zero" || bad "FAIL night must fail the unit: $out"
has "$(rec_last)" ' FAIL ' && ok "the FAIL line is what got recorded" || bad "expected a FAIL line: $(rec_last)"

# 7 ── run.sh exits 0 but never records PASS: the wrapper must not trust the exit code alone
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 FAKE_ZNET_MODE=silent); rc=$(printf '%s' "$out" | head -1)
[ "$rc" != "exit:0" ] && ok "an unrecorded run fails the unit" || bad "no PASS line yet exit 0: $out"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 FAKE_ZNET_MODE=wrong); rc=$(printf '%s' "$out" | head -1)
[ "$rc" != "exit:0" ] && ok "a PASS for another commit fails the unit" || bad "PASS of the wrong commit accepted: $out"

# 8 ── the prune: a worktree older than the keep window is removed, a fresh one is kept
OLD=0123456789012345678901234567890123456789
git -C "$REPO" worktree add --quiet --detach "$ROOT/work/$OLD" main
mkdir -p "$ROOT/work/$OLD/target/debug"
printf 'x\n' >"$ROOT/work/$OLD/target/debug/fake-artifact.o"   # untracked content = git refuses to remove
touch -d '2026-01-01 00:00:00 UTC' "$ROOT/work/$OLD" "$ROOT/work/$OLD/target" "$ROOT/work/$OLD/target/debug/fake-artifact.o"
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200 LUCINANET_NIGHTLY_WORKTREE_KEEP_DAYS=3); rc=$(printf '%s' "$out" | head -1)
[ "$rc" = "exit:0" ] && ok "the prune night itself exits 0" || bad "prune night failed: $out"
[ -d "$ROOT/work/$OLD/target" ] && ok "an old worktree holding a cargo target dir is NOT deleted" || bad "a cargo target dir was deleted"
has "$out" 'refusing to delete' && ok "the wrapper says it left the un-clean worktree alone" || bad "no note about the un-clean worktree: $out"
git -C "$REPO" worktree remove --force "$ROOT/work/$OLD"   # cleanup for the next assertions

# 8b ── a worktree left by an interrupted night is removed and re-added, and the night still runs
git -C "$REPO" worktree add --quiet --detach "$ROOT/work/$SHA" main
out=$(run_nightly LUCINANET_NIGHTLY_LOAD=1 LUCINANET_NIGHTLY_FREE_GIB=200); rc=$(printf '%s' "$out" | head -1)
[ "$rc" = "exit:0" ] && ok "a leftover worktree of the same commit is replaced, night exits 0" || bad "leftover worktree case failed: $out"
has "$out" 'removed the worktree '"$ROOT/work/$SHA" && ok "the wrapper says it removed the leftover first" || bad "no removal note for the leftover: $out"
[ ! -e "$ROOT/work/$SHA" ] && ok "the replaced worktree is gone at the end too" || bad "leftover case left a worktree behind"

# 9 ── install.sh --dry-run changes nothing
UD=$WORK/unitdir; mkdir -p "$UD"
export SYSTEMCTL_STUB_LOG=$WORK/systemctl-calls.txt
export SYSTEMCTL_STUB_STATE=$WORK/timer-enabled.state
: >"$SYSTEMCTL_STUB_LOG"
real_before=$(find "$HOME/.config/systemd/user" -maxdepth 1 -name 'lucinanet-zero-network.*' | sort | tr '\n' ' ')
out=$(LUCINANET_NIGHTLY_SYSTEMD_DIR=$UD bash "$INSTALL" --dry-run 2>&1); rc=$?
[ "$rc" = 0 ] && ok "install.sh --dry-run exits 0" || bad "--dry-run exit $rc: $out"
[ -z "$(find "$UD" -type f)" ] && ok "--dry-run wrote no unit file" || bad "--dry-run wrote units: $(find "$UD" -type f)"
[ ! -s "$SYSTEMCTL_STUB_LOG" ] && ok "--dry-run called no systemctl (no daemon-reload, no enable)" || bad "--dry-run called systemctl: $(cat "$SYSTEMCTL_STUB_LOG")"
has "$out" 'dry-run' && ok "--dry-run says it is a dry run" || bad "--dry-run silent about itself: $out"
has "$out" 'daemon-reload' && ok "--dry-run lists the daemon-reload it would run" || bad "--dry-run does not list daemon-reload: $out"
after=$(find "$HOME/.config/systemd/user" -maxdepth 1 -name 'lucinanet-zero-network.*' | sort | tr '\n' ' ')
[ "$real_before" = "$after" ] && ok "--dry-run left the real unit dir alone" || bad "--dry-run touched ~/.config/systemd/user"

# 10 ── install.sh for real, into the temp unit dir, and idempotent
out=$(LUCINANET_NIGHTLY_SYSTEMD_DIR=$UD bash "$INSTALL" 2>&1); rc=$?
[ "$rc" = 0 ] && ok "install.sh exits 0" || bad "install exit $rc: $out"
[ -f "$UD/lucinanet-zero-network.service" ] && [ -f "$UD/lucinanet-zero-network.timer" ] && ok "both units are in place" || bad "units missing in $UD"
has "$(cat "$SYSTEMCTL_STUB_LOG")" 'daemon-reload' && ok "install ran daemon-reload" || bad "no daemon-reload: $(cat "$SYSTEMCTL_STUB_LOG")"
has "$(cat "$SYSTEMCTL_STUB_LOG")" 'enable --now lucinanet-zero-network.timer' && ok "install enabled and started the timer" || bad "timer not enabled: $(cat "$SYSTEMCTL_STUB_LOG")"
before_calls=$(wc -l <"$SYSTEMCTL_STUB_LOG")
before_copy=$(find "$UD" -type f -exec md5sum {} \; | sort)
out=$(LUCINANET_NIGHTLY_SYSTEMD_DIR=$UD bash "$INSTALL" 2>&1); rc=$?
[ "$rc" = 0 ] && ok "a second install.sh exits 0" || bad "second install exit $rc: $out"
[ "$(find "$UD" -type f -exec md5sum {} \; | sort)" = "$before_copy" ] && ok "install.sh is idempotent (units byte-identical)" || bad "install.sh changed the units on re-run"
has "$out" 'unchanged' && ok "install.sh reports the units already in place on re-run" || bad "install.sh re-run output: $out"
has "$out" 'already enabled' && ok "install.sh reports the timer already enabled on re-run" || bad "install.sh re-run output: $out"
new_calls=$(tail -n +$((before_calls + 1)) "$SYSTEMCTL_STUB_LOG")
if has "$new_calls" 'daemon-reload'; then bad "re-run reloaded the daemon: $new_calls"; else ok "re-run did not reload the daemon (nothing changed)"; fi
if has "$new_calls" 'enable --now'; then bad "re-run re-enabled the timer: $new_calls"; else ok "re-run did not re-enable the enabled timer"; fi

# 11 ── uninstall takes it back out
before_calls=$(wc -l <"$SYSTEMCTL_STUB_LOG")
out=$(LUCINANET_NIGHTLY_SYSTEMD_DIR=$UD bash "$INSTALL" --uninstall 2>&1); rc=$?
[ "$rc" = 0 ] && ok "--uninstall exits 0" || bad "--uninstall exit $rc: $out"
[ -z "$(find "$UD" -type f)" ] && ok "--uninstall removed both unit files" || bad "units left: $(find "$UD" -type f)"
has "$(tail -n +$((before_calls + 1)) "$SYSTEMCTL_STUB_LOG")" 'disable' && ok "--uninstall disabled the timer" || bad "--uninstall did not disable: $(tail -n +$((before_calls + 1)) "$SYSTEMCTL_STUB_LOG")"
out=$(LUCINANET_NIGHTLY_SYSTEMD_DIR=$UD bash "$INSTALL" --uninstall --dry-run 2>&1); rc=$?
[ "$rc" = 0 ] && ok "--uninstall --dry-run exits 0" || bad "--uninstall --dry-run exit $rc: $out"
has "$out" 'WOULD' && ok "--uninstall --dry-run only prints" || bad "--uninstall --dry-run output: $out"

printf '\n%s\n' "$([ "$fails" = 0 ] && echo 'test-nightly: ALL PASS' || echo "test-nightly: $fails FAILURE(S)")"
[ "$fails" = 0 ] || exit 1

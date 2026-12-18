#!/bin/sh
# test-flow.sh: a whole run with a fake cargo and fake check scripts: the build command, the muted checks and what
# happens on each outcome; the log (no URL, 5 MiB cap with one rotation); the owner's profile is never touched.
. "$(dirname "$0")/lib.sh"
mkenv

reset() { # clean slate between scenarios
    rm -rf "$E/fake" "$SRC/target" "$H/LucinaNet-mac/out-agent"
    mkdir -p "$E/fake"
    rm -f "$LOG" "$LOG.1" "$UPD/build-agent-state.json" "$UPD/build-agent-last.json" "$UPD/build-agent-baseline" "$UPD/build-agent.paused" "$UPD/build-agent-retry"
    unset FAKE_SINK_RC FAKE_SCROLL_RC FAKE_P50 FAKE_FRAMES FAKE_RC_CRASH FAKE_RC_GITHUB_HOME FAKE_RC_FONT_CHECK
    fake_cargo ok; fake_checks
}
field() { sed -n "s/.*\"$2\": *\"\\([^\"]*\\)\".*/\\1/p" "$1"; }

# the owner's profile directory (the agent's own state is in LucinaNetUpdate, a different directory): files the agent must never read or change
PROF="$H/Library/Application Support/LucinaNet"
mkdir -p "$PROF/sessions"
echo 'https://private.example/history' > "$PROF/history.db"
echo '{"host":"private.example"}' > "$PROF/errors.jsonl"
echo 'session' > "$PROF/sessions/s1.log"
before=$(cd "$PROF" && find . -type f -print | sort | while read -r f; do cksum "$f"; ls -l --time-style=+%s "$f" | awk '{print $6}'; done)

# --- a good run
reset
run_agent
eq "good: exit" 0 "$?"
eq "good: result ok" ok "$(field "$UPD/build-agent-last.json" result)"
eq "good: last.json commit" "$COMMIT" "$(field "$UPD/build-agent-last.json" commit)"
eq "good: failed_check empty" "" "$(field "$UPD/build-agent-last.json" failed_check)"
check "good: started and ended are set" test -n "$(field "$UPD/build-agent-last.json" started)" -a -n "$(field "$UPD/build-agent-last.json" ended)"
eq "good: state idle" idle "$(field "$UPD/build-agent-state.json" state)"
eq "good: state last_result" ok "$(field "$UPD/build-agent-state.json" last_result)"
eq "good: state last_commit" "$COMMIT" "$(field "$UPD/build-agent-state.json" last_commit)"
check "good: state has since" test -n "$(field "$UPD/build-agent-state.json" since)"
check "build command: release, -j 4, -p lucinanet-servo, desktop,media" grep -Fq "args: build --locked --release -j 4 -p lucinanet-servo --features desktop,media" "$FAKEDIR/cargo-calls"
check "build env: nice 10, CARGO_INCREMENTAL=0, DEBUG=0, cwd = the source tree" grep -Fq "env: nice=10 CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 cwd=$SRC" "$FAKEDIR/cargo-calls"
check "bundle: binary copied to out-agent/<commit>/" test -x "$H/LucinaNet-mac/out-agent/$COMMIT/lucinanet-servo"
check "checks ran muted with profile none: sink-check" grep -q '^sink-check sink=none profile=none' "$FAKEDIR/checks"
check "checks ran muted with profile none: scroll-bench" grep -q '^scroll-bench sink=none profile=none' "$FAKEDIR/checks"
check "checks ran muted with profile none: crash" grep -q '^crash sink=none profile=none' "$FAKEDIR/checks"
check "checks ran muted with profile none: github-home" grep -q '^github-home sink=none profile=none' "$FAKEDIR/checks"
check "checks ran muted with profile none: font-check" grep -q '^font-check sink=none profile=none' "$FAKEDIR/checks"
check "sink-check ran FIRST" test "$(head -n1 "$FAKEDIR/checks" | cut -d' ' -f1)" = sink-check
check "scroll-bench: long page only, offscreen defaults, short matrix" grep -q 'scroll-bench .*--pages long --scales 2,1 --steps 30 --runs 1' "$FAKEDIR/checks"
check "stage stub logged and moved nothing" logged "stage: update client not installed"
eq "stage stub: bundle dir holds only the binary and the build log (the check outputs are in the fixed out-agent/checks)" "build.log lucinanet-servo" "$(ls "$H/LucinaNet-mac/out-agent/$COMMIT" | tr "\n" " " | sed "s/ $//")"
check "the check outputs are in the one fixed directory out-agent/checks" test -d "$H/LucinaNet-mac/out-agent/checks/shim"
check "baseline written for the next build" grep -q '^scroll_p50_s2=16.7' "$UPD/build-agent-baseline"
check "log has the result line" logged "result: ok commit $COMMIT"
check "log never carries a URL (a check printed one)" test -z "$(logtext | grep -Ei 'https?://|example')"
check "log is human readable: starts with a timestamp" test -n "$(logtext | head -n1 | grep -E '^[0-9]{4}-[0-9]{2}-[0-9]{2}T')"
# running again: the commit is built, not built again
: > "$FAKEDIR/cargo-calls"
run_agent
eq "already built: cargo not run again" 0 "$(grep -c '^args:' "$FAKEDIR/cargo-calls")"
check "already built: logged" logged "decision: skip: already built"

# --- skip decisions are logged once per change, not every 5 minutes
reset
rm -f "$UPD/eligible-commit"
run_agent; run_agent; run_agent
eq "no eligible commit: logged exactly once for three starts" 1 "$(logtext | grep -c 'no eligible commit')"
eq "no eligible commit: state idle with reason" "no eligible commit" "$(field "$UPD/build-agent-state.json" reason)"
: > "$UPD/build-agent.paused"; run_agent
eq "paused: state paused" paused "$(field "$UPD/build-agent-state.json" state)"
check "paused: logged" logged "decision: skip: paused"
printf '%s\n' "$COMMIT" > "$UPD/eligible-commit"; rm -f "$UPD/build-agent.paused"

# --- a failed build
reset; fake_cargo fail
run_agent
eq "build failed: result" build-failed "$(field "$UPD/build-agent-last.json" result)"
check "build failed: no check ran" test ! -e "$FAKEDIR/checks"
check "build failed: nothing staged" test "$(logtext | grep -c 'stage:')" = 0

# --- C4: cargo build --locked; a lock mismatch is a build failure that says why
reset; fake_cargo lockfail
run_agent
eq "C4 lock mismatch: result build-failed" build-failed "$(field "$UPD/build-agent-last.json" result)"
check "C4 lock mismatch: the log names the reason" logged "build failed: Cargo.lock does not match the manifests"
check "C4 lock mismatch: no check ran" test ! -e "$FAKEDIR/checks"
check "C4 the build log announces --locked" logged "build: cargo build --locked --release"

# --- the mute proof fails: NOTHING else runs, nothing staged
reset; FAKE_SINK_RC=1; export FAKE_SINK_RC
run_agent
eq "sink-check failed: result" check-failed "$(field "$UPD/build-agent-last.json" result)"
eq "sink-check failed: failed_check" sink-check "$(field "$UPD/build-agent-last.json" failed_check)"
eq "sink-check failed: only sink-check ran" 1 "$(wc -l < "$FAKEDIR/checks" | tr -d ' ')"
check "sink-check failed: nothing staged" test "$(logtext | grep -c 'stage:')" = 0
eq "sink-check failed: the commit is remembered (no rebuild loop)" "$COMMIT" "$(field "$UPD/build-agent-state.json" last_commit)"
check "sink-check failed: no baseline" test ! -e "$UPD/build-agent-baseline"
# sink-check.sh missing at the commit: not provable, fail
reset; rm -f "$SRC/tests/media/sink-check.sh"
run_agent
eq "no sink-check.sh: failed_check" sink-check "$(field "$UPD/build-agent-last.json" failed_check)"

# --- scroll: over the cap, and regression against the previous build
reset; FAKE_P50=80; export FAKE_P50
run_agent
eq "scroll over the cap: failed_check" scroll-bench "$(field "$UPD/build-agent-last.json" failed_check)"
check "scroll over the cap: log says so" logged "over the cap"
reset; FAKE_FRAMES=3; export FAKE_FRAMES
run_agent
eq "scroll with too few frames: failed_check" scroll-bench "$(field "$UPD/build-agent-last.json" failed_check)"
reset; printf 'scroll_p50_s2=10\nscroll_p50_s1=10\n' > "$UPD/build-agent-baseline"; FAKE_P50=20; export FAKE_P50
run_agent
eq "scroll 10 ms worse than the previous build: failed_check" scroll-bench "$(field "$UPD/build-agent-last.json" failed_check)"
check "scroll regression: log names the previous build" logged "over the previous build"
reset; printf 'scroll_p50_s2=16\nscroll_p50_s1=16\n' > "$UPD/build-agent-baseline"; FAKE_P50=18; export FAKE_P50
run_agent
eq "scroll 2 ms worse (within 4 ms): ok" ok "$(field "$UPD/build-agent-last.json" result)"

# --- crash page fails
reset; FAKE_RC_CRASH=1; export FAKE_RC_CRASH
run_agent
# C7 changed this (a network-dependent first failure is no longer final): the first failure is a retry, the second is final
eq "crash page failed (1st): result check-retry" check-retry "$(field "$UPD/build-agent-last.json" result)"
eq "crash page failed (1st): failed_check" crash-pages "$(field "$UPD/build-agent-last.json" failed_check)"
check "C7 1st failure: the commit is NOT remembered as built" test -z "$(field "$UPD/build-agent-state.json" last_commit)"
check "C7 1st failure: logged as one more try" logged "one more try in a later window"
check "C7 1st failure: nothing staged" test "$(logtext | grep -c 'stage:')" = 0
eq "C7 the retry file names the commit" "$COMMIT" "$(head -n1 "$UPD/build-agent-retry")"
run_agent
eq "C7 crash page failed (2nd window): result check-failed" check-failed "$(field "$UPD/build-agent-last.json" result)"
eq "C7 2nd failure: failed_check" crash-pages "$(field "$UPD/build-agent-last.json" failed_check)"
eq "C7 2nd failure: the commit is remembered (no rebuild loop)" "$COMMIT" "$(field "$UPD/build-agent-state.json" last_commit)"
check "C7 2nd failure: the retry file is gone" test ! -e "$UPD/build-agent-retry"
: > "$FAKEDIR/cargo-calls"; run_agent
eq "C7 after the final failure: already built, cargo not run again" 0 "$(grep -c '^args:' "$FAKEDIR/cargo-calls")"
# the network is back in the later window: the retry passes, the retry file is gone
reset; FAKE_RC_CRASH=1; export FAKE_RC_CRASH
run_agent
eq "C7 retry: 1st window result" check-retry "$(field "$UPD/build-agent-last.json" result)"
unset FAKE_RC_CRASH
run_agent
eq "C7 retry passes in the later window: ok" ok "$(field "$UPD/build-agent-last.json" result)"
check "C7 retry passed: the retry file is gone" test ! -e "$UPD/build-agent-retry"
# a retry file of ANOTHER commit does not use up this commit's one more try
reset; FAKE_RC_CRASH=1; export FAKE_RC_CRASH
printf 'ffffffffffffffffffffffffffffffffffffffff\n' > "$UPD/build-agent-retry"
run_agent
eq "C7 another commit's retry file: still a retry" check-retry "$(field "$UPD/build-agent-last.json" result)"
# a failure that does not depend on the network is final at once (sink-check, scroll-bench, thread-death, font-check)
reset; FAKE_RC_FONT_CHECK=1; export FAKE_RC_FONT_CHECK; unset FAKE_RC_CRASH
run_agent
eq "C7 font-check failure: final at once" check-failed "$(field "$UPD/build-agent-last.json" result)"
check "C7 font-check failure: no retry file" test ! -e "$UPD/build-agent-retry"
# the web page with no network (77) is a skip, not a failure
reset; FAKE_RC_GITHUB_HOME=77; export FAKE_RC_GITHUB_HOME
run_agent
eq "github-home exit 77 (no network): still ok" ok "$(field "$UPD/build-agent-last.json" result)"
check "github-home exit 77: logged as skipped" logged "check web-github-home: skipped (no network)"
reset; FAKE_RC_GITHUB_HOME=1; export FAKE_RC_GITHUB_HOME
run_agent
eq "github-home failed (1st): result check-retry" check-retry "$(field "$UPD/build-agent-last.json" result)"
eq "github-home failed (1st): failed_check" web-github-home "$(field "$UPD/build-agent-last.json" failed_check)"
run_agent
eq "github-home failed (2nd window): result check-failed" check-failed "$(field "$UPD/build-agent-last.json" result)"
eq "github-home failed (2nd): failed_check" web-github-home "$(field "$UPD/build-agent-last.json" failed_check)"

# --- scripts that do not exist at this commit are skipped and the skip is LOGGED
reset; rm -f "$SRC/tests/crash/run.sh" "$SRC/tests/web/github-home.sh" "$SRC/tests/fonts/font-check.sh"
run_agent
eq "missing crash/web/font scripts: still ok" ok "$(field "$UPD/build-agent-last.json" result)"
check "skip logged: crash-pages" logged "check crash-pages: skipped"
check "skip logged: web-github-home" logged "check web-github-home: skipped"
check "skip logged: thread-death" logged "check thread-death: skipped"
check "skip logged: font-check" logged "check font-check: skipped"
reset; rm -rf "$SRC/tools/font-tofu-check"
run_agent
check "font tool project absent: skip logged" logged "check font-check: skipped"
# a thread-death page that exists is used
reset; printf '#!/bin/sh\necho "thread-death args=$*" >> "$FAKEDIR/checks"\nexit 0\n' > "$SRC/tests/crash/thread-death.sh"
run_agent
check "thread-death page used when present" grep -q '^thread-death args=--bin' "$FAKEDIR/checks"

# --- font: --max-tofu only when the conf names a number
reset
run_agent
check "font-check: no --max-tofu when the conf is empty" test -z "$(grep '^font-check' "$FAKEDIR/checks" | grep -- --max-tofu)"
sed -i.bak 's/^font_max_tofu=.*/font_max_tofu=3/' "$H/LucinaNet-mac/agent/agent-checks.conf"
reset
run_agent
check "font-check: --max-tofu 3 from the conf" grep -q 'font-check .*--max-tofu 3' "$FAKEDIR/checks"

# --- never the owner's profile
after=$(cd "$PROF" && find . -type f -print | sort | while read -r f; do cksum "$f"; ls -l --time-style=+%s "$f" | awk '{print $6}'; done)
eq "owner's profile files (history, errors.jsonl, sessions): byte- and time-identical" "$before" "$after"
check "profile listing has the three files" test "$(cd "$PROF" && find . -type f -print | wc -l | tr -d ' ')" = 3
check "no update/ directory was made in the profile" test ! -e "$PROF/update"
check "the agent state lives in LucinaNetUpdate, not in the profile" test -f "$UPD/build-agent-state.json"

# --- the log: 5 MiB cap, one rotation
reset
head -c 5242880 /dev/zero | tr '\0' 'x' > "$LOG"
rm -f "$UPD/eligible-commit"
run_agent
check "rotation: build-agent.log.1 exists" test -f "$LOG.1"
eq "rotation: .1 holds the full 5 MiB" 5242880 "$(wc -c < "$LOG.1" | tr -d ' ')"
check "rotation: the new log is small and starts fresh" test "$(wc -c < "$LOG" | tr -d ' ')" -lt 1000
head -c 5242879 /dev/zero | tr '\0' 'y' > "$LOG"
rm -f "$UPD/build-agent-state.json"
run_agent
check "no rotation below the cap (5 MiB - 1 stays in place, the line is appended)" test "$(wc -c < "$LOG" | tr -d ' ')" -gt 5242879
check "second rotation overwrites .1 (never a .2)" test ! -e "$LOG.2"
head -c 5242880 /dev/zero | tr '\0' 'z' > "$LOG"
printf '%s\n' "$COMMIT" > "$UPD/eligible-commit"; rm -f "$UPD/build-agent-state.json"
run_agent
check "rotation again: still only .1" test ! -e "$LOG.2"
check "rotation again: .1 now holds the z file" test "$(head -c 3 "$LOG.1")" = zzz

# --- C5: a stop that lands between two checks starts no further group
# stop_between NAME AFTER NEXT: the check AFTER writes the stop (as the watcher would) and exits 0; the check NEXT must not start
thread_pages() { # two thread pages: the first can write the stop, the second must then not run
    for tp in a b; do
        printf '#!/bin/sh\necho "thread-%s args=$*" >> "$FAKEDIR/checks"\n[ "${FAKE_STOP_AFTER:-}" = thread-%s ] && echo "test stop" > "$HOME/Library/Application Support/LucinaNetUpdate/build-agent.lock/stop-reason"\nexit 0\n' "$tp" "$tp" > "$SRC/tests/crash/$tp-thread.sh"
    done
}
stop_between() {
    reset; thread_pages
    FAKE_STOP_AFTER=$2; export FAKE_STOP_AFTER
    run_agent
    unset FAKE_STOP_AFTER
    eq "C5 $1: result stopped" stopped "$(field "$UPD/build-agent-last.json" result)"
    check "C5 $1: the check that wrote the stop ran" grep -q "^$2" "$FAKEDIR/checks"
    check "C5 $1: no further group started ($3 did not run)" test -z "$(grep "^$3" "$FAKEDIR/checks")"
    check "C5 $1: the stop is logged, no check failure" sh -c "grep -q 'stopped: test stop' '$LOG' && ! grep -q 'check failed' '$LOG'"
    check "C5 $1: nothing staged" test "$(logtext | grep -c 'stage:')" = 0
    check "C5 $1: the commit is not remembered as built" test -z "$(field "$UPD/build-agent-state.json" last_commit)"
}
stop_between "after sink-check" sink-check scroll-bench
stop_between "after scroll-bench" scroll-bench crash
stop_between "after crash-pages" crash github-home
stop_between "after web-github-home" github-home thread-a
stop_between "inside the thread-death loop" thread-a thread-b
stop_between "after the last thread page" thread-b font-check
stop_between "after font-check (nothing follows)" font-check stage
check "C5: a refused start leaves no pgid behind" test ! -e "$UPD/build-agent.lock/pgid"

# --- C6: retention: the newest three out-agent/<commit>/ stay, older 40-hex directories go through safe_rm, nothing else
reset
OUT=$H/LucinaNet-mac/out-agent
mkdir -p "$OUT"
n=0; OLD=""
for d in 1111111111111111111111111111111111111111 2222222222222222222222222222222222222222 3333333333333333333333333333333333333333 4444444444444444444444444444444444444444 5555555555555555555555555555555555555555; do
    n=$((n + 1)); mkdir -p "$OUT/$d"; echo bin > "$OUT/$d/lucinanet-servo"; touch -t "20260101000$n" "$OUT/$d"; OLD="$OLD $d"
done
# things that must never be removed, whatever their age: other names, a short hex name, uppercase hex, a file, a symlink
mkdir -p "$OUT/notes" "$OUT/333333333333333333333333333333333333333" "$OUT/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" "$E/outside"
echo keep > "$E/outside/keep"; : > "$OUT/6666666666666666666666666666666666666666"
ln -s "$E/outside" "$OUT/7777777777777777777777777777777777777777"
for x in notes 333333333333333333333333333333333333333 AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA 6666666666666666666666666666666666666666; do touch -t 202501010000 "$OUT/$x"; done
run_agent
eq "C6: the build itself ran" ok "$(field "$UPD/build-agent-last.json" result)"
check "C6: the commit just built stays" test -x "$OUT/$COMMIT/lucinanet-servo"
check "C6: the two newest older bundles stay (5555, 4444)" test -d "$OUT/5555555555555555555555555555555555555555" -a -d "$OUT/4444444444444444444444444444444444444444"
check "C6: the three oldest are gone (3333, 2222, 1111)" test ! -e "$OUT/3333333333333333333333333333333333333333" -a ! -e "$OUT/2222222222222222222222222222222222222222" -a ! -e "$OUT/1111111111111111111111111111111111111111"
check "C6: other names, the short hex name and the uppercase one stay" test -d "$OUT/notes" -a -d "$OUT/333333333333333333333333333333333333333" -a -d "$OUT/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
check "C6: a 40-hex FILE stays" test -f "$OUT/6666666666666666666666666666666666666666"
check "C6: a 40-hex SYMLINK stays and so does its target" test -L "$OUT/7777777777777777777777777777777777777777" -a -f "$E/outside/keep"
check "C6: the checks directory stays" test -d "$OUT/checks"
eq "C6: three removals logged, by name" 3 "$(logtext | grep -c 'retention: removed out-agent/[0-9a-f]\{40\}')"
eq "C6: exactly three real 40-hex bundle directories remain" 3 "$(for x in "$OUT"/*; do [ -d "$x" ] && [ ! -L "$x" ] && basename "$x"; done | grep -c '^[0-9a-f]\{40\}$')"
rm -f "$OUT/6666666666666666666666666666666666666666"; rm -f "$OUT/7777777777777777777777777777777777777777"


# --- C1: the agent dies without its handler (kill -9): the watcher stops the build group before it ends
reset; fake_cargo long
BUILD_AGENT_RECHECK_S=1; BUILD_AGENT_TERM_GRACE_S=2; export BUILD_AGENT_RECHECK_S BUILD_AGENT_TERM_GRACE_S
bg_agent
if wait_for "$FAKEDIR/cargo-running" 15; then
    cpid=$(cut -d' ' -f1 "$FAKEDIR/cargo-pids"); spid=$(cut -d' ' -f2 "$FAKEDIR/cargo-pids"); echo "$cpid $spid" >> "$E/pids"
    check "C1 orphan: the build is its own process group" test "$(ps -o pgid= -p "$cpid" | tr -d ' ')" = "$cpid"
    kill -9 "$AGENT_PID"
    check "C1 orphan: the agent is gone" wait_gone "$AGENT_PID" 5
    check "C1 orphan: the build leader is gone within the grace time (watcher interval 1 s, grace 2 s)" wait_gone "$cpid" 8
    check "C1 orphan: the build's child is gone" wait_gone "$spid" 5
    sleep 1
    check "C1 orphan: the watcher ended too" test "$(ps -eo command= | grep -c "$H/LucinaNet-mac/agent/[b]uild-agent.sh")" = 0
else
    fail "C1 orphan: the fake build never started"
fi
unset BUILD_AGENT_RECHECK_S BUILD_AGENT_TERM_GRACE_S

summary

#!/bin/sh
# test-flow.sh: a whole run with a fake cargo and fake check scripts: the build command, the muted checks and what
# happens on each outcome; the log (no URL, 5 MiB cap with one rotation); the owner's profile is never touched.
. "$(dirname "$0")/lib.sh"
mkenv

reset() { # clean slate between scenarios
    rm -rf "$E/fake" "$SRC/target" "$H/LucinaNet-mac/out-agent"
    mkdir -p "$E/fake"
    rm -f "$LOG" "$LOG.1" "$UPD/build-agent-state.json" "$UPD/build-agent-last.json" "$UPD/build-agent-baseline" "$UPD/build-agent.paused"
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
check "build command: release, -j 4, -p lucinanet-servo, desktop,media" grep -Fq "args: build --release -j 4 -p lucinanet-servo --features desktop,media" "$FAKEDIR/cargo-calls"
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
eq "crash page failed: failed_check" crash-pages "$(field "$UPD/build-agent-last.json" failed_check)"
# the web page with no network (77) is a skip, not a failure
reset; FAKE_RC_GITHUB_HOME=77; export FAKE_RC_GITHUB_HOME
run_agent
eq "github-home exit 77 (no network): still ok" ok "$(field "$UPD/build-agent-last.json" result)"
check "github-home exit 77: logged as skipped" logged "check web-github-home: skipped (no network)"
reset; FAKE_RC_GITHUB_HOME=1; export FAKE_RC_GITHUB_HOME
run_agent
eq "github-home failed: failed_check" web-github-home "$(field "$UPD/build-agent-last.json" failed_check)"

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

summary

#!/bin/sh
# test-stop.sh: a running build is stopped by the agent's watcher the moment a condition fails, by SIGTERM to the
# process group it started, and nothing else is killed. The "clock" is the watcher interval (BUILD_AGENT_RECHECK_S=1,
# honoured only with BUILD_AGENT_TEST=1) and the fakes are files the test changes while the build runs.
. "$(dirname "$0")/lib.sh"
mkenv
BUILD_AGENT_RECHECK_S=1; BUILD_AGENT_TERM_GRACE_S=2; export BUILD_AGENT_RECHECK_S BUILD_AGENT_TERM_GRACE_S

# a fake pkill/killall that would shout if anything called it (PATH of the agent is fixed, so this also proves
# nothing reaches for them through the test's own PATH)
mkdir -p "$E/badbin"
for b in pkill killall; do printf '#!/bin/sh\ntouch "%s/%s-called"\n' "$E" "$b" > "$E/badbin/$b"; chmod +x "$E/badbin/$b"; done
PATH="$E/badbin:$PATH"; export PATH

# scenario NAME CHANGE_FILE CHANGE_VALUE EXPECTED_REASON: start a long fake build, flip one fake, expect the stop
scenario() {
    name=$1; file=$2; value=$3; reason=$4
    rm -rf "$E/fake" "$UPD/build-agent-state.json" "$UPD/build-agent-last.json" "$UPD/build-agent.paused" "$SRC/target"
    mkdir -p "$E/fake"; rm -f "$LOG"
    fakes_in_files
    fake_cargo long; fake_checks
    spawn_sentinel; sent=$SENTINEL                 # an unrelated process: it must survive
    bg_agent
    if ! wait_for "$FAKEDIR/cargo-running" 15; then fail "$name: the fake build never started"; return; fi
    check "$name: build runs as its own process group" test "$(ps -o pgid= -p "$(cut -d' ' -f1 "$FAKEDIR/cargo-pids")" | tr -d ' ')" = "$(cut -d' ' -f1 "$FAKEDIR/cargo-pids")"
    cpid=$(cut -d' ' -f1 "$FAKEDIR/cargo-pids"); spid=$(cut -d' ' -f2 "$FAKEDIR/cargo-pids")
    echo "$cpid $spid" >> "$E/pids"
    eq "$name: state is building" building "$(sed -n 's/.*"state": *"\([^"]*\)".*/\1/p' "$UPD/build-agent-state.json")"
    case $file in
        pause) : > "$UPD/build-agent.paused" ;;
        *) setfake "$file" "$value" ;;
    esac
    if wait_gone "$AGENT_PID" 20; then pass "$name: agent ended"; else fail "$name: agent still running 20 s after the change"; fi
    check "$name: build leader is dead" test "$(wait_gone "$cpid" 5 && echo dead)" = dead
    check "$name: build's child (same group) is dead" test "$(wait_gone "$spid" 5 && echo dead)" = dead
    check "$name: the unrelated sentinel survived" alive "$sent"
    kill "$sent" 2>/dev/null
    check "$name: log says stopped: $reason" logged "stopped: $reason"
    eq "$name: last result" stopped "$(sed -n 's/.*"result": *"\([^"]*\)".*/\1/p' "$UPD/build-agent-last.json")"
    eq "$name: state back to idle" idle "$(sed -n 's/.*"state": *"\([^"]*\)".*/\1/p' "$UPD/build-agent-state.json")"
    check "$name: a stopped commit is NOT marked built" test -z "$(sed -n 's/.*"last_commit": *"\([^"]*\)".*/\1/p' "$UPD/build-agent-state.json")"
    check "$name: lock removed" test ! -e "$UPD/build-agent.lock"
    check "$name: no pkill/killall was called" test ! -e "$E/pkill-called" -a ! -e "$E/killall-called"
    check "$name: no check ran after the stop" test ! -e "$FAKEDIR/checks"
}

# the user is back: idle below 10 minutes and the display awake
scenario user-back IDLE_S 5 "user active"
# C2: still idle, but a film or call holds the display awake
scenario display-held DISPLAY_HELD 2 "user present (display held awake)"
# power unplugged
scenario unplugged AC 0 "not on AC power"
# lid closed without an external display
scenario lid LID closed "lid closed without external display"
# low disk
scenario low-disk FREE_KB 1000 "low disk space"
# the pause switch
scenario pause pause x "paused"

# TERM ignored by the build: after the grace period the SAME group gets KILL (and still nothing else)
rm -rf "$E/fake" "$UPD/build-agent-state.json" "$UPD/build-agent-last.json" "$UPD/build-agent.paused" "$SRC/target"; mkdir -p "$E/fake"; rm -f "$LOG"
fakes_in_files; fake_cargo stubborn; fake_checks; spawn_sentinel; sent=$SENTINEL
bg_agent
check "build started" wait_for "$FAKEDIR/cargo-running" 15
cpid=$(cut -d' ' -f1 "$FAKEDIR/cargo-pids"); spid=$(cut -d' ' -f2 "$FAKEDIR/cargo-pids"); echo "$cpid $spid" >> "$E/pids"
setfake AC 0
check "stubborn build: agent ended after TERM then KILL" wait_gone "$AGENT_PID" 25
check "stubborn build: leader dead" wait_gone "$cpid" 5
check "stubborn build: child dead" wait_gone "$spid" 5
check "stubborn build: sentinel survived" alive "$sent"
kill "$sent" 2>/dev/null

# a TERM to the agent itself (launchctl bootout): it stops its own group and ends as stopped
rm -rf "$E/fake" "$UPD/build-agent-state.json" "$UPD/build-agent-last.json" "$UPD/build-agent.paused" "$SRC/target"; mkdir -p "$E/fake"; rm -f "$LOG"
fakes_in_files; fake_cargo long; fake_checks; spawn_sentinel; sent=$SENTINEL
bg_agent
check "build started" wait_for "$FAKEDIR/cargo-running" 15
cpid=$(cut -d' ' -f1 "$FAKEDIR/cargo-pids"); spid=$(cut -d' ' -f2 "$FAKEDIR/cargo-pids"); echo "$cpid $spid" >> "$E/pids"
kill -TERM "$AGENT_PID"
check "TERM to the agent: it ends" wait_gone "$AGENT_PID" 15
check "TERM to the agent: build leader dead" wait_gone "$cpid" 5
check "TERM to the agent: build child dead" wait_gone "$spid" 5
check "TERM to the agent: sentinel survived" alive "$sent"
check "TERM to the agent: log says stopped: agent terminated" logged "stopped: agent terminated"
check "TERM to the agent: lock removed" test ! -e "$UPD/build-agent.lock"
kill "$sent" 2>/dev/null

# the watcher itself is gone when the agent has ended (no orphan loop): its group leader is not alive
sleep 1
check "no stray watcher: no process left whose command line is this agent for this HOME" test "$(ps -eo command= | grep -c "$H/LucinaNet-mac/agent/[b]uild-agent.sh")" = 0

summary

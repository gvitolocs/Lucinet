#!/bin/sh
# test-lock.sh: single instance (an atomic lock directory with the pid inside) and stale-lock handling.
. "$(dirname "$0")/lib.sh"
mkenv
BUILD_AGENT_RECHECK_S=1; export BUILD_AGENT_RECHECK_S
fake_cargo long; fake_checks

# --- single instance: while one agent builds, a second exits at once and starts nothing
spawn_sentinel; sent=$SENTINEL
bg_agent
wait_for "$FAKEDIR/cargo-running" 15
check "lock directory exists while building" test -d "$UPD/build-agent.lock"
eq "lock holds the pid of the running agent" "$AGENT_PID" "$(cat "$UPD/build-agent.lock/pid")"
t0=$(date +%s)
run_agent; rc=$?
t1=$(date +%s)
eq "second instance exits 0" 0 "$rc"
check "second instance exits at once (under 3 s)" test $((t1 - t0)) -lt 3
eq "the fake build was started exactly once" 1 "$(grep -c '^args:' "$FAKEDIR/cargo-calls")"
check "the first instance is still running" alive "$AGENT_PID"
check "the lock is still the first instance's" test "$(cat "$UPD/build-agent.lock/pid")" = "$AGENT_PID"
# end the first one the sanctioned way: a TERM to the agent we started
cpid=$(cut -d' ' -f1 "$FAKEDIR/cargo-pids"); spid=$(cut -d' ' -f2 "$FAKEDIR/cargo-pids"); echo "$cpid $spid" >> "$E/pids"
kill -TERM "$AGENT_PID"; wait_gone "$AGENT_PID" 15
check "sentinel survived" alive "$sent"; kill "$sent" 2>/dev/null
check "lock removed when the holder ended" test ! -e "$UPD/build-agent.lock"

# --- stale lock: a pid that is not running is removed, the run goes on
rm -rf "$E/fake"; mkdir -p "$E/fake"; rm -f "$LOG" "$UPD/build-agent-state.json"
fake_cargo ok
sh -c 'exit 0' & deadpid=$!; wait "$deadpid"
mkdir "$UPD/build-agent.lock"; echo "$deadpid" > "$UPD/build-agent.lock/pid"
run_agent
check "stale lock (dead pid): log says removed" logged "stale lock of pid $deadpid removed"
check "stale lock (dead pid): the run went on and built" test -s "$FAKEDIR/cargo-calls"
check "stale lock (dead pid): lock gone at the end" test ! -e "$UPD/build-agent.lock"

# --- stale lock whose pid is ALIVE but is not an agent (pid reuse): removed, and that process is not touched
rm -rf "$E/fake"; mkdir -p "$E/fake"; rm -f "$LOG" "$UPD/build-agent-state.json"
spawn_sentinel; other=$SENTINEL
mkdir "$UPD/build-agent.lock"; echo "$other" > "$UPD/build-agent.lock/pid"
run_agent
check "stale lock (live unrelated pid): removed" logged "stale lock of pid $other removed"
check "stale lock (live unrelated pid): that process is untouched" alive "$other"
check "stale lock (live unrelated pid): the run built" test -s "$FAKEDIR/cargo-calls"
kill "$other" 2>/dev/null

# --- a lock with no pid file at all (a crash between mkdir and the pid write) is stale after a short wait
rm -rf "$E/fake"; mkdir -p "$E/fake"; rm -f "$LOG" "$UPD/build-agent-state.json"
mkdir "$UPD/build-agent.lock"
run_agent
check "lock without pid: removed and the run built" test -s "$FAKEDIR/cargo-calls"

summary

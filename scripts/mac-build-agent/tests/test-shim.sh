#!/bin/sh
# test-shim.sh: the timeout shim (the Mac has no GNU timeout) kills only the group it started and returns 124;
# the stat shim maps the GNU form onto BSD stat.
. "$(dirname "$0")/lib.sh"
mkenv
S=$AGENT_DIR/timeout-shim.sh

# a command that finishes: its status passes through
"$AGENT_SH" "$S" 5 sh -c 'exit 7'; eq "exit status passes through" 7 "$?"
"$AGENT_SH" "$S" 5 true; eq "true -> 0" 0 "$?"
"$AGENT_SH" "$S" -s KILL 5 true; eq "-s KILL form accepted" 0 "$?"
"$AGENT_SH" "$S" --kill-after=2 5 true; eq "--kill-after=N form accepted" 0 "$?"
"$AGENT_SH" "$S" 1m true; eq "minutes suffix accepted" 0 "$?"
"$AGENT_SH" "$S" abc true 2>/dev/null; eq "bad duration -> 125" 125 "$?"

# a long command with a child: both die at the time limit, status 124, and an unrelated sentinel survives
spawn_sentinel; sent=$SENTINEL
cat > "$E/long.sh" <<EOF
#!/bin/sh
sleep 300 &
echo "\$$ \$!" > "$E/long-pids"
wait
EOF
t0=$(date +%s)
"$AGENT_SH" "$S" 1 sh "$E/long.sh"; rc=$?
t1=$(date +%s)
eq "timeout: 124" 124 "$rc"
check "timeout: it took about the limit, not 300 s" test $((t1 - t0)) -lt 8
lp=$(cut -d' ' -f1 "$E/long-pids"); cp=$(cut -d' ' -f2 "$E/long-pids")
check "timeout: the command died" wait_gone "$lp" 3
check "timeout: its child (same group) died" wait_gone "$cp" 3
check "timeout: the unrelated sentinel survived" alive "$sent"
kill "$sent" 2>/dev/null

# a command that ignores TERM is killed after --kill-after
cat > "$E/stubborn.sh" <<EOF
#!/bin/sh
trap '' TERM
echo "\$$" > "$E/stubborn-pid"
while :; do sleep 1; done
EOF
t0=$(date +%s)
"$AGENT_SH" "$S" --kill-after=2 1 sh "$E/stubborn.sh"; rc=$?
t1=$(date +%s)
eq "stubborn: 124" 124 "$rc"
check "stubborn: killed within limit + kill-after" test $((t1 - t0)) -lt 10
check "stubborn: dead" wait_gone "$(cat "$E/stubborn-pid")" 3

# the stat shim: the GNU form becomes BSD's. /usr/bin/stat on Linux has no -f %z, so only the pass-through is run here
printf 'hello' > "$E/f"
eq "stat shim: a normal call is passed to /usr/bin/stat" "5" "$("$AGENT_SH" "$AGENT_DIR/stat-shim.sh" --format=%s "$E/f")"
check "stat shim maps -c %s to -f %z" grep -Fq 'exec /usr/bin/stat -f %z "$3"' "$AGENT_DIR/stat-shim.sh"

summary

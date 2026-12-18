# lib.sh: shared by the tests of the build agent (sourced, POSIX sh). Tests run on Linux (the build host) with injectable
# fakes; nothing here touches a real HOME, a real profile, a real Mac tool. Each test builds a throw-away HOME under
# $TMPDIR (default $HOME/scratch/tmp), and its cleanup removes it and ends only the processes the test started
# (their pids are written to $E/pids and checked against a marker before a signal).
#
# The shell under test is $AGENT_SH (default sh); tests/run-all.sh runs everything under dash and under bash.

T_DIR=$(cd "$(dirname "$0")" && pwd)
AGENT_DIR=$(cd "$T_DIR/.." && pwd)
AGENT_SH=${AGENT_SH:-sh}
T_PASS=0
T_FAIL=0
E=""

pass() { T_PASS=$((T_PASS + 1)); printf 'PASS %s\n' "$1"; }
fail() { T_FAIL=$((T_FAIL + 1)); printf 'FAIL %s\n' "$1"; }
# check NAME CMD...: passes when CMD exits 0
check() { n=$1; shift; if "$@"; then pass "$n"; else fail "$n"; fi; }
# eq NAME EXPECTED ACTUAL
eq() { if [ "$2" = "$3" ]; then pass "$1"; else fail "$1: expected [$2] got [$3]"; fi; }
summary() { printf 'SUMMARY %s [%s]: %s passed, %s failed\n' "$(basename "$0")" "$AGENT_SH" "$T_PASS" "$T_FAIL"; [ "$T_FAIL" = 0 ]; }

# Processes the test started: spawn_sentinel starts a long sleep with a unique marker argument and records its pid.
spawn_sentinel() {
    sleep 3000 &
    SENTINEL=$!
    echo "$SENTINEL" >> "$E/pids"
}
alive() { kill -0 "$1" 2>/dev/null; }

cleanup_env() {
    if [ -n "$E" ] && [ -f "$E/pids" ]; then
        while read -r p; do
            [ -n "$p" ] || continue
            # only a pid whose command line is one of ours (sleep 3000/300 or the fake cargo)
            if ps -o command= -p "$p" 2>/dev/null | grep -Eq 'sleep (3000|300)|fake-cargo|build-agent\.sh'; then kill "$p" 2>/dev/null; fi
        done < "$E/pids"
    fi
    case $E in */bat.*) rm -rf "$E" ;; esac
    E=""
}

# mkenv: a fresh fake HOME laid out like the Mac, the agent "installed" the way README.md says, and the default fakes
# (everything allows a build). Sets E, H (home), SRC, UPD, LOG, A (the installed agent script), COMMIT.
mkenv() {
    tb=${TMPDIR:-$HOME/scratch/tmp}
    mkdir -p "$tb"
    E=$(mktemp -d "$tb/bat.XXXXXX") || exit 2
    trap cleanup_env EXIT
    trap 'cleanup_env; exit 130' INT TERM
    H=$E/home
    SRC=$H/LucinaNet-mac/src
    UPD="$H/Library/Application Support/LucinaNetUpdate"
    LOG=$H/Library/Logs/LucinaNet/build-agent.log
    A=$H/LucinaNet-mac/agent/build-agent.sh
    COMMIT=0123456789abcdef0123456789abcdef01234567
    FAKEDIR=$E/fake
    mkdir -p "$UPD" "$H/Library/Logs/LucinaNet" "$H/LucinaNet-mac/agent" "$H/.cargo/bin" "$FAKEDIR" \
        "$SRC/tests/media" "$SRC/scripts" "$SRC/tests/crash" "$SRC/tests/web" "$SRC/tests/fonts" "$SRC/tools/font-tofu-check"
    cp "$AGENT_DIR/build-agent.sh" "$AGENT_DIR/agent-checks.conf" "$AGENT_DIR/timeout-shim.sh" "$AGENT_DIR/stat-shim.sh" "$H/LucinaNet-mac/agent/"
    : > "$E/pids"
    printf 'refresh-mac manifest\n  command:  refresh-mac.sh\n  resolved: %s\n  subject:  x\n\nCOMPONENT REPOSITORY REVISION\nlucinanet                LucinaNet                                %s\n' "$COMMIT" "$COMMIT" > "$SRC/MANIFEST.txt"
    printf '%s\n' "$COMMIT" > "$UPD/eligible-commit"
    BUILD_AGENT_TEST=1; BUILD_AGENT_FAKE_AC=1; BUILD_AGENT_FAKE_IDLE_S=3600; BUILD_AGENT_FAKE_DISPLAY_ASLEEP=0; BUILD_AGENT_FAKE_DISPLAY_HELD=0
    BUILD_AGENT_FAKE_LID=open; BUILD_AGENT_FAKE_FREE_KB=99999999
    export BUILD_AGENT_TEST BUILD_AGENT_FAKE_AC BUILD_AGENT_FAKE_IDLE_S BUILD_AGENT_FAKE_DISPLAY_ASLEEP BUILD_AGENT_FAKE_DISPLAY_HELD BUILD_AGENT_FAKE_LID BUILD_AGENT_FAKE_FREE_KB FAKEDIR
}

# fakes_in_files: put the six fakes in files (@file) so a test can change them while the agent runs
fakes_in_files() {
    for fk in AC IDLE_S DISPLAY_ASLEEP DISPLAY_HELD LID FREE_KB; do
        case $fk in AC) fv=1 ;; IDLE_S) fv=3600 ;; DISPLAY_ASLEEP) fv=0 ;; DISPLAY_HELD) fv=0 ;; LID) fv=open ;; FREE_KB) fv=99999999 ;; esac
        printf '%s' "$fv" > "$E/fake-$fk"
        eval "BUILD_AGENT_FAKE_$fk=@$E/fake-$fk"
        eval "export BUILD_AGENT_FAKE_$fk"
    done
}
setfake() { printf '%s' "$2" > "$E/fake-$1"; }

# the fake cargo: mode "long" sleeps (a build that is still running), "ok" makes a binary, "fail" exits 3. It records
# its arguments, its environment and its nice value, and the pids of itself and its child in $FAKEDIR/cargo-pids.
fake_cargo() {
    cat > "$H/.cargo/bin/cargo" <<'EOF'
#!/bin/sh
# fake-cargo
echo "args: $*" >> "$FAKEDIR/cargo-calls"
echo "env: nice=$(ps -o ni= -p $$ | tr -d ' ') CARGO_INCREMENTAL=${CARGO_INCREMENTAL-unset} CARGO_PROFILE_RELEASE_DEBUG=${CARGO_PROFILE_RELEASE_DEBUG-unset} cwd=$(pwd)" >> "$FAKEDIR/cargo-calls"
case ${FAKE_CARGO_MODE:-ok} in
    long) sleep 300 & echo "$$ $!" >> "$FAKEDIR/cargo-pids"; touch "$FAKEDIR/cargo-running"; wait ;;
    stubborn) trap '' TERM; sleep 300 & echo "$$ $!" >> "$FAKEDIR/cargo-pids"; touch "$FAKEDIR/cargo-running"; while :; do sleep 1; done ;;
    fail) echo "error: something" >&2; exit 3 ;;
    lockfail) echo "error: the lock file $(pwd)/Cargo.lock needs to be updated but --locked was passed to prevent this" >&2; exit 101 ;;
    *) mkdir -p target/release && printf '#!/bin/sh\nexit 0\n' > target/release/lucinanet-servo && chmod +x target/release/lucinanet-servo ;;
esac
EOF
    chmod +x "$H/.cargo/bin/cargo"
    FAKE_CARGO_MODE=${1:-ok}; export FAKE_CARGO_MODE
}

# fake_checks: the scripts the agent calls inside the source tree, recording how they were called
fake_checks() {
    cat > "$SRC/tests/media/sink-check.sh" <<'EOF'
#!/bin/sh
echo "sink-check sink=$LUCINANET_MEDIA_SINK profile=$LUCINANET_PROFILE_DIR bin=$1" >> "$FAKEDIR/checks"
echo "page https://example.invalid/secret-title"   # a check may print a URL: it must never reach the log
[ "${FAKE_STOP_AFTER:-}" = sink-check ] && echo "test stop" > "$HOME/Library/Application Support/LucinaNetUpdate/build-agent.lock/stop-reason"
exit ${FAKE_SINK_RC:-0}
EOF
    cat > "$SRC/scripts/scroll-bench.sh" <<'EOF'
#!/bin/bash
echo "scroll-bench sink=$LUCINANET_MEDIA_SINK profile=$LUCINANET_PROFILE_DIR args=$*" >> "$FAKEDIR/checks"
out=; scales=2
while [ $# -gt 0 ]; do case $1 in --out) out=$2; shift 2;; --scales) scales=$2; shift 2;; *) shift;; esac; done
mkdir -p "$out/json"
for s in $(echo "$scales" | tr , ' '); do
    v=${FAKE_P50:-16.7}
    { printf '{"frames":[{"interval_ms":0.0,"paint_ms":1}'; i=0; while [ $i -lt ${FAKE_FRAMES:-20} ]; do printf ',{"interval_ms":%s,"paint_ms":5.0}' "$v"; i=$((i+1)); done; echo ']}'; } > "$out/json/long-s$s-rust-vsync-r1.json"
done
[ "${FAKE_STOP_AFTER:-}" = scroll-bench ] && echo "test stop" > "$HOME/Library/Application Support/LucinaNetUpdate/build-agent.lock/stop-reason"
exit ${FAKE_SCROLL_RC:-0}
EOF
    for f in tests/crash/run.sh tests/web/github-home.sh tests/fonts/font-check.sh; do
        n=$(basename "$f" .sh)
        [ "$f" = tests/crash/run.sh ] && n=crash
        cat > "$SRC/$f" <<EOF
#!/bin/sh
echo "$n sink=\$LUCINANET_MEDIA_SINK profile=\$LUCINANET_PROFILE_DIR args=\$*" >> "\$FAKEDIR/checks"
[ "\${FAKE_STOP_AFTER:-}" = "$n" ] && echo "test stop" > "\$HOME/Library/Application Support/LucinaNetUpdate/build-agent.lock/stop-reason"
exit \${FAKE_RC_$(echo "$n" | tr 'a-z-' 'A-Z_'):-0}
EOF
    done
    mkdir -p "$SRC/tools/font-tofu-check"
    echo '[package]' > "$SRC/tools/font-tofu-check/Cargo.toml"
}

# run_agent ARGS...: one agent run under the fake HOME, with the shell under test
run_agent() { HOME=$H "$AGENT_SH" "$A" "$@"; }
# bg_agent: the same in the background; sets AGENT_PID and records it
bg_agent() {
    HOME=$H "$AGENT_SH" "$A" > "$E/agent.out" 2>&1 &
    AGENT_PID=$!
    echo "$AGENT_PID" >> "$E/pids"
}
# wait_for FILE SECONDS: waits for a file to exist
wait_for() { w=0; while [ ! -e "$1" ] && [ "$w" -lt $(( $2 * 10 )) ]; do sleep 0.1; w=$((w + 1)); done; [ -e "$1" ]; }
# wait_gone PID SECONDS
wait_gone() { w=0; while alive "$1" && [ "$w" -lt $(( $2 * 10 )) ]; do sleep 0.1; w=$((w + 1)); done; ! alive "$1"; }
logtext() { cat "$LOG" 2>/dev/null; }
logged() { logtext | grep -Fq -- "$1"; }

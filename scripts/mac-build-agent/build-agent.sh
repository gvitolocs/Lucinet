#!/bin/bash
# build-agent.sh: the LucinaNet Mac build agent (change LN-C036, update slice U7). README.md says what it is, every
# condition, every path, how to pause it and how to remove it. LAYOUT.md says what happens to a built bundle.
#
# Started every 5 minutes by the LaunchAgent net.lucinanet.build-agent (user domain, never root, no sudo). Each start
# decides quickly and exits when a condition is not met or another instance runs. When everything holds it builds the
# eligible commit with the existing Mac procedure (docs/mac-tree.md), re-checks the conditions every 30 seconds while it
# runs and stops its own process group the moment one fails, then runs the muted headless checks and hands a passing
# bundle to the update client (stage_bundle, a no-op until change U3).
#
# Runs under /bin/bash (3.2 on macOS; the plist names it) because `set -m` (a process group per job) needs bash: dash
# refuses it without a tty. The syntax is POSIX-style anyway (no arrays, no [[ ]]), and no GNU-only flags, no
# `timeout`, no `setsid`, no `readlink -f`, no `date -d`, no `sed -i`. It reads no key, token or credential and never
# prompts.
#
# Modes (read-only, for the tests and for a person at a terminal):
#   build-agent.sh                run once as the LaunchAgent does
#   build-agent.sh --decide       print the decision ("build <commit>" or "skip: <reason>") and exit; no lock, no write
#   build-agent.sh --provider N   print one provider value (ac idle_s display_asleep display_held lid free_kb) and exit
set -u
umask 077

HERE=$(cd "$(dirname "$0")" && pwd)

# ---------------------------------------------------------------- paths (all under $HOME) and fixed numbers
PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
export PATH
TREE="$HOME/LucinaNet-mac"                       # the existing Mac build tree (docs/mac-tree.md)
SRC="$TREE/src"                                  # the assembled tree; the project lead refreshes it by hand (README.md)
OUTDIR="$TREE/out-agent"                         # built bundles: out-agent/<commit>/lucinanet-servo
CHK="$OUTDIR/checks"                             # the checks' work directory: ONE fixed directory under the agent's tree, wiped
                                                 # (through safe_rm) before each run of the checks; never built from input
UPD="$HOME/Library/Application Support/LucinaNetUpdate"   # the agent's own state directory, NOT the browser profile
LOGDIR="$HOME/Library/Logs/LucinaNet"
LOG="$LOGDIR/build-agent.log"
STATE="$UPD/build-agent-state.json"
LAST="$UPD/build-agent-last.json"
BASELINE="$UPD/build-agent-baseline"
RETRY="$UPD/build-agent-retry"                   # the commit whose network-dependent check already got its one more try
ELIGIBLE="$UPD/eligible-commit"
PAUSE="$UPD/build-agent.paused"
LOCK="$UPD/build-agent.lock"
CONF="$HERE/agent-checks.conf"
LOG_MAX=5242880                                  # 5 MiB, one rotation (.1)
IDLE_MIN_S=600                                   # 10 minutes without input
MIN_FREE_KB=15728640                             # 15 GiB in 1 KiB blocks
RECHECK_S=30                                     # re-check every 30 seconds while a build runs
TERM_GRACE_S=60                                  # then KILL our own group if TERM was ignored
BUILD_CMD_FEATURES="desktop,media"
# a build that can reach a user never has the `harness` feature (docs/harness-doors.md). Checked on the feature list
# here and on the built binary below (the marker is in its version line); same two checks as tools/release/harness-guard.sh.
HARNESS_MARKER="LUCINANET-HARNESS-BUILD"
case ",$BUILD_CMD_FEATURES," in *,harness,*) echo "build-agent: BUILD_CMD_FEATURES names harness: refusing" >&2; exit 1 ;; esac

# ---------------------------------------------------------------- test fakes: honoured ONLY with BUILD_AGENT_TEST=1
TESTING=0
[ "${BUILD_AGENT_TEST:-}" = 1 ] && TESTING=1
if [ "$TESTING" = 1 ]; then
    RECHECK_S=${BUILD_AGENT_RECHECK_S:-$RECHECK_S}
    TERM_GRACE_S=${BUILD_AGENT_TERM_GRACE_S:-$TERM_GRACE_S}
fi

# fake NAME: prints the fake value and returns 0 when BUILD_AGENT_FAKE_<NAME> is set and tests are on. A value that
# starts with @ names a file whose content is read at each call (so a test can change it while a build runs).
fake() {
    [ "$TESTING" = 1 ] || return 1
    # a fixed list of names: no eval, nothing a caller could inject
    case $1 in
        AC) fv=${BUILD_AGENT_FAKE_AC-__unset__} ;;
        IDLE_S) fv=${BUILD_AGENT_FAKE_IDLE_S-__unset__} ;;
        DISPLAY_ASLEEP) fv=${BUILD_AGENT_FAKE_DISPLAY_ASLEEP-__unset__} ;;
        DISPLAY_HELD) fv=${BUILD_AGENT_FAKE_DISPLAY_HELD-__unset__} ;;
        LID) fv=${BUILD_AGENT_FAKE_LID-__unset__} ;;
        FREE_KB) fv=${BUILD_AGENT_FAKE_FREE_KB-__unset__} ;;
        *) return 1 ;;
    esac
    [ "$fv" = "__unset__" ] && return 1
    case $fv in @*) fv=$(cat "${fv#@}" 2>/dev/null) ;; esac
    printf '%s' "$fv"
}

# ---------------------------------------------------------------- log, state, small helpers
now() { date '+%Y-%m-%dT%H:%M:%S%z'; }

# safe_rm FLAGS PATH: the ONLY way this script deletes anything (-f or -rf, ONE path). Refuses an empty path, `/`, a
# path equal to $HOME, a relative path, a path containing `..`, a path shorter than 20 characters, and any path that is
# not strictly below $HOME. Every operand is a fixed path under the agent's own directories (UPD, LOCK, CHK).
safe_rm() {
    sr_flags=${1-}; sr_p=${2-}
    case $sr_flags in -f|-rf) ;; *) echo "safe_rm: bad flags" >&2; return 2 ;; esac
    if [ -z "${HOME-}" ] || [ "$HOME" = / ]; then echo "safe_rm: refused: no usable HOME" >&2; return 2; fi
    case $sr_p in
        ''|/|"$HOME"|"$HOME"/) echo "safe_rm: refused: empty, / or HOME" >&2; return 2 ;;
        /*) ;;
        *) echo "safe_rm: refused: not absolute" >&2; return 2 ;;
    esac
    case $sr_p in *..*) echo "safe_rm: refused: contains .." >&2; return 2 ;; esac
    if [ "${#sr_p}" -lt 20 ]; then echo "safe_rm: refused: too short" >&2; return 2; fi
    case $sr_p in "$HOME"/?*) ;; *) echo "safe_rm: refused: not below HOME" >&2; return 2 ;; esac
    rm "$sr_flags" -- "$sr_p"
}

# One line per decision, human readable. Never a URL, a title, a history entry or anything from a profile: only
# commits, states, reasons, check names and durations. Size cap 5 MiB, one rotation.
log() {
    if [ -f "$LOG" ]; then
        lsz=$(wc -c < "$LOG" 2>/dev/null | tr -d ' ')
        if [ "${lsz:-0}" -ge "$LOG_MAX" ]; then mv -f "$LOG" "$LOG.1"; fi
    fi
    printf '%s %s\n' "$(now)" "$*" >> "$LOG"
}

# json_get FILE KEY: the string value of a one-field-per-line file written by json_write below.
json_get() {
    [ -f "$1" ] || return 0
    sed -n "s/^ *\"$2\": *\"\\([^\"]*\\)\".*/\\1/p" "$1" | head -n1
}

# atomic file write: content on stdin
atomic_write() {
    cat > "$1.tmp.$$" && mv -f "$1.tmp.$$" "$1"
}

# write_state STATE REASON: build-agent-state.json (fields state, since, last_result, last_commit; reason as an aid)
write_state() {
    ws_state=$1; ws_reason=$2
    ws_since=$(json_get "$STATE" since)
    if [ "$(json_get "$STATE" state)" != "$ws_state" ] || [ "$(json_get "$STATE" reason)" != "$ws_reason" ] || [ -z "$ws_since" ]; then
        ws_since=$(now)
    fi
    atomic_write "$STATE" <<EOF
{
  "state": "$ws_state",
  "reason": "$ws_reason",
  "since": "$ws_since",
  "last_result": "$(json_get "$STATE" last_result)",
  "last_commit": "$(json_get "$STATE" last_commit)"
}
EOF
}

# conf KEY DEFAULT: a value from agent-checks.conf (key=value, # starts a comment)
conf() {
    cv=$(sed -n "s/^$1=\\([^#]*\\).*/\\1/p" "$CONF" 2>/dev/null | head -n1 | tr -d ' \t\r')
    if [ -n "$cv" ]; then printf '%s' "$cv"; else printf '%s' "$2"; fi
}

# ---------------------------------------------------------------- providers (each can be faked, see fake())
# AC power: `pmset -g batt` prints "Now drawing from 'AC Power'" (also on a desktop Mac).
prov_ac() {
    if pv=$(fake AC); then printf '%s\n' "$pv"; return 0; fi
    if pmset -g batt 2>/dev/null | grep -q 'AC Power'; then echo 1; else echo 0; fi
}

# Seconds without keyboard/mouse input: `ioreg -c IOHIDSystem` HIDIdleTime is in nanoseconds. Unreadable = 0 (active).
prov_idle_s() {
    if pv=$(fake IDLE_S); then printf '%s\n' "$pv"; return 0; fi
    ioreg -c IOHIDSystem 2>/dev/null | awk '
        /"HIDIdleTime"/ { n = $NF; if (n ~ /^[0-9]+$/) { printf "%d\n", n / 1000000000; found = 1 } exit }
        END { if (!found) print 0 }'
}

# Display asleep: ABSENT ON APPLE SILICON (C8). The class this once read, `ioreg -n IODisplayWrapper` (with its
# "CurrentPowerState" / "MaxPowerState"), does not exist there: on macOS 27.0.1, M4 laptop, display awake, the output has
# 2219 lines and none contains IODisplayWrapper, CurrentPowerState or MaxPowerState (tests/fixtures/macos-27.0.1/
# ioreg-n-IODisplayWrapper.note.txt, which tests/test-decision.sh checks). So the answer is always 0 = not asleep, never
# guessed true, and presence while idle is decided by the idle time and by prov_display_held. (`ioreg -r -k
# AppleClamshellState` carries an IOPowerManagement line too: it is the SYSTEM's, not a display's.) Only the test fake
# can answer 1.
prov_display_asleep() {
    if pv=$(fake DISPLAY_ASLEEP); then printf '%s\n' "$pv"; return 0; fi
    echo 0
}

# Display held awake: the count of the system-wide `PreventUserIdleDisplaySleep` assertion in `pmset -g assertions`
# (a film, a call or a presentation holds the display awake; "Assertion status system-wide:" lists one line per kind,
# e.g. "   PreventUserIdleDisplaySleep    0"). Prints the number, or "unreadable" when pmset or the line is missing.
# The agent only READS assertions: it adds none (on AC `pmset -g` shows `sleep 0`, the Mac does not idle-sleep).
prov_display_held() {
    if pv=$(fake DISPLAY_HELD); then printf '%s\n' "$pv"; return 0; fi
    pmset -g assertions 2>/dev/null | awk '
        /^ *PreventUserIdleDisplaySleep +[0-9]+ *$/ { print $2; found = 1; exit }
        END { if (!found) print "unreadable" }'
}

# Lid: open | closed_ext | closed. `ioreg -r -k AppleClamshellState -d 4` says Yes when the lid is shut. A shut lid
# with an external display (clamshell mode) does not force sleep; without one it does. No key (a desktop Mac) = open.
prov_lid() {
    if pv=$(fake LID); then printf '%s\n' "$pv"; return 0; fi
    st=$(ioreg -r -k AppleClamshellState -d 4 2>/dev/null | awk '/"AppleClamshellState"/ { print $NF; exit }')
    if [ "$st" = "Yes" ]; then
        if system_profiler SPDisplaysDataType 2>/dev/null | grep -Eiq 'Connection Type: *(Thunderbolt|DisplayPort|HDMI|DVI)'; then
            echo closed_ext
        else
            echo closed
        fi
    else
        echo open
    fi
}

# Free space in KiB on the volume that holds the build directory (df -kP: Available is the 4th column).
prov_free_kb() {
    if pv=$(fake FREE_KB); then printf '%s\n' "$pv"; return 0; fi
    fdir=$TREE
    [ -d "$fdir" ] || fdir=$HOME
    df -kP "$fdir" 2>/dev/null | awk 'NR == 2 { print $4; found = 1 } END { if (!found) print 0 }'
}

# ---------------------------------------------------------------- the conditions
# conditions_ok: 0 when every run-time condition holds; otherwise 1 with REASON set. Used for the start decision and,
# every 30 seconds, by the watcher of a running build.
conditions_ok() {
    if [ -f "$PAUSE" ]; then REASON="paused"; return 1; fi
    c_ac=$(prov_ac)
    if [ "$c_ac" != 1 ]; then REASON="not on AC power"; return 1; fi
    c_lid=$(prov_lid)
    if [ "$c_lid" = closed ]; then REASON="lid closed without external display"; return 1; fi
    c_idle=$(prov_idle_s)
    case $c_idle in ''|*[!0-9]*) c_idle=0 ;; esac
    if [ "$c_idle" -lt "$IDLE_MIN_S" ]; then
        c_disp=$(prov_display_asleep)
        if [ "$c_disp" != 1 ]; then REASON="user active"; return 1; fi
    else
        # idle over the limit with the display awake can be a film, a call or a presentation: a display held awake
        # (PreventUserIdleDisplaySleep > 0) means a user is present. Unreadable = present.
        c_held=$(prov_display_held)
        case $c_held in
            0) ;;
            *) REASON="user present (display held awake)"; return 1 ;;
        esac
    fi
    c_free=$(prov_free_kb)
    case $c_free in ''|*[!0-9]*) c_free=0 ;; esac
    if [ "$c_free" -lt "$MIN_FREE_KB" ]; then REASON="low disk space"; return 1; fi
    return 0
}

# Interface 1: the eligible commit is whatever the update client wrote after verifying the server's signed
# statement. The agent never fetches or trusts anything itself. One line, a full 40-hex hash.
read_eligible() {
    [ -r "$ELIGIBLE" ] || return 1
    rc_c=$(head -n1 "$ELIGIBLE" 2>/dev/null | tr -d ' \r\t')
    case $rc_c in ''|*[!0-9a-f]*) return 1 ;; esac
    [ "${#rc_c}" -eq 40 ] || return 1
    printf '%s' "$rc_c"
}

# The source tree is put there by the project lead by hand (the agent holds no ssh, rsync or credential; later a signed
# source bundle, README.md). It is the right one when its MANIFEST.txt names the eligible commit as the revision.
src_at_commit() {
    [ -f "$SRC/MANIFEST.txt" ] || return 1
    grep -Eq "^ *resolved: +$1\$|^lucinanet +[A-Za-z]+ +$1\$" "$SRC/MANIFEST.txt"
}

# decide: sets DECISION=build|skip, REASON, COMMIT. Order is part of the contract (the first failing wins):
# paused, no eligible commit, already built, source tree not at the commit, AC, lid, idle/display, disk.
decide() {
    DECISION=skip; REASON=""; COMMIT=""
    if [ -f "$PAUSE" ]; then REASON="paused"; return 0; fi
    if ! COMMIT=$(read_eligible); then COMMIT=""; REASON="no eligible commit"; return 0; fi
    if [ "$(json_get "$STATE" last_commit)" = "$COMMIT" ]; then REASON="already built"; return 0; fi
    if ! src_at_commit "$COMMIT"; then REASON="source tree not at eligible commit"; return 0; fi
    if ! conditions_ok; then return 0; fi
    DECISION=build
}

# ---------------------------------------------------------------- single instance, process groups
LOCKED=0
lock_holder_alive() {
    [ -n "$1" ] || return 1
    kill -0 "$1" 2>/dev/null || return 1
    ps -o command= -p "$1" 2>/dev/null | grep -q 'build-agent\.sh'
}

acquire_lock() {
    if mkdir "$LOCK" 2>/dev/null; then echo $$ > "$LOCK/pid"; LOCKED=1; return 0; fi
    al_i=0
    while [ ! -s "$LOCK/pid" ] && [ "$al_i" -lt 2 ]; do sleep 1; al_i=$((al_i + 1)); done
    al_pid=$(cat "$LOCK/pid" 2>/dev/null)
    if lock_holder_alive "$al_pid"; then return 1; fi
    log "lock: stale lock of pid ${al_pid:-unknown} removed"
    safe_rm -f "$LOCK/pid"; safe_rm -f "$LOCK/pgid"; safe_rm -f "$LOCK/stop-reason"
    rmdir "$LOCK" 2>/dev/null || return 1
    mkdir "$LOCK" 2>/dev/null || return 1
    echo $$ > "$LOCK/pid"; LOCKED=1
    return 0
}

# kill_group LEADER SIGNAL: signal the process group of a LEADER this script started. The pgid must equal the
# leader's pid (it was started under set -m, so it is its own group) or nothing is sent. Never by name.
kill_group() {
    kg_pg=$(ps -o pgid= -p "$1" 2>/dev/null | tr -d ' ')
    if [ -z "$kg_pg" ] || [ "$kg_pg" != "$1" ]; then return 1; fi
    kill -s "$2" -- "-$kg_pg" 2>/dev/null
}

WPID=""
# run_group OUTFILE CMD...: run CMD in its own process group (set -m), in $GROUP_CWD, output to OUTFILE (not the
# log: a build prints crate names and paths). The group leader's pid is in $LOCK/pgid while it runs so the watcher
# and the signal handler know which group is ours.
GROUP_CWD=$HOME
run_group() {
    rg_out=$1; shift
    # a stop that landed between two groups holds: no further group starts (C5)
    if stopped_p; then return 75; fi
    set -m
    ( cd "$GROUP_CWD" && exec "$@" ) >> "$rg_out" 2>&1 &
    rg_pid=$!
    set +m
    echo "$rg_pid" > "$LOCK/pgid"
    # a stop written while this group was starting (before its pgid was in $LOCK, so the watcher or the signal handler
    # had no group to signal and the watcher has ended) is acted on here
    if stopped_p; then reap_group "$rg_pid"; fi
    wait "$rg_pid"
    rg_rc=$?
    # a trapped signal interrupts the first wait: reap for real
    if kill -0 "$rg_pid" 2>/dev/null; then wait "$rg_pid"; rg_rc=$?; fi
    safe_rm -f "$LOCK/pgid"
    return $rg_rc
}

# The watcher: its own group, a loop inside this same script instance. Every $RECHECK_S it re-checks the run-time
# conditions; the first failure writes the reason and sends TERM to the running group (kill -s TERM -- -<pgid>,
# verified), then KILL to that same group if it is still there after the grace period.
MAIN_PID=$$

# reap_group LEADER: TERM to the group of a leader this script started, then KILL to the same group when the leader is
# still there after the grace period. Returns when the leader is gone.
reap_group() {
    rp_gp=$1
    kill_group "$rp_gp" TERM || return 0
    rp_i=0
    while [ "$rp_i" -lt "$TERM_GRACE_S" ]; do
        sleep 1; rp_i=$((rp_i + 1))
        if [ "$(ps -o pgid= -p "$rp_gp" 2>/dev/null | tr -d ' ')" != "$rp_gp" ]; then return 0; fi
    done
    kill_group "$rp_gp" KILL
}

watcher() {
    while :; do
        sleep "$RECHECK_S"
        if ! kill -0 "$MAIN_PID" 2>/dev/null; then
            # the agent died without its handler (SIGKILL, crash): the build group (its own group, not launchd's) would
            # run on unattended and unwatched. Stop the group named in $LOCK/pgid before this watcher ends.
            w_gp=$(cat "$LOCK/pgid" 2>/dev/null)
            [ -n "$w_gp" ] && reap_group "$w_gp"
            exit 0
        fi
        if conditions_ok; then continue; fi
        printf '%s\n' "$REASON" > "$LOCK/stop-reason"
        w_gp=$(cat "$LOCK/pgid" 2>/dev/null)
        [ -n "$w_gp" ] && reap_group "$w_gp"
        exit 0
    done
}

start_watcher() {
    set -m
    ( watcher ) &
    WPID=$!
    set +m
}

stop_watcher() {
    [ -n "$WPID" ] || return 0
    kill_group "$WPID" TERM
    WPID=""
}

# A TERM/INT/HUP to the agent (launchctl bootout): stop the group we started, if any, and end as "stopped".
on_signal() {
    printf '%s\n' "agent terminated" > "$LOCK/stop-reason" 2>/dev/null
    os_gp=$(cat "$LOCK/pgid" 2>/dev/null)
    if [ -n "$os_gp" ]; then kill_group "$os_gp" TERM; return 0; fi
    exit 0
}

cleanup() {
    stop_watcher
    if [ "$LOCKED" = 1 ] && [ "$(cat "$LOCK/pid" 2>/dev/null)" = "$$" ]; then
        safe_rm -f "$LOCK/pid"; safe_rm -f "$LOCK/pgid"; safe_rm -f "$LOCK/stop-reason"
        rmdir "$LOCK" 2>/dev/null
    fi
}

# ---------------------------------------------------------------- interface 2: staging
# stage_bundle BUNDLE_DIR COMMIT. A DOCUMENTED NO-OP until the update client (change U3) exists. U3 replaces the body
# with:   lucinanet-update stage "$1" --commit "$2"
# The agent names what it builds by COMMIT; the update client (not the agent) maps it to the SERIAL of the signed
# manifest entry (SPEC-lucinanet-update-core.md 4.1b) and installs versions/<serial>/. The stub moves nothing, touches
# no bundle and no app, and returns 0. It stays a stub in this revision, as does read_eligible (the eligible commit).
stage_bundle() {
    log "stage: update client not installed"
    return 0
}

# ---------------------------------------------------------------- the checks (muted, headless, never a window)
# run_check NAME CMD...: one check, in the group runner, muted, profile none; one log line; returns the exit code.
run_check() {
    rc_name=$1; shift
    if stopped_p; then return 75; fi          # a stop that landed between two checks holds (C5)
    rc_t0=$(date +%s)
    mkdir -p "$CHK/tmp"
    run_group "$CHK/$rc_name.out" env LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none TMPDIR="$CHK/tmp" "$@"
    rc_rc=$?
    log "check $rc_name: exit $rc_rc ($(( $(date +%s) - rc_t0 )) s)"
    return $rc_rc
}

stopped_p() { [ -f "$LOCK/stop-reason" ]; }

# net_check_p NAME: the checks that need the network (C7): a failure there says little about the commit
net_check_p() { case $1 in crash-pages|web-github-home) return 0 ;; esac; return 1; }

# p50 and count of the positive frame intervals of one scroll-bench json: "<p50> <n>" or "none 0"
scroll_p50() {
    grep -o '"interval_ms": *[0-9.eE+-]*' "$1" 2>/dev/null | sed 's/.*: *//' | awk '$1 + 0 > 0' | sort -n | awk '
        { a[NR] = $1 }
        END { if (NR == 0) { print "none 0"; exit }
              if (NR % 2) m = a[(NR + 1) / 2]; else m = (a[NR / 2] + a[NR / 2 + 1]) / 2
              print m, NR }'
}

num_le() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a + 0 <= b + 0) }'; }

check_scroll() {
    cs_scales=$(conf scroll_scales 2,1)
    cs_steps=$(conf scroll_steps 30)
    cs_min=$(conf scroll_min_frames 10)
    cs_reg=$(conf scroll_regress_ms 4)
    cs_out="$CHK/scroll"
    mkdir -p "$cs_out"
    # the long synthetic page only: no network, nothing of anyone's, offscreen (--render) as docs/specs/scroll-bench.md
    run_check scroll-bench bash "$SRC/scripts/scroll-bench.sh" "$BIN" --pages long --scales "$cs_scales" \
        --steps "$cs_steps" --runs 1 --out "$cs_out" || return 1
    NEWBASE=""
    for cs_s in $(printf '%s' "$cs_scales" | tr ',' ' '); do
        cs_res=$(scroll_p50 "$cs_out/json/long-s${cs_s}-rust-vsync-r1.json")
        cs_p=${cs_res% *}; cs_n=${cs_res#* }
        if [ "$cs_p" = none ] || [ "$cs_n" -lt "$cs_min" ]; then
            log "check scroll-bench: scale $cs_s only $cs_n frames (need $cs_min)"; return 1
        fi
        cs_cap=$(conf "scroll_max_p50_ms_s$cs_s" 50)
        if ! num_le "$cs_p" "$cs_cap"; then
            log "check scroll-bench: scale $cs_s p50 $cs_p ms over the cap $cs_cap ms"; return 1
        fi
        cs_prev=$(sed -n "s/^scroll_p50_s$cs_s=//p" "$BASELINE" 2>/dev/null | head -n1)
        if [ -n "$cs_prev" ] && ! num_le "$cs_p" "$(awk -v a="$cs_prev" -v b="$cs_reg" 'BEGIN { print a + b }')"; then
            log "check scroll-bench: scale $cs_s p50 $cs_p ms is more than $cs_reg ms over the previous build ($cs_prev ms)"; return 1
        fi
        log "check scroll-bench: scale $cs_s p50 $cs_p ms over $cs_n frames (previous ${cs_prev:-none})"
        NEWBASE="${NEWBASE}scroll_p50_s$cs_s=$cs_p
"
    done
    return 0
}

# skip_log NAME WHY
skip_log() { log "check $1: skipped ($2)"; }

# run_checks: sets FAILED to the name of the first failed check. Returns 0 only when none failed.
run_checks() {
    FAILED=""
    safe_rm -rf "$CHK"; mkdir -p "$CHK/shim"
    # GNU timeout is not on a Mac and tests/crash/run.sh also uses `stat -c`: put small shims first on PATH for the
    # checks only when the real ones are missing. They kill only the group they started (timeout-shim.sh).
    if ! command -v timeout >/dev/null 2>&1; then
        cp "$HERE/timeout-shim.sh" "$CHK/shim/timeout" && chmod +x "$CHK/shim/timeout"
    fi
    if ! stat -c %s "$HERE" >/dev/null 2>&1; then
        cp "$HERE/stat-shim.sh" "$CHK/shim/stat" && chmod +x "$CHK/shim/stat"
    fi
    PATH="$CHK/shim:$PATH"; export PATH
    GROUP_CWD=$SRC

    # (1) the mute proof comes first; if it fails (or cannot run) NOTHING else runs
    if [ ! -f "$SRC/tests/media/sink-check.sh" ]; then
        log "check sink-check: tests/media/sink-check.sh missing at this commit: mute not provable, nothing else runs"
        FAILED=sink-check; return 1
    fi
    if ! run_check sink-check sh "$SRC/tests/media/sink-check.sh" "$BIN"; then
        stopped_p && return 1
        FAILED=sink-check; return 1
    fi
    stopped_p && return 1

    # (2) scroll bench
    if [ -f "$SRC/scripts/scroll-bench.sh" ]; then
        if ! check_scroll; then stopped_p && return 1; FAILED=scroll-bench; return 1; fi
    else
        skip_log scroll-bench "scripts/scroll-bench.sh not present at this commit"
    fi
    stopped_p && return 1

    # (3) crash and hang pages: what exists at this commit
    if [ "$(conf run_crash_pages 1)" = 1 ] && [ -f "$SRC/tests/crash/run.sh" ]; then
        if ! run_check crash-pages bash "$SRC/tests/crash/run.sh" --bin "$BIN" --out "$CHK/crash"; then
            stopped_p && return 1; FAILED=crash-pages; return 1
        fi
    else
        skip_log crash-pages "tests/crash/run.sh not present or switched off"
    fi
    stopped_p && return 1
    if [ "$(conf run_github_home 1)" = 1 ] && [ -f "$SRC/tests/web/github-home.sh" ]; then
        run_check web-github-home sh "$SRC/tests/web/github-home.sh" --bin "$BIN" --out "$CHK/web"
        w_rc=$?
        if [ "$w_rc" = 77 ]; then skip_log web-github-home "no network"
        elif [ "$w_rc" != 0 ]; then stopped_p && return 1; FAILED=web-github-home; return 1; fi
    else
        skip_log web-github-home "tests/web/github-home.sh not present or switched off"
    fi
    stopped_p && return 1
    # (3b) a thread-death crash page: it may not have landed at this commit; any tests/crash/*thread*.sh is run
    # with the same --bin/--out convention as tests/crash/run.sh, and its absence is logged
    td_found=0
    for td in "$SRC"/tests/crash/*thread*.sh; do
        [ -f "$td" ] || continue
        td_found=1
        if ! run_check thread-death bash "$td" --bin "$BIN" --out "$CHK/thread-death"; then
            stopped_p && return 1; FAILED=thread-death; return 1
        fi
        stopped_p && return 1
    done
    [ "$td_found" = 1 ] || skip_log thread-death "no tests/crash/*thread*.sh at this commit"
    stopped_p && return 1

    # (4) the font page: with the tofu tool when the tool project is there, else nothing to score
    if [ -f "$SRC/tests/fonts/font-check.sh" ] && [ -f "$SRC/tools/font-tofu-check/Cargo.toml" ]; then
        f_max=$(conf font_max_tofu "")
        if [ -n "$f_max" ]; then
            run_check font-check sh "$SRC/tests/fonts/font-check.sh" --bin "$BIN" --out "$CHK/fonts" --max-tofu "$f_max"
            f_rc=$?
        else
            run_check font-check sh "$SRC/tests/fonts/font-check.sh" --bin "$BIN" --out "$CHK/fonts"
            f_rc=$?
        fi
        if [ "$f_rc" != 0 ]; then stopped_p && return 1; FAILED=font-check; return 1; fi
    else
        skip_log font-check "tests/fonts/font-check.sh or tools/font-tofu-check not present at this commit"
    fi
    stopped_p && return 1
    return 0
}

# ---------------------------------------------------------------- one build
# prune_bundles: retention (C6). Keep the newest three out-agent/<commit>/ (by modification time) and delete the older
# ones through safe_rm, only when the name is exactly 40 lowercase hex characters and the entry is a real directory
# directly under $OUTDIR (so `checks`, any other name and any symlink stay). The commit just built is never removed.
# Every removal is logged.
prune_bundles() {
    pb_n=0
    for pb_d in $(ls -1t "$OUTDIR" 2>/dev/null); do
        case $pb_d in *[!0-9a-f]*) continue ;; esac
        [ "${#pb_d}" -eq 40 ] || continue
        [ -d "$OUTDIR/$pb_d" ] && [ ! -L "$OUTDIR/$pb_d" ] || continue
        pb_n=$((pb_n + 1))
        [ "$pb_n" -gt 3 ] || continue
        [ "$pb_d" = "${COMMIT:-}" ] && continue
        if safe_rm -rf "$OUTDIR/$pb_d"; then log "retention: removed out-agent/$pb_d (older than the newest three)"; fi
    done
}

# finish RESULT [FAILED_CHECK]: last-json, state, one log line. A commit is remembered as built for ok, check-failed
# and build-failed (a rebuild would give the same answer); a stopped run is not, so the next window resumes it.
finish() {
    fi_res=$1; fi_fail=${2:-}
    fi_end=$(now)
    atomic_write "$LAST" <<EOF
{
  "commit": "$COMMIT",
  "started": "$STARTED",
  "ended": "$fi_end",
  "result": "$fi_res",
  "failed_check": "$fi_fail"
}
EOF
    fi_lc=$(json_get "$STATE" last_commit)
    case $fi_res in ok|check-failed|build-failed) fi_lc=$COMMIT ;; esac
    atomic_write "$STATE" <<EOF
{
  "state": "idle",
  "reason": "",
  "since": "$fi_end",
  "last_result": "$fi_res",
  "last_commit": "$fi_lc"
}
EOF
    log "result: $fi_res${fi_fail:+ ($fi_fail)} commit $COMMIT, $(( $(date +%s) - T0 )) s"
    prune_bundles
}

do_build() {
    STARTED=$(now); T0=$(date +%s)
    log "decision: build commit $COMMIT"
    write_state building ""
    mkdir -p "$OUTDIR/$COMMIT" || { finish build-failed; return; }
    safe_rm -f "$LOCK/stop-reason"
    start_watcher
    GROUP_CWD=$SRC
    BLOG="$OUTDIR/$COMMIT/build.log"
    log "build: cargo build --locked --release -j 4 -p lucinanet-servo --features $BUILD_CMD_FEATURES (output in the build tree)"
    # the existing Mac procedure (docs/mac-tree.md), at nice 10, at most 4 jobs, no incremental, no debug info; --locked:
    # an unattended build never re-resolves dependencies (a Cargo.lock that needs an update is a build failure)
    : > "$BLOG"
    run_group "$BLOG" env CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 nice -n 10 \
        cargo build --locked --release -j 4 -p lucinanet-servo --features "$BUILD_CMD_FEATURES"
    b_rc=$?
    if stopped_p; then
        log "stopped: $(cat "$LOCK/stop-reason") (during build; the next window resumes from the compiled crates in target/)"
        finish stopped; return
    fi
    if [ "$b_rc" != 0 ]; then
        if grep -q 'needs to be updated but --locked was passed' "$BLOG" 2>/dev/null; then
            log "build failed: Cargo.lock does not match the manifests (--locked: an unattended build never re-resolves; exit $b_rc, see $BLOG)"
        else
            log "build failed: exit $b_rc (see $BLOG)"
        fi
        finish build-failed; return
    fi
    BIN="$OUTDIR/$COMMIT/lucinanet-servo"
    if ! cp "$SRC/target/release/lucinanet-servo" "$BIN"; then
        log "build failed: no binary at target/release/lucinanet-servo"
        finish build-failed; return
    fi
    if grep -aqF -- "$HARNESS_MARKER" "$BIN"; then
        log "build failed: $BIN is a harness build (marker $HARNESS_MARKER): never staged"
        finish build-failed; return
    fi
    log "build: ok, $(( $(date +%s) - T0 )) s; muted headless checks next"
    write_state checking ""
    if ! run_checks; then
        if stopped_p; then
            log "stopped: $(cat "$LOCK/stop-reason") (during checks)"
            finish stopped; return
        fi
        log "check failed: $FAILED: nothing staged"
        # C7: a commit whose failed check depends on the network gets ONE more try in a later window before it is
        # remembered as check-failed (a retry is not "built": the next window runs it again)
        if net_check_p "$FAILED" && [ "$(head -n1 "$RETRY" 2>/dev/null | tr -d " \r\t")" != "$COMMIT" ]; then
            printf '%s\n' "$COMMIT" | atomic_write "$RETRY"
            log "check $FAILED needs the network: one more try in a later window before $COMMIT is remembered as check-failed"
            finish check-retry "$FAILED"; return
        fi
        safe_rm -f "$RETRY"
        finish check-failed "$FAILED"; return
    fi
    safe_rm -f "$RETRY"
    if [ -n "${NEWBASE:-}" ]; then printf '%s' "$NEWBASE" | atomic_write "$BASELINE"; fi
    write_state staging ""
    stage_bundle "$OUTDIR/$COMMIT" "$COMMIT"
    finish ok
}

# ---------------------------------------------------------------- main
main() {
    case ${1:-} in
        --decide) decide; if [ "$DECISION" = build ]; then echo "build $COMMIT"; else echo "skip: $REASON"; fi; exit 0 ;;
        --provider)
            case ${2:-} in
                ac) prov_ac ;; idle_s) prov_idle_s ;; display_asleep) prov_display_asleep ;; display_held) prov_display_held ;; lid) prov_lid ;; free_kb) prov_free_kb ;;
                *) echo "usage: $0 --provider ac|idle_s|display_asleep|display_held|lid|free_kb" >&2; exit 2 ;;
            esac
            exit 0 ;;
        '') ;;
        *) echo "usage: $0 [--decide | --provider NAME]" >&2; exit 2 ;;
    esac
    mkdir -p "$UPD" "$LOGDIR" || exit 1
    acquire_lock || exit 0              # another instance runs: exit at once
    trap cleanup EXIT
    trap 'on_signal TERM' TERM
    trap 'on_signal INT' INT
    trap 'on_signal HUP' HUP
    decide
    if [ "$DECISION" != build ]; then
        if [ "$REASON" = paused ]; then nst=paused; else nst=idle; fi
        # one line per CHANGE of decision, not one every 5 minutes
        if [ "$(json_get "$STATE" state)" != "$nst" ] || [ "$(json_get "$STATE" reason)" != "$REASON" ]; then
            log "decision: skip: $REASON"
        fi
        write_state "$nst" "$REASON"
        exit 0
    fi
    do_build
    exit 0
}

main "$@"

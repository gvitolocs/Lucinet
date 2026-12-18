#!/bin/sh
# popup-ax-close (LN-C163 bug 1): does the browser still answer after a pop-up tab closes?
#   tests/web/popup-ax-close.sh [--bin PATH] [--ctl PATH] [--hold SECONDS]
#
# What this gates. Closing the tab in view runs `Browser::switched` for the one shown again, and that calls
# `WebView::set_accessibility_active(true)`. Servo answers the call by handing two trees to
# `Delegate::notify_accessibility_tree_update` on the calling thread - the webview's own root node, then the document's -
# and only then returns the tree id. `PageAx`'s mutex is not reentrant, so the old `fill_ax`, which asked the web view
# for the viewport, the load and the strip while holding that lock, deadlocked the engine thread inside the callback:
# the window stopped painting, and every later request on the accessibility socket came back
# `no answer from <socket>: Resource temporarily unavailable (os error 11)`.
#
# So the assertion here is a clock, not a picture. With the tree open, a pop-up is opened with `window.open`, loaded and
# closed - once by its own script and once through `lucinet-ctl tabs close`, both of them the shown tab closing - and
# after each close `status` and `tree` must answer within a couple of seconds. The replies' words are scored too, since
# a `switched` that parked before it mirrored the strip would answer fast and say the wrong thing.
#
# Needs a harness build (tools/build-harness.sh): the socket's path is the `LUCINANET_AX` door, and the run is kept up by
# `LUCINANET_RENDER_HOLD`. `lucinet-ctl` is the same workspace's binary
# (`cargo build -p lucinanet-ax --bin lucinet-ctl`). Portable sh. No network, no media, no profile.
# Exit: 0 the browser answered after both closes, 1 any reply hung or said the wrong thing, 2 nothing to run.
set -u

name=popup-ax-close
bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
ctl=${LUCINET_CTL:-}
hold=80
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        --ctl) ctl=$2; shift 2 ;;
        --hold) hold=$2; shift 2 ;;
        -h|--help) echo "usage: $0 [--bin PATH] [--ctl PATH] [--hold SECONDS]"; exit 0 ;;
        *) echo "$name: unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "$name: no executable at $bin (tools/build-harness.sh)" >&2; exit 2; }
"$bin" --version 2>/dev/null | grep -q LUCINANET-HARNESS-BUILD \
    || { echo "$name: $bin is not a harness build, so LUCINANET_AX opens no socket at a path of ours" >&2; exit 2; }

# `lucinet-ctl` beside the browser is what a probe build leaves; failing that, whatever is on PATH.
if [ -z "$ctl" ]; then
    if [ -x "$(dirname "$bin")/lucinet-ctl" ]; then ctl=$(dirname "$bin")/lucinet-ctl; else ctl=$(command -v lucinet-ctl || true); fi
fi
[ -n "$ctl" ] && [ -x "$ctl" ] \
    || { echo "$name: no lucinet-ctl (cargo build -p lucinanet-ax --bin lucinet-ctl), or pass it: --ctl PATH" >&2; exit 2; }

# `timeout` is GNU; macOS ships none (coreutils names it gtimeout). Without one the request still gives up on its own
# socket read, so the hung case is caught by the exit status rather than by the clock.
if command -v timeout >/dev/null 2>&1; then to=timeout
elif command -v gtimeout >/dev/null 2>&1; then to=gtimeout
else to=''; fi

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/lucinanet-popup-ax.XXXXXX") || exit 2
browser=''
cleanup() {
    [ -n "$browser" ] && kill "$browser" 2>/dev/null
    [ -n "${KEEP_WORK:-}" ] || rm -rf "$work"
}
[ -n "${KEEP_WORK:-}" ] && echo "$name: keeping $work" >&2
trap 'cleanup' EXIT INT TERM

sock=$work/ax.sock
env -u DISPLAY -u WAYLAND_DISPLAY \
    LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none LUCINANET_CONSOLE=1 \
    LUCINANET_AX="$sock" LUCINANET_RENDER_HOLD="$hold" \
    "$bin" --render "file://$here/popup-ax-close.html" "$work/page.png" 900x700 \
    > "$work/engine.out" 2> "$work/engine.err" &
browser=$!

# The socket appears once the engine is up; the tree is still off until `tree` below asks for it.
waited=0
while [ ! -S "$sock" ] && [ "$waited" -lt 40 ]; do
    kill -0 "$browser" 2>/dev/null || break
    sleep 1
    waited=$((waited + 1))
done
if [ ! -S "$sock" ]; then
    echo "$name: no accessibility socket at $sock after ${waited}s; the engine's last lines:" >&2
    tail -20 "$work/engine.err" >&2
    exit 1
fi

# ctl LIMIT <args...>: one bounded request. Its own exit status comes back, with 124/137 meaning `timeout` gave up on
# it - the hang this test exists for, an engine thread parked on a lock the delegate needs.
ctl() {
    limit=$1; shift
    if [ -n "$to" ]; then
        out=$("$to" "$limit" "$ctl" --socket "$sock" "$@" 2>&1)
    else
        out=$("$ctl" --socket "$sock" "$@" 2>&1)
    fi
    rc=$?
    printf '%s\n' "$out"
    return $rc
}

# want LIMIT PATTERN <args...>: the request answers inside LIMIT seconds and its reply says PATTERN.
want() {
    limit=$1; pattern=$2; shift 2
    got=$(ctl "$limit" "$@"); rc=$?
    case $rc in
        0) ;;
        124|137) echo "FAIL: lucinet-ctl $* never answered within ${limit}s - the engine thread is parked"; return 1 ;;
        *) echo "FAIL: lucinet-ctl $* exited $rc: $(printf '%s' "$got" | tr '\n' ' ' | cut -c1-200)"; return 1 ;;
    esac
    case $got in
        *"$pattern"*) echo "  ok: $* says ${pattern}" ;;
        *) echo "FAIL: lucinet-ctl $* answered without '$pattern': $(printf '%s' "$got" | tr '\n' ' ' | cut -c1-200)"; return 1 ;;
    esac
    return 0
}

# tries LIMIT <args...>: the request answers inside LIMIT seconds, whatever it says. A page closing its own window is
# not sure to get the script's answer back before the tab is gone, and that is not what is under test: what is, is that
# the engine is still answering afterwards.
tries() {
    limit=$1; shift
    got=$(ctl "$limit" "$@"); rc=$?
    case $rc in
        124|137) echo "FAIL: lucinet-ctl $* never answered within ${limit}s - the engine thread is parked"; return 1 ;;
    esac
    echo "  ok: lucinet-ctl $* came back (exit $rc, $(printf '%s' "$got" | tr '\n' ' ' | cut -c1-80))"
    return 0
}

fail=0
parent=popup-ax-close.html
child=popup-ax-close-child.html

echo "$name: the tree opens on the page a pop-up is opened from"
want 30 'Popup AX parent' tree || fail=1
want 10 "$parent" status || fail=1

echo "$name: a pop-up opens and becomes the tab in view"
want 15 'true' eval "window.open('$child','child') !== null" || fail=1
want 30 "$child" wait load --timeout 12000 || fail=1
want 15 'Popup child ready' tree || fail=1

echo "$name: the pop-up closes from its own script"
tries 15 eval "window.close()" || fail=1
want 8 "$parent" status || fail=1
want 8 'Popup AX parent' tree || fail=1

echo "$name: a second pop-up, closed through the tab strip instead"
want 15 'true' eval "window.open('$child','child2') !== null" || fail=1
want 30 "$child" wait load --timeout 12000 || fail=1
tabs=$(ctl 10 tabs list) || echo "FAIL: lucinet-ctl tabs list did not answer"
# The shown tab and the child's address on one line: what `tabs close` has to name is the pop-up, not the page it
# came out of, and closing the one in view is the path that runs `Browser::switched`.
popup=$(printf '%s\n' "$tabs" | awk -v c="$child" '$1 == "*" && index($0, c) { print $2; exit }')
if [ -z "$popup" ]; then
    echo "FAIL: no pop-up tab in the strip to close; it reads:"
    printf '%s\n' "$tabs"
    fail=1
else
    want 15 'done=' tabs close "$popup" || fail=1
    want 8 "$parent" status || fail=1
    want 8 'Popup AX parent' tree || fail=1
fi

# The child's own console line is the proof it loaded and ran, rather than being a tab the shell only half opened.
case "$(cat "$work/engine.out" "$work/engine.err")" in
    *'POPUP-AX child ready'*) echo '  ok: the pop-up ran its own script' ;;
    *) echo 'FAIL: the pop-up never logged POPUP-AX child ready, so it never loaded and nothing was closed'; fail=1 ;;
esac

if [ "$fail" = 0 ]; then
    echo "$name: PASS - status and tree answered within seconds after both ways of closing a pop-up"
else
    echo "$name: FAIL - see $work; the engine's last lines:"
    tail -20 "$work/engine.err"
fi
exit "$fail"

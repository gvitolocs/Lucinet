#!/bin/sh
# clipboard (CO-R238): what a page's clipboard legs reach is the machine's own pasteboard.
#   tests/web/clipboard.sh [--bin PATH]
#
# On a harness build (`--render` with LUCINANET_LOADS, `edit`/`key` steps: docs/harness-doors.md) under Xvfb, with the X
# CLIPBOARD set and read by xclip. Three runs, because the two legs and the two ways in are different code:
#   voxl      `edit paste`, then a click whose focus handler calls navigator.clipboard.writeText: the hidden textarea's
#             paste handler must get what xclip planted (its own length, and `trusted=1`), and the page's text must be
#             what xclip reads back from the CLIPBOARD while the engine is held up by LUCINANET_RENDER_HOLD.
#   codeboxes `key ctrl+v`: the keystroke itself, the chord a Linux window leaves to the page. Six one-character boxes
#             must spread the six digits between them, the way Apple's two-factor step does (LOG-ISSUES.md, bug 2).
#   copy      a selection the page made itself, then `edit copy`: the CLIPBOARD must hold the page's own text.
# The texts live once, in this script, and reach the page in the URL fragment (`#local=…`): a check that wanted a
# length the page was not given would measure the disagreement between two copies of a constant and not the clipboard.
# Each run plants its own text with xclip and reads it back before the engine starts, so a pasteboard that takes
# nothing says so as a broken fixture rather than as a broken engine. The pages log lengths and match flags, never
# clipboard contents; the lines are read from both of the engine's streams (`console Log:` and `paste-trace` are on
# stderr, `render:` on stdout). Before the fix the first run logs `write absent` (`navigator.clipboard` is not in a
# build without `dom_async_clipboard_enabled`, so voxl's own writeText throws) and the CLIPBOARD keeps the planted
# text; the paste legs then carry a pasteboard that never got the session's selection.
# Exit 0 all three hold, 1 any fails, 2 no harness binary, no Xvfb, no xclip, no pasteboard to plant on. Portable sh.
# No network, no profile of the owner's.
set -u

bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        *) echo "clipboard: unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "clipboard: no executable at $bin (tools/build-harness.sh)" >&2; exit 2; }
"$bin" --version 2>/dev/null | grep -q LUCINANET-HARNESS-BUILD || { echo "clipboard: $bin is not a harness build" >&2; exit 2; }
for tool in Xvfb xclip; do
    command -v "$tool" >/dev/null 2>&1 || { echo "clipboard: $tool is needed to hold and read the X CLIPBOARD" >&2; exit 2; }
done

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
mkdir -p "$root/out/clipboard" || exit 2
work=$(mktemp -d "$root/out/clipboard/run.XXXXXX") || exit 2
APP=""
XVFB=""
cleanup() {
    [ -n "$APP" ] && kill -TERM "$APP" 2>/dev/null
    [ -n "$XVFB" ] && kill -TERM "$XVFB" 2>/dev/null
    [ -n "${KEEP_WORK:-}" ] && echo "clipboard: keeping $work" >&2 || rm -rf "$work"
}
trap cleanup EXIT INT TERM
[ -n "${KEEP_WORK:-}" ] && echo "clipboard: work dir $work" >&2

# A display of our own: Xvfb's socket is under /tmp whatever the run dir is, so a free number is chosen the way
# tests/zero-network/run.sh does it, and no TCP listener is opened.
DISPLAY_NO=""
for n in $(seq 100 119); do
    [ ! -e "/tmp/.X11-unix/X$n" ] && [ ! -e "/tmp/.X$n-lock" ] && { DISPLAY_NO=$n; break; }
done
[ -n "$DISPLAY_NO" ] || { echo "clipboard: no free Xvfb display (:100-:119)" >&2; exit 2; }
Xvfb ":$DISPLAY_NO" -screen 0 1280x800x24 -nolisten tcp > "$work/xvfb.log" 2>&1 &
XVFB=$!
for _ in $(seq 1 25); do [ -e "/tmp/.X11-unix/X$DISPLAY_NO" ] && break; sleep 0.2; done
[ -e "/tmp/.X11-unix/X$DISPLAY_NO" ] || { echo "clipboard: Xvfb :$DISPLAY_NO did not come up ($work/xvfb.log)" >&2; exit 2; }
export DISPLAY=":$DISPLAY_NO"

# What each leg moves. Distinct strings, so a pasteboard that kept an old one cannot read as a pass. They are written
# once, here, and handed to the page through the URL fragment, so a check can never want a length the page was not
# given. The pages log lengths and match flags, never the text.
LOCAL=voxl-local-1234
REMOTE=voxl-remote-5678
COPIED=voxl-copied-31
CODE=481926
VOXL_PAGE="clipboard-voxl.html#local=$LOCAL&remote=$REMOTE&copied=$COPIED"

fail=0
want() { case $2 in *"$3"*) echo "ok: $1" ;; *) echo "FAIL: $1 (wanted [$3] in: ${2:-no line})"; fail=1 ;; esac; }
# A run's own output. `console Log:` lines and the `paste-trace` lines are on stderr, `render:` lines on stdout; both
# files are read because which stream carries which line is the engine's choice, not the measurement's, and the last
# match is taken (`tests/web/console-api.sh` reads them the same way).
logs() { cat "$work/$1.out" "$work/$1.err" 2>/dev/null; }
cli() { logs "$1" | sed -n "s/.*CLIP $2.*/&/p" | tail -1; }
traceline() { logs "$1" | grep "paste-trace: clipboard: $2" | tail -1; }
board() { xclip -o -selection clipboard 2>/dev/null; }
# hold_of <name>: the seconds this run's frame is held, as run() recorded them.
hold_of() { cat "$work/$1.hold" 2>/dev/null || echo 0; }
# budget <name>: the seconds the harness can take to reach ANY step of this run, from its own order
# (`render_page`, crates/lucinanet-ui/src/lib.rs): the first load is settled for up to 12 s (`settle_windows`,
# :390-396), then the frame is held for LUCINANET_RENDER_HOLD seconds - "render: held N s" is printed at :585, BEFORE
# the loads loop at :646 - and then the steps run, each followed by a quiet window of up to 5 s (:738). On top: the
# waits the loads file asks for itself, and 6 s of margin for a machine doing other things. A step's line can land
# thirty-odd seconds after the start, so a wait written as a small literal gives up while the engine is still holding
# and reports a paste that did happen as "no line" - which is how 005775e lost the voxl paste at 28 s. One number for
# every leg, derived from the run rather than guessed per call; a dead engine still ends the wait at once.
budget() {
    ms=0
    steps=0
    while read -r step arg; do
        case $step in
            wait) ms=$(( ms + ${arg:-0} )) ;;
            timing) ;;
            *) steps=$(( steps + 1 )) ;;
        esac
    done < "$work/$1.loads"
    echo $(( 12 + $(hold_of "$1") + ms / 1000 + 5 * steps + 6 ))
}
# until_seen <name> <pattern>: the engine logged this yet, within its budget. 100 ms, so a board read follows the
# write it measures as closely as the shell allows. 1 when the line never came or the engine died first.
until_seen() {
    for _ in $(seq 1 "$(( $(budget "$1") * 10 ))"); do
        logs "$1" | grep -q "$2" && return 0
        kill -0 "$APP" 2>/dev/null || return 1
        sleep 0.1
    done
    return 1
}
# run <name> <page> <loads lines> <hold seconds> <text to plant>
# The text is planted before the engine starts and read back through xclip: a pasteboard that will not take what this
# leg is about to paste would otherwise be reported as a clipboard that does not work.
started=""
run() {
    printf '%s\n' "$3" > "$work/$1.loads"
    printf '%s\n' "$4" > "$work/$1.hold"
    printf '%s' "$5" | xclip -selection clipboard
    for _ in $(seq 1 20); do
        planted=$(board)
        [ "$planted" = "$5" ] && break
        sleep 0.1
    done
    [ "$planted" = "$5" ] || {
        echo "clipboard: the X CLIPBOARD holds [${planted:-nothing}] where the test planted ${#5} bytes, so $1 measures nothing (no pasteboard to work with)" >&2
        exit 2
    }
    started=$(date +%s)
    env LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none LUCINANET_CONSOLE=1 \
        LUCINANET_LOADS="$work/$1.loads" LUCINANET_RENDER_HOLD="$4" \
        "$bin" --render "file://$here/$2" "$work/$1.png" 900x700 > "$work/$1.out" 2> "$work/$1.err" &
    APP=$!
}
# board_seen <name> <text>: the CLIPBOARD holding <text> yet, while this run's engine - the selection's
# owner - is still up. Under Xvfb there is no clipboard manager, so a selection dies with the process that owned it and
# a read made after the exit says nothing whatever the page did. `got` is what the board answered, `alive` whether the
# engine was up at that moment and `took` the seconds since the run started: the three together tell a write that never
# happened from a read that was made too late.
got=""
alive=""
took=""
board_seen() {
    until=$(($(date +%s) + $(budget "$1")))
    while :; do
        got=$(board)
        kill -0 "$APP" 2>/dev/null && alive=up || alive=down
        [ "$got" = "$2" ] && break
        [ "$alive" = down ] && break
        [ "$(date +%s)" -lt "$until" ] || break
        sleep 0.1
    done
    took=$(( $(date +%s) - started ))
}
# want_board <name> <label> <text>: the board check, with the timing of the read and the line the engine itself
# logged about the write, so a board that stayed empty is not confused with an empty board read too late.
want_board() {
    engine=$(traceline "$1" "a copy wrote")
    if [ "$got" = "$3" ]; then
        echo "ok: $2 reached the X CLIPBOARD (${#3} bytes, read ${took}s after the run started, engine $alive, held $(hold_of "$1")s before its steps; $engine)"
    else
        echo "FAIL: the X CLIPBOARD holds [${got:-nothing}] ${took}s after the run started, with the engine $alive (held $(hold_of "$1")s before its steps; $engine), not $2's ${#3} bytes"
        fail=1
    fi
}
finish() { wait "$APP" 2>/dev/null; APP=""; }

run voxl "$VOXL_PAGE" 'wait 1200
edit paste
wait 800
click 450 40' 15 "$LOCAL"
until_seen voxl 'CLIP paste '
until_seen voxl 'a copy wrote'
board_seen voxl "$REMOTE"
finish
# The line is taken from the finished log, not from the moment the wait ended: a paste that landed late is a paste
# that happened, and the budget above is what orders the board read against the write it measures.
want "the command path fires a paste the page can read" "$(cli voxl paste)" "trusted=1 len=${#LOCAL} is_local=1"
want "the page's own focus handler sees navigator.clipboard" "$(cli voxl write)" "write ok len=${#REMOTE}"
want_board voxl "writeText" "$REMOTE"

run codeboxes "clipboard-codeboxes.html#code=$CODE" 'wait 1200
key ctrl+v
wait 800' 0 "$CODE"
finish
want "the keystroke itself reaches six fields that spread it" "$(cli codeboxes paste)" \
    "trusted=1 len=${#CODE} filled=${#CODE} is_code=1"

run copied "$VOXL_PAGE" 'wait 1200
click 450 130
wait 800
edit copy' 15 "$LOCAL"
until_seen copied 'CLIP selected '
until_seen copied 'a copy wrote'
board_seen copied "$COPIED"
finish
want "the page made a selection a copy has something to take" "$(cli copied selected)" "selected len=${#COPIED}"
want_board copied "the copy" "$COPIED"

echo "clipboard: $work"
[ "$fail" = 0 ] && echo "PASS: a page's clipboard is the machine's clipboard, both ways and by both doors"
exit "$fail"

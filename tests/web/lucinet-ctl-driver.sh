#!/bin/sh
# lucinet-ctl-driver: the agent driver end to end — a real engine, a real page, and only the socket between them.
#   tests/web/lucinet-ctl-driver.sh [--bin PATH] [--ctl PATH]
#
# Runs a HARNESS build (`tools/build-harness.sh`) of LucinaNet offscreen over `tests/web/lucinet-ctl-driver.html`, with the
# accessibility socket at `$LUCINANET_AX` and the window at two device pixels per CSS pixel, and drives it with `lucinet-ctl`
# alone: no code, no GUI, no network. What it proves is what the seven gaps were about.
#
#   1  a point is the window's own CSS pixel at the page's own scale: read `#hit`'s rect with `eval`, `click-at` that centre,
#      and the page says the click landed there (`data-xy`); the reply names its space and its device point
#   2  an element is named by its place in the page: `click --selector` acts on `#go` with a trusted event, and refuses with
#      the code a browser's own automation would give — not found, ambiguous, out of range, not painted, disabled, painted over
#   3  waiting is the page's: `wait --selector` comes back when the page shows the element — the page's own
#      MutationObserver wakes it, so its `ms` is the length of the page's timer and not of a clock of ours — and a wait
#      that runs out is a refusal
#   4  keys are keys: `type` and `fill` write a field through real keyboard events, so the page's own `input` handlers run
#      (æøå and é included) and nothing anywhere writes a `.value`
#   5  a reply says where it is, in what units, and what state each node is in: `bounds_coordinate_space`, `viewport`,
#      `scroll`, and per-node `states`, `html_tag`, `class_name` and `actions`
#   6  an element in plain sight is never called off screen: the mirrored window moves with the page's own scroll, and
#      `find` changes its mind about `#low` the moment it has been scrolled to
#   7  every no costs an exit status: each refusal below exits non-zero and names its code, and a bad command line exits 2
#
# Exit 0 the driver did every one of these, 1 some part of it did not, 2 no harness build to ask. Portable sh; the work
# directory goes with the run unless KEEP_WORK is set, and the engine's own log is kept beside the replies inside it.
set -u

bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
ctl=${LUCINANET_CTL:-}
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        --ctl) ctl=$2; shift 2 ;;
        -h|--help) sed -n '2,/^set -u/p' "$0" | sed '$d'; exit 0 ;;
        *) echo "lucinet-ctl-driver: unknown option $1" >&2; exit 2 ;;
    esac
done
ctl=${ctl:-$(dirname "$bin")/lucinet-ctl}
[ -x "$bin" ] || { echo "lucinet-ctl-driver: no executable at $bin (tools/build-harness.sh)" >&2; exit 2; }
[ -x "$ctl" ] || { echo "lucinet-ctl-driver: no lucinet-ctl at $ctl (cargo build -p lucinanet-ax --bin lucinet-ctl)" >&2; exit 2; }
"$bin" --version 2>/dev/null | grep -q LUCINANET-HARNESS-BUILD || { echo "lucinet-ctl-driver: $bin is not a harness build" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/lucinanet-ctl-driver.XXXXXX") || exit 2
page="file://$here/lucinet-ctl-driver.html"
other="file://$here/console-api.html"
sock=$work/ax.sock
pid=
trap 'kill $pid 2>/dev/null; [ -n "${KEEP_WORK:-}" ] || rm -rf "$work"' EXIT INT TERM
[ -n "${KEEP_WORK:-}" ] && echo "lucinet-ctl-driver: keeping $work" >&2

# 1400x1200 at two device pixels per CSS pixel is a 700x600 CSS window: big enough to hold the top of the fixture, short
# enough that the button after the two-screen spacer is genuinely below it. The scale is the point of the whole run — a
# factor of 2 in the wrong place is a click in the wrong place, and a window mirrored in device pixels is an element in
# plain sight called off screen.
env -u DISPLAY -u WAYLAND_DISPLAY \
    LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none \
    LUCINANET_AX="$sock" LUCINANET_RENDER_HOLD=600 LUCINANET_SCALE=2 \
    "$bin" --render "$page" "$work/render.png" 1400x1200 > "$work/engine.log" 2>&1 &
pid=$!
echo "lucinet-ctl-driver: engine $pid, socket $sock, scale 2, 1400x1200"
i=0
while [ ! -S "$sock" ] && [ "$i" -lt 100 ]; do
    sleep 0.05
    i=$((i + 1))
done

fail=0
say() { printf '%s\n' "$*"; }
bad() { say "FAIL: $*"; fail=1; }

# One request: the whole reply as JSON in `reply`, and the driver's exit status in `rc`.
reply=
rc=
ask() {
    reply=$("$ctl" --socket "$sock" --json "$@" 2>"$work/stderr")
    rc=$?
}

# The first answer to a key, anywhere in the reply, stripped of its quotes. Anchored to a line on purpose:
# an expression echoed back by `eval` can hold the same word, and must not be read as the answer to it.
field() {
    printf '%s\n' "$reply" |
        sed -n "s/^[[:space:]]*\"$1\"[[:space:]]*:[[:space:]]*//p" | head -1 |
        sed 's/,[[:space:]]*$//; s/^"\(.*\)"$/\1/'
}
# One number out of a reply's list, counting from one: the viewport's width is its third.
list() {
    printf '%s\n' "$reply" | awk -v k="\"$1\"" -v idx="$2" '
        index($0, k) > 0 && index($0, "[") > 0 {
            buf = substr($0, index($0, "[") + 1)
            while (index(buf, "]") == 0 && (getline line) > 0) { buf = buf " " line }
            sub(/\].*$/, "", buf)
            gsub(/[[:space:]]/, "", buf)
            n = split(buf, a, ",")
            if (idx >= 1 && idx <= n) { print a[idx] }
            exit
        }
    '
}
has() { printf '%s\n' "$reply" | grep -qF -- "$1"; }
looks() { printf '%s\n' "$reply" | grep -q -- "$1"; }
no() { printf '%s (%s)' "$(field error)" "$(field why)"; }

# What the page itself says, read back through the driver's own `eval` door.
page_says() {
    ask eval "$1"
    if [ "$rc" -ne 0 ]; then
        say "     the page refused the read: $(no)" >&2
        return 1
    fi
    field value
}

# A request that had to work.
want_ok() {
    label=$1
    shift
    ask "$@"
    if [ "$rc" -ne 0 ] || ! has '"ok": true'; then
        bad "$label: exit $rc, $(no)"
        return 1
    fi
    say "ok: $label"
}

# A request that had to be refused: the code a caller branches on, and never a zero exit status.
want_no() {
    label=$1
    code=$2
    shift 2
    ask "$@"
    if [ "$rc" -eq 0 ]; then
        bad "$label: refused but exited 0"
        return 1
    fi
    got=$(field error)
    if [ "$got" != "$code" ]; then
        bad "$label: said $got ($(field why)), not $code"
        return 1
    fi
    say "ok: $label refused with $code (exit $rc)"
}

# Wait for the page's mirror to agree about one node's place. The scroll a probe reports arrives on the engine's
# schedule and not on this script's, so the check asks the driver again rather than assuming a moment has passed.
seen_where() {
    query=$1
    want=$2
    i=0
    while [ "$i" -lt 20 ]; do
        i=$((i + 1))
        ask find "$query"
        [ "$(field in_viewport)" = "$want" ] && return 0
        sleep 0.2
    done
    return 1
}

# ---- the page is there, and a reply says where ------------------------------------------------------------------
want_ok "wait load, which the page answers" wait load --timeout 20000
want_ok "status, with no tree walk" status
has "$page" || bad "status does not name the page: $(printf '%s\n' "$reply" | head -12)"
say "     url $(field url), title $(field title), loading $(field loading)"

"$ctl" --socket "$sock" tree > "$work/tree.txt" 2>&1 || bad "tree (stage B's own reply) exited non-zero"
grep -qF 'Driver fixture' "$work/tree.txt" || bad "tree: the page's own heading is not in the text"
say "ok: tree still prints the page as text ($(wc -l < "$work/tree.txt" | tr -d ' ') lines)"

ask json
if ! has '"ok": true'; then
    bad "json: exit $rc, $(no)"
else
    for kept in '"app": "lucinanet"' '"version":' '"text": ' '"truncated":' '"juno": {'; do
        has "$kept" || bad "json: the reply no longer carries $kept"
    done
    [ "$(field bounds_coordinate_space)" = "document_css" ] || bad "json: bounds are in $(field bounds_coordinate_space)"
    has '"viewport": [' || bad "json: no viewport in the reply"
    has '"scroll": [' || bad "json: no scroll in the reply"
    has '"focused": ' || bad "json: no states on the tree's nodes"
    say "ok: the tree still answers as stage B's, and now names its units, its window and every node's states"
fi

# The window a reply mirrors is the page's own, in the page's own CSS pixels and not the surface's device pixels: a reply
# that says 1400x1200 here is a window measured twice over, and every point read out of it lands half way up the page.
mirrored="$(list viewport 3)x$(list viewport 4)"
inner=$(page_says 'window.innerWidth + "x" + window.innerHeight')
if [ -n "$inner" ] && [ "$mirrored" = "$inner" ]; then
    say "ok: the mirrored window is the page's own $inner CSS pixels"
else
    bad "the reply mirrors $mirrored and the page says its window is $inner"
fi

ask find "Pay now"
if has '"html_tag": "button"' && has '"states": {' && has '"disabled": true' && has '"in_viewport": '; then
    say "ok: a found node says what it is, where it is, and that the page has it disabled"
else
    bad "find returned a node without html_tag, states, in_viewport or the disabled state"
    printf '%s\n' "$reply" | head -40 >&2
fi

# ---- 1: the point, the page's factor, and what stands at it -----------------------------------------------------
# From the top of the page, so that the box read below is the box in the window; and one probe after it, which
# is what puts the mirrored window back where the page is.
ask eval '(function(){window.scrollTo(0,0);return "top";})()'
[ "$rc" -eq 0 ] || bad "the page would not scroll to its own top: $(no)"
want_ok "wait --selector, for an element already in the window" wait --selector "#hit" --state visible --timeout 6000

rect=$(page_says '(function(){var r=document.getElementById("hit").getBoundingClientRect();return Math.round(r.left)+","+Math.round(r.top)+","+Math.round(r.width)+","+Math.round(r.height);})()')
hx=$(printf '%s' "$rect" | cut -d, -f1)
hy=$(printf '%s' "$rect" | cut -d, -f2)
hw=$(printf '%s' "$rect" | cut -d, -f3)
hh=$(printf '%s' "$rect" | cut -d, -f4)
box=1
for n in "$hx" "$hy" "$hw" "$hh"; do
    case $n in
        '' | *[!0-9]*) box= ;;
    esac
done
if [ -z "$box" ]; then
    bad "the page would not give #hit's rect in the window's own pixels ($rect)"
else
    cx=$((hx + hw / 2))
    cy=$((hy + hh / 2))
    want_ok "inspect --at names what stands at the point" inspect --at "$cx,$cy"
    has '"id": "hit"' || bad "inspect --at $cx,$cy did not name #hit: $(printf '%s\n' "$reply" | head -12)"
    ask click-at "$cx" "$cy"
    if [ "$rc" -ne 0 ] || ! has '"ok": true'; then
        bad "click-at $cx $cy: exit $rc, $(no)"
    else
        has '"point_space": "viewport_css"' || bad "click-at did not say which space its point is in"
        dx=$(list point_device 1); dy=$(list point_device 2)
        [ "${dx%.*}" = "$((cx * 2))" ] && [ "${dy%.*}" = "$((cy * 2))" ] || bad "click-at did not scale the point by the page's factor of 2 (got ${dx},${dy})"
        has '"dispatched": true' || bad "click-at did not say it dispatched a press and a release"
        has '"before": {' && has '"after": {' || bad "click-at carried no page state from before and after"
        at=$(page_says 'document.getElementById("hit").getAttribute("data-xy")')
        if [ "$at" = "$cx,$cy" ]; then
            say "ok: the window's $cx,$cy is the page's $at, mapped to the surface's $((cx * 2)),$((cy * 2))"
        else
            bad "click-at $cx $cy: the page read the click at \"$at\""
        fi
    fi
    want_no "a point past the window" out_of_viewport click-at 5000 5000
    want_no "a negative point" bad_request click-at -5 10
fi

# ---- 2: an element by its place in the page, actionability first -------------------------------------------------
want_ok "click --selector #go" click --selector "#go"
trusted=$(page_says 'document.documentElement.getAttribute("data-trusted")')
if [ "$trusted" = "true" ]; then
    say "ok: the page's own handler says the click was a real event (isTrusted)"
else
    bad "the click on #go was not a trusted event (data-trusted=$trusted)"
fi
want_no "three matches and no nth" selector_ambiguous click --selector ".multi"
say "     it said $(field matched) matched, at once: a selector's meaning is not a state to wait out"
want_ok "click --selector .multi --nth 2" click --selector ".multi" --nth 2
picked=$(page_says 'document.documentElement.getAttribute("data-picked")')
[ "$picked" = "2" ] || bad "--nth 2 took the element the page calls $picked, not the third"
say "ok: --nth 2 was the third .multi (data-picked=$picked)"
# The four that a page could grow out of are waited for, which is why they are given a short budget here: the
# fixture is not going to hide #dead or move the banner, and a wait that runs out says so with the same code.
want_no "nothing matches it" selector_not_found click --selector "#nope" --timeout 1200
want_no "past the last match" selector_out_of_range click --selector ".multi" --nth 9 --timeout 1200
want_no "display: none" not_visible click --selector "#hidden" --timeout 1200
want_no "a disabled button" disabled click --selector "#dead" --timeout 1200
want_no "a banner painted over it" blocked_by click --selector "#covered" --timeout 1200
has '"blocked_by": {' || bad "the blocked_by refusal named nothing to close"
say "     $(field why)"
want_no "a selector the page cannot read" bad_selector click --selector "#{"

# ---- 4: keys, as keys --------------------------------------------------------------------------------------------
words='Smørrebrød æøå é'
want_ok "type into #card" type --selector "#card" "$words"
got=$(page_says 'document.getElementById("card").value')
if [ "$got" = "$words" ]; then
    say "ok: the field holds what was typed, non-ASCII and all"
else
    bad "type left the field holding \"$got\", not \"$words\""
fi
count=$(page_says 'document.getElementById("card").getAttribute("data-input")')
case $count in
    '' | *[!0-9]*)
        bad "the page logged no input events for the typing (data-input=$count)"
        count=0
        ;;
    *)
        say "ok: the page's own handler ran $count times, so those were keys and not a written .value"
        [ "$count" -ge 15 ] ||
            bad "$count input events for a string of ${#words} characters: the keys were not one per character"
        ;;
esac
want_ok "fill empties it by keys" fill --selector "#card" "4242"
got=$(page_says 'document.getElementById("card").value')
[ "$got" = "4242" ] || bad "fill left the field holding \"$got\""
again=$(page_says 'document.getElementById("card").getAttribute("data-input")')
case $again in
    '' | *[!0-9]*) bad "fill logged no input events for the clearing or the typing ($again)" ;;
    *)
        [ "$again" -gt "$count" ] || bad "fill wrote the field without the page noticing ($again events, was $count)"
        say "ok: fill cleared it and typed again ($again input events in all)"
        ;;
esac

want_ok "press a character" press "é"
[ "$(field pressed)" = "é" ] || bad "press é answered that it pressed $(field pressed)"
want_ok "press a chord" press "Control+a"
[ "$(field pressed)" = "Control+a" ] || bad "press Control+a answered that it pressed $(field pressed)"
want_ok "press Tab, which the page answers by moving" press Tab
focus=$(page_says 'document.activeElement ? document.activeElement.tagName.toLowerCase() : "none"')
case $focus in
    '' | body | none) bad "after Tab the page is still looking at $(printf '%s' "${focus:-nothing}")" ;;
    *) say "ok: after Tab the page is looking at a $focus" ;;
esac
want_no "a browser's own chord" bad_request press "Cmd-S"
want_no "a key that is not on the list" bad_request press "F13"
want_no "a modifier with nothing to press" bad_request press "Control"

# ---- 3: waiting on the page, and never on a clock ----------------------------------------------------------------
# A settled page is idle: it answered nothing for the quiet window, which is all "idle" can mean. Requiring the page to
# have moved first would make a page with nothing to say answer a `wait idle` with a timeout.
want_ok "wait idle, which this page already is" wait idle --timeout 8000
idle=$(field ms)
case $idle in
    '' | *[!0-9]*) bad "wait idle answered no ms: $(printf '%s\n' "$reply" | head -12)" ;;
    *)
        if [ "$idle" -lt 3000 ]; then
            say "ok: it answered idle in $idle ms, which is the quiet window and not the budget"
        else
            bad "wait idle took $idle ms: a settled page should not cost a caller its budget"
        fi
        ;;
esac
want_ok "wait for words the page says" wait text "Driver fixture" --timeout 8000
want_no "wait for words the page never says" wait_timeout wait text "not one word of this page" --timeout 700
say "     it held $(field ms) ms and then said no"
want_ok "wait --state hidden, which it already is" wait --selector "#hidden" --state hidden --timeout 3000
# The page shows #late 1.2 s after it loads, on its own timer. Nothing here sleeps and the socket polls nothing: the wait
# arms the page's MutationObserver, and that is what wakes it. Taking that reveal first is also what makes the measured one
# below repeatable — by now the page's own timer has run out, so the wait's clock starts on the arm and not on the load.
want_ok "wait --selector catches the page's own reveal" wait --selector "#late" --state visible --timeout 15000
say "     it took $(field ms) ms, and no timer of ours was in it"
# And a second reveal, armed by the page at the script's asking: 1.5 s of the page's time, and the reply's `ms` should
# read that length and not the 12 s the caller was willing to give it.
arm=$(page_says '(function(){var l=document.getElementById("late");l.hidden=true;setTimeout(function(){l.hidden=false;},1500);return "armed";})()')
[ "$arm" = "armed" ] || bad "the page would not arm its own reveal ($arm)"
ask wait --selector "#late" --state visible --timeout 12000
if [ "$rc" -ne 0 ] || ! has '"met": true'; then
    bad "wait --selector #late: exit $rc, $(no)"
else
    ms=$(field ms)
    case $ms in
        '' | *[!0-9]*) bad "the wait answered no ms: $(printf '%s\n' "$reply" | head -12)" ;;
        *)
            if [ "$ms" -ge 1200 ] && [ "$ms" -lt 9000 ]; then
                say "ok: the wait came back on its own at $ms ms, past the page's 1500 and not by much"
            else
                bad "wait --selector #late answered in $ms ms: it either sat on a clock or never saw the page change"
            fi
            ;;
    esac
fi
want_ok "and it can be clicked now" click --selector "#late"
want_no "a selector that never appears" wait_timeout wait --selector "#gone" --state visible --timeout 800
want_no "a selector the page cannot read while waiting" bad_selector wait --selector "#{" --state visible --timeout 6000

# ---- 6: an element in plain sight is never called off screen -----------------------------------------------------
ask json
say "     the mirror says the page is scrolled to y=$(list scroll 2)"
if seen_where "Low down" false; then
    "$ctl" --socket "$sock" find "Low down" > "$work/low.txt" 2>&1
    if grep -qF '(off screen)' "$work/low.txt"; then
        say "ok: two screens below the window, #low is off screen and find says so"
    else
        bad "find named it off screen in the reply but not in the line: $(cat "$work/low.txt")"
    fi
else
    bad "#low is on screen while the page is still at the top of itself"
fi
# The way an agent gets there is the element tool itself: it scrolls to what it was asked for, and the mirrored
# window — measured by the page, not by the embedder's surface — follows it down.
want_ok "click --selector scrolls to what it names" click --selector "#low"
if seen_where "Low down" true; then
    "$ctl" --socket "$sock" find "Low down" > "$work/low.txt" 2>&1
    if grep -qF '(off screen)' "$work/low.txt"; then
        bad "#low is in the window now and find still calls it off screen: $(cat "$work/low.txt")"
    else
        say "ok: scrolled to, #low is on screen and nothing calls it off screen any more"
    fi
    ask json
    down=$(list scroll 2)
    case $down in
        '' | *[!0-9]*) bad "the reply says it is scrolled to \"$down\"" ;;
        *)
            [ "$down" -gt 0 ] || bad "the mirror still says y=$down after the page was scrolled to an element"
            say "ok: the mirrored window moved with the page, to y=$down"
            ;;
    esac
else
    bad "#low is still off screen after being scrolled to and clicked"
fi

# ---- 7: every no costs a status, and a yes costs nothing more -----------------------------------------------------
want_ok "screenshot writes the frame the engine painted" screenshot "$work/shot.png"
if [ -s "$work/shot.png" ]; then
    say "ok: $(field width)x$(field height) at $(field bytes) bytes"
else
    bad "the engine answered ok and left nothing at $work/shot.png"
fi
want_no "a screenshot into a directory that is not there" screenshot_failed screenshot "$work/nodir/shot.png"
want_no "a screenshot that is not a .png" bad_request screenshot "$work/shot.jpg"
want_ok "console, from what the embedder mirrored" console --limit 20
has 'driver-fixture-ready' || bad "the page's own line is missing from the console reply"
say "ok: the page's last words, with no question asked of the engine"
want_ok "tabs list" tabs list
has '"shown": true' || bad "the strip names nothing as shown: $(printf '%s\n' "$reply" | head -20)"
want_no "a switch the strip never carried out" tab_unchanged tabs switch 99
# Stage B's own door, unchanged: a node id read from a tree, acted on against the version that tree was answered for.
ask find "Add to basket"
node=$(field id)
case $node in
    '' | null) bad "find returned no node id to act on ($node)" ;;
    *)
        want_ok "act <id> click" act "$node" click
        # `done` names the action the node carried out, which is stage B's reply and stays as it was.
        [ "$(field done)" = "click" ] || bad "act did not say it clicked: $(printf '%s\n' "$reply" | head -10)"
        say "ok: the button a node id names still takes the click a tree advertised"
        ;;
esac
"$ctl" --socket "$sock" nonsense > "$work/stderr" 2>&1
status=$?
[ "$status" -eq 2 ] || bad "an unknown command exited $status rather than 2"
"$ctl" --socket "$sock" --help > "$work/help.txt" 2>&1 || bad "--help exited non-zero"
for named in "click --selector" "type" "fill" "wait --selector" "click-at" "inspect --overlays"; do
    grep -qF -- "$named" "$work/help.txt" || bad "the usage says nothing about $named"
done
say "ok: a bad command line exits 2, and the usage names every tool the socket answers"

# ---- the history steps, on the same socket ----------------------------------------------------------------------
want_ok "navigate to another page" navigate "$other" --wait load --timeout 20000
[ "$(field met)" = "true" ] || bad "navigate did not say the wait was met: $(printf '%s\n' "$reply" | head -10)"
ask status
has "$other" || bad "the address never moved: $(field url)"
say "     the page is $(field url) now"
want_ok "back, as the window's Back takes it" back --wait load --timeout 20000
ask find "Add to basket"
listed=$(field matched)
case $listed in
    '' | *[!0-9]*) listed=0 ;;
esac
[ "$listed" -gt 0 ] || bad "back did not bring the fixture back ($listed matches)"
say "ok: the fixture is there again behind the same socket"

if [ "$fail" = 0 ]; then
    say "PASS: lucinet-ctl drove the page the way a browser's own automation does"
else
    say "FAILED: see the FAIL lines above (the engine's log: $work/engine.log)"
    tail -15 "$work/engine.log" >&2
fi
exit "$fail"

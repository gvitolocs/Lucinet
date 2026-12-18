#!/bin/bash
# nav08 runner: frames presented in 8 s, and whether layout ran, for the three pages
# a.html (animations nobody can see), b.html (a visible opacity+transform pulse), c.html (a visible width/top animation).
#   tests/web/nav08/run.sh [--bin PATH] [--idle SECONDS] [--shots DIR]
# Each page is one offscreen `--render` run with LUCINANET_IDLE_TEST=<seconds> (the engine itself counts the
# frames of the idle window, which starts once the load is done), the frame log and the stage diagnostics on
# (stderr is a file, so the log has the `layout` and `dl` columns), no network, no sound
# (LUCINANET_MEDIA_SINK=none), and no profile (LUCINANET_PROFILE_DIR=none).
#   engine      frames the engine presented in the idle window (its own count).
#   log frames  lines of the frame log in the last <seconds>.
#   layout col. of those, the lines with a `layout` column. That column is the time of restyle plus the box and
#               fragment trees: an animation tick spends it (about 0.1 ms) even when no layout runs. It is NOT a
#               layout pass; before LN-C087 it was read as one.
#   reflows     the engine's own line per reflow (`layout-phases ... ran ReflowPhasesRun(...)`), whole run.
#   ran layout  of those, the reflows that ran layout (RanLayout), whole run.
#   built dl    of those, the reflows that built a display list (BuiltDisplayList), whole run.
# The load itself has 1 or 2 of each of the last two; a static page whose only animation is compositor-only should
# add none, and one that animates width/top adds one per frame.
# With --shots DIR a PNG per page is kept there too (taken at the end of the run).
# NAV08_KEEP=<dir> keeps each page's frame log and stderr there.
# Exit 0 the runs were made, 2 no executable. The numbers are measurements; this script does not pass or fail them.
set -u
bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
idle=8
shots=
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        --idle) idle=$2; shift 2 ;;
        --shots) shots=$2; shift 2 ;;
        *) echo "nav08: unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "nav08: no executable at $bin" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/lucinanet-nav08.XXXXXX") || exit 2
trap 'rm -rf "$work"' EXIT INT TERM
[ -n "$shots" ] && mkdir -p "$shots"

row='%-5s %8s %11s %11s %8s %11s %9s\n'
printf "$row" page engine "log frames" "layout col." reflows "ran layout" "built dl"
printf "$row" "" "(${idle}s)" "(${idle}s)" "(${idle}s)" "(run)" "(run)" "(run)"
for page in a b c; do
    env -u DISPLAY -u WAYLAND_DISPLAY \
        LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none LUCINANET_SCALE=1 LUCINANET_RENDER_QUIET_MS=800 \
        LUCINANET_IDLE_TEST="$idle" LUCINANET_FRAME_LOG="$work/$page.log" \
        LUCINANET_RENDER_STATS=1 LUCINANET_WR_PHASES=1 LUCINANET_LAYOUT_PHASES=1 LUCINANET_RENDERING_REASON=1 \
        "$bin" --render "file://$here/$page.html" "$work/$page.png" 800x500 > "$work/$page.out" 2> "$work/$page.err"
    frames=$(sed -n "s/.*render: idle [0-9]* s: \([0-9]*\) frames.*/\1/p" "$work/$page.err" | tail -1)
    read -r total withlayout < <(grep -v '^#' "$work/$page.log" 2>/dev/null | awk -v idle="$idle" '
        { t = ""; l = 0
          for (i = 1; i <= NF; i++) {
              if (substr($i, 1, 2) == "t=") t = substr($i, 3) + 0
              if (substr($i, 1, 7) == "layout=") l = 1
          }
          if (t == "") next
          T[++n] = t; L[n] = l }
        END { cut = T[n] - idle * 1000
              for (i = 1; i <= n; i++) if (T[i] > cut) { f++; wl += L[i] }
              printf "%d %d\n", f, wl }')
    reflows=$(grep -c '^layout-phases' "$work/$page.err")
    ran=$(grep '^layout-phases' "$work/$page.err" | grep -c 'RanLayout')
    dls=$(grep '^layout-phases' "$work/$page.err" | grep -c 'BuiltDisplayList')
    printf "$row" "$page" "${frames:-?}" "${total:-0}" "${withlayout:-0}" "$reflows" "$ran" "$dls"
    [ -n "$shots" ] && [ -f "$work/$page.png" ] && cp "$work/$page.png" "$shots/$page.png"
    [ -n "${NAV08_KEEP:-}" ] && cp "$work/$page.log" "$work/$page.err" "$NAV08_KEEP/" 2>/dev/null
done
exit 0

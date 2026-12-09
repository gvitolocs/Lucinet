#!/bin/sh
# console-api (LN-C155): a page sees the full standard console, not the engine's five-method one.
#   tests/web/console-api.sh [--bin PATH]
#
# Loads tests/web/console-api.html offscreen (`--render`, a HARNESS build: tools/build-harness.sh). The page prints one line to
# the console (LUCINANET_CONSOLE=1 prints it as `console Log: ...`; both output streams are read): `CONSOLE-API assert=<typeof> table=... group=... time=...
# log=... keys=N`. Every one of the five must be `function` (before the fix console.assert, table, group and time were
# `undefined`: the engine's own console hid the full one, Speedometer died on `console.assert is not a function`, WEBAPI-01).
# Exit 0 all five are functions, 1 any is not or the line is missing, 2 no harness binary. Portable sh. No network, no media,
# no profile.
set -u

bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        *) echo "console-api: unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "console-api: no executable at $bin (tools/build-harness.sh)" >&2; exit 2; }
"$bin" --version 2>/dev/null | grep -q LUCINANET-HARNESS-BUILD || { echo "console-api: $bin is not a harness build" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/lucinanet-console-api.XXXXXX") || exit 2
[ -n "${KEEP_WORK:-}" ] && echo "console-api: keeping $work" >&2 || trap 'rm -rf "$work"' EXIT INT TERM

env -u DISPLAY -u WAYLAND_DISPLAY \
    LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none LUCINANET_CONSOLE=1 \
    "$bin" --render "file://$here/console-api.html" "$work/page.png" 800x600 > "$work/page.out" 2> "$work/page.err"
line=$(cat "$work/page.out" "$work/page.err" | grep 'CONSOLE-API ' | tail -1)
echo "${line:-no CONSOLE-API line}"
fail=0
for name in assert table group time log; do
    case $line in
        *" $name=function "*|*" $name=function") ;;
        *) echo "FAIL: console.$name is not a function"; fail=1 ;;
    esac
done
[ "$fail" = 0 ] && echo "PASS: the page sees the full console"
exit "$fail"

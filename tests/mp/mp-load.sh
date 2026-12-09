#!/bin/sh
# mp-load (CO-C083, WP-02): with the `mp` feature and LUCINANET_MP=1, a local page loads and runs script in a content process.
#   tests/mp/mp-load.sh [--bin PATH]
#
# A HARNESS build with `--features mp` (tools/build-harness.sh plus `--features mp`). Loads tests/mp/mp-load.html offscreen
# (`--render`) with LUCINANET_MP=1, and while it loads looks for a child of the browser started as `--content-process`.
# PASS needs both: the page's line `MP-LOAD sum=500500 body=ran`, and at least one such child seen. A build without `mp` has no
# such child, so this is also the check that `mp` off stays one process: run it with LUCINANET_MP=0 and EXPECT_CHILD=0.
# Exit 0 pass, 1 fail, 2 no harness binary. Portable sh. No network, no media, no profile.
set -u

bin=${LUCINANET_BIN:-$HOME/scratch/lucinanet/target-fullrust-x86/probe/lucinanet-servo}
while [ $# -gt 0 ]; do
    case $1 in
        --bin) bin=$2; shift 2 ;;
        *) echo "mp-load: unknown option $1" >&2; exit 2 ;;
    esac
done
[ -x "$bin" ] || { echo "mp-load: no executable at $bin" >&2; exit 2; }
"$bin" --version 2>/dev/null | grep -q LUCINANET-HARNESS-BUILD || { echo "mp-load: $bin is not a harness build" >&2; exit 2; }

here=$(cd "$(dirname "$0")" && pwd)
work=${MP_LOAD_WORK:-$here/../../out/mp-load}
mkdir -p "$work" || exit 2
expect_child=${EXPECT_CHILD:-1}

env -u DISPLAY -u WAYLAND_DISPLAY \
    LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none LUCINANET_CONSOLE=1 LUCINANET_MP="${LUCINANET_MP:-1}" \
    "$bin" --render "file://$here/mp-load.html" "$work/page.png" 800x600 > "$work/page.out" 2> "$work/page.err" &
pid=$!
children=0
while kill -0 "$pid" 2>/dev/null; do
    n=$(ps -o args= --ppid "$pid" 2>/dev/null | grep -c -- '--content-process')
    [ "$n" -gt "$children" ] && children=$n
    sleep 0.05
done
wait "$pid"
line=$(cat "$work/page.out" "$work/page.err" | grep 'MP-LOAD ' | tail -1)
echo "${line:-no MP-LOAD line} children=$children"
fail=0
case $line in *"sum=500500 body=ran"*) ;; *) echo "FAIL: the page did not run its script"; fail=1 ;; esac
if [ "$expect_child" = 1 ] && [ "$children" -lt 1 ]; then echo "FAIL: no content process was seen"; fail=1; fi
if [ "$expect_child" = 0 ] && [ "$children" -ne 0 ]; then echo "FAIL: a content process ran with mp off"; fail=1; fi
[ "$fail" = 0 ] && echo "PASS"
exit "$fail"

#!/bin/bash
# Read the tree after the page has settled, in --render mode (no window, as the laptop test runs).
bin=${BIN:-/home/user/scratch/stage-f/target-net/probe/lucinanet-servo}
axctl=/home/user/scratch/stage-f/target-axtest/debug/examples/axctl
out=/home/user/scratch/stage-f/proof/out; sock=/run/user/$(id -u)/stage-f/render-ax.sock; rm -f $sock
U='https://en.wikipedia.org/wiki/Rust_(programming_language)'
LUCINANET_AX=$sock LUCINANET_IDLE_TEST=25 timeout 90 "$bin" --render "$U" /tmp/stagef-r.png 1280x700 > $out/render-read.log 2>&1 &
p=$!
for _ in $(seq 100); do grep -q "render: complete" $out/render-read.log && break; sleep 0.3; done
sleep 2
for n in 1 2; do s=$(date +%s.%N); $axctl $sock tree > $out/render-read-$n.txt 2>&1; e=$(date +%s.%N); echo "read $n: $(echo "$e - $s" | bc | cut -c1-5) s: $(head -1 $out/render-read-$n.txt)"; done
wait $p; grep "idle 25 s" $out/render-read.log | cut -c1-120

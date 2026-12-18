#!/bin/bash
# Stage F on a real site: Wikipedia's search, by node id through LucinaNet's accessibility socket.
set -u
dir=/home/user/scratch/stage-f/proof
bin=/home/user/scratch/stage-f/target-net/probe/lucinanet-servo
axctl=/home/user/scratch/stage-f/target-axtest/debug/examples/axctl
sock=/run/user/$(id -u)/stage-f/lucinanet-ax.sock
mkdir -p "$(dirname "$sock")" "$dir/out"
LUCINANET_AX=$sock xvfb-run -a -s "-screen 0 1280x900x24" nice -n 5 "$bin" --desktop https://en.wikipedia.org/wiki/Main_Page > "$dir/out/wiki-lucinanet.log" 2>&1 &
pid=$!
trap 'pkill -P $pid 2>/dev/null; kill $pid 2>/dev/null' EXIT
search=""
for _ in $(seq 90); do
  search=$("$axctl" "$sock" find SearchInput "Search Wikipedia" 2>/dev/null) && break
  sleep 1
done
"$axctl" "$sock" tree > "$dir/out/wiki-1-tree.txt"
head -3 "$dir/out/wiki-1-tree.txt"; grep -c . "$dir/out/wiki-1-tree.txt"
[ -n "$search" ] || { echo "no search field"; grep -n -i search "$dir/out/wiki-1-tree.txt" | head; exit 1; }
echo "search field $search"
"$axctl" "$sock" act "$search" set_value "Servo (software)" | grep -n "Servo (software)" | head -2
go=$("$axctl" "$sock" find Button "Search") || { grep -n -i "button" "$dir/out/wiki-1-tree.txt" | head; exit 1; }
"$axctl" "$sock" act "$go" click > /dev/null
for _ in $(seq 40); do
  "$axctl" "$sock" tree > "$dir/out/wiki-2-tree.txt" 2>/dev/null
  grep -q 'heading .*"Servo (software)"' "$dir/out/wiki-2-tree.txt" && break
  sleep 1
done
head -4 "$dir/out/wiki-2-tree.txt"; grep -m3 -n 'heading' "$dir/out/wiki-2-tree.txt"
grep -q 'heading .*"Servo (software)"' "$dir/out/wiki-2-tree.txt" && echo "WIKI PROOF OK" || echo "WIKI PROOF FAILED"

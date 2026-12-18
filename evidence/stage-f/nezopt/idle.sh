#!/bin/bash
# Cost of the accessibility tree on an idle page: tree off (no socket), socket open but nobody reading,
# and somebody reading (one tree request, then idle: the tree stays on for 30 s).
# Per run: reflows in 15 s idle, and the Script thread's CPU over those 15 s.
out=/home/user/scratch/stage-f/proof/out/idle; mkdir -p "$out"
bin=${BIN:-/home/user/scratch/stage-f/target-net/probe/lucinanet-servo}
axctl=/home/user/scratch/stage-f/target-axtest/debug/examples/axctl
url=${1:-https://en.wikipedia.org/wiki/Rust_(programming_language)}
sock=/run/user/$(id -u)/stage-f/idle-ax.sock
ticks() { for t in /proc/$1/task/*; do [ "$(cat $t/comm)" = "Script#1" ] && cut -d")" -f2- $t/stat | awk "{print \$12+\$13}"; done | head -1; }
for mode in off socket reading; do
  rm -f "$sock"
  env=(LUCINANET_LAYOUT_PHASES=1)
  [ $mode != off ] && env+=(LUCINANET_AX=$sock)
  env "${env[@]}" xvfb-run -a -n 78 -s "-screen 0 1280x900x24" "$bin" --desktop "$url" > $out/$mode.log 2>&1 &
  sleep 12
  pid=$(pgrep -n -f "lucinanet-servo --desktop")
  [ $mode = reading ] && "$axctl" "$sock" tree > $out/reading-tree.txt 2>&1
  sleep 2
  r0=$(grep -c layout-phases $out/$mode.log); t0=$(ticks $pid)
  sleep 15
  r1=$(grep -c layout-phases $out/$mode.log); t1=$(ticks $pid)
  kill $pid; sleep 1; pkill -f "Xvfb :78" 2>/dev/null
  printf "%-8s reflows in 15 s %5s   Script#1 CPU %3s%%\n" $mode $((r1-r0)) $(( (t1-t0) / 15 ))
done
head -3 $out/reading-tree.txt

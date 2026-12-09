#!/bin/sh
# Stage F, laptop round 2: lucinanet's idle test (Rust article, 10 s), interleaved, then read timing after load.
U='https://en.wikipedia.org/wiki/Rust_(programming_language)'
O=/data/net/stagef; mkdir -p $O
ms() { cut -d" " -f1 /proc/uptime; }
run() { # name binary prefs reader
  LUCINANET_PREFS="$3" LUCINANET_IDLE_TEST=10 timeout 90 "$2" --render "$U" /tmp/a.png 1280x700 > $O/$1.log 2>&1 &
  p=$!
  if [ "$4" = 1 ]; then
    i=0; while [ $i -lt 100 ] && ! grep -q "render: complete" $O/$1.log; do sleep 0.3; i=$((i+1)); done
    s=$(ms); timeout 30 /data/net/stagef-axctl /run/lucina/ax/$p.sock tree > $O/$1-tree.txt 2>&1; e=$(ms)
    echo "$1: first read $(echo "$s $e" | awk '{printf "%d", ($2-$1)*1000}') ms: $(head -1 $O/$1-tree.txt)"
  fi
  wait $p
  echo "$1: $(grep 'idle 10 s' $O/$1.log | sed 's/render: idle 10 s: //' | cut -c1-140)"
}
run off-next3 /data/net/t accessibility_enabled=false 0
run gate-nobody /data/net/stagef-t "" 0
run gate-reader /data/net/stagef-t "" 1
run off-next3-2 /data/net/t accessibility_enabled=false 0
run gate-nobody-2 /data/net/stagef-t "" 0
run gate-reader-2 /data/net/stagef-t "" 1

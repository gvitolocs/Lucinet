#!/bin/bash
# Compile growing prefixes of the V8 suite with Perry; record wall time per prefix.
cd ~/scratch/perry-eval/v8
export PERRY_NO_TELEMETRY=1
P=~/Projects/AI/perry-release/x86_64/perry
for n in 286 825 2365 4300 8987 10751 11535; do
  { head -n $n v8.js; tail -n +11536 v8.js; } > pre$n.js
  s=$(date +%s.%N)
  timeout 900 /usr/bin/time -f "%e %U %M" -o pre$n.time $P compile pre$n.js -o pre$n.bin > pre$n.log 2>&1
  rc=$?
  echo "prefix=$n lines rc=$rc time=$(cat pre$n.time 2>/dev/null | tail -1) bytes=$(wc -c < pre$n.js)" >> bisect.out
done
echo DONE >> bisect.out

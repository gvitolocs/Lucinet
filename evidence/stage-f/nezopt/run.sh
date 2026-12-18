#!/bin/bash
# Stage F proof on the build host: Lucina's requests (lucina-ax protocol) read a page's tree and fill and submit a search form by
# node id, through LucinaNet's accessibility socket. No page JavaScript is sent; no coordinates.
# Usage: run.sh <url>   (default: the local search page)
set -u
dir=/home/user/scratch/stage-f/proof
bin=/home/user/scratch/stage-f/target-net/probe/lucinanet-servo
axctl=/home/user/scratch/stage-f/target-axtest/debug/examples/axctl
sock=/run/user/$(id -u)/stage-f/lucinanet-ax.sock
if [ -z "${1:-}" ]; then
  # The local pages over loopback HTTP, as a site would serve them.
  (cd "$dir" && exec python3 -m http.server 18977 --bind 127.0.0.1 > "$dir/out/http.log" 2>&1) &
  http=$!
  sleep 1
fi
url=${1:-http://127.0.0.1:18977/search.html}
mkdir -p "$(dirname "$sock")" "$dir/out"
LUCINANET_AX=$sock xvfb-run -a -s "-screen 0 1280x900x24" nice -n 5 "$bin" --desktop "$url" > "$dir/out/lucinanet.log" 2>&1 &
pid=$!
trap 'pkill -P $pid 2>/dev/null; kill $pid ${http:-} 2>/dev/null' EXIT
for _ in $(seq 120); do [ -S "$sock" ] && "$axctl" "$sock" tree >/dev/null 2>&1 && break; sleep 0.5; done
sleep 2
echo "== tree"; "$axctl" "$sock" tree | tee "$dir/out/1-tree.txt"
"$axctl" "$sock" json > "$dir/out/1-tree.json"
if grep -q hunter2 "$dir/out/1-tree.json"; then echo "FAIL: the password's value is in the tree"; else echo "ok: no password value in the reply"; fi
q=$("$axctl" "$sock" find SearchInput "What to look for") || exit 1
shop=$("$axctl" "$sock" find ComboBox "Shop") || exit 1
organic=$("$axctl" "$sock" find CheckBox "Organic only") || exit 1
pw=$("$axctl" "$sock" find PasswordInput "Password (should stay hidden)") || exit 1
go=$("$axctl" "$sock" find Button "Search") || exit 1
echo "== set_value on the password field (must be refused)"; "$axctl" "$sock" act "$pw" set_value nope > /dev/null
echo "== fill"; "$axctl" "$sock" act "$q" set_value "eggs" > "$dir/out/2-after-q.txt"; grep -n "eggs" "$dir/out/2-after-q.txt"
"$axctl" "$sock" act "$shop" set_value "Rema 1000" > "$dir/out/3-after-shop.txt"; grep -n "Rema" "$dir/out/3-after-shop.txt" | head -2
"$axctl" "$sock" act "$organic" click > "$dir/out/4-after-organic.txt"; grep -n "Organic" "$dir/out/4-after-organic.txt"
echo "== submit"; "$axctl" "$sock" act "$go" click > "$dir/out/5-after-click.txt"
for _ in $(seq 20); do "$axctl" "$sock" tree > "$dir/out/6-results.txt"; grep -q "Searched for" "$dir/out/6-results.txt" && break; sleep 0.5; done
cat "$dir/out/6-results.txt"
grep -q "Searched for eggs at Rema 1000, organic only" "$dir/out/6-results.txt" && echo "PROOF OK" || echo "PROOF FAILED"

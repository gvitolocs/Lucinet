#!/bin/bash
# Per script: node --check (parse), bs run to first error, perry compile (cap 900 s).
cd ~/scratch/perry-eval/corpus
export PERRY_NO_TELEMETRY=1
P=~/Projects/AI/perry-release/x86_64/perry
BS=~/scratch/perry-eval/target-brim/release/bs
printf "site\tfile\tbytes\tnode_check_s\tnode_rc\tbs_s\tbs_first_line\tperry_s\tperry_user_s\tperry_rss_kb\tperry_rc\tperry_err\n" > results.tsv
while read site f mod; do
  cd ~/scratch/perry-eval/corpus/work/$site
  b=$(wc -c < $f); stem=${f%.js}
  if [ $mod = 1 ]; then cp $f /tmp/pe-$stem.mjs; nf=/tmp/pe-$stem.mjs; bsf="-m"; else nf=$f; bsf=""; fi
  s=$(date +%s.%N); node --check $nf >/dev/null 2>&1; nrc=$?; ns=$(echo "$(date +%s.%N)-$s"|bc)
  s=$(date +%s.%N); bl=$(timeout 120 $BS $bsf $f 2>&1 | grep -m1 -E "Error|error" | cut -c1-90); bss=$(echo "$(date +%s.%N)-$s"|bc)
  timeout 900 /usr/bin/time -f "%e %U %M" -o ../../$stem.ptime $P compile $f -o ../../$stem.pbin > ../../$stem.plog 2>&1; prc=$?
  pt=$(tail -1 ../../$stem.ptime 2>/dev/null); [ $prc = 124 ] && pt="900 - -"
  perr=$(grep -m1 -iE "error|unsupported" ../../$stem.plog | cut -c1-140)
  read pw pu pm <<< "$pt"
  printf "%s\t%s\t%s\t%.2f\t%s\t%.2f\t%s\t%s\t%s\t%s\t%s\t%s\n" $site $f $b $ns $nrc $bss "$bl" "$pw" "$pu" "$pm" $prc "$perr" >> ~/scratch/perry-eval/corpus/results.tsv
done < ~/scratch/perry-eval/corpus/list.txt
echo DONE >> ~/scratch/perry-eval/corpus/results.tsv

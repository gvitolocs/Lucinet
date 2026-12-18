#!/bin/bash
# lucinanet's checks before handover: the accessibility tree is not built when off, and the compositor
# animation fast path survives. Runs anim.html 8 s three ways and takes two frames of each.
set -u
out=/home/user/scratch/stage-f/proof/out/anim; mkdir -p "$out"
page=file:///home/user/scratch/lucinanet/bench/anim/anim.html
run() { # name binary ax(0/1)
  local name=$1 bin=$2 ax=$3 env=(LUCINANET_LAYOUT_PHASES=1 LUCINANET_DEBUG=accessibility-tree)
  [ "$ax" = 1 ] && env+=(LUCINANET_AX=/run/user/$(id -u)/stage-f/anim-ax.sock)
  env "${env[@]}" xvfb-run -a -n 77 -s "-screen 0 1280x900x24" sh -c "\"$bin\" --desktop $page > $out/$name.log 2>&1 & p=\$!; sleep 4; DISPLAY=:77 import -window root $out/$name-a.png; sleep 1.5; DISPLAY=:77 import -window root $out/$name-b.png; sleep 2.5; kill \$p" 
  printf "%-10s reflows %4s  display lists %3s  animated-only %4s  tree printed %3s  frames differ: %s\n" "$name" \
    "$(grep -c layout-phases $out/$name.log)" "$(grep -c BuiltDisplayList $out/$name.log)" \
    "$(grep -c 'ran ReflowPhasesRun(0x0)' $out/$name.log)" "$(grep -c -E 'RootWebArea|root_web_area' $out/$name.log)" \
    "$(compare -metric AE $out/$name-a.png $out/$name-b.png null: 2>&1)"
}
run baseline /home/user/scratch/lucinanet/target/probe/lucinanet-servo 0
run ax-off /home/user/scratch/stage-f/target-net/probe/lucinanet-servo 0
run ax-on /home/user/scratch/stage-f/target-net/probe/lucinanet-servo 1

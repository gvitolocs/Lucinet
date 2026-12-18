#!/bin/sh
# test-decision.sh: the decision table. One row per combination of the conditions (AC, idle, display asleep, lid,
# free space, pause, eligible commit, already built, source tree), with fakes (BUILD_AGENT_TEST=1) through the
# read-only `--decide` mode, plus the rule that fakes are refused without BUILD_AGENT_TEST=1.
. "$(dirname "$0")/lib.sh"
mkenv

OTHER=ffffffffffffffffffffffffffffffffffffffff
GOOD=20000000     # KiB, above the 15 GiB line (15728640)

# name ac idle disp lid free paused elig built src : expected decision
# elig: 1 good, 0 missing, bad, short, upper, crlf, two ; built: 0 none, 1 this commit, other ; src: 1 at the commit, 0 not
CASES="
all-good            1 3600 0 open       $GOOD 0 1 0 1 : build
ac-off              0 3600 0 open       $GOOD 0 1 0 1 : skip: not on AC power
idle-599-awake      1 599  0 open       $GOOD 0 1 0 1 : skip: user active
idle-600-boundary   1 600  0 open       $GOOD 0 1 0 1 : build
idle-0-asleep       1 0    1 open       $GOOD 0 1 0 1 : build
idle-0-awake        1 0    0 open       $GOOD 0 1 0 1 : skip: user active
idle-599-asleep     1 599  1 open       $GOOD 0 1 0 1 : build
idle-huge           1 99999 0 open      $GOOD 0 1 0 1 : build
idle-text-awake     1 abc  0 open       $GOOD 0 1 0 1 : skip: user active
idle-text-asleep    1 abc  1 open       $GOOD 0 1 0 1 : build
lid-closed          1 3600 0 closed     $GOOD 0 1 0 1 : skip: lid closed without external display
lid-closed-ext      1 3600 0 closed_ext $GOOD 0 1 0 1 : build
lid-closed-asleep   1 0    1 closed     $GOOD 0 1 0 1 : skip: lid closed without external display
free-below-line     1 3600 0 open       15728639 0 1 0 1 : skip: low disk space
free-on-line        1 3600 0 open       15728640 0 1 0 1 : build
free-zero           1 3600 0 open       0 0 1 0 1 : skip: low disk space
free-text           1 3600 0 open       abc 0 1 0 1 : skip: low disk space
paused              1 3600 0 open       $GOOD 1 1 0 1 : skip: paused
paused-and-ac-off   0 3600 0 open       $GOOD 1 1 0 1 : skip: paused
paused-no-commit    1 3600 0 open       $GOOD 1 0 0 1 : skip: paused
all-bad             0 0    0 closed     0 1 0 1 0 : skip: paused
elig-missing        1 3600 0 open       $GOOD 0 0 0 1 : skip: no eligible commit
elig-garbage        1 3600 0 open       $GOOD 0 bad 0 1 : skip: no eligible commit
elig-short          1 3600 0 open       $GOOD 0 short 0 1 : skip: no eligible commit
elig-uppercase      1 3600 0 open       $GOOD 0 upper 0 1 : skip: no eligible commit
elig-crlf           1 3600 0 open       $GOOD 0 crlf 0 1 : build
elig-two-lines      1 3600 0 open       $GOOD 0 two 0 1 : build
elig-missing-ac-off 0 3600 0 open       $GOOD 0 0 0 1 : skip: no eligible commit
already-built       1 3600 0 open       $GOOD 0 1 1 1 : skip: already built
built-other-commit  1 3600 0 open       $GOOD 0 1 $OTHER 1 : build
built-and-ac-off    0 3600 0 open       $GOOD 0 1 1 1 : skip: already built
src-mismatch        1 3600 0 open       $GOOD 0 1 0 0 : skip: source tree not at eligible commit
src-mismatch-ac-off 0 3600 0 open       $GOOD 0 1 0 0 : skip: source tree not at eligible commit
ac-before-lid       0 3600 0 closed     $GOOD 0 1 0 1 : skip: not on AC power
ac-before-ext       0 3600 0 closed_ext $GOOD 0 1 0 1 : skip: not on AC power
lid-before-idle     1 0    0 closed     $GOOD 0 1 0 1 : skip: lid closed without external display
idle-before-disk    1 0    0 open       0 0 1 0 1 : skip: user active
ac-before-disk      0 3600 0 open       0 0 1 0 1 : skip: not on AC power
"

printf '%s\n' "$CASES" | while IFS= read -r line; do
    [ -n "$line" ] || continue
    exp=${line#*: }
    left=${line%% : *}
    set -- $left
    name=$1 ac=$2 idle=$3 disp=$4 lid=$5 free=$6 paused=$7 elig=$8 built=$9
    shift 9
    src=$1
    rm -f "$UPD/build-agent.paused" "$UPD/build-agent-state.json" "$UPD/eligible-commit"
    [ "$paused" = 1 ] && : > "$UPD/build-agent.paused"
    case $elig in
        1) printf '%s\n' "$COMMIT" > "$UPD/eligible-commit" ;;
        0) ;;
        bad) printf 'not-a-hash\n' > "$UPD/eligible-commit" ;;
        short) printf 'abc123\n' > "$UPD/eligible-commit" ;;
        upper) printf '%s\n' "0123456789ABCDEF0123456789ABCDEF01234567" > "$UPD/eligible-commit" ;;
        crlf) printf '%s \r\n' "$COMMIT" > "$UPD/eligible-commit" ;;
        two) printf '%s\nsecond line\n' "$COMMIT" > "$UPD/eligible-commit" ;;
    esac
    case $built in
        0) ;;
        1) printf '{\n  "state": "idle",\n  "last_commit": "%s"\n}\n' "$COMMIT" > "$UPD/build-agent-state.json" ;;
        *) printf '{\n  "state": "idle",\n  "last_commit": "%s"\n}\n' "$built" > "$UPD/build-agent-state.json" ;;
    esac
    if [ "$src" = 1 ]; then s=$COMMIT; else s=$OTHER; fi
    printf 'refresh-mac manifest\n  resolved: %s\nlucinanet                LucinaNet                                %s\n' "$s" "$s" > "$SRC/MANIFEST.txt"
    got=$(HOME=$H BUILD_AGENT_TEST=1 BUILD_AGENT_FAKE_AC=$ac BUILD_AGENT_FAKE_IDLE_S=$idle BUILD_AGENT_FAKE_DISPLAY_ASLEEP=$disp \
        BUILD_AGENT_FAKE_LID=$lid BUILD_AGENT_FAKE_FREE_KB=$free "$AGENT_SH" "$A" --decide)
    case $exp in build) want="build $COMMIT" ;; *) want=$exp ;; esac
    if [ "$got" = "$want" ]; then echo "PASS case $name"; else echo "FAIL case $name: expected [$want] got [$got]"; fi
done > "$E/cases.out"
cat "$E/cases.out"
T_PASS=$(grep -c '^PASS' "$E/cases.out"); T_FAIL=$(grep -c '^FAIL' "$E/cases.out")
ncases=$(grep -c '^\(PASS\|FAIL\) case' "$E/cases.out")
check "at least 30 cases ran ($ncases)" test "$ncases" -ge 30

# --decide is read-only: no lock, no state, no log written
rm -f "$UPD/build-agent-state.json"; rm -f "$LOG"
printf '%s\n' "$COMMIT" > "$UPD/eligible-commit"
printf 'x\n  resolved: %s\n' "$COMMIT" > "$SRC/MANIFEST.txt"
run_agent --decide > /dev/null
check "--decide writes no state" test ! -e "$UPD/build-agent-state.json"
check "--decide takes no lock" test ! -e "$UPD/build-agent.lock"
check "--decide writes no log" test ! -s "$LOG"

# fakes are honoured ONLY with BUILD_AGENT_TEST=1: each provider, with and without. The values are ones the real
# provider cannot produce on this Linux host (no pmset/ioreg: AC 0, idle 0, display 0, lid open).
prov() { HOME=$H "$@"; }
for pair in ac:1 idle_s:123456 display_asleep:1 display_held:4 lid:closed free_kb:7; do
    p=${pair%%:*}; v=${pair#*:}
    up=$(echo "$p" | tr 'a-z' 'A-Z')
    withtest=$(env HOME="$H" BUILD_AGENT_TEST=1 "BUILD_AGENT_FAKE_$up=$v" "$AGENT_SH" "$A" --provider "$p")
    without=$(env -u BUILD_AGENT_TEST HOME="$H" "BUILD_AGENT_FAKE_$up=$v" "$AGENT_SH" "$A" --provider "$p")
    eq "fake $p honoured with BUILD_AGENT_TEST=1" "$v" "$withtest"
    check "fake $p REFUSED without BUILD_AGENT_TEST=1 (got [$without])" test "$without" != "$v"
    other=$(env HOME="$H" BUILD_AGENT_TEST=0 "BUILD_AGENT_FAKE_$up=$v" "$AGENT_SH" "$A" --provider "$p")
    check "fake $p REFUSED with BUILD_AGENT_TEST=0" test "$other" != "$v"
done
# a fake that names a file (@file) is read at each call
echo 5 > "$E/f5"
eq "fake @file" 5 "$(env HOME="$H" BUILD_AGENT_TEST=1 BUILD_AGENT_FAKE_IDLE_S=@$E/f5 "$AGENT_SH" "$A" --provider idle_s)"

# --- C2: presence = idle over the limit but the display held awake (PreventUserIdleDisplaySleep > 0), or unreadable
decide_with() { # ARGS: IDLE HELD -> the decision line (HELD "-" leaves the fake unset: the real provider runs)
    if [ "$2" = - ]; then
        env -u BUILD_AGENT_FAKE_DISPLAY_HELD HOME="$H" BUILD_AGENT_FAKE_IDLE_S="$1" "$AGENT_SH" "$A" --decide
    else
        env HOME="$H" BUILD_AGENT_FAKE_IDLE_S="$1" BUILD_AGENT_FAKE_DISPLAY_HELD="$2" "$AGENT_SH" "$A" --decide
    fi
}
printf '%s\n' "$COMMIT" > "$UPD/eligible-commit"; rm -f "$UPD/build-agent-state.json" "$UPD/build-agent.paused"
printf 'x\n  resolved: %s\n' "$COMMIT" > "$SRC/MANIFEST.txt"
eq "C2 idle 3600, display held 0: build" "build $COMMIT" "$(decide_with 3600 0)"
eq "C2 idle 3600, display held 1: present" "skip: user present (display held awake)" "$(decide_with 3600 1)"
eq "C2 idle 600 (the limit), display held 2: present" "skip: user present (display held awake)" "$(decide_with 600 2)"
eq "C2 idle 3600, held unreadable (text): present" "skip: user present (display held awake)" "$(decide_with 3600 unreadable)"
eq "C2 idle 3600, held empty: present" "skip: user present (display held awake)" "$(decide_with 3600 '')"
eq "C2 idle 599, held 0: still user active" "skip: user active" "$(decide_with 599 0)"
eq "C2 idle 599, held 3: user active comes first" "skip: user active" "$(decide_with 599 3)"
# the real provider against the real macOS 27.0.1 output (tests/fixtures/macos-27.0.1/), through a fake pmset the agent finds first on its PATH
FX=$AGENT_DIR/tests/fixtures/macos-27.0.1
fake_pmset() { printf '#!/bin/sh\nif [ "$1 $2" = "-g assertions" ]; then %s; else exit 3; fi\n' "$1" > "$H/.cargo/bin/pmset"; chmod +x "$H/.cargo/bin/pmset"; }
held() { env -u BUILD_AGENT_FAKE_DISPLAY_HELD HOME="$H" BUILD_AGENT_TEST=1 "$AGENT_SH" "$A" --provider display_held; }
fake_pmset "cat '$FX/pmset-g-assertions.txt'"
eq "C2 fixture (macOS 27.0.1, PreventUserIdleDisplaySleep 0): count 0" 0 "$(held)"
eq "C2 fixture: the whole decision builds" "build $COMMIT" "$(decide_with 3600 -)"
sed 's/^\( *PreventUserIdleDisplaySleep *\)0 *$/\12/' "$FX/pmset-g-assertions.txt" > "$E/assert-held.txt"
check "C2 the edited fixture really holds the display" grep -q 'PreventUserIdleDisplaySleep *2' "$E/assert-held.txt"
fake_pmset "cat '$E/assert-held.txt'"
eq "C2 fixture with the count 2: count 2" 2 "$(held)"
eq "C2 fixture with the count 2: present" "skip: user present (display held awake)" "$(decide_with 3600 -)"
grep -v 'PreventUserIdleDisplaySleep' "$FX/pmset-g-assertions.txt" > "$E/assert-noline.txt"
fake_pmset "cat '$E/assert-noline.txt'"
eq "C2 no PreventUserIdleDisplaySleep line: unreadable" unreadable "$(held)"
eq "C2 no line: present" "skip: user present (display held awake)" "$(decide_with 3600 -)"
fake_pmset "exit 1"
eq "C2 pmset fails: unreadable" unreadable "$(held)"
rm -f "$H/.cargo/bin/pmset"
eq "C2 no pmset at all: unreadable" unreadable "$(held)"
# the other assertion kinds are not the display's: PreventUserIdleSystemSleep 1 alone is NOT presence
check "C2 fixture: only PreventUserIdleSystemSleep is held (1), the display line is 0" sh -c "grep -q '^ *PreventUserIdleSystemSleep *1' '$FX/pmset-g-assertions.txt' && grep -q '^ *PreventUserIdleDisplaySleep *0' '$FX/pmset-g-assertions.txt'"

# --- C8: the display-asleep provider is absent on Apple silicon: the real macOS 27.0.1 output is its test
NOTE=$FX/ioreg-n-IODisplayWrapper.note.txt
check "C8 fixture: the real ioreg -n IODisplayWrapper output says ZERO lines name the class or its keys" grep -q 'ZERO lines contain IODisplayWrapper, CurrentPowerState or MaxPowerState' "$NOTE"
eq "C8 fixture: no output line (comments aside) has IODisplayWrapper, CurrentPowerState or MaxPowerState" 0 "$(grep -v '^#' "$NOTE" | grep -Ec 'IODisplayWrapper|CurrentPowerState|MaxPowerState')"
printf '#!/bin/sh\ncase "$*" in "-n IODisplayWrapper") grep -v "^#" "%s" ;; *) exit 1 ;; esac\n' "$NOTE" > "$H/.cargo/bin/ioreg"; chmod +x "$H/.cargo/bin/ioreg"
eq "C8 the provider answers 0 (not asleep) on the real macOS output" 0 "$(env -u BUILD_AGENT_FAKE_DISPLAY_ASLEEP HOME="$H" BUILD_AGENT_TEST=1 "$AGENT_SH" "$A" --provider display_asleep)"
rm -f "$H/.cargo/bin/ioreg"
eq "C8 the provider answers 0 with no ioreg at all" 0 "$(env -u BUILD_AGENT_FAKE_DISPLAY_ASLEEP HOME="$H" BUILD_AGENT_TEST=1 "$AGENT_SH" "$A" --provider display_asleep)"


# the fake() branch is dead without BUILD_AGENT_TEST=1 (change 5, no eval): with ALL six fakes set and the switch off,
# a whole --decide ignores them and decides from the real providers (no pmset here: not on AC power)
dead=$(env -u BUILD_AGENT_TEST HOME="$H" BUILD_AGENT_FAKE_AC=1 BUILD_AGENT_FAKE_IDLE_S=3600 BUILD_AGENT_FAKE_DISPLAY_ASLEEP=1 BUILD_AGENT_FAKE_DISPLAY_HELD=0 BUILD_AGENT_FAKE_LID=open BUILD_AGENT_FAKE_FREE_KB=99999999 "$AGENT_SH" "$A" --decide)
eq "all six fakes set, no BUILD_AGENT_TEST: ignored" "skip: not on AC power" "$dead"

summary

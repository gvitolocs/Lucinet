#!/bin/sh
# test-static.sh: syntax (sh -n, bash -n), what the scripts must not contain, the plist, and the "no profile path"
# assertion (the agent never reads the owner's profile; the only directory under the profile root it names is update/).
. "$(dirname "$0")/lib.sh"
D=$AGENT_DIR
SCRIPTS="build-agent.sh timeout-shim.sh stat-shim.sh launcher.sh swap-version.sh"
TESTS=$(ls "$D"/tests/*.sh)
AGENT=$D/build-agent.sh

for f in $SCRIPTS; do
    check "sh -n $f" sh -n "$D/$f"
    check "bash -n $f" bash -n "$D/$f"
done
for f in $TESTS; do
    check "sh -n tests/$(basename "$f")" sh -n "$f"
    check "bash -n tests/$(basename "$f")" bash -n "$f"
done
if command -v dash >/dev/null 2>&1; then
    for f in $SCRIPTS; do check "dash -n $f" dash -n "$D/$f"; done
fi
if command -v shellcheck >/dev/null 2>&1; then
    for f in $SCRIPTS; do check "shellcheck -S error $f" shellcheck -S error -s sh "$D/$f"; done
fi

# the agent and its helpers: nothing a Mac's bash 3.2 / BSD userland does not have, nothing that daemonises or kills by name
code() { grep -v "^ *#" "$1" | sed "s/  *# .*$//"; }    # code only: comments (whole-line and trailing) may name what is forbidden
for f in $SCRIPTS; do
    c=$(code "$D/$f")
    for bad in 'pkill' 'killall' 'nohup' 'disown' 'setsid' 'sudo' 'readlink -f' 'date -d' 'declare -A' '(^|[|;&( ])timeout [-0-9]' 'xargs kill' 'kill \$\(''\[\[ '; do
        if printf '%s\n' "$c" | grep -Eq -- "$bad"; then fail "$f contains forbidden: $bad"; else pass "$f has no: $bad"; fi
    done
    if printf '%s\n' "$c" | grep -Eq 'sed -i( |$)'; then fail "$f: sed -i without a suffix"; else pass "$f: no sed -i without a suffix"; fi
    if printf '%s\n' "$c" | grep -Eq '(^|[^A-Za-z_])(\w+)=\(' ; then fail "$f: an array"; else pass "$f: no arrays"; fi
done
check "the agent never calls kill by name: every kill goes through kill_group or an own pid" test "$(code "$AGENT" | grep -c 'kill ')" = "$(code "$AGENT" | grep -c 'kill -s \|kill -0')"

# no GNU-only flags in the agent
for bad in 'stat -c' 'find .* -printf' 'sort -V' 'grep -P' 'cp --' 'mktemp --' 'df --' 'ps -p' 'ps --' 'head -[0-9]'; do
    # the one `stat -c %s "$HERE"` is the probe that decides whether the stat shim is needed, not a use of it
    if code "$AGENT" | grep -v 'stat -c %s "\$HERE"' | grep -Eq -- "$bad"; then fail "agent has GNU-ism: $bad"; else pass "agent has no: $bad"; fi
done

# the agent never reads or writes a secret and never prompts
for bad in 'read ' 'security ' 'keychain' 'token' 'password' 'ssh ' 'curl' 'wget' 'rsync' 'git '; do
    if code "$AGENT" | grep -Eqi -- "(^|[^A-Za-z_-])$bad"; then fail "agent mentions: $bad"; else pass "agent never uses: $bad"; fi
done

# NO PROFILE PATH. No history, session, error log, or profile file name appears in the agent's code at all, and the
# agent's state directory is ~/Library/Application Support/LucinaNetUpdate, never the browser's profile directory.
# STATIC: no line (comments included) of the agent, the launcher, the shims, the plist, README.md or LAYOUT.md may contain
# the profile directory path, i.e. "Application Support" followed by anything but LucinaNetUpdate.
for f in build-agent.sh launcher.sh swap-version.sh timeout-shim.sh stat-shim.sh net.lucinanet.build-agent.plist README.md LAYOUT.md agent-checks.conf; do
    n=$(grep -Ec 'Application.{1,2}Support' "$D/$f")
    ok=$(grep -Ec 'Application.{1,2}Support/LucinaNetUpdate([^A-Za-z]|$)' "$D/$f")
    bad=$(grep -E 'Application.{1,2}Support' "$D/$f" | grep -Ec 'Application.{1,2}Support/LucinaNet([^U]|$)')
    eq "$f: no line names the profile directory (Application Support/LucinaNet)" "0" "$bad"
    eq "$f: every Application Support path is LucinaNetUpdate" "$n" "$ok"
done
eq "the agent names the state directory exactly once in code" 1 "$(code "$AGENT" | grep -c 'Application Support/LucinaNetUpdate"')"
for bad in 'errors.jsonl' 'history' 'session' 'bookmarks' 'Cookies' 'cookies' 'Local Storage' 'profile/' 'PROFILE_DIR=[^n]'; do
    if code "$AGENT" | grep -q -- "$bad"; then fail "agent names a profile file/path: $bad"; else pass "agent names no: $bad"; fi
done
check "the only PROFILE_DIR value the agent sets is none" test "$(code "$AGENT" | grep -c 'LUCINANET_PROFILE_DIR=none')" = 1
check "the mute switch is set to none for every check" test "$(code "$AGENT" | grep -c 'LUCINANET_MEDIA_SINK=none')" = 1
check "checks run through ONE function (run_check) that sets both" sh -c "code_lines=\$(grep -v '^ *#' '$AGENT'); printf '%s\n' \"\$code_lines\" | grep 'LUCINANET_MEDIA_SINK=none' | grep -q 'LUCINANET_PROFILE_DIR=none'"
check "C2: the agent adds no power assertion (no caffeinate, no IOPMAssertion)" test -z "$(code "$AGENT" | grep -Ei 'caffeinate|IOPMAssertion')"
check "C2: pmset is only ever read: every pmset call is pmset -g" test -z "$(code "$AGENT" | grep -o 'pmset[^|)]*' | grep -v '^pmset -g ')"
check "C2: the display-held provider reads pmset -g assertions" test "$(code "$AGENT" | grep -c 'pmset -g assertions')" = 1
check "C8: no parser of a class macOS does not have: the agent never calls ioreg -n IODisplayWrapper" test -z "$(code "$AGENT" | grep -E 'IODisplayWrapper|CurrentPowerState|MaxPowerState')"
eq "C3: the watcher re-checks every 30 s" "RECHECK_S=30" "$(code "$AGENT" | grep -o '^RECHECK_S=[0-9]*' | head -n1)"
check "C4: the build is cargo build --locked (once, nothing else builds)" test "$(code "$AGENT" | grep -c 'cargo build --locked --release')" = 2 -a "$(code "$AGENT" | grep -c 'cargo build')" = 2
# no eval anywhere (change 5): the fakes are a fixed `case` over six names, all inside fake(), dead without BUILD_AGENT_TEST=1
for f in $SCRIPTS; do
    if code "$D/$f" | grep -Eq '(^|[^A-Za-z_])eval([^A-Za-z_]|$)'; then fail "$f uses eval"; else pass "$f has no eval"; fi
done
fn_body() { awk -v n="$1" '$0 ~ "^"n"\\(\\) \\{" { p = 1 } p { print } p && /^}/ { exit }' "$AGENT"; }
fake_total=$(code "$AGENT" | grep -c 'BUILD_AGENT_FAKE_')
fake_inside=$(fn_body fake | grep -v '^ *#' | grep -c 'BUILD_AGENT_FAKE_')
eq "every BUILD_AGENT_FAKE_ name is read inside fake() only, 6 of them" "6 6" "$fake_total $fake_inside"
check "fake(): first line of the body returns unless TESTING=1" test "$(fn_body fake | sed -n 2p)" = '    [ "$TESTING" = 1 ] || return 1'
eq "fake(): the case has the six names and a default" 7 "$(fn_body fake | grep -c '^        \(AC\|IDLE_S\|DISPLAY_ASLEEP\|DISPLAY_HELD\|LID\|FREE_KB\|\*\))')"

# every delete goes through safe_rm (change 4): the one raw `rm` of the agent is inside safe_rm, the shim's inside rm_flag,
# swap-version.sh and launcher.sh and stat-shim.sh have none
eq "build-agent.sh: the only raw rm is in safe_rm" "1" "$(code "$AGENT" | grep -Ec '(^|[^A-Za-z_])rm ')"
eq "build-agent.sh: that raw rm is in safe_rm" "1" "$(fn_body safe_rm | grep -Ec '(^|[^A-Za-z_])rm ')"
eq "timeout-shim.sh: the only raw rm is in rm_flag" "1" "$(code "$D/timeout-shim.sh" | grep -Ec '(^|[^A-Za-z_])rm ')"
for f in swap-version.sh launcher.sh stat-shim.sh; do
    eq "$f: no rm at all" "0" "$(code "$D/$f" | grep -Ec '(^|[^A-Za-z_])rm(dir)? ')"
done
eq "build-agent.sh: CHK is assigned once, at the top, from the fixed OUTDIR" "1 CHK=\"\$OUTDIR/checks\"" "$(code "$AGENT" | grep -c '^ *CHK=') $(code "$AGENT" | grep '^ *CHK=' | sed 's/ *#.*//;s/  *$//')"
# C6 changed this: the second safe_rm -rf is the retention of old bundles, in prune_bundles only
check "build-agent.sh: safe_rm -rf only of CHK and, in prune_bundles, of out-agent/<40-hex name>" test "$(code "$AGENT" | grep -c 'safe_rm -rf')" = "$(code "$AGENT" | grep -c 'safe_rm -rf "\$CHK"\|safe_rm -rf "\$OUTDIR/\$pb_d"')"
eq "C6: the retention rm is inside prune_bundles" 1 "$(fn_body prune_bundles | grep -c 'safe_rm -rf "\$OUTDIR/\$pb_d"')"
eq "C6: the retention guards on the name (40 hex), a real directory and the newest three" "1 1 1 1" "$(fn_body prune_bundles | grep -c '\*\[!0-9a-f\]\*') $(fn_body prune_bundles | grep -c 'eq 40') $(fn_body prune_bundles | grep -c '! -L') $(fn_body prune_bundles | grep -c 'gt 3')"
eq "C7: only crash-pages and web-github-home get the one more try" "crash-pages|web-github-home" "$(code "$AGENT" | grep '^net_check_p()' | sed 's/.*case \$1 in \([a-z|-]*\)).*/\1/')"
check "build-agent.sh: set -u is on before CHK is used" test "$(grep -n '^set -u' "$AGENT" | head -n1 | cut -d: -f1)" -lt "$(grep -n '^CHK=' "$AGENT" | head -n1 | cut -d: -f1)"

# safe_rm refuses what it must, and deletes what it may (function cut out of the agent, run with a fake HOME)
RT=$(mktemp -d "${TMPDIR:-$HOME/scratch/tmp}/bat.XXXXXX") || exit 2
trap 'case $RT in */bat.*) rm -rf "$RT" ;; esac' EXIT
mkdir -p "$RT/h/LucinaNet-mac/out-agent/checks/sub" "$RT/outside"
: > "$RT/h/LucinaNet-mac/out-agent/checks/sub/f"; : > "$RT/outside/keep"; : > "$RT/h/short"
fn_body safe_rm > "$RT/safe_rm.sh"
srm() { HOME=$RT/h sh -c '. "$1"; shift; safe_rm "$@"' sh "$RT/safe_rm.sh" "$@" 2>/dev/null; }
srm -rf ""; eq "safe_rm refuses an empty path" 2 "$?"
srm -rf /; eq "safe_rm refuses /" 2 "$?"
srm -rf "$RT/h"; eq "safe_rm refuses HOME" 2 "$?"
srm -rf "$RT/h/"; eq "safe_rm refuses HOME/" 2 "$?"
srm -rf relative/path/long/enough/here; eq "safe_rm refuses a relative path" 2 "$?"
srm -rf "$RT/h/LucinaNet-mac/../../outside"; eq "safe_rm refuses a path with .." 2 "$?"
srm -rf "$RT/outside"; eq "safe_rm refuses a path outside HOME" 2 "$?"
srm -rf /tmp; eq "safe_rm refuses a short path" 2 "$?"
srm -x "$RT/h/short"; eq "safe_rm refuses other flags" 2 "$?"
check "nothing was deleted by the refusals" test -e "$RT/outside/keep" -a -e "$RT/h/short" -a -e "$RT/h/LucinaNet-mac/out-agent/checks/sub/f"
HOME= sh -c '. "$1"; safe_rm -rf "$2"' sh "$RT/safe_rm.sh" "$RT/h/LucinaNet-mac/out-agent/checks" 2>/dev/null; eq "safe_rm refuses an empty HOME" 2 "$?"
srm -rf "$RT/h/LucinaNet-mac/out-agent/checks"; eq "safe_rm deletes a directory below HOME" 0 "$?"
check "the directory is gone" test ! -e "$RT/h/LucinaNet-mac/out-agent/checks"
srm -rf "$RT/h/LucinaNet-mac/out-agent/checks"; eq "safe_rm -rf of a missing path is fine" 0 "$?"

# rm_flag of the timeout shim refuses what it must (function cut out of the shim)
awk '/^rm_flag\(\) \{/ { p = 1 } p { print } p && /^}/ { exit }' "$D/timeout-shim.sh" > "$RT/rm_flag.sh"
: > "$RT/timeout-shim.abcdef"; : > "$RT/other-file-here-long-name"
rmf() { HOME=$RT/h sh -c '. "$1"; flag=$2; rm_flag' sh "$RT/rm_flag.sh" "$1"; }
rmf ""; eq "rm_flag refuses an empty flag" 1 "$?"
rmf /; eq "rm_flag refuses /" 1 "$?"
rmf "$RT/h"; eq "rm_flag refuses HOME" 1 "$?"
rmf "$RT/other-file-here-long-name"; eq "rm_flag refuses a name that is not timeout-shim.XXXXXX" 1 "$?"
rmf "$RT/timeout-shim.abcdef"; eq "rm_flag deletes its own temp file" 0 "$?"
check "the other file was not touched" test -e "$RT/other-file-here-long-name"


# the plist
P=$D/net.lucinanet.build-agent.plist
check "plist: exists" test -f "$P"
if command -v xmllint >/dev/null 2>&1; then check "plist: xmllint --noout" xmllint --noout "$P"; fi
# a tag-balance check with awk (xmllint is not on every host): every <x> closes, self-closing <true/> <false/> fine
bal=$(awk '/<!--/ { c = 1 } !c { print } /-->/ { c = 0 }' "$P" | awk '
    { s = $0; while (match(s, /<[^>]+>/)) { t = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH)
        if (t ~ /^<\?/ || t ~ /^<!/ || t ~ /\/>$/) continue
        if (t ~ /^<\//) { n = substr(t, 3, length(t) - 3); if (top < 1 || stack[top] != n) { print "mismatch at " n; bad = 1; exit } top-- }
        else { n = substr(t, 2, length(t) - 2); sub(/ .*/, "", n); stack[++top] = n } } }
    END { if (!bad && top == 0) print "balanced"; else if (!bad) print "unclosed" }' 2>&1)
eq "plist: tags balanced" balanced "$bal"
check "plist: starts with the xml declaration" test "$(head -n1 "$P")" = '<?xml version="1.0" encoding="UTF-8"?>'
check "plist: has the plist DOCTYPE" grep -q '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"' "$P"
# key -> next value pairs of the top-level dict
pv() { awk -v k="$1" '/<key>/ { cur = $0; sub(/.*<key>/, "", cur); sub(/<\/key>.*/, "", cur); next }
    cur == k { v = $0; gsub(/^ *<|\/?>.*$/, "", v); if ($0 ~ /<(string|integer)>/) { v = $0; sub(/^ *<[a-z]+>/, "", v); sub(/<\/.*/, "", v) } print v; exit }' "$P"; }
eq "plist Label" net.lucinanet.build-agent "$(pv Label)"
eq "plist StartInterval 300" 300 "$(pv StartInterval)"
eq "plist RunAtLoad false" false "$(pv RunAtLoad)"
eq "plist ProcessType Background" Background "$(pv ProcessType)"
eq "plist LowPriorityIO true" true "$(pv LowPriorityIO)"
eq "plist Nice 10" 10 "$(pv Nice)"
eq "plist StandardOutPath is the log" '@HOME@/Library/Logs/LucinaNet/build-agent.log' "$(pv StandardOutPath)"
eq "plist StandardErrorPath is the log" '@HOME@/Library/Logs/LucinaNet/build-agent.log' "$(pv StandardErrorPath)"
for bad in KeepAlive UserName GroupName EnvironmentVariables WatchPaths QueueDirectories SessionCreate LaunchOnlyOnce RunAtLoad-true AbandonProcessGroup; do
    if grep -q "<key>$bad</key>" "$P"; then fail "plist has $bad"; else pass "plist has no $bad"; fi
done
check "plist: no test switch anywhere" test "$(grep -c 'BUILD_AGENT_TEST' "$P")" = 0
check "plist: no nohup/disown/setsid/sudo" test "$(grep -Ec 'nohup|disown|setsid|sudo' "$P")" = 0
check "plist: runs /bin/bash on the installed script, nothing as root" grep -q '<string>/bin/bash</string>' "$P"
check "plist: not a LaunchDaemon path" test "$(grep -c 'LaunchDaemons' "$P")" = 0
check "plist: the only placeholder is @HOME@" test "$(grep -o '@[A-Z_]*@' "$P" | sort -u | tr '\n' ' ')" = '@HOME@ '

# README and LAYOUT exist and name the label, the pause file, the removal
for w in net.lucinanet.build-agent build-agent.paused 'launchctl bootout' 'eligible-commit' stage_bundle; do
    check "README mentions: $w" grep -Fq -- "$w" "$D/README.md"
done
for w in versions current previous refused start-count 'codesign --force --sign -'; do
    check "LAYOUT mentions: $w" grep -Fq -- "$w" "$D/LAYOUT.md"
done

summary

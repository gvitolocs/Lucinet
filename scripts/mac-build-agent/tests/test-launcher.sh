#!/bin/sh
# test-launcher.sh: the launcher (versions are SERIALS, as SPEC-lucinanet-update-core.md says) and the swap rule, in a temp tree that looks like LucinaNet.app (Linux, no codesign:
# CODESIGN is a test hook honoured only with BUILD_AGENT_TEST=1).
. "$(dirname "$0")/lib.sh"
E=$(mktemp -d "${TMPDIR:-$HOME/scratch/tmp}/bat.XXXXXX") || exit 2
trap 'case $E in */bat.*) rm -rf "$E" ;; esac' EXIT
APP=$E/LucinaNet.app
M=$APP/Contents/MacOS
C1=41
C2=42
C3=43

mkdir -p "$M"
cp "$AGENT_DIR/launcher.sh" "$M/lucinanet"; chmod +x "$M/lucinanet"
mkver() { mkdir -p "$M/versions/$1"; printf '#!/bin/sh\necho "version %s args: $*"\n' "$1" > "$M/versions/$1/lucinanet-servo"; chmod +x "$M/versions/$1/lucinanet-servo"; }
HM=$E/home; LOGS=$HM/Library/Logs/LucinaNet
# run ARGS: the launcher under a throw-away HOME; its stdout+stderr go to the session log (as the installed launcher does),
# so this prints that log; the launcher's own exit status is kept
run() { rm -rf "$HM"; mkdir -p "$HM"; HOME=$HM "$AGENT_SH" "$M/lucinanet" "$@"; rc_=$?; cat "$LOGS"/session-*.log 2>/dev/null; return $rc_; }
mkver "$C1"; mkver "$C2"; mkver "$C3"

# current picks the right binary, and passes --desktop plus the caller's arguments
echo "$C1" > "$M/current"
eq "current -> its version" "version $C1 args: --desktop" "$(run)"
eq "arguments are passed after --desktop" "version $C1 args: --desktop --x y" "$(run --x y)"
echo "$C2" > "$M/current"
eq "current changed -> the other version" "version $C2 args: --desktop" "$(run)"
printf '%s\n' "  $C3 " > "$M/current"
eq "whitespace around the commit is ignored" "version $C3 args: --desktop" "$(run)"

# refused falls back to previous
echo "$C3" > "$M/current"; echo "$C2" > "$M/previous"; printf '%s\n%s\n' "$C1" "$C3" > "$M/refused"
eq "current refused -> previous" "version $C2 args: --desktop" "$(run)"
printf '%s\n' "$C1" > "$M/refused"
eq "refused names another commit -> current stays" "version $C3 args: --desktop" "$(run)"
printf '%s\n%s\n' "$C3" "$C2" > "$M/refused"
run > "$E/out" 2> "$E/err"; rc=$?
eq "current AND previous refused -> exit 1" 1 "$rc"
check "current AND previous refused -> says so on stderr" grep -q 'no usable version' "$E/err"
: > "$M/refused"
rm -f "$M/refused"
eq "no refused file -> current" "version $C3 args: --desktop" "$(run)"
# current binary missing -> previous
rm -rf "$M/versions/$C3"
eq "current binary missing -> previous" "version $C2 args: --desktop" "$(run)"
# a partial line in refused is not a match (whole lines only)
mkver "$C3"; printf '%s\n' "${C3%?}" > "$M/refused"
eq "refused matches whole lines only" "version $C3 args: --desktop" "$(run)"
rm -f "$M/refused"
# the launcher never writes: start-count and every other file are untouched
echo 7 > "$M/start-count"; before=$(cd "$M" && cksum current previous start-count)
run > /dev/null
eq "launcher does not touch current/previous/start-count" "$before" "$(cd "$M" && cksum current previous start-count)"
# a damaged current (not hex) is not executed
echo '../../etc/x' > "$M/current"
run > /dev/null 2>&1; eq "a path in current is refused (falls to previous)" "version $C2 args: --desktop" "$(run 2>/dev/null)"
# bootstrap: no current at all, the pre-layout binary is used
rm -f "$M/current" "$M/previous"; printf '#!/bin/sh\necho "legacy args: $*"\n' > "$M/lucinanet-bin"; chmod +x "$M/lucinanet-bin"
eq "no current -> bootstrap lucinanet-bin" "legacy args: --desktop" "$(run)"
# bootstrap is used when NO version is usable, not only when `current` is empty (change 3)
echo "$C3" > "$M/current"; rm -f "$M/previous"; echo "$C3" > "$M/refused"
eq "refused current + no previous + bootstrap present -> bootstrap starts" "legacy args: --desktop" "$(run)"
echo "$C2" > "$M/previous"; printf '%s\n%s\n' "$C3" "$C2" > "$M/refused"
eq "refused current + refused previous + bootstrap present -> bootstrap starts" "legacy args: --desktop" "$(run)"
rm -f "$M/previous"; rm -f "$M/refused"; rm -rf "$M/versions/$C3"
eq "current binary missing + no previous + bootstrap present -> bootstrap starts" "legacy args: --desktop" "$(run)"
mkver "$C3"
eq "a usable current is still preferred to the bootstrap binary" "version $C3 args: --desktop" "$(run)"
rm -f "$M/lucinanet-bin"; echo "$C3" > "$M/refused"
run > /dev/null 2> "$E/err"; eq "refused current + no previous + NO bootstrap -> exit 1" 1 "$?"
check "... and says so" grep -q 'no usable version' "$E/err"
rm -f "$M/refused"
printf '#!/bin/sh\necho "legacy args: $*"\n' > "$M/lucinanet-bin"; chmod +x "$M/lucinanet-bin"

# --- what the installed launcher does before it execs: the log directory, LUCINANET_CONSOLE, stdout+stderr appended to the
# session log of that stamp, no LUCINANET_MEDIA_YUV, and (LN-C116) no LUCINA* / LUCINANET_* variable of the caller's: the
# only one the engine sees is the one the launcher sets itself
cat > "$M/versions/$C3/lucinanet-servo" <<'XEOF'
#!/bin/sh
echo "out console=${LUCINANET_CONSOLE-unset} missing=${LUCINANET_JS_MISSING_LOG-unset} yuv=${LUCINANET_MEDIA_YUV-unset}"
echo "lucina-env: $(env | grep '^LUCINA' | sort | tr '\n' ' ')"
echo "err line" >&2
echo "args: $*"
XEOF
echo "$C3" > "$M/current"
rm -rf "$HM"; mkdir -p "$HM"
HOME=$HM LUCINANET_USER_JS=/x.js LUCINANET_USER_CSS=/x.css LUCINANET_PREFS=a=b LUCINANET_SCRIPT=/x.script LUCINANET_AX=/x.sock \
  LUCINANET_JS_MISSING_LOG=/x.log LUCINANET_RENDER_HOLD=3 LUCINA_ELSE=1 "$AGENT_SH" "$M/lucinanet" --x > "$E/stdout" 2> "$E/stderr"
check "log: ~/Library/Logs/LucinaNet is created" test -d "$LOGS"
sess=$(ls "$LOGS"/session-*.log 2>/dev/null | head -n1)
stampname=$(basename "$sess" .log); stamp=${stampname#session-}
check "log: a session log exists" test -n "$sess"
check "log: it is named session-<YYYYMMDD-HHMMSS>.log" sh -c "printf %s \"\$1\" | grep -Eq '^[0-9]{8}-[0-9]{6}\$'" sh "$stamp"
eq "LUCINANET_CONSOLE=1 is exported" "1" "$(sed -n 's/^out console=\([^ ]*\) .*/\1/p' "$sess")"
eq "LUCINANET_JS_MISSING_LOG is not set (it had no reader; a planted one is scrubbed too)" "unset" "$(sed -n 's/^out .* missing=\([^ ]*\) yuv=.*/\1/p' "$sess")"
eq "every planted LUCINA* / LUCINANET_* variable is scrubbed; only the launcher's own LUCINANET_CONSOLE is left" "lucina-env: LUCINANET_CONSOLE=1 " "$(grep '^lucina-env:' "$sess")"
eq "LUCINANET_MEDIA_YUV is not set by the launcher" "unset" "$(sed -n 's/^out .* yuv=\(.*\)$/\1/p' "$sess")"
check "stdout and stderr both reach the session log" grep -q '^err line$' "$sess"
check "the session log has the arguments (--desktop first)" grep -q '^args: --desktop --x$' "$sess"
check "nothing of the child went to the launcher's own stdout/stderr" test ! -s "$E/stdout" -a ! -s "$E/stderr"
# appended, not truncated: a second start in the same second adds to the same file
HOME=$HM "$AGENT_SH" "$M/lucinanet" --y > /dev/null 2>&1
check "the session log is appended to (two starts, two args lines)" test "$(cat "$LOGS"/session-*.log | grep -c '^args:')" -ge 2
check "the launcher code never mentions LUCINANET_MEDIA_YUV" test "$(grep -v "^ *#" "$AGENT_DIR/launcher.sh" | grep -c MEDIA_YUV)" = 0
mkver "$C3"

# versions in Contents/Resources are found too
rm -f "$M/lucinanet-bin"; rm -rf "$M/versions"
mkdir -p "$APP/Contents/Resources/versions/$C1"; printf '#!/bin/sh\necho "resources version"\n' > "$APP/Contents/Resources/versions/$C1/lucinanet-servo"; chmod +x "$APP/Contents/Resources/versions/$C1/lucinanet-servo"
echo "$C1" > "$M/current"
eq "versions under Contents/Resources are found" "resources version" "$(run)"
rm -rf "$APP/Contents/Resources/versions"

# --- the swap is a rename
mkver "$C1"; mkver "$C2"
echo "$C1" > "$M/current"; rm -f "$M/previous"
cat > "$E/fake-codesign" <<EOF
#!/bin/sh
echo "codesign \$*" > "$E/codesign.log"
EOF
chmod +x "$E/fake-codesign"
swap() { BUILD_AGENT_TEST=1 CODESIGN="$E/fake-codesign" "$AGENT_SH" "$AGENT_DIR/swap-version.sh" "$APP" "$1"; }
# watch inodes: the files are replaced by rename (new inode), never rewritten in place
ino_before=$(ls -i "$M/current" | cut -d' ' -f1)
swap "$C2"; rc=$?
eq "swap: exit 0" 0 "$rc"
eq "swap: current is the new commit" "$C2" "$(cat "$M/current")"
eq "swap: previous is the old current" "$C1" "$(cat "$M/previous")"
check "swap: current was replaced by a rename (new inode)" test "$(ls -i "$M/current" | cut -d' ' -f1)" != "$ino_before"
check "swap: no .new file left behind" test ! -e "$M/current.new" -a ! -e "$M/previous.new"
check "swap: the old version is kept" test -x "$M/versions/$C1/lucinanet-servo"
eq "swap: re-signed ad hoc exactly as the current procedure" "codesign --force --sign - $APP" "$(cat "$E/codesign.log")"
eq "after the swap the launcher starts the new version" "version $C2 args: --desktop" "$(run)"
swap "$C2"
eq "swap to the same commit keeps previous" "$C1" "$(cat "$M/previous")"
swap "$C3" > /dev/null 2>&1; eq "swap to a version that is not there: refused (exit 2)" 2 "$?"
eq "failed swap changed nothing" "$C2" "$(cat "$M/current")"
echo "$C1" > "$M/refused"; swap "$C1" > /dev/null 2>&1; eq "swap to a refused commit: refused (exit 2)" 2 "$?"
rm -f "$M/refused"
# swap back (rollback) is the same rename
swap "$C1"
eq "rollback: current" "$C1" "$(cat "$M/current")"
eq "rollback: previous" "$C2" "$(cat "$M/previous")"
# CODESIGN is ignored without the test switch (the real codesign is looked up; none on Linux -> it fails, nothing fakes it)
rm -f "$E/codesign.log"
BUILD_AGENT_TEST=0 CODESIGN="$E/fake-codesign" "$AGENT_SH" "$AGENT_DIR/swap-version.sh" "$APP" "$C2" > /dev/null 2>&1
check "CODESIGN hook ignored without BUILD_AGENT_TEST=1" test ! -e "$E/codesign.log"

summary

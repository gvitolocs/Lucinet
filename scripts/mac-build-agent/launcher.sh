#!/bin/sh
# launcher.sh: the launcher of Lucinet.app (Contents/MacOS/lucinanet). LAYOUT.md has the whole layout.
#
# It scrubs every LUCINA* and LUCINANET_* variable from the caller's environment (LN-C116), does what the installed launcher
# does before it execs (session log, console switch), then execs
# the versioned binary named by the small file `current` beside it:  versions/<serial>/lucinanet-servo
# so swapping a version is a rename of that file. When the `refused` list (written by the start counter of change U4)
# names the current serial, or the current binary is missing, it execs the version named by `previous` instead.
# When NO version is usable it execs the bootstrap binary lucinanet-bin if there is one.
# It reads `refused` and never writes any of those files; the file `start-count` is reserved for U4 and untouched here.
#
# Files beside the launcher:
#   current       one line: the serial (decimal, no leading zero) of the version to start
#   previous      one line: the serial of the version kept for fallback
#   refused       serials, one per line, that must not be started (U4)
#   start-count   reserved for U4
#   versions/<serial>/lucinanet-servo     (or ../Resources/versions/..., see LAYOUT.md)
#   lucinanet-bin   the pre-layout binary of the first install: used only when no version is usable (bootstrap)
#
# POSIX sh, runs on the Mac's bash 3.2 as /bin/sh and on Linux dash for the tests. No readlink -f.
dir=$(cd "$(dirname "$0")" && pwd)
bin_name=lucinanet-servo

first_line() { [ -r "$1" ] && head -n1 "$1" | tr -d ' \r\t'; }

# a serial: decimal digits, no leading zero, at most 18 digits (a path or a hash is not a serial)
valid_serial() {
    case $1 in ''|0*|*[!0-9]*) return 1 ;; esac
    [ "${#1}" -le 18 ]
}

is_refused() {
    [ -r "$dir/refused" ] && grep -Fxq "$1" "$dir/refused"
}

# version_bin SERIAL: prints the executable path of that version, or fails
version_bin() {
    valid_serial "$1" || return 1
    for vroot in "$dir/versions" "$dir/../Resources/versions"; do
        if [ -x "$vroot/$1/$bin_name" ]; then
            printf '%s\n' "$vroot/$1/$bin_name"
            return 0
        fi
    done
    return 1
}

# The caller's environment is not the engine's (LN-C116): every LUCINA* and LUCINANET_* variable is removed here, first, so a
# profile, an rc file or `launchctl setenv` cannot hand the engine a user script, preferences, a start script or any other
# experiment (docs/harness-doors.md). What this launcher sets itself comes after the loop: it is the whole allow-list.
for v in $(env | sed -n 's/^\(LUCINA[A-Za-z0-9_]*\)=.*/\1/p'); do unset "$v"; done

# what the installed launcher does before it execs: the log directory, the console switch, and the session log that
# takes stdout and stderr, named by the start time. (No LUCINANET_MEDIA_YUV, no missing-API log: nothing reads one.)
logs="$HOME/Library/Logs/LucinaNet"
mkdir -p "$logs" 2>/dev/null
stamp=$(date +%Y%m%d-%H%M%S)
LUCINANET_CONSOLE=1
export LUCINANET_CONSOLE

# start BIN ARGS...: run BIN --desktop ARGS with stdout and stderr appended to the session log
start() {
    s_bin=$1; shift
    exec "$s_bin" --desktop "$@" >> "$logs/session-$stamp.log" 2>&1
}

cur=$(first_line "$dir/current")
prev=$(first_line "$dir/previous")

if ! is_refused "$cur"; then
    if b=$(version_bin "$cur"); then start "$b" "$@"; fi
fi
# the current version is refused or missing: the previous one, if it is usable and not refused itself
if [ -n "$prev" ] && ! is_refused "$prev"; then
    if b=$(version_bin "$prev"); then start "$b" "$@"; fi
fi
# bootstrap: NO version is usable (current refused or missing, and previous refused, missing or absent):
# the binary of the install before this layout existed
if [ -x "$dir/lucinanet-bin" ]; then start "$dir/lucinanet-bin" "$@"; fi
echo "lucinanet launcher: no usable version in $dir" >&2
exit 1

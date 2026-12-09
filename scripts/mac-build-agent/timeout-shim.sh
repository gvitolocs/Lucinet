#!/bin/bash
# timeout-shim.sh: a `timeout` for a Mac that has no GNU coreutils. The build agent copies it as `timeout` into a
# directory that goes first on PATH for the checks only, and only when the machine has no `timeout` of its own.
#
#   timeout [-s SIGNAL] [-k SECS | --kill-after=SECS] [--signal=SIGNAL] DURATION CMD [ARG...]
#
# DURATION is a number with an optional s, m or h. CMD runs in its OWN process group (set -m); when the time is up
# the shim sends SIGNAL (default TERM) to that group, and KILL after the kill-after time if it is still there. Only
# the group the shim started is ever signalled, verified with ps -o pgid= before each signal: never by name.
# Exit: CMD's own status, 124 when the time ran out (as GNU timeout), 125 for a bad call.
sig=TERM
kill_after=0
while [ $# -gt 0 ]; do
    case $1 in
        -s) sig=${2:-}; shift 2 ;;
        --signal=*) sig=${1#--signal=}; shift ;;
        -k) kill_after=${2:-0}; shift 2 ;;
        --kill-after=*) kill_after=${1#--kill-after=}; shift ;;
        --) shift; break ;;
        -*) echo "timeout-shim: unknown option $1" >&2; exit 125 ;;
        *) break ;;
    esac
done
[ $# -ge 2 ] || { echo "usage: timeout [-s SIG] [-k SECS] DURATION CMD..." >&2; exit 125; }
dur=$1; shift
case $dur in
    *h) dur=$(( ${dur%h} * 3600 )) ;;
    *m) dur=$(( ${dur%m} * 60 )) ;;
    *s) dur=${dur%s} ;;
esac
case $dur in ''|*[!0-9]*) echo "timeout-shim: bad duration" >&2; exit 125 ;; esac
case $kill_after in ''|*[!0-9]*) kill_after=0 ;; esac
case $sig in KILL|9) sig=KILL ;; esac

sig_group() { # LEADER SIGNAL
    pg=$(ps -o pgid= -p "$1" 2>/dev/null | tr -d ' ')
    [ -n "$pg" ] && [ "$pg" = "$1" ] && kill -s "$2" -- "-$pg" 2>/dev/null
}

# rm_flag: the ONLY delete in this script. It removes the one temp file mktemp made below ($flag), and only when the
# name is a plain absolute path of the form <dir>/timeout-shim.XXXXXX that is a regular file: never empty, never `/`,
# never $HOME, never short, never a directory.
rm_flag() {
    case $flag in
        ''|/|"${HOME-}") return 1 ;;
        /*/timeout-shim.??????) ;;
        *) return 1 ;;
    esac
    [ "${#flag}" -ge 20 ] && [ -f "$flag" ] && [ ! -L "$flag" ] || return 1
    rm -f -- "$flag"
}

flag=$(mktemp "${TMPDIR:-/tmp}/timeout-shim.XXXXXX") || exit 125
set -m
"$@" &
child=$!
( sleep "$dur"; if sig_group "$child" "$sig"; then echo timed-out > "$flag"
    if [ "$kill_after" -gt 0 ]; then sleep "$kill_after"; sig_group "$child" KILL; fi; fi ) &
watch=$!
set +m
wait "$child"
rc=$?
# the child may have been interrupted by the watcher's signal: reap it for real
kill -0 "$child" 2>/dev/null && { wait "$child"; rc=$?; }
sig_group "$watch" TERM
if [ -s "$flag" ]; then rm_flag; exit 124; fi
rm_flag
exit "$rc"

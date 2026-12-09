# shellcheck shell=bash
# LN-C116: the one place that says what a harness build is and refuses it. SOURCED by tools/release/package-macos.sh and
# tools/release/build-linux-desktop.sh; scripts/mac-build-agent/build-agent.sh carries the same two checks inline (it runs on
# a Mac without this tree). A harness build (cargo feature `harness`, docs/harness-doors.md) carries test and measurement
# doors the shipped browser must not have: it is never packaged, published, installed or put over the owner's app.
#
# The marker is in the binary's own version line (`lucinanet --version`, crates/lucinanet-ui/src/lib.rs VERSION_LINE) and
# nowhere else, so a file that holds it is a harness build whatever it was named.

HARNESS_MARKER="LUCINANET-HARNESS-BUILD"

# harness_binary FILE: true when FILE is a regular file holding the marker.
harness_binary() {
  [ -f "$1" ] && grep -aqF -- "$HARNESS_MARKER" "$1"
}

# harness_features "a,b c": true when the cargo feature list (commas or spaces) names `harness`, however it is spelt.
harness_features() {
  local list
  list=",$(printf '%s' "$1" | tr ' ' ',' | tr -s ','),"
  case $list in
    *,harness,*|*,lucinanet-servo/harness,*|*,lucinanet-ui/harness,*) return 0 ;;
  esac
  return 1
}

# installed_app_path PATH: true when PATH is, or is inside, a place an app is installed from: /Applications,
# ~/Applications, /System/Applications. A relative path is read against the current directory.
installed_app_path() {
  local p=$1 parent base
  case $p in /*) ;; *) p=$PWD/$p ;; esac
  parent=$(cd "$(dirname "$p")" 2>/dev/null && pwd) && base=$(basename "$p") && p=$parent/$base
  case $p in
    /Applications|/Applications/*|/System/Applications|/System/Applications/*) return 0 ;;
    "${HOME:-/nonexistent-home}/Applications"|"${HOME:-/nonexistent-home}/Applications/"*) return 0 ;;
  esac
  return 1
}

# refuse_harness_features PROG FEATURES: exit 1 with a message when the features name `harness`.
refuse_harness_features() {
  if harness_features "$2"; then
    echo "$1: refusing: the cargo features '$2' include 'harness'. A harness build carries test and measurement doors and is never packaged, published or installed (docs/harness-doors.md)." >&2
    exit 1
  fi
}

# refuse_harness_binary PROG FILE [DESTINATION]: exit 1 with a message when FILE is a harness build. When the destination
# is an installed app path the message says that too: a measurement build is never put over the owner's app.
refuse_harness_binary() {
  harness_binary "$2" || return 0
  if [ -n "${3:-}" ] && installed_app_path "$3"; then
    echo "$1: refusing: $2 is a harness build and $3 is an installed app path. A measurement build is never installed over the owner's app (docs/harness-doors.md)." >&2
  else
    echo "$1: refusing: $2 is a harness build (it carries the marker $HARNESS_MARKER). A harness build is never packaged, published or installed (docs/harness-doors.md)." >&2
  fi
  exit 1
}

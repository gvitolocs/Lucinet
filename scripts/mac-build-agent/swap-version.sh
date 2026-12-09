#!/bin/sh
# swap-version.sh: the reference of the swap rule in LAYOUT.md; the update client (change U3) and the start counter
# (U4) own the real calls. It makes SERIAL the current version of an app bundle, keeps the old current as `previous`,
# then re-signs the bundle ad hoc.
#
#   swap-version.sh /path/to/Lucinet.app SERIAL
#
# Each file is replaced by writing <name>.new beside it and renaming it over the old one, so a reader sees the old
# value or the new one, never half of one. Nothing is deleted: versions/<previous> stays. Refuses a SERIAL whose
# versions/<serial>/lucinanet-servo is not an executable file, and a SERIAL that the `refused` list names.
# The re-sign line is the one the Mac install already uses for the bundle (notes of 2026-11-11: "replace the binary
# in the app and re-sign", ad hoc). CODESIGN is a test hook, honoured only with BUILD_AGENT_TEST=1.
app=${1:-}; serial=${2:-}
[ -d "$app/Contents/MacOS" ] || { echo "swap-version: no Contents/MacOS in '$app'" >&2; exit 2; }
case $serial in ''|0*|*[!0-9]*) echo "swap-version: bad serial" >&2; exit 2 ;; esac
macos="$app/Contents/MacOS"
[ -x "$macos/versions/$serial/lucinanet-servo" ] || [ -x "$app/Contents/Resources/versions/$serial/lucinanet-servo" ] \
    || { echo "swap-version: versions/$serial/lucinanet-servo is not there" >&2; exit 2; }
if [ -r "$macos/refused" ] && grep -Fxq "$serial" "$macos/refused"; then
    echo "swap-version: $serial is on the refused list" >&2; exit 2
fi
old=$(head -n1 "$macos/current" 2>/dev/null | tr -d ' \r\t')
if [ -n "$old" ] && [ "$old" != "$serial" ]; then
    printf '%s\n' "$old" > "$macos/previous.new" && mv -f "$macos/previous.new" "$macos/previous" || exit 1
fi
printf '%s\n' "$serial" > "$macos/current.new" && mv -f "$macos/current.new" "$macos/current" || exit 1
cs=codesign
[ "${BUILD_AGENT_TEST:-}" = 1 ] && cs=${CODESIGN:-codesign}
"$cs" --force --sign - "$app"

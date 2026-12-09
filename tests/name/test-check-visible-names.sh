#!/bin/sh
# CO-C125 (CO-R250): tests for tests/name/check-visible-names.sh, on fixtures (no build).
#
#   tests/name/test-check-visible-names.sh        (exit 0 = everything passed)
#
# The check is the gate that keeps "Servo" out of anything a person reads, so it has to
# be proven on both sides: a fixture whose strings are visible MUST be reported, and a
# fixture whose names are internal MUST be left alone. A checker that only ever passes
# is not a gate. It also runs against the tree itself, which is where CO-C125's own
# violation showed up before the fix.
set -u
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root" || exit 2
check=tests/name/check-visible-names.sh
fx=tests/name/fixtures
PASS=0
FAILED=0

ok() { printf 'ok    %s\n' "$1"; PASS=$((PASS + 1)); }
bad() { printf 'FAIL  %s\n' "$1"; FAILED=$((FAILED + 1)); }

# counted: <fixture> <expect: exit> <expect: hits> — the hits are the reported lines only.
counted() {
  label=$1; want_code=$2; want_hits=$3; file=$4
  out=$(sh "$check" "$file" 2>&1); code=$?
  hits=$(printf '%s\n' "$out" | grep -c "^$file:[0-9]*: ")
  if [ "$code" = "$want_code" ] && [ "$hits" = "$want_hits" ]; then
    ok "$label ($hits hit(s), exit $code)"
  else
    bad "$label: wanted $want_hits hit(s) exit $want_code, got $hits exit $code"
    printf '%s\n' "$out" | sed 's/^/      /'
  fi
}

# silent: the fixture must produce no report at all.
silent() {
  label=$1; file=$2
  out=$(sh "$check" "$file" 2>&1); code=$?
  hits=$(printf '%s\n' "$out" | grep -c "^$file:[0-9]*: ")
  if [ "$code" = 0 ] && [ "$hits" = 0 ]; then ok "$label (nothing reported)";
  else bad "$label: $hits hit(s), exit $code"; printf '%s\n' "$out" | sed 's/^/      /'; fi
}

# a person reads a Rust string, whatever wrote it: literal, format!(), after a char literal
counted "a Rust string literal is visible" 1 3 "$fx/visible-string.rs"
# about:home is one r#"..."#; a line inside it is text, and the scanner follows it
counted "a raw string spanning lines is visible" 1 3 "$fx/visible-raw-html.rs"
# the shipped plists are the app's own name and its permission prompts
counted "a plist <string> is visible" 1 2 "$fx/Info.plist"
# page text and an attribute of a page the app serves
counted "an HTML text node is visible" 1 3 "$fx/page.html"
# comments, `use servo::...`, identifiers: code, not text. The two crate-name strings
# inside it are the allowlist's job, and they are allowed, not ignored by accident.
silent "comments, code and internal names are left alone" "$fx/internal.rs"

# the allowlist's own trap: `lucinanet-servo` is an allowed NAME, and this file's PATH
# says it too. If a name were tried against the path as well, every label written under
# that crate would excuse itself - the hole that was there before path rules were pinned.
counted "a file whose path names the crate is still read" 1 1 "$fx/lucinanet-servo/page.rs"

# the gate on the tree itself: CO-C125's own finding, then the clean run after it
out=$(sh "$check" 2>&1); code=$?
if [ "$code" = 0 ]; then
  ok "the tree says no Servo a person can read"
elif printf '%s\n' "$out" | grep -q 'crates/lucinanet-ax/src/lib.rs'; then
  bad "a person-visible string in the tree says Servo:"; printf '%s\n' "$out" | sed 's/^/      /'
else
  bad "the tree failed for another reason:"; printf '%s\n' "$out" | sed 's/^/      /'
fi

# an allowlist entry with no reason is refused: exceptions are records, not muting
if sh "$check" --allowlist "$fx/no-reason.txt" "$fx/visible-string.rs" >/dev/null 2>&1; then
  bad "an allowlist line without a reason was accepted"
else
  ok "an allowlist line without a reason is refused (exit 2)"
fi

# ---------------------------------------------------------------- the second banned name
#
# CO-R273: the browser is Lucinet, so "LucinaNet" is banned beside "Servo" - matched as a WORD, in
# any case, which is what leaves the crate names (lucinanet-ui), the env variables (LUCINANET_*)
# and the module paths alone without needing a rule for each.
#
# counted_with: <label> <want_exit> <want_hits> <file> [options] - the file last, so the count is
# of ITS lines only, whatever allowlists are in play.
counted_with() {
  label=$1; want_code=$2; want_hits=$3; file=$4; shift 4
  out=$(sh "$check" "$@" "$file" 2>&1); code=$?
  hits=$(printf '%s\n' "$out" | grep -c "^$file:[0-9]*: ")
  if [ "$code" = "$want_code" ] && [ "$hits" = "$want_hits" ]; then
    ok "$label ($hits hit(s), exit $code)"
  else
    bad "$label: wanted $want_hits hit(s) exit $want_code, got $hits exit $code"
    printf '%s\n' "$out" | sed 's/^/      /'
  fi
}

both_off=--allowlist=-
both_off="$both_off --lucinanet-allowlist=-"

# The five kinds of text the owner named, one fixture each, with no exceptions in the way.
counted_with "a label says LucinaNet" 1 1 "$fx/lucinanet/label.rs" $both_off
counted_with "a menu title says LucinaNet" 1 2 "$fx/lucinanet/menu.rs" $both_off
counted_with "the About text says LucinaNet" 1 1 "$fx/lucinanet/about.rs" $both_off
counted_with "a window title says LucinaNet, mixed case and capitals" 1 2 "$fx/lucinanet/window.rs" $both_off
counted_with "an error page says LucinaNet" 1 1 "$fx/lucinanet/error.html" $both_off
# the sentence a label writer reaches for first, and the report has to name both names in it
counted_with "one string naming both is one violation" 1 1 "$fx/lucinanet/both.rs" $both_off
out=$(sh "$check" --allowlist=- --lucinanet-allowlist=- "$fx/lucinanet/both.rs" 2>&1)
if printf '%s\n' "$out" | grep -q 'both.rs:2: .*  \[Servo, LucinaNet\]$'; then
  ok "the finding says which two names"
else
  bad "the finding does not name both:"; printf '%s\n' "$out" | sed 's/^/      /'
fi

# what an allowlist line must NOT be needed for: code, not text
out=$(sh "$check" --allowlist=- --lucinanet-allowlist=- "$fx/lucinanet/internal.rs" 2>&1); code=$?
if [ "$code" = 0 ]; then
  ok "a crate name, an env variable and an argv[0] are no string at all"
else
  bad "internal names were reported:"; printf '%s\n' "$out" | sed 's/^/      /'
fi

# allowed only where pinned. The shipped file excuses the bare bundle identifier (it is a whole
# string, a reverse-DNS key) and the profile folder in the one file that reads it.
pin=$fx/lucinanet/allowlist.txt
counted_with "the bundle id, as the whole string, is allowed" 0 0 "$fx/lucinanet/pinned.rs" \
  --allowlist=/dev/null --lucinanet-allowlist "$pin"
counted_with "the same path in a file no rule names is a finding" 1 1 \
  "$fx/lucinanet/profile-in-a-label.rs" --allowlist=/dev/null --lucinanet-allowlist "$pin"
counted_with "the id inside a sentence is text, not an identifier" 1 1 "$fx/lucinanet/sentence.rs" \
  --allowlist=/dev/null --lucinanet-allowlist "$pin"
# and what the SHIPPED exceptions cover: the bare identifier and the profile path in the file
# that reads it - nothing else in this directory, which is eleven strings and one of them an id
out=$(sh "$check" "$fx/lucinanet" 2>&1); code=$?
n=$(printf '%s\n' "$out" | grep -c "^$fx/lucinanet/")
if [ "$code" = 1 ] && [ "$n" = 11 ]; then
  ok "the shipped allowlists excuse the pinned identifier and nothing else ($n hit(s), exit $code)"
else
  bad "the shipped allowlists over the fixtures: wanted 11 hits exit 1, got $n exit $code"
  printf '%s\n' "$out" | sed 's/^/      /'
fi

# ---------------------------------------------------------------- --bundle: a built Mac bundle
#
# The release gate cannot read sources: what ships is the .app, and the strings a person sees are
# the ones Info.plist and the .strings files carry after the build substituted everything.
app=tests/name/fixtures/bundle
out=$(sh "$check" --bundle "$app/Lucinet.app" 2>&1); code=$?
if [ "$code" = 0 ] && printf '%s\n' "$out" | grep -q 'Lucinet.app says Lucinet everywhere'; then
  ok "a bundle that says Lucinet passes (exit 0)"
else
  bad "the good bundle was refused:"; printf '%s\n' "$out" | sed 's/^/      /'
fi

# the same fixture through the awk plist reader, which is the only one a Linux host has: the build
# Mac runs PlistBuddy, and this is what makes the two agree on one set of fixtures
out=$(VISIBLE_NAMES_PLIST=awk sh "$check" --bundle "$app/Lucinet.app" 2>&1); code=$?
if [ "$code" = 0 ]; then ok "the awk plist reader agrees (exit 0)"
else bad "the awk fallback refused the good bundle:"; printf '%s\n' "$out" | sed 's/^/      /'; fi

out=$(sh "$check" --bundle "$app/LucinaNet.app" 2>&1); code=$?
n=$(printf '%s\n' "$out" | grep -c '^bundle: ')
if [ "$code" = 1 ] && [ "$n" = 10 ]; then
  ok "build 46 is refused, one line each ($n, exit 1)"
else
  bad "the bad bundle: wanted 10 lines exit 1, got $n exit $code"; printf '%s\n' "$out" | sed 's/^/      /'
fi
for want in 'bundle folder is "LucinaNet.app"' 'CFBundleName is "LucinaNet"' \
            'CFBundleDisplayName is "LucinaNet"' 'NSHumanReadableCopyright says' \
            'NSCameraUsageDescription says' 'NSLocationWhenInUseUsageDescription says' \
            'Menu.strings:1: "LucinaNet"' 'Menu.strings:3: .*Servo' 'violation(s) in LucinaNet.app'; do
  if printf '%s\n' "$out" | grep -q "$want"; then ok "the bundle check reports $want"
  else bad "the bundle check never said: $want"; fi
done
# the identifier is exempt, and says so under -v rather than passing quietly
out=$(sh "$check" -v --bundle "$app/Lucinet.app" 2>&1)
if printf '%s\n' "$out" | grep -q 'exempt .*CFBundleIdentifier = "io.github.gvitolocs.lucinanet"' \
   && ! printf '%s\n' "$out" | grep -q '^bundle: .*CFBundleIdentifier'; then
  ok "CFBundleIdentifier is exempt, and the exemption is on the record"
else
  bad "the identifier exemption is wrong:"; printf '%s\n' "$out" | sed 's/^/      /'
fi

# usage: a bundle is not a file sweep, and a folder without an Info.plist is not a bundle
if sh "$check" --bundle "$app/Lucinet.app" "$fx/lucinanet/label.rs" >/dev/null 2>&1; then
  bad "--bundle accepted a file argument as well"
else
  ok "--bundle refuses a file argument (exit 2)"
fi
if sh "$check" --bundle "$app" >/dev/null 2>&1; then
  bad "--bundle accepted a folder that is not a bundle"
else
  ok "--bundle refuses a folder with no Contents/Info.plist (exit 2)"
fi

printf 'visible-names selftest: %d passed, %d failed\n' "$PASS" "$FAILED"
[ "$FAILED" = 0 ] || exit 1
exit 0

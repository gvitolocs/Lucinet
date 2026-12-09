#!/bin/sh
# CO-C125 (CO-R250), extended by CO-C125 (CO-R273): nothing a PERSON can see says "Servo",
# and nothing says "LucinaNet" either. The browser is Lucinet; the engine is LucinaEngine.
#
#   tests/name/check-visible-names.sh [-v] [--allowlist FILE] [--lucinanet-allowlist FILE] [FILE|DIR ...]
#   tests/name/check-visible-names.sh --bundle path/to/Lucinet.app
#
# Each option also takes its value joined (--bundle=PATH). A DIR is swept for the same
# extensions the default walk uses. With no arguments it sweeps the sources that reach the
# running app: crates/, ios/, packaging/, assets/, manifest.app and the vendored renderer trees.
#
# What counts as seen by a person: the CONTENT of a string literal, of a plist
# <string> element, of an HTML text node or attribute, of a "key = value" line in
# manifest.app. Comments are not strings and code is not text, so `use servo::...`,
# crate and module names, paths, feature keys, env variables and log targets are
# not reported: the scanner walks each file and looks only inside quoted text.
# Rust raw strings (r#"..."#) are followed across lines, because about:home is
# written that way (crates/lucinanet-servo/src/home.rs:195), and a page the app
# serves itself is the most person-visible text in the tree.
#
# "Servo" is matched anywhere in a string, as it always was. "LucinaNet" is matched as a WORD
# in any case (LucinaNet, Lucinanet, LUCINANET): the characters on either side may not be a
# letter, a digit, "_" or "-". That is what keeps the internals internal without an allowlist
# line each - the crate and repository names (lucinanet-ui, LucinaNet-servo), the env variables
# (LUCINANET_*) and the module paths are one word, not the browser's name. What it does catch is
# text: a label, a menu title, a window title, the last segment of a bundle id, the profile
# folder in a path shown to a person, `LucinaNet.app`.
#
# Exceptions live in one allowlist per banned name - --allowlist (default
# tests/name/servo-allowlist.txt) and --lucinanet-allowlist (default
# tests/name/lucinanet-allowlist.txt), one "<ERE> :: reason" per line. A pattern is tried
# against the string's content; only one that spells [|] - a path rule, "<path>[|]<content>" -
# is also tried against the path, so an exception can be pinned to a single file. Pinning
# matters: an unanchored crate name would otherwise match the path of every file under it and
# excuse any label written there. Every exception must carry a reason: allowing a name through
# is a decision on the record, not a way to make a finding quiet. `--allowlist -` and
# `--lucinanet-allowlist -` run with that name's exceptions switched off.
#
# --bundle checks a BUILT Mac bundle instead of sources, the way the release gate needs it: the
# folder is Lucinet.app, CFBundleName and CFBundleDisplayName are both Lucinet, and the
# copyright line, every permission prompt and every .strings file carry neither banned name.
# CFBundleIdentifier is exempt - io.github.gvitolocs.lucinanet is a reverse-DNS key, and
# renaming it strands the app's own preferences. Plain sh, awk and find;
# /usr/libexec/PlistBuddy is used when it exists and the XML plist is read with awk when it does
# not, so one fixture set proves the mode on nezopt and on the build Mac alike.
#
# Exit 0 = clean. Exit 1 = violations, printed as file:line: "the string"  [name].
# Exit 2 = usage error. awk and find only: no build, no network, no display.
set -u

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
allow=$here/servo-allowlist.txt
allow2=$here/lucinanet-allowlist.txt
verbose=0
files=""
bundle=""
want_name=Lucinet
want_app=$want_name.app

# The extensions the scanner reads, in one place: the default walk and a directory argument both
# use it, so "check this tree" and "check the repository" sweep the same kinds of file. A file of
# another kind is not person-visible text by this check's definition.
sweep() {
  find "$1" -type f \( -name '*.rs' -o -name '*.swift' -o -name '*.c' -o -name '*.h' -o -name '*.m' \
       -o -name '*.mm' -o -name '*.js' -o -name '*.css' -o -name '*.html' -o -name '*.htm' \
       -o -name '*.xml' -o -name '*.plist' -o -name '*.in' -o -name '*.strings' -o -name '*.xib' \
       -o -name '*.storyboard' -o -name '*.svg' \) 2>/dev/null | LC_ALL=C sort
}

while [ $# -gt 0 ]; do
  case $1 in
    -v|--verbose) verbose=1 ;;
    --allowlist|--lucinanet-allowlist|--bundle)
      opt=$1; shift
      [ $# -gt 0 ] || { echo "check-visible-names: $opt needs a path (or - for the option of an allowlist)" >&2; exit 2; }
      case $opt in
        --allowlist) [ "$1" = "-" ] && allow="" || allow=$1 ;;
        --lucinanet-allowlist) [ "$1" = "-" ] && allow2="" || allow2=$1 ;;
        *) bundle=$1 ;;
      esac ;;
    --allowlist=*) [ "${1#*=}" = "-" ] && allow="" || allow=${1#*=} ;;
    --lucinanet-allowlist=*) [ "${1#*=}" = "-" ] && allow2="" || allow2=${1#*=} ;;
    --bundle=*) bundle=${1#*=} ;;
    -h|--help) awk 'NR == 1 { next } /^#/ { sub(/^#( )?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    --*) echo "check-visible-names: unknown option $1" >&2; exit 2 ;;
    *) if [ -d "$1" ]; then
         files="$files
$(sweep "$1")"
       elif [ -f "$1" ]; then
         files="$files
$1"
       else
         echo "check-visible-names: no such file or directory: $1" >&2; exit 2
       fi ;;
  esac
  shift
done

for a in "$allow" "$allow2"; do
  [ -z "$a" ] && continue
  [ -r "$a" ] || { echo "check-visible-names: cannot read the allowlist $a" >&2; exit 2; }
done

# The source sweep and the bundle checker share one definition of what a banned name is.
# Every program that uses it calls banned_table() in its BEGIN and declares WC, BN, label, re,
# wordonly as globals (awk arrays are global anyway; the point is that the table has one home).
MATCH='
# word_hit(TEXT, RE): does RE occur in TEXT as a word, that is with no WC character on either
# side? awk has neither \b nor a case-insensitive flag, so the case classes are spelled out in
# the pattern and the two neighbours are checked here, on the characters around each match.
function word_hit(text, re,   off, tail, pos, before, after) {
  off = 0; tail = text
  while (match(tail, re)) {
    pos = off + RSTART
    before = (pos > 1) ? substr(text, pos - 1, 1) : ""
    after = substr(text, pos + RLENGTH, 1)
    if ((before == "" || before !~ WC) && (after == "" || after !~ WC)) return 1
    off = pos + RLENGTH - 1
    tail = substr(text, off + 1)
    if (tail == "") return 0
  }
  return 0
}
function hit_names(   h, n) {
  h = ""
  for (n = 1; n <= BN; n++) if (index(NAMES, label[n])) h = (h == "" ? label[n] : h ", " label[n])
  return h
}
# says_banned(TEXT): 1 when TEXT names a banned name; NAMES then holds the names it hit, joined
# by "+", for the report line. A string that names both is one violation, not two.
function says_banned(text,   n) {
  NAMES = ""
  for (n = 1; n <= BN; n++)
    if (wordonly[n] ? word_hit(text, re[n]) : (text ~ re[n]))
      NAMES = NAMES (NAMES == "" ? "" : "+") label[n]
  return (NAMES == "") ? 0 : 1
}
function banned_table() {
  WC = "[A-Za-z0-9_-]"
  BN = 2
  label[1] = "Servo";     re[1] = "[Ss]ervo";                              wordonly[1] = 0
  label[2] = "LucinaNet"; re[2] = "[Ll][Uu][Cc][Ii][Nn][Aa][Nn][Ee][Tt]";  wordonly[2] = 1
}
'

PROG='
BEGIN {
  banned_table()
  DQ = sprintf("%c", 34); AP = sprintf("%c", 39); BS = sprintf("%c", 92)
  bad = 0; held = 0; missing = 0
  src[1] = ALLOW; src[2] = ALLOW2
  for (n = 1; n <= BN; n++) {
    nallow[n] = 0
    if (src[n] == "") continue
    while ((getline l < src[n]) > 0) {
      if (l ~ /^[ \t]*#/ || l ~ /^[ \t]*$/) continue
      p = l; r = ""
      k = index(l, " :: ")
      if (k > 0) { p = substr(l, 1, k - 1); r = substr(l, k + 4) }
      if (r == "") { missing++; continue }
      nallow[n]++; i = nallow[n]
      pat[n, i] = p; why[n, i] = r
      # A pattern that spells [|] asks about the file as well as the string. One that
      # does not is tried against the string ALONE: else `lucinanet-servo`, meant for a
      # path inside a string, would also match the path of every file under that crate
      # and excuse any new label written there.
      scoped[n, i] = (index(p, "[|]") > 0) ? 1 : 0
    }
    close(src[n])
  }
  if (missing > 0) {
    printf("visible-names: %d allowlist line(s) carry no \" :: reason\"\n", missing) > "/dev/stderr"
    exit 2
  }
}

# The mode is the file: a .rs string is code, a plist string is markup.
FNR == 1 {
  inblock = 0; bd = 0; instr = 0; buf = ""; inraw = 0; rc = ""
  inq = 0; qbuf = ""; incomment = 0; intag = 0
  name = FILENAME
  if (name ~ /\.(rs|swift|c|h|m|mm)$/) m = "code"
  else if (name ~ /\.(js|css)$/) m = "quote"
  else if (name ~ /\.(html?|xml|in|plist|strings|xib|storyboard|svg)$/) m = "markup"
  else m = "ini"
  shown = name
  if (index(shown, ROOT "/") == 1) shown = substr(shown, length(ROOT) + 2)
}

function report(s,   i, c, n, ok, hit) {
  gsub(BS "r", "", s)
  if (!says_banned(s)) return
  c = s
  sub(/^[ \t]+/, "", c); sub(/[ \t]+$/, "", c)
  if (c == "") return
  for (n = 1; n <= BN; n++) {
    if (index(NAMES, label[n]) == 0) continue
    ok = 0
    for (i = 1; i <= nallow[n]; i++)
      if (c ~ pat[n, i] || (scoped[n, i] && (shown "|" c) ~ pat[n, i])) {
        ok = 1
        if (VERBOSE) printf("  allowed  %s:%d: \"%s\"  [%s: %s]\n", shown, FNR, c, label[n], why[n, i])
        break
      }
    if (ok) { held++; continue }
    hit = (hit == "" ? label[n] : hit ", " label[n])
  }
  if (hit == "") return
  bad++
  printf("%s:%d: \"%s\"  [%s]\n", shown, FNR, c, hit)
}

# Rust / C / Swift: only the inside of a "..." or r#"..."# counts.
function codestate(line,   i, n, c, c2, j, h, rest, k, o, pre) {
  n = length(line); i = 1
  while (i <= n) {
    if (inblock) {
      rest = substr(line, i)
      o = index(rest, "/*"); c2 = index(rest, "*/")
      if (c2 == 0) return
      if (o != 0 && o < c2) { bd++; i += o + 1; continue }
      bd--; i += c2 + 1
      if (bd <= 0) { bd = 0; inblock = 0 }
      continue
    }
    if (inraw) {
      rest = substr(line, i)
      k = index(rest, rc)
      if (k == 0) { report(rest); return }
      report(substr(rest, 1, k - 1)); inraw = 0; i += k + length(rc) - 1
      continue
    }
    if (instr) {
      c = substr(line, i, 1)
      if (c == BS) { i += 2; continue }
      if (c == DQ) { report(buf); instr = 0; buf = ""; i++; continue }
      buf = buf c; i++; continue
    }
    if (inq) {
      c = substr(line, i, 1)
      if (c == BS) { i += 2; continue }
      if (c == AP) { report(qbuf); inq = 0; qbuf = ""; i++; continue }
      qbuf = qbuf c; i++; continue
    }
    c = substr(line, i, 1)
    if (c == "/") {
      c2 = substr(line, i + 1, 1)
      if (c2 == "/") return
      if (c2 == "*") { inblock = 1; bd = 1; i += 2; continue }
      i++; continue
    }
    if (c == DQ) { instr = 1; buf = ""; i++; continue }
    if (c == AP && m == "quote") { inq = 1; qbuf = ""; i++; continue }
    if (c == AP) {
      # a Rust char or lifetime, not a quote: skip 'x' and 39 so that 39 never opens a string
      if (substr(line, i + 2, 1) == AP) { i += 4; continue }
      if (substr(line, i + 1, 1) == BS && substr(line, i + 3, 1) == AP) { i += 5; continue }
      i++; continue
    }
    if (c == "r") {
      j = i + 1; h = 0
      while (substr(line, j, 1) == "#") { h++; j++ }
      if (substr(line, j, 1) == DQ) {
        pre = (i > 1) ? substr(line, i - 1, 1) : ""
        if (pre !~ /[A-Za-z0-9_]/) {
          rc = DQ; while (h > 0) { rc = rc "#"; h-- }
          inraw = 1; i = j + 1; continue
        }
      }
    }
    i++
  }
}

# XML, plist, SVG, HTML: the element text and the attribute values are what a person reads.
function markstate(line,   i, n, c, rest, k, q) {
  n = length(line); i = 1
  while (i <= n) {
    if (incomment) {
      rest = substr(line, i); k = index(rest, "-->")
      if (k == 0) return
      incomment = 0; i += k + 2; continue
    }
    if (substr(line, i, 4) == "<!--") { incomment = 1; i += 4; continue }
    c = substr(line, i, 1)
    if (intag) {
      if (c == ">") { intag = 0; i++; continue }
      if (c == DQ || c == AP) {
        q = c; k = index(substr(line, i + 1), q)
        if (k == 0) { i++; continue }
        report(substr(line, i + 1, k - 1)); i += k + 1; continue
      }
      i++; continue
    }
    if (c == "<") { intag = 1; i++; continue }
    rest = substr(line, i); k = index(rest, "<")
    if (k == 0) { report(rest); return }
    report(substr(rest, 1, k - 1)); intag = 1; i += k
  }
}

# manifest.app and .desktop: the value of each key.
function inistate(line,   k, v) {
  sub(/^[ \t]*#.*/, "", line)
  k = index(line, "=")
  if (k == 0) return
  v = substr(line, k + 1)
  gsub(DQ, "", v)
  report(v)
}

{
  if (m == "code") codestate($0)
  else if (m == "quote") codestate($0)
  else if (m == "markup") markstate($0)
  else inistate($0)
}

END {
  if (missing) exit 2
  if (bad == 0) printf("visible-names: clean, %d string(s) allowlisted as internal\n", held)
  else printf("visible-names: %d person-visible string(s) say Servo or LucinaNet (%d allowlisted)\n", bad, held)
  exit(bad == 0 ? 0 : 1)
}
'

# ---------------------------------------------------------------- the built bundle

# plist_pairs FILE: every <key>/<string> pair of an XML plist as "key<TAB>value". Setting RS to
# "<" makes each record a tag and the text that follows it, so no assumption is made about
# indentation or line wrapping; the entities are turned back into the characters a person reads.
plist_pairs() {
  awk '
  BEGIN { RS = "<"; key = "" }
  {
    gt = index($0, ">")
    if (gt == 0) next
    tag = substr($0, 1, gt - 1); txt = substr($0, gt + 1)
    gsub(/^[ \t\r\n]+|[ \t\r\n]+$/, "", txt)
    if (tag == "key") { key = txt; next }
    if (tag != "string" || key == "") next
    gsub(/&#169;/, "(c)", txt); gsub(/&amp;/, "\\&", txt)
    gsub(/&lt;/, "<", txt); gsub(/&gt;/, ">", txt); gsub(/&quot;/, "\"", txt); gsub(/&apos;/, "'\''", txt)
    printf("%s\t%s\n", key, txt)
    key = ""
  }' "$1"
}

# bundle_says TEXT: echo TEXT when it names a banned name, nothing when it does not. One awk
# process per string is cheap next to a build, and it is the same word rule the sweep uses.
bundle_says() {
  printf '%s\n' "$1" | awk "$MATCH"'
  BEGIN { banned_table() }
  { text = (text == "" ? $0 : text " " $0) }
  END { if (says_banned(text)) print text }'
}

# bundle_strings FILE: the value of each `key = "value";` line of a .strings file, reported the
# way a source string is. The key is an identifier and is not read; comments are not read.
bundle_strings() {
  awk -v SHOWN="$2" "$MATCH"'
  BEGIN { banned_table() }
  {
    line = $0
    sub(/^[ \t]*\/\/.*/, "", line)
    gsub(/\/\*([^*]|\*[^\/])*\*\//, "", line)
    eq = index(line, "=")
    if (eq == 0) next
    v = substr(line, eq + 1)
    gsub(/\\./, "", v)
    if (!match(v, /"[^"]*"/)) next
    val = substr(v, RSTART + 1, RLENGTH - 2)
    if (says_banned(val)) printf("%s:%d: \"%s\"  [%s]\n", SHOWN, FNR, val, hit_names())
  }' "$1"
}

bundle_mode() {
  app=$1
  [ -d "$app" ] || { echo "check-visible-names: no such bundle: $app" >&2; return 2; }
  plist=$app/Contents/Info.plist
  [ -f "$plist" ] || { echo "check-visible-names: $app is not a bundle: no Contents/Info.plist" >&2; return 2; }

  tmpd=$(mktemp -d "${TMPDIR:-/tmp}/visible-names.XXXXXX") || {
    echo "check-visible-names: cannot make a work directory" >&2; return 2; }
  trap 'rm -rf "$tmpd"' EXIT INT TERM

  pb=""
  # PlistBuddy is the Mac's own reader. VISIBLE_NAMES_PLIST=awk forces the fallback anywhere, so
  # the build Mac proves the awk path over the identical fixtures that nezopt runs.
  if [ "${VISIBLE_NAMES_PLIST:-}" != "awk" ] && [ -x /usr/libexec/PlistBuddy ]; then
    pb=/usr/libexec/PlistBuddy
  fi
  # The keys are read from the text either way: PlistBuddy answers for one key at a time, and the
  # NS*UsageDescription set is only knowable from the plist itself.
  plist_pairs "$plist" > "$tmpd/pairs"
  plist_value() {
    if [ -n "$pb" ]; then
      "$pb" -c "Print :$1" "$plist" 2>/dev/null | awk 'NR == 1 { gsub(/^[ \t]+|[ \t]+$/, ""); print }'
    else
      awk -F '\t' -v KEY="$1" '$1 == KEY { print $2 }' "$tmpd/pairs"
    fi
  }

  bad=0
  fail() { printf 'bundle: %s\n' "$1"; bad=$((bad + 1)); }

  folder=$(basename "$app")
  [ "$folder" = "$want_app" ] || \
    fail "the bundle folder is \"$folder\": Finder shows this name, so it must be \"$want_app\""

  for k in CFBundleName CFBundleDisplayName; do
    v=$(plist_value "$k")
    [ -n "$v" ] || { fail "Info.plist has no $k, which must be \"$want_name\""; continue; }
    [ "$v" = "$want_name" ] || fail "Info.plist $k is \"$v\", which must be \"$want_name\""
  done

  # The bundle text a person reads: the copyright line of the About panel, every permission
  # prompt, every .strings value. CFBundleIdentifier is exempt on purpose: a reverse-DNS key is
  # not text, and io.github.gvitolocs.lucinanet outlives the product name.
  cut -f1 "$tmpd/pairs" | LC_ALL=C sort -u > "$tmpd/keys"
  while IFS= read -r k; do
    case $k in
      CFBundleName|CFBundleDisplayName|CFBundleIdentifier) continue ;;
      NSHumanReadableCopyright|NS*UsageDescription) ;;
      *) continue ;;
    esac
    v=$(plist_value "$k")
    hit=$(bundle_says "$v")
    [ -z "$hit" ] || fail "Info.plist $k says \"$hit\"; it must say Lucinet, not the old names"
  done < "$tmpd/keys"

  if [ -d "$app/Contents/Resources" ]; then
    find "$app/Contents/Resources" -type f -name '*.strings' 2>/dev/null | LC_ALL=C sort > "$tmpd/list"
    while IFS= read -r sf; do
      shown=$sf
      case $shown in "$root"/*) shown=${shown#"$root/"} ;; esac
      out=$(bundle_strings "$sf" "$shown")
      [ -z "$out" ] && continue
      n=$(printf '%s\n' "$out" | wc -l | tr -d ' ')
      bad=$((bad + n))
      printf '%s\n' "$out" | sed 's/^/bundle: /'
    done < "$tmpd/list"
  fi

  [ "$verbose" = 1 ] && printf '  exempt   %s: CFBundleIdentifier = "%s"\n' "$folder" "$(plist_value CFBundleIdentifier)"

  if [ "$bad" -gt 0 ]; then
    printf 'visible-names: %d violation(s) in %s\n' "$bad" "$folder"
    return 1
  fi
  printf 'visible-names: %s says Lucinet everywhere a person reads it\n' "$folder"
  return 0
}

# ---------------------------------------------------------------- dispatch

if [ -n "$bundle" ]; then
  [ -z "$files" ] || { echo "check-visible-names: --bundle checks a built bundle, not files" >&2; exit 2; }
  bundle_mode "$bundle"
  exit $?
fi

# ---------------------------------------------------------------- the source sweep

for a in "$allow" "$allow2"; do
  [ -z "$a" ] && continue
  [ -r "$a" ] || { echo "check-visible-names: cannot read the allowlist $a" >&2; exit 2; }
done

list=""
if [ -n "$files" ]; then
  list=$files
else
  for d in crates ios packaging assets blitz raster swgl; do
    [ -d "$root/$d" ] || continue
    list="$list
$(sweep "$root/$d")"
  done
  [ -f "$root/manifest.app" ] && list="$list
$root/manifest.app"
fi

set --
while IFS= read -r f; do [ -n "$f" ] && [ -f "$f" ] && set -- "$@" "$f"; done <<LIST
$list
LIST

[ $# -gt 0 ] || { echo "visible-names: nothing to scan under $root" >&2; exit 2; }

awk -v ALLOW="$allow" -v ALLOW2="$allow2" -v VERBOSE="$verbose" -v ROOT="$root" \
    "$MATCH$PROG" "$@"

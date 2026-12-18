#!/usr/bin/env bash
# Re-assembles ~/scratch/lucinanet-ci/mono-mac (the tree the Mac build is made from) from the CURRENT mains and checks that it resolves.
#
# TWO COPIES, KEEP THEM IDENTICAL: the live script is ~/scratch/lucinanet-ci/bin/refresh-mac.sh, the one that stages the tree the Mac is
# built from; the version-controlled copy is scripts/refresh-mac.sh in LucinaNet. Edit one, `cp -p` it over the other, and run
# scripts/check-mac-tree: it fails when the two differ, and it re-runs the LucinaOS resolution below, so a LucinaOS pin that moves or
# renames a crate is caught on Linux instead of at Mac build time. Only --check-lucinaos works from the repository copy; the assembling
# modes need bin/assemble-proto.sh, which stays in ~/scratch/lucinanet-ci/bin.
#
# Usage: refresh-mac.sh [--js-main]
#        refresh-mac.sh --lucinanet-rev <rev> --out <dir>
#        refresh-mac.sh --check-lucinaos (--lock <Cargo.lock> | --lucinanet-rev <rev>)
#   default     what LucinaNet main pins: LucinaNet main HEAD, and the JS, Brimstone, Servo, webrender, wr-glyph and LucinaOS revs in its Cargo.lock.
#               The LucinaNet-ipc-channel fork is also carried (at its [patch.crates-io] rev once that pin lands, else at the fork trunk):
#               the tree must already hold it so that pin does not break the owner's next Mac build, even though nothing depends on it yet.
#   --js-main   LucinaNet-js main, with the Brimstone revision that js main itself pins (mozjs-sys/Cargo.toml), instead of the lock's JS pair.
#   --lucinanet-rev <rev> --out <dir>   (the two go together; <rev> is a full hash or a name resolvable in $P/LucinaNet, <dir> a name under $B)
#               assemble THAT LucinaNet revision into <dir> instead, taking every component pin from that revision's own Cargo.lock and its own
#               Cargo.toml, and run the same resolve check on it. mono-mac is never read or written: --out refuses mono-mac and anything inside it,
#               refuses a name outside $B, refuses an existing directory that carries no .assembled-by-refresh-mac marker. The tree gets
#               MANIFEST.txt and the marker; $B/<dir>.* are its sidecars. --js-main does not apply (the revision pins its own JS pair).
#   --check-lucinaos   read-only: resolve every package that the given lock pins to LucinaOS against the LucinaOS repository at that
#               revision and print what was found (package, revision, directory in the repository, the subtree it is staged with). Nothing
#               is extracted, no tree is written, no lock is taken. Exit 2 with the names and revisions of anything that cannot be found.
# Both run modes execute bin/assemble-proto.sh as a PATCHED COPY made in a temporary directory (never the original, so the two modes cannot
# drift apart): the LucinaOS crates are located by their [package] name wherever they sit in LucinaOS at the pinned revision and staged
# before any extraction runs, the subtree around a crate under third_party/ comes with it, and lucinaos/third_party joins the workspace
# exclude list for the reason LucinaOS excludes it: those crates' own dev-dependencies are not in the revision's lock and cannot be
# resolved offline here. In the revision mode the copy is patched twice more: the Cargo.lock it reads becomes that revision's own.
# The copy also loses the `| head -1` of the four revision extractions, which kills a run now and then with SIGPIPE (exit 141) because
# head closes the pipe while grep still has dozens of matches to write; sed -n '1s///p' takes the first line without closing early.
# Each patch must match the number of times the header says or the run stops.
# Touches only mono-mac, its sidecar files mono-mac.* and its lock file in the default mode; only <dir>, <dir>.new and <dir>.* in the revision
# mode; a flock stops two runs from interleaving (--check-lucinaos takes none, it writes nothing). The new tree is built beside the
# destination (as <dir>.new) and swapped in only when it resolved. It does not run cargo check (the Mac build is the check).
# Exit: 0 resolved, 1 unmapped dependencies or no resolution, 2 usage/lock/disk/refused output/bad revision/LucinaOS package not found,
#       3 another run in progress.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
B=/home/user/scratch/lucinanet-ci
P=/home/user/Projects/Lucina
MAIN=$B/mono-mac
ASM=$HERE/assemble-proto.sh
MARKER=.assembled-by-refresh-mac
js_main=0
want_rev=
want_out=
want_lock=
given_rev=0
given_out=0
given_lock=0
check_mode=0

usage() {
    echo "usage: refresh-mac.sh [--js-main]" >&2
    echo "       refresh-mac.sh --lucinanet-rev <rev|branch> --out <dir>" >&2
    echo "       refresh-mac.sh --check-lucinaos (--lock <Cargo.lock> | --lucinanet-rev <rev|branch>)" >&2
}

while [ $# -gt 0 ]; do
    case $1 in
        "") ;;
        --js-main) js_main=1 ;;
        --check-lucinaos) check_mode=1 ;;
        --lucinanet-rev) [ $# -ge 2 ] || { echo "refresh-mac: --lucinanet-rev needs a value" >&2; usage; exit 2; }; want_rev=$2; given_rev=1; shift ;;
        --out) [ $# -ge 2 ] || { echo "refresh-mac: --out needs a value" >&2; usage; exit 2; }; want_out=$2; given_out=1; shift ;;
        --lock) [ $# -ge 2 ] || { echo "refresh-mac: --lock needs a value" >&2; usage; exit 2; }; want_lock=$2; given_lock=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "refresh-mac: unknown argument '$1'" >&2; usage; exit 2 ;;
    esac
    shift
done

mode=main
if [ "$check_mode" = 1 ]; then
    [ "$given_out" = 0 ] || { echo "refresh-mac: --check-lucinaos writes nothing, so --out does not go with it" >&2; usage; exit 2; }
    [ "$js_main" = 0 ] || { echo "refresh-mac: --check-lucinaos only reads a lock; --js-main does not apply" >&2; usage; exit 2; }
    [ "$given_lock" = 1 ] || [ "$given_rev" = 1 ] || { echo "refresh-mac: --check-lucinaos needs --lock <Cargo.lock> or --lucinanet-rev <rev>" >&2; usage; exit 2; }
    [ "$given_lock" = 0 ] || [ "$given_rev" = 0 ] || { echo "refresh-mac: --check-lucinaos: --lock and --lucinanet-rev pick the same lock; give one" >&2; usage; exit 2; }
    mode=check
elif [ "$given_rev" = 1 ] || [ "$given_out" = 1 ]; then
    if [ "$given_rev" != 1 ] || [ "$given_out" != 1 ]; then
        echo "refresh-mac: --lucinanet-rev and --out are used together, or not at all (the default is main -> mono-mac)" >&2
        usage; exit 2
    fi
    if [ "$js_main" = 1 ]; then
        echo "refresh-mac: --js-main is only for the default run; --lucinanet-rev <rev> takes the JS pair from <rev>'s own lock" >&2
        usage; exit 2
    fi
    [ -n "$want_rev" ] || { echo "refresh-mac: --lucinanet-rev needs a value" >&2; usage; exit 2; }
    [ -n "$want_out" ] || { echo "refresh-mac: --out needs a value" >&2; usage; exit 2; }
    mode=rev
fi

# ---- where a package sits in LucinaOS: refresh-mac.sh and the assembler it patches share these five functions ----
# A revision can keep a crate anywhere in the repository, and the directory is not always the package name, so a crate is found by the
# [package] name its own Cargo.toml declares, read out of the object database (git show, git grep): no checkout, nothing is written to LucinaOS.
LUCINAOS_LS_DIR=${LUCINAOS_LS_DIR:-}      # where the per-revision ls-tree caches are kept; the caller sets it

lucinaos_lock_list() { # <Cargo.lock> <dest file>: "package revision" for every package the lock pins to the LucinaOS repository
    awk '/^name = /{n=$3} /^source = "git\+file:\/\/\/home\/nez\/Projects\/Lucina\/LucinaOS\?rev=/{gsub(/"/,"",n); s=$3; sub(/.*rev=/,"",s); sub(/#.*/,"",s); print n, s}' "$1" | sort -u > "$2"
}

lucinaos_ls_file() { # <rev>: the cached ls-tree of LucinaOS at that rev; the rev is the cache key, and an empty cache is refetched
    local r=$1 f
    case $r in ''|*[!0-9a-fA-F]*) echo "lucinaos_ls_file: '$r' is not a hexadecimal LucinaOS revision" >&2; return 2 ;; esac
    [ -n "$LUCINAOS_LS_DIR" ] || { echo "lucinaos_ls_file: LUCINAOS_LS_DIR is not set, so the ls-tree has nowhere to be cached" >&2; return 2; }
    f=$LUCINAOS_LS_DIR/ls.$r.txt
    if [ ! -s "$f" ]; then
        mkdir -p "$LUCINAOS_LS_DIR"
        if ! git -C $P/LucinaOS ls-tree -r --name-only "$r" > "$f.tmp.$$" 2>/dev/null; then
            rm -f "$f.tmp.$$"; echo "lucinaos_ls_file: git ls-tree -r failed for $r in $P/LucinaOS" >&2; return 1
        fi
        mv -f "$f.tmp.$$" "$f"
    fi
    printf '%s\n' "$f"
}

lucinaos_pkg_of() { # <rev> <Cargo.toml path>: the name that manifest declares in its [package] table, or nothing
    git -C $P/LucinaOS show "$1:$2" 2>/dev/null | awk '
      /^[[:space:]]*\[package\]/ { inp = 1; next }
      /^[[:space:]]*\[/ { inp = 0 }
      inp && /^[[:space:]]*name[[:space:]]*=/ { if (match($0, /"[^"]*"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit } }'
}

lucinaos_dir() { # <package> <rev>: the directory of that package in LucinaOS at that rev; 1 when no manifest declares that name
    local n=$1 r=$2 f c d best=""
    case $n in ''|*[!A-Za-z0-9_.-]*) echo "lucinaos_dir: '$n' is not a package name" >&2; return 2 ;; esac
    f=$(lucinaos_ls_file "$r") || return 1
    # the candidates are the Cargo.toml paths of that revision's own tree; git grep only narrows which of them mention the name at all,
    # and each survivor is read back with git show to confirm the name is the [package] one and not a [[bin]] or table entry.
    while IFS= read -r c; do
        [ -n "$c" ] || continue
        [ "$(lucinaos_pkg_of "$r" "$c")" = "$n" ] || continue
        case $c in */*) d=${c%/*} ;; *) d=. ;; esac
        [ "$d" = "crates/$n" ] && { printf '%s\n' "$d"; return 0; }      # crates/<name> wins when several manifests declare the name
        if [ -z "$best" ] || [ ${#d} -lt ${#best} ]; then best=$d; fi   # else the shallowest
    done < <(grep -F -x -f <(git -C $P/LucinaOS grep -l -I -E "^[[:space:]]*name[[:space:]]*=[[:space:]]*\"$n\"" "$r" -- '*.toml' 2>/dev/null | sed "s|^$r:||") "$f" 2>/dev/null)
    [ -n "$best" ] || return 1
    printf '%s\n' "$best"
}

lucinaos_export() { # <package dir>: the LucinaOS subtree to stage with it: one level up to third_party/<stack>, so a crate that reaches
                    # its neighbours by relative path still does so in the assembled tree (the whole eyra-stack, not c-gull alone).
    local p=$1 a=${1%%/*} rest=${1#*/}
    case $a/$rest in
        third_party/*/*) printf '%s\n' "$a/${rest%%/*}" ;;
        *) printf '%s\n' "$p" ;;
    esac
}

# ---- the check mode: the resolution only, no writes, no lock ----
check_lucinaos() { # <Cargo.lock>
    local lock=$1 list n r p e missing=0 found=0
    list=$(mktemp "${TMPDIR:-/tmp}/refresh-mac-check.XXXXXX")
    trap 'rm -f "${list:-}"' RETURN
    if ! lucinaos_lock_list "$lock" "$list"; then echo "refresh-mac: cannot read $lock" >&2; return 2; fi
    if [ ! -s "$list" ]; then
        echo "refresh-mac: --check-lucinaos: $lock pins no package to LucinaOS, so there is nothing to locate"
        return 0
    fi
    printf '%-22s %-40s %-44s %s\n' PACKAGE REVISION PACKAGE-DIR-IN-LUCINAOS STAGED-WITH
    while read -r n r; do
        if ! p=$(lucinaos_dir "$n" "$r"); then
            printf '%-22s %-40s %s\n' "$n" "$r" "NOT FOUND: no Cargo.toml in $P/LucinaOS at that revision declares it by [package] name" >&2
            missing=1; continue
        fi
        e=$(lucinaos_export "$p")
        printf '%-22s %-40s %-44s %s\n' "$n" "$r" "$p" "$e"
        found=$((found + 1))
    done < "$list"
    if [ "$missing" != 0 ]; then
        echo "refresh-mac: --check-lucinaos FAILED: the Mac tree cannot be assembled from this lock; refresh-mac.sh stops with exit 2 before staging." >&2
        return 2
    fi
    echo "refresh-mac: --check-lucinaos ok: $found LucinaOS packages located in $P/LucinaOS at the revisions that lock pins"
}

check_main() {
    LSCACHE=$(mktemp -d "${TMPDIR:-/tmp}/refresh-mac-ls.XXXXXX")
    trap 'rm -rf "${LSCACHE:-}"' EXIT
    export LUCINAOS_LS_DIR=$LSCACHE
    local lock
    if [ "$given_rev" = 1 ]; then
        if ! ln_rev=$(git -C $P/LucinaNet rev-parse --verify "${want_rev}^{commit}" 2>/dev/null); then
            echo "refresh-mac: '$want_rev' is not a revision of $P/LucinaNet (a full hash or a name it resolves)" >&2; exit 2
        fi
        lock=$LSCACHE/Cargo.lock
        git -C $P/LucinaNet show "$ln_rev:Cargo.lock" > "$lock" || { echo "refresh-mac: $ln_rev has no Cargo.lock" >&2; exit 2; }
        echo "refresh-mac: --check-lucinaos $ln_rev $(git -C $P/LucinaNet log -1 --format=%s "$ln_rev")"
    else
        [ -f "$want_lock" ] || { echo "refresh-mac: no lock file at $want_lock" >&2; exit 2; }
        lock=$want_lock
        echo "refresh-mac: --check-lucinaos the LucinaOS pins of $lock"
    fi
    check_lucinaos "$lock"
}

# ---- the assembler copy both run modes use: the original is never touched ----
make_assembler() { # <dest dir> [<Cargo.lock to read instead of the checkout's>]
    local dst=$1 lockfile=${2:-}
    [ -f "$ASM" ] || { echo "refresh-mac: $ASM is not there: the assembling modes run from ~/scratch/lucinanet-ci/bin, where assemble-proto.sh lives (the scripts/ copy in LucinaNet is the reference; --check-lucinaos runs from anywhere)" >&2; return 2; }
    LUCINAOS_HELPERS=$(declare -f lucinaos_lock_list lucinaos_ls_file lucinaos_pkg_of lucinaos_dir lucinaos_export) \
    python3 - "$ASM" "$dst/assemble-proto.sh" "$lockfile" <<'PY'
import os, sys
src, dst, lock = sys.argv[1:4]
helpers = os.environ["LUCINAOS_HELPERS"]
if not helpers.strip():
    sys.exit("refresh-mac: the LucinaOS helper functions came out empty, so nothing was patched or run")
t = open(src).read()
def once(old, new, what):
    if not replace(old, new, what, 1):
        sys.exit("refresh-mac: patching %s: expected the %s pattern once in %s, found %d - assemble-proto.sh has changed, so nothing was run" % (src, what, src, t.count(old)))
def replace(old, new, what, want):
    global t
    n = t.count(old)
    if n != want:
        return False
    t = t.replace(old, new)
    return True
if lock:
    once("lock=$LN/Cargo.lock", 'lock="%s"' % lock, "lock")
# `grep -o ... | head -1` dies of SIGPIPE now and then: head closes the pipe while grep still has its many matches to write, and
# pipefail turns that into exit 141 in the middle of an assemble. sed -n '1s///p' keeps the first line without closing early.
if not replace("| head -1 | sed 's/.*rev=//'", "| sed -n '1s/.*rev=//p'", "revision extraction", 4):
    sys.exit("refresh-mac: patching %s: expected the revision-extraction pattern 4 times in %s, found %d - assemble-proto.sh has changed, so nothing was run" % (src, src, t.count("| head -1 | sed 's/.*rev=//'")))
PREFLIGHT = r'''
# --- the LucinaOS preflight, injected by refresh-mac.sh: the pinned packages and the directory of each are settled here, before the
# first extraction, so a pin that moved or renamed a crate leaves an empty tree and stops the run with exit 2 instead of half-staging.
lucinaos_lock_list "$lock" "$OUT/.lucinaos.txt"
declare -A LUCINAOS_EXPORT_OF
lucinaos_missing=
while read -r n r; do
  if ! p=$(lucinaos_dir "$n" "$r"); then lucinaos_missing="$lucinaos_missing
  $n  $r"; continue; fi
  LUCINAOS_EXPORT_OF["$n $r"]=$(lucinaos_export "$p")
  echo "lucinaos-crate $n $r -> lucinaos/$p (staged inside lucinaos/${LUCINAOS_EXPORT_OF["$n $r"]}, the subtree it reaches its neighbours by)"
done < "$OUT/.lucinaos.txt"
if [ -n "$lucinaos_missing" ]; then
  echo "assemble-proto: FATAL: these packages are pinned to LucinaOS by the Cargo.lock, but no Cargo.toml in $P/LucinaOS at the revision that lock names declares them by [package] name:" >&2
  printf '%s\n' "$lucinaos_missing" >&2
  echo "assemble-proto: nothing was extracted; the run stopped before any tar ran." >&2
  exit 2
fi
'''[1:]
LIST = r'''awk '/^name = /{n=$3} /^source = "git\+file:\/\/\/home\/nez\/Projects\/Lucina\/LucinaOS\?rev=/{gsub(/"/,"",n); s=$3; sub(/.*rev=/,"",s); sub(/#.*/,"",s); print n, s}' "$lock" | sort -u > "$OUT/.lucinaos.txt"'''
STAGE_OLD = r'''while read -r n r; do
  mkdir -p lucinaos/$n; git -C $P/LucinaOS archive "$r" -- crates/$n | tar -x -C lucinaos/$n --strip-components=2
done < "$OUT/.lucinaos.txt"'''
STAGE_NEW = r'''while read -r n r; do
  e=${LUCINAOS_EXPORT_OF["$n $r"]}
  mkdir -p "lucinaos/$(dirname "$e")"; git -C $P/LucinaOS archive "$r" -- "$e" | tar -x -C lucinaos
done < "$OUT/.lucinaos.txt"'''
once('mkdir -p "$OUT"; cd "$OUT"', 'mkdir -p "$OUT"; cd "$OUT"\n' + PREFLIGHT, "LucinaOS preflight")
once(LIST, '# the pinned LucinaOS list, and the directory of every package on it, were settled by the preflight above', "LucinaOS list")
once(STAGE_OLD, STAGE_NEW, "LucinaOS staging")
once('"third_party/indexmap-allocator-api", "js"]#', '"third_party/indexmap-allocator-api", "js", "lucinaos/third_party"]#', "workspace exclude")
if not t.startswith("#!/usr/bin/env bash\n"):
    sys.exit("refresh-mac: %s does not start with the expected shebang, so nothing was run" % src)
open(dst, "w").write(t.replace("#!/usr/bin/env bash\n", "#!/usr/bin/env bash\n" + helpers + "\n", 1))
os.chmod(dst, 0o755)
PY
    # the patched copy looks for the manifest converter next to itself, so it goes there too; that file is not modified
    cp -p "$HERE/convert-manifests.pl" "$dst/convert-manifests.pl"
}

# ---- the manifest of an assembled tree: what revision, which repositories at which full hash, when, from which script ----
write_manifest() { # <staging tree> <date> <command line> <resolved lucinanet rev> <output path>
    local stage=$1 date=$2 command=$3 rev=$4 outpath=$5 subject sc_git sc_mtime n r p d dup
    subject=$(git -C $P/LucinaNet log -1 --format=%s "$rev" 2>/dev/null || echo '(subject unavailable)')
    sc_git=$(git -C "$HERE" rev-parse HEAD 2>/dev/null || echo "(no git: $HERE is not in a repository)")
    sc_mtime=$(stat -c '%y' "$HERE/refresh-mac.sh" 2>/dev/null || echo unknown)
    dup=$(cut -d' ' -f1 "$stage/.lucinaos.txt" | sort | uniq -d | tr '\n' ' ')
    {
        echo "refresh-mac manifest"
        echo "  command:  $command"
        echo "  resolved: $rev"
        echo "  subject:  $subject"
        echo "  output:   $outpath"
        echo "  date:     $date"
        echo "  script:   $HERE/refresh-mac.sh"
        echo "    git:    $sc_git"
        echo "    mtime:  $sc_mtime"
        echo
        echo "LucinaNet and the revisions its own Cargo.lock / Cargo.toml pin"
        printf '%-24s %-40s %s\n' COMPONENT REPOSITORY REVISION
        tail -n +2 "$stage/.manifest.tsv" | while IFS=$'\t' read -r n r p d; do printf '%-24s %-40s %s\n' "$n" "$r" "$p"; done
        echo
        echo "LucinaOS crates, each at the revision that lock pins, taken from $P/LucinaOS (local; nothing is fetched)"
        printf '%-24s %-40s %s\n' CRATE REVISION IN-TREE-PATH
        while read -r n r; do
            p=$(awk -v n="$n" -v r="$r" '$1=="lucinaos-crate" && $2==n && $3==r {print $5; exit}' "$stage.log")
            printf '%-24s %-40s %s\n' "$n" "$r" "${p:-not staged}"
        done < "$stage/.lucinaos.txt"
        echo
        echo "names: LucinaEngine is the LucinaNet-servo repository (third_party/servo); LucinaJS is LucinaNet-js (js)."
        echo "notes: the fonts and blitz revisions are those repositories' HEAD and lucinanet branch at assemble time, not lock pins."
        if [ -n "${dup// /}" ]; then
            echo "  ${dup% } is pinned at more than one revision in that lock; the tree holds one copy of it, from the revision extracted last."
        fi
        echo "  A LucinaOS crate is found by the [package] name its own Cargo.toml declares, at the revision the lock pins (git show and"
        echo "  git grep only: LucinaOS is never checked out). The IN-TREE-PATH column is that crate's directory in this tree."
        echo "  LucinaOS crates are staged under lucinaos/ at their own path in the LucinaOS repository, so that a crate LucinaOS keeps"
        echo "  outside crates/ (in third_party/) still reaches its neighbours by relative path; that subtree is excluded from the workspace,"
        echo "  as LucinaOS excludes it itself, because its dev-dependencies are not in the revision's lock and cannot be resolved offline."
    } > "$stage/MANIFEST.txt"
}

# ---- the default mode: LucinaNet main -> mono-mac ----
refresh_main() {
    [ -z "$(git -C $P/LucinaNet status --porcelain --untracked-files=no)" ] || echo "refresh-mac: note: the LucinaNet main checkout has uncommitted changes; only its committed HEAD is used" >&2
    branch=$(git -C $P/LucinaNet rev-parse --abbrev-ref HEAD)
    [ "$branch" = main ] || { echo "refresh-mac: the LucinaNet main checkout is on '$branch', not main" >&2; exit 2; }
    ln_rev=$(git -C $P/LucinaNet rev-parse HEAD)
    if [ "$js_main" = 1 ]; then
        JS_REV=$(git -C $P/LucinaNet-js rev-parse main)
        BRIM_REV=$(git -C $P/LucinaNet-js show "$JS_REV:mozjs-sys/Cargo.toml" | sed -nE 's/^brimstone_core *=.*rev *= *"([0-9a-f]{40})".*/\1/p' | head -1)
        [ -n "$BRIM_REV" ] || { echo "refresh-mac: cannot read the Brimstone rev from js main's mozjs-sys/Cargo.toml" >&2; exit 2; }
        export JS_REV BRIM_REV
    fi
    LSCACHE=$(mktemp -d "${TMPDIR:-/tmp}/refresh-mac-ls.XXXXXX")
    trap 'rm -rf "${LSCACHE:-}"' EXIT
    make_assembler "$LSCACHE"                                  # the same patched assembler the revision mode runs
    new=$B/mono-mac.new
    rm -rf "$new" "$B"/mono-mac.new.*
    set +e
    LUCINAOS_LS_DIR=$LSCACHE bash "$LSCACHE/assemble-proto.sh" "$new" > "$B/mono-mac.new.log" 2>&1
    rc=$?
    set -e
    tail -4 "$B/mono-mac.new.log"
    unm=$(sed -n 's/.*unmapped: \([0-9]*\).*/\1/p' "$B/mono-mac.new.convert.log" 2>/dev/null | tail -1) || unm=
    if [ "$rc" = 2 ]; then                                     # a precondition failed before anything was staged: say so and keep the code
        echo "refresh-mac: FAILED before staging (assemble rc=2, see $B/mono-mac.new.log); $MAIN is untouched." >&2
        exit 2
    fi
    if [ "$rc" -ne 0 ] || [ "${unm:-1}" != 0 ]; then
        echo "refresh-mac: FAILED (assemble rc=$rc, unmapped=${unm:-?}); the old tree is untouched. Log: $B/mono-mac.new.log, $B/mono-mac.new.convert.log" >&2
        exit 1
    fi
    date_utc=$(date -u +%FT%TZ)
    write_manifest "$new" "$date_utc" "refresh-mac.sh$( [ "$js_main" = 1 ] && echo ' --js-main')" "$ln_rev" "$MAIN"
    echo "resolve check in the final tree: cargo metadata --offline --locked -> ok ($(date -u +%FT%TZ))" >> "$new/MANIFEST.txt"
    rm -rf "$B/mono-mac"
    for x in manifest.tsv convert.log Cargo.lock.private meta.json meta.err log; do rm -f "$B/mono-mac.$x"; done   # the old sidecars only
    mv "$new" "$B/mono-mac"
    for x in manifest.tsv convert.log Cargo.lock.private meta.json meta.err log; do [ -e "$B/mono-mac.new.$x" ] && mv "$B/mono-mac.new.$x" "$B/mono-mac.$x"; done
    echo "refresh-mac: resolved (cargo metadata --offline --locked ok), mode: $([ "$js_main" = 1 ] && echo 'js main' || echo 'what LucinaNet main pins')"
    echo "tree: $B/mono-mac    manifest: $B/mono-mac.manifest.tsv    MANIFEST: $B/mono-mac/MANIFEST.txt"
    cat "$B/mono-mac/MANIFEST.txt"
}

# ---- the revision mode: <rev> -> <dir>, mono-mac untouched ----
refresh_rev() {
    # the output directory first: nothing is written until the destination is one we are allowed to write
    local out=${want_out%/} x
    [ -n "$out" ] && [ "$out" != "." ] && [ "$out" != ".." ] || { echo "refresh-mac: bad --out '$want_out': give a directory under $B/" >&2; exit 2; }
    case $out in /*) ;; *) out=$B/$out ;; esac
    B_REAL=$(realpath -m -- "$B")
    OUT_ABS=$(realpath -m -- "$out")          # normalises ../ and any symlinked ancestor before anything is compared
    [ "$OUT_ABS" != "$B_REAL" ] || { echo "refresh-mac: refusing --out: $B itself is not an output directory" >&2; exit 2; }
    case $OUT_ABS in "$B_REAL"/*) ;; *) echo "refresh-mac: --out must be a directory under $B (got $OUT_ABS)" >&2; exit 2 ;; esac
    MAIN_REAL=$(realpath -m -- "$MAIN")
    case $OUT_ABS in "$MAIN_REAL"|"$MAIN_REAL"/*)
        echo "refresh-mac: refusing --out '$want_out': $OUT_ABS is the tree the normal Mac build is made from, or a directory inside it" >&2; exit 2 ;;
    esac
    case ${OUT_ABS##*/} in
        mono-mac) echo "refresh-mac: refusing --out '$want_out': the name mono-mac belongs to the tree the normal Mac build is made from" >&2; exit 2 ;;
        mono-mac.*) echo "refresh-mac: refusing --out '$want_out': mono-mac.* is the staging name that tree uses during a run" >&2; exit 2 ;;
    esac
    if [ -e "$OUT_ABS" ] || [ -L "$OUT_ABS" ]; then     # -L as well: a dangling symlink is invisible to -e but mv would follow it
        if [ -L "$OUT_ABS" ] || [ ! -d "$OUT_ABS" ]; then
            echo "refresh-mac: refusing --out '$want_out': $OUT_ABS exists and is not a directory" >&2; exit 2
        elif [ ! -f "$OUT_ABS/$MARKER" ]; then
            echo "refresh-mac: refusing to overwrite $OUT_ABS: it has no $MARKER marker, so it is not an output of this script" >&2; exit 2
        fi
    fi
    STAGE=$OUT_ABS.new
    if [ -e "$STAGE" ]; then
        if [ -f "$STAGE.log" ] || [ -f "$STAGE/$MARKER" ]; then rm -rf "$STAGE"   # a staging tree left by an earlier run of this script
        else echo "refresh-mac: refusing: $STAGE exists and is not a staging tree of this script" >&2; exit 2; fi
    fi

    # the requested revision
    if ! ln_rev=$(git -C $P/LucinaNet rev-parse --verify "${want_rev}^{commit}" 2>/dev/null); then
        echo "refresh-mac: '$want_rev' is not a revision of $P/LucinaNet (a full hash or a name it resolves)" >&2; exit 2
    fi
    echo "refresh-mac: --lucinanet-rev $want_rev = $ln_rev"
    echo "refresh-mac:   $(git -C $P/LucinaNet log -1 --format=%s "$ln_rev")"
    REV_TMP=$(mktemp -d "${TMPDIR:-/tmp}/refresh-mac-rev.XXXXXX")
    trap 'rm -rf "${REV_TMP:-}"' EXIT
    git -C $P/LucinaNet show "$ln_rev:Cargo.lock" > "$REV_TMP/Cargo.lock" || { echo "refresh-mac: $ln_rev has no Cargo.lock" >&2; exit 2; }
    LUCINAOS_LS_DIR=$REV_TMP make_assembler "$REV_TMP" "$REV_TMP/Cargo.lock"

    echo "refresh-mac: assembling $ln_rev into $STAGE from its own Cargo.lock, then checking it resolves"
    set +e
    LN_REV=$ln_rev LUCINAOS_LS_DIR=$REV_TMP bash "$REV_TMP/assemble-proto.sh" "$STAGE" > "$STAGE.log" 2>&1
    rc=$?
    set -e
    tail -4 "$STAGE.log"
    unm=$(sed -n 's/.*unmapped: \([0-9]*\).*/\1/p' "$STAGE.convert.log" 2>/dev/null | tail -1) || unm=
    if [ "$rc" = 2 ]; then
        echo "refresh-mac: FAILED before staging (assemble rc=2, see $STAGE.log); $OUT_ABS was not created or changed." >&2
        exit 2
    fi
    if [ "$rc" -ne 0 ] || [ "${unm:-1}" != 0 ]; then
        echo "refresh-mac: FAILED (assemble rc=$rc, unmapped=${unm:-?}); $OUT_ABS was not created or changed. Log: $STAGE.log, $STAGE.convert.log" >&2
        exit 1
    fi

    date_utc=$(date -u +%FT%TZ)
    {
        echo "assembled-by: refresh-mac.sh"
        echo "command: refresh-mac.sh --lucinanet-rev $want_rev --out $want_out"
        echo "lucinanet-revision: $ln_rev"
        echo "date: $date_utc"
    } > "$STAGE/$MARKER"
    write_manifest "$STAGE" "$date_utc" "refresh-mac.sh --lucinanet-rev $want_rev --out $want_out" "$ln_rev" "$OUT_ABS"

    rm -rf "$OUT_ABS"                       # only reachable when it existed with our marker
    mv "$STAGE" "$OUT_ABS"
    for x in manifest.tsv convert.log Cargo.lock.private meta.json meta.err log; do
        if [ -e "$STAGE.$x" ]; then mv "$STAGE.$x" "$OUT_ABS.$x"; fi
    done

    # the same resolve check, on the tree in its final place
    local res=ok
    if ! ( cd "$OUT_ABS" && cargo metadata --offline --locked --format-version 1 > /dev/null 2> "$OUT_ABS.meta-lock.err" ); then
        res=FAILED
    fi
    echo "refresh-mac: resolve check on $OUT_ABS: cargo metadata --offline --locked -> $res"
    echo "resolve check in the final tree: cargo metadata --offline --locked -> $res ($(date -u +%FT%TZ))" >> "$OUT_ABS/MANIFEST.txt"
    if [ "$res" != ok ]; then
        head -6 "$OUT_ABS.meta-lock.err"
        echo "refresh-mac: the assembled tree did not resolve (kept for inspection); $OUT_ABS.meta-lock.err" >&2
        exit 1
    fi
    echo "tree: $OUT_ABS"
    echo "manifest: $OUT_ABS/MANIFEST.txt"
    cat "$OUT_ABS/MANIFEST.txt"
}

exec 9>"$B/.refresh-mac.lock"
if [ "$mode" = check ]; then
    check_main                        # read-only: no flock, nothing is staged, mono-mac is never opened
    exit $?
fi
flock -n 9 || { echo "refresh-mac: another run is in progress" >&2; exit 3; }
unset JS_REV BRIM_REV
if [ "$mode" = rev ]; then refresh_rev; else refresh_main; fi

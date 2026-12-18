#!/bin/sh
# run-all.sh: every test of the build agent, under bash and under bash invoked as `sh` (POSIX mode: that is how the
# Mac runs /bin/sh, bash 3.2). The agent needs `set -m` to give each job its own process group; dash refuses that
# without a tty ("job control turned off"), so dash is used for the syntax check only (test-static.sh). Run on the build host
# (Linux), never on the Mac:
#   scripts/mac-build-agent/tests/run-all.sh          (TMPDIR defaults to $HOME/scratch/tmp)
# Prints each test file's SUMMARY line, every FAIL line, and a TOTAL line. Exit 0 only when nothing failed.
here=$(cd "$(dirname "$0")" && pwd)
TMPDIR=${TMPDIR:-$HOME/scratch/tmp}; export TMPDIR
mkdir -p "$TMPDIR"
bashbin=$(command -v bash) || { echo "run-all: no bash"; exit 2; }
link=$(mktemp -d "$TMPDIR/shlink.XXXXXX") || exit 2
ln -s "$bashbin" "$link/sh"
trap 'rm -f "$link/sh"; rmdir "$link"' EXIT
fails=0; total=0
for sh_ in "$bashbin" "$link/sh"; do
    for t in test-static test-decision test-flow test-stop test-lock test-launcher test-shim; do
        out=$(AGENT_SH=$sh_ "$sh_" "$here/$t.sh" 2>&1); rc=$?
        printf '%s\n' "$out" | grep -E '^FAIL'
        printf '%s\n' "$out" | grep -E '^SUMMARY'
        n=$(printf '%s\n' "$out" | grep -cE '^(PASS|FAIL)'); total=$((total + n))
        [ "$rc" = 0 ] || fails=$((fails + 1))
    done
done
echo "TOTAL: $total checks, $fails failing test file(s), shells: bash, bash-as-sh"
[ "$fails" = 0 ]

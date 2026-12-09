#!/bin/sh
# stat-shim.sh: tests/crash/run.sh reads a file size with the GNU form `stat -c %s FILE`, which BSD stat on a Mac
# does not have. The build agent copies this as `stat` into the checks' shim directory only when the machine's stat
# rejects that form. `stat -c %s FILE` becomes `/usr/bin/stat -f %z FILE`; every other call goes to /usr/bin/stat.
if [ "${1:-}" = "-c" ] && [ "${2:-}" = "%s" ] && [ $# -eq 3 ]; then
    exec /usr/bin/stat -f %z "$3"
fi
exec /usr/bin/stat "$@"

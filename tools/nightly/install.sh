#!/usr/bin/env bash
# LN-C115: install (or remove) the LucinaNet nightly zero-network timer for the current user.
#
#   tools/nightly/install.sh                 copy the two units into ~/.config/systemd/user, daemon-reload,
#                                            enable --now lucinanet-zero-network.timer, print the next run
#   tools/nightly/install.sh --dry-run       print exactly what would happen; change nothing at all
#   tools/nightly/install.sh --uninstall     disable the timer, remove the two units, daemon-reload
#   tools/nightly/install.sh --uninstall --dry-run
#
# Idempotent: a unit already byte-identical is not re-copied, an enabled timer is not re-enabled, and
# daemon-reload only runs when something actually changed. Safe to re-run after every merge.
# The nightly itself is tools/nightly/run-zero-network-nightly.sh; the record it writes is what
# tests/zero-network/release-check.sh reads (docs/release-checklist.md step 2). Only the coordinator
# installs; a lane runs this with --dry-run at most.
set -u

SRC=$(cd "$(dirname "$0")" && pwd)
UNIT_DIR=${LUCINANET_NIGHTLY_SYSTEMD_DIR:-$HOME/.config/systemd/user}
TIMER=lucinanet-zero-network.timer
UNITS=(lucinanet-zero-network.service lucinanet-zero-network.timer)

MODE=install
DRY=0
for a in "$@"; do
  case "$a" in
    --install)   MODE=install ;;
    --uninstall) MODE=uninstall ;;
    --dry-run)   DRY=1 ;;
    -h|--help)   sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
    *) printf 'install.sh: unknown option "%s" (use --dry-run or --uninstall)\n' "$a" >&2; exit 2 ;;
  esac
done

say()  { printf '%s\n' "$*"; }
note() { printf '  %s\n' "$*"; }
tag()  { if [ "$DRY" = 1 ]; then printf '[dry-run] '; fi; }

# act <cmd...>: run it, or print what would run. Every change in this script goes through act.
act() {
  if [ "$DRY" = 1 ]; then
    printf '  WOULD  %s\n' "$*"
    return 0
  fi
  printf '  RUN    %s\n' "$*"
  "$@"
}

for u in "${UNITS[@]}"; do
  if [ ! -f "$SRC/$u" ]; then
    say "install.sh: no unit source at $SRC/$u - run this from a LucinaNet tree."
    exit 1
  fi
done

if [ "$MODE" = uninstall ]; then
  say "$(tag)install.sh: uninstalling the LucinaNet nightly from $UNIT_DIR"
  act systemctl --user disable --now "$TIMER"
  for u in "${UNITS[@]}"; do
    if [ -e "$UNIT_DIR/$u" ]; then
      act rm "$UNIT_DIR/$u"
    else
      note "no $u to remove"
    fi
  done
  act systemctl --user daemon-reload
  say "$(tag)install.sh: done. Check: systemctl --user list-timers $TIMER"
  exit 0
fi

say "$(tag)install.sh: installing the LucinaNet nightly into $UNIT_DIR"
changed=0
if [ ! -d "$UNIT_DIR" ]; then
  act mkdir -p "$UNIT_DIR"
  changed=1
fi
for u in "${UNITS[@]}"; do
  if [ -f "$UNIT_DIR/$u" ] && cmp -s "$SRC/$u" "$UNIT_DIR/$u"; then
    note "$u: unchanged (already installed, byte-identical)"
  else
    act install -m 0644 "$SRC/$u" "$UNIT_DIR/$u"
    changed=1
  fi
done

# The units start %h/Projects/Lucina/LucinaNet/tools/nightly/run-zero-network-nightly.sh. Installing from
# a lane worktree before the merge lands units that point at a file main does not have yet - say so here,
# because the alternative is a unit that fails at 03:30 with "No such file or directory".
target=$(sed -n 's/^ExecStart=//p' "$SRC/lucinanet-zero-network.service" | head -1)
target=${target//%h/$HOME}
if [ ! -f "$target" ]; then
  note "NOTE: ExecStart points at $target, which does not exist yet."
  note "      Merge tools/nightly/ into main first, or install from the merged checkout."
fi

if [ "$DRY" = 1 ]; then
  act systemctl --user daemon-reload
  act systemctl --user enable --now "$TIMER"
  act systemctl --user list-timers --no-pager "$TIMER"
  say "$(tag)install.sh: nothing was written and nothing was started."
  exit 0
fi

if [ "$changed" = 1 ]; then
  act systemctl --user daemon-reload
else
  note "nothing copied: no daemon-reload needed"
fi
if systemctl --user is-enabled --quiet "$TIMER" 2>/dev/null; then
  note "$TIMER already enabled and running: no enable needed"
else
  act systemctl --user enable --now "$TIMER"
fi

say "install.sh: next runs:"
systemctl --user list-timers --no-pager "$TIMER" || note "could not list the timer"
if [ "$(loginctl show-user "${USER:-$(id -un)}" --property=Linger --value 2>/dev/null)" != yes ]; then
  note "NOTE: lingering is off for this user, so the timer does not fire without a login session:"
  note "      sudo loginctl enable-linger $(id -un)"
fi
say "install.sh: done."
say "  the record:   $HOME/scratch/lucinanet/nightly/zero-network.log"
say "  the unit:     systemctl --user status lucinanet-zero-network.service"
say "  the gate:     tests/zero-network/release-check.sh \$HOME/scratch/lucinanet/nightly/zero-network.log \"\$(git -C $HOME/Projects/Lucina/LucinaNet rev-parse main)\""
exit 0

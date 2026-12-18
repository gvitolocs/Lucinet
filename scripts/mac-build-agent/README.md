# The LucinaNet Mac build agent

Change LN-C036 (auto-update slice U7). Mac binaries cannot be cross-built on Linux (the Apple SDK licence), so the
Mac builds new LucinaNet versions itself. This agent does it **only when the Mac is idle, visibly, and pausably**.
It is one script, one LaunchAgent and one config file. It reads no key, token or credential and never prompts.

What belongs to other changes, and is only an interface here:

| Interface | Owner | What the agent does until it exists |
|---|---|---|
| 1. eligible commit: `~/Library/Application Support/LucinaNetUpdate/eligible-commit` | update client (U3), publish gate (U9) | builds only the full hash found in that file; file absent or unreadable: does nothing |
| 2. staging: `lucinanet-update stage <bundle-dir> --commit <hash>` | update client (U3) | calls `stage_bundle`, a stub that logs `stage: update client not installed` and moves nothing |
| pause switch: the file `.../LucinaNetUpdate/build-agent.paused` | update page (U3) | only READS it |
| `refused` list and `start-count` next to the launcher | start counter (U4) | the launcher reads `refused`; `start-count` is reserved |

## The conditions (all fixed, all tested: `tests/test-decision.sh`)

A build **starts** only when every line holds. The first one that fails is the logged reason (this order is part of
the contract):

1. the pause file does not exist (`paused`)
2. `eligible-commit` holds a full 40-hex hash (`no eligible commit`)
3. that commit is not the one already built (`already built`; a stopped build is not "built", it resumes)
4. the source tree `~/LucinaNet-mac/src/MANIFEST.txt` names that commit as the LucinaNet revision (`source tree not at eligible commit`; see "Where the source comes from")
5. AC power (`not on AC power`): `pmset -g batt` contains `AC Power`
6. the lid is not shut without an external display (`lid closed without external display`): `ioreg -r -k AppleClamshellState -d 4`; shut and an external display is on (`system_profiler SPDisplaysDataType` shows a Thunderbolt/DisplayPort/HDMI/DVI connection) is allowed (clamshell mode does not force sleep)
7. no keyboard/mouse input for at least 10 minutes (`user active`): `ioreg -c IOHIDSystem` `HIDIdleTime` in nanoseconds. A "display asleep" provider exists but is **absent on Apple silicon**: the class it read (`ioreg -n IODisplayWrapper`) does not exist there (real macOS 27.0.1 output in `tests/fixtures/macos-27.0.1/`), so it always answers 0 = not asleep, never guessed true. With 10 minutes of idle time or more the display must also not be held awake (`user present (display held awake)`): the system-wide `PreventUserIdleDisplaySleep` count of `pmset -g assertions` must be 0 (a film, a call or a presentation holds it; unreadable counts as present). The agent only reads assertions and adds none (on AC `pmset -g` shows `sleep 0`: the Mac does not idle-sleep)
8. at least 15 GiB free (15728640 KiB) on the volume holding `~/LucinaNet-mac` (`low disk space`): `df -kP`

While a build runs, a **watcher inside the same script instance** re-checks 1 and 5-8 every 30 seconds. The first
failure writes the reason and sends `kill -s TERM -- -<pgid>` to the process group the agent started (the build runs
under `set -m`, so it is its own group; the pgid is verified with `ps -o pgid= -p <pid>` before every signal; never by
name, never `pkill`/`killall`). After 60 s a group that ignored TERM gets KILL. The agent `wait`s, logs `stopped: <reason>`
and ends. The next window resumes: cargo keeps its compiled crates in `target/` (`CARGO_INCREMENTAL=0`, not incremental).
`launchctl bootout` (a TERM to the agent) stops the group the same way (`stopped: agent terminated`).

## The build and the checks

In `~/LucinaNet-mac/src`: `CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_DEBUG=0 nice -n 10 cargo build --locked --release -j 4 -p
lucinanet-servo --features desktop,media` (docs/mac-tree.md). `--locked`: an unattended build never re-resolves
dependencies; a `Cargo.lock` that needs an update is a build failure and the log line says so. The binary is copied to
`~/LucinaNet-mac/out-agent/<commit>/lucinanet-servo`; the build output goes to `out-agent/<commit>/build.log`, never
into the agent log.

Then the **muted headless checks**, each with `LUCINANET_MEDIA_SINK=none LUCINANET_PROFILE_DIR=none`, no window, no sound,
in this order (`agent-checks.conf` holds every budget, each marked "to be confirmed by the owner side"):

1. `tests/media/sink-check.sh <new binary>`: proves the mute. **If it fails or is missing, nothing else runs.**
2. `scripts/scroll-bench.sh --pages long` at scales 2 and 1, 30 steps, one run (offscreen `--render`, no network): median frame interval under a cap per scale and within 4 ms of the previous passing build (`build-agent-baseline`).
3. the crash and hang pages that exist at the built commit: `tests/crash/run.sh`, `tests/web/github-home.sh` (exit 77 = no network = logged skip), and any `tests/crash/*thread*.sh`. A script that does not exist is skipped and the skip is logged.
4. `tests/fonts/font-check.sh` when `tools/font-tofu-check` is in the tree (report only until `font_max_tofu` is set).

A passing run calls `stage_bundle <out-agent/<commit>> <commit>` (interface 2) and the previous version stays. A **failed
check stages nothing**; it is recorded in the log and in `build-agent-last.json`. The commit is then remembered, so a
failing commit is not rebuilt every 5 minutes; a new eligible commit is.

GNU `timeout` and `stat -c` do not exist on a Mac and two of the check scripts use them. For the checks only, the agent
puts `timeout-shim.sh` (as `timeout`, kills only the group it started, exit 124) and `stat-shim.sh` first on PATH, and only
when the machine lacks the real one.

## Where the source comes from

The agent holds **no ssh, no rsync and no credential of any kind**, and it never fetches source itself. It builds
`~/LucinaNet-mac/src` and only when that tree's `MANIFEST.txt` says it is at the eligible commit; otherwise it logs
`source tree not at eligible commit` and waits.

* **Interim (this revision):** the project lead refreshes `~/LucinaNet-mac/src` by hand (the build host's `refresh-mac.sh`, then
  the copy into the Mac tree, keeping `.git` and `target`, exactly as today). The agent builds it when the Mac is idle.
* **Planned (stubs only, nothing of this exists yet):** the source bundle is a **signed manifest entry** (kind `source`,
  platform `mac`) downloaded over the update channel and verified by the update client (SPEC-lucinanet-update-core.md
  4.1b); the client unpacks it into the build tree and the agent builds that. Two interfaces stay stubs until then:
  the **eligible commit** (`read_eligible`: today a one-line file, later derived from the verified manifest) and
  **`stage_bundle`** (logs `stage: update client not installed` and moves nothing). Versions are named by **serial**
  inside the app (LAYOUT.md); the agent still names its own builds by commit, and the update client maps commit to serial.

## Paths (everything the agent reads or writes)

| Path | What | Who writes |
|---|---|---|
| `~/LucinaNet-mac/agent/` | the installed, reviewed copy: `build-agent.sh`, `agent-checks.conf`, `timeout-shim.sh`, `stat-shim.sh` | the owner's install (below) |
| `~/LucinaNet-mac/src` | the assembled tree, built in place (`target/` inside) | the project lead by hand (source, until the signed source bundle exists), the agent (`target/`) |
| `~/LucinaNet-mac/out-agent/<commit>/` | `lucinanet-servo`, `build.log` | the agent; retention keeps the newest three (see "What the agent deletes") |
| `~/LucinaNet-mac/out-agent/checks/` | the checks' work directory, ONE fixed directory, wiped (through `safe_rm`) before each run of the checks | the agent |
| `~/Library/Logs/LucinaNet/build-agent.log` (+ `.1`) | the log: one human-readable line per decision, 5 MiB cap with one rotation | the agent, launchd (stdout/stderr) |
| `~/Library/Application Support/LucinaNetUpdate/eligible-commit` | interface 1 | update client |
| `.../LucinaNetUpdate/build-agent.paused` | the pause switch | update page |
| `.../LucinaNetUpdate/build-agent-state.json` | `state` (idle, paused, building, checking, staging), `reason`, `since`, `last_result`, `last_commit` | the agent |
| `.../LucinaNetUpdate/build-agent-last.json` | `commit`, `started`, `ended`, `result` (ok, check-failed, check-retry, build-failed, stopped), `failed_check` | the agent |
| `.../LucinaNetUpdate/build-agent-baseline` | the previous passing build's scroll medians | the agent |
| `.../LucinaNetUpdate/build-agent-retry` | the commit whose network-dependent check (`crash-pages`, `web-github-home`) failed once and got its one more try; deleted when the commit ends as `ok` or `check-failed` | the agent |
| `.../LucinaNetUpdate/build-agent.lock/` | single instance: an atomic directory with the pid inside | the agent |

The agent's state directory is `~/Library/Application Support/LucinaNetUpdate`: its own, created by the agent, and **not
the browser's profile directory**, which the agent never names, reads or writes (no history, session logs or `errors.jsonl`).
Every check runs with `LUCINANET_PROFILE_DIR=none`; `tests/test-static.sh` asserts that no line of the agent, the launcher, the
plist, this file or LAYOUT.md contains the profile directory path, and `tests/test-flow.sh` that the profile's files stay
byte- and mtime-identical across a run. Every delete goes through `safe_rm` (never an empty path, `/`, `$HOME`, a path with
`..` or one outside `$HOME`). Fakes of the tests (`BUILD_AGENT_FAKE_*`) are read in one `case` over six fixed names, no `eval`.
The log never carries a URL, a title or a history entry:
only commits, states, reasons, check names and durations. A skip is logged once per change of reason, not every 5 minutes.

## What the agent deletes

Every delete goes through `safe_rm` (its guards: never an empty path, `/`, `$HOME`, a relative path, one with `..`, one
shorter than 20 characters or one outside `$HOME`). This is the complete list:

| What | When | Extra guard |
|---|---|---|
| `build-agent.lock/pid`, `pgid`, `stop-reason` (files) | a stale lock is taken over; the run ends (`cleanup`); a new build starts (`stop-reason`) | fixed names inside the agent's own lock directory |
| `build-agent.lock/pgid` (file) | after each process group ends | fixed name |
| `~/LucinaNet-mac/out-agent/checks/` (directory) | before each run of the checks | the one fixed `CHK` directory |
| `.../LucinaNetUpdate/build-agent-retry` (file) | the commit ends as `ok` or as `check-failed` | fixed name |
| `~/LucinaNet-mac/out-agent/<commit>/` (directory) | after each build (`prune_bundles`): every one beyond the **newest three** by modification time | the name is exactly 40 lowercase hex characters, a real directory (not a symlink) directly under `out-agent/`; the commit just built is never removed; each removal is logged (`retention: removed out-agent/<commit>`) |

## Install (the owner side does this once; nothing here runs it)

```
mkdir -p ~/LucinaNet-mac/agent ~/Library/Logs/LucinaNet ~/Library/LaunchAgents
cp scripts/mac-build-agent/{build-agent.sh,agent-checks.conf,timeout-shim.sh,stat-shim.sh} ~/LucinaNet-mac/agent/
chmod +x ~/LucinaNet-mac/agent/*.sh
sed "s|@HOME@|$HOME|g" scripts/mac-build-agent/net.lucinanet.build-agent.plist > ~/Library/LaunchAgents/net.lucinanet.build-agent.plist
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/net.lucinanet.build-agent.plist
```

The agent is a copy, not run from `src/`, so a source refresh never changes the code that decides when to build. The log
directory must exist before the first start (launchd opens the log and does not create the directory).

## See what it is doing

`launchctl print gui/$(id -u)/net.lucinanet.build-agent`, `cat ~/Library/Application\ Support/LucinaNetUpdate/build-agent-state.json`, `tail ~/Library/Logs/LucinaNet/build-agent.log`.
Dry run of one decision, no lock and no write: `/bin/bash ~/LucinaNet-mac/agent/build-agent.sh --decide`.

## A failed network check gets one more try

`crash-pages` and `web-github-home` depend on the network. When the first failed check of a commit is one of them, the
result is `check-retry` (logged as `one more try in a later window`), the commit is **not** remembered as built, and the
next window builds and checks it again (the compiled crates are still in `target/`). If that second run fails again the
result is `check-failed` and the commit is remembered; if it passes it is `ok`. The retry is recorded in
`build-agent-retry` (the commit hash). A failure of any other check (`sink-check`, `scroll-bench`, `thread-death`,
`font-check`) is final at once. The agent stops at the first failed check, so "only failed check" means: the first one.

## Pause, stop, remove

* Pause (the update page's switch does this): `touch ~/Library/Application\ Support/LucinaNetUpdate/build-agent.paused`; a running build stops within 30 seconds. Resume: delete the file.
* Stop it entirely: `launchctl bootout gui/$(id -u)/net.lucinanet.build-agent` (a running build is stopped as above).
* Remove it: the `launchctl bootout` above, then delete `~/Library/LaunchAgents/net.lucinanet.build-agent.plist`. Nothing else to clean: the copy in `~/LucinaNet-mac/agent/`, the logs and `LucinaNetUpdate/` files are inert and can stay or be deleted.

## Tests (the build host, Linux; nothing runs on the Mac)

`tests/run-all.sh` runs every test under bash and under bash-as-`sh` (the Mac's /bin/sh flavour). The agent needs `set -m`
for process groups, which dash refuses without a tty, so dash only syntax-checks. Fakes (`BUILD_AGENT_FAKE_AC`, `_IDLE_S`,
`_DISPLAY_ASLEEP`, `_DISPLAY_HELD`, `_LID` = open|closed_ext|closed, `_FREE_KB`) are honoured only with `BUILD_AGENT_TEST=1`, which nothing
in the plist sets.

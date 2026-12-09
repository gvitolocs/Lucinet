# Harness doors (LN-C116)

A few ways to start a request or run script from outside the browser exist only for tests and measurements: the environment
names a user script or a start script, or the command line asks for an unattended page load. They are the **doors**. A door a
normal launch can open is a hole (a shell rc, `launchctl setenv` or a wrapper could hand the engine a script that fetches
something nobody asked for), so since LN-C116 they are **compiled in only with the cargo feature `harness`**. The feature is off
by default and off in every build that can reach a user; a normal build does not contain the code, and the names below are not
strings in its binary (`tests/harness-gate/check-release-binary.sh` proves that from the built file).

| Door | Where | What it did |
|---|---|---|
| `LUCINANET_USER_JS=<file>` | `crates/lucinanet-servo/src/doors.rs`, read in `engine.rs` | a user script on every page, before the page's own |
| `LUCINANET_USER_CSS=<file>` | same | a user style sheet on every page |
| `LUCINANET_PREFS=name=value,...` | same | any engine preference by name |
| `LUCINANET_AX=<socket path>` | same | where the accessibility socket opens off the device |
| `LUCINANET_SCRIPT=<file>` | `crates/lucinanet-ui/src/lib.rs` (`script_door`) | replays typed input, loads and clicks from a file (non-desktop `run()` only) |
| `--render <url> <out.png> [WxH] [dump.json]` | `crates/lucinanet-ui/src/lib.rs` (`parse_mode`, `render`) | loads a page without a window and writes a picture |
| `LUCINANET_LOADS=<file>`, `LUCINANET_RENDER_HOLD=<s>` | inside `render()` | a scripted session - a URL, `back`, `forward`, `typed`, `newtab`, `click <x> <y>`, `key <mods>+<key>`, `edit paste|copy|cut`, `bookmark`, `pagetext`, `wait`, `timing` - and N more seconds of engine; they go with `--render` |
| `--netprobe`, `--dnsprobe`, `--dnsparallel`, `--asyncprobe`, `--udpdns`, `--udpconnect`, `--libcdns`, `--pollgap` | `crates/lucinanet-servo/src/probes.rs` | raw DNS and connect diagnostics, no browser |

What stays in every build, on purpose: the embedded compat shims (`COMPAT_JS`, switched off only by `LUCINANET_COMPAT_SHIMS=0`), the
allow-listed `LUCINANET_CSS_PREFS`, the debug and trace variables that start no request (`LUCINANET_CONSOLE`, `_TIMING`,
`_MEDIA_SINK`, `_PROFILE_DIR`, `_MEDIA_TRACE` and the like), and the accessibility socket itself: on the device the socket opens
because `/run/lucina` exists (`engine.rs` `ax_wanted`), which is a product feature the assistant uses. Only the
environment-chosen path went.

## What a normal build does with them

* The variables are not read; `script_door`, `extra_prefs`, `user_files` and `ax_socket_override` are constant `None`/empty.
* `--render` and every other `--option` except `--desktop`, `--incognito`, `--import-passwords` and `--version` is
  refused: `lucinanet: unknown option --render`, exit status 2, nothing started. (Before, such an argument was taken
  for an address and became a search request.) `--incognito` is a start flag and not a door (LN-C014): it opens nothing
  from outside, it only says that what this session does is not kept. `--import-passwords <csv>` is one too (LN-C018):
  it names a file of the person's own logins for this session's vault to read, which is a feature and not a test door,
  so it is in every build and the gate has nothing to say about it.
* `lucinanet --version` prints `lucinanet <version>`.

## What a harness build says about itself

`lucinanet --version` prints `lucinanet <version> harness build (LUCINANET-HARNESS-BUILD: ...)` and the window title is
`LucinaNet (harness)`. The marker `LUCINANET-HARNESS-BUILD` is in no other build, so a script can tell from the file.
`tools/release/package-macos.sh`, `tools/release/build-linux-desktop.sh` and `scripts/mac-build-agent/build-agent.sh` refuse a binary
that has it and a cargo feature list that names `harness`; the packager says so differently when the destination is an installed
app path. A measurement build is never installed over the owner's app.

## What a harness build starts, and where it keeps a profile (LN-C142)

`lucinanet --help` (or `-h`) in a harness build prints the usage and exits 0 before a window, an engine or a profile is
touched: it lists the options, the doors and the probes this binary really has, and says it is a measurement build. Any
other `-option` it does not know is refused there exactly as a normal build refuses one - `lucinanet: unknown option X`
on stderr with the usage, exit 2, nothing started - so a mistyped probe name no longer opens a window and searches for
the typo. A plain address still opens the browser.

It also keeps no profile of its own. With `LUCINANET_PROFILE_DIR` unset a harness build runs on a memory-only profile and
prints one line on stderr saying so; set, that directory is used - unless it is this machine's real profile directory,
which is refused (`lucinanet (harness build): refusing the real profile directory <dir>`, exit 2) however it is written:
a trailing slash, doubled separators, a `.` or a `..` step all name the same directory the guard sees. A harness build
therefore cannot read or write the owner's browsing state by accident, which is what an incident on 2026-11-22 showed it
could do. The rule itself is `lucinanet_ui::decide_profile`, a pure function of the variable and the platform default,
tested in `crates/lucinanet-ui` without a window; a symlink that points at the real profile is not followed, so a script
that plants one gets what it planted.

## Building and using one

```sh
tools/build-harness.sh            # prints the command and where the binary lands
tools/build-harness.sh --run      # builds it (cargo build --profile probe -p lucinanet-servo --features desktop,media,harness) and checks it
cargo build-harness               # the same command as a cargo alias (.cargo/config.toml)
```

The scripts that need the doors and how each finds its binary are in `tests/acceptance/README.md`. The shared helper
`require_harness_binary` (`tests/acceptance/lib.sh`) stops a run on a binary that is not a harness build instead of letting it
measure nothing.

## The gates that keep it so

* `cargo test -p lucinanet-ui --lib door_tests` and `cargo test -p lucinanet-servo doors` (once without and once with
  `--features harness`): the door does nothing without the feature, and works as before with it. The usage, the refusal and
  the profile rule are in the same runs (`door_tests` and `harness_profile_tests`, the latter compiled only with the feature).
* `tests/harness-gate/check-release-binary.sh <binary>` on the built release binary, and `--harness <binary>` as the positive control
  on a harness build; `tests/harness-gate/test-check-release-binary.sh` tests the checker on stubs.
* `tests/zero-network/run.sh planted`: the shipped binary is started with the doors' variables planted at files that would reach a
  local listener, and `--render` as an argument; nothing may connect.
* The launchers (`packaging/macos/launcher.sh`, `scripts/mac-build-agent/launcher.sh`) remove every `LUCINA*` and `LUCINANET_*`
  variable of the caller before they set their own; `packaging/macos/tests/test-package.sh` and
  `scripts/mac-build-agent/tests/test-launcher.sh` plant them and check the engine sees only `LUCINANET_CONSOLE`.

Findings F1-F9 of the doors study (`LN-R132`) are closed by these: F1 `LUCINANET_USER_JS`, F2 `LUCINANET_USER_CSS`, F3 `LUCINANET_PREFS`,
F4 `LUCINANET_AX`, F5 `LUCINANET_SCRIPT`, F6 `--render` with `LUCINANET_LOADS` and `LUCINANET_RENDER_HOLD`, F7 the probe subcommands,
F8 the zero-network gate measuring the real launcher, F9 the dead `LUCINANET_JS_MISSING_LOG` export (removed).

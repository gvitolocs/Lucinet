# The app bundle layout: versioned binaries, the launcher, the swap

Change LN-C036 (U7), revised by LN-C036b. This is what the update client (U3) and the start counter (U4) build on.
Nothing here is run by the build agent: the agent only produces `out-agent/<commit>/lucinanet-servo` and hands it to
`stage_bundle` (interface 2, a stub).

## Names: serials, not commits

Versions inside the app are named by **serial** (decimal, no leading zero), as SPEC-lucinanet-update-core.md section 1
says ("Version ids are serials ... a serial orders versions, a commit does not"). The commit lives in the version's
`.lucina-verified`, not in a directory name. The build agent still names its own builds by commit
(`out-agent/<commit>/`); the update client maps commit to serial from the signed manifest when it stages. Every
`<serial>` below is such a number, and the launcher refuses anything else (a path, a hash) in `current`, `previous`
and `refused`.

## The tree

```
Lucinet.app/Contents/MacOS/
  lucinanet              the launcher (launcher.sh): execs the version named by `current`
  current                one line: the serial of the version to start             (swap = rename of this file)
  previous               one line: the serial kept for fallback                   (rename too)
  refused                serials, one per line, that must not be started          (written by U4; the launcher only reads)
  start-count            RESERVED for U4's start counter; the launcher never touches it
  versions/<serial>/lucinanet-servo     one directory per version; the previous one stays
  lucinanet-bin          the binary of the first, pre-layout install: used only when NO version is usable (bootstrap)
```

`versions/` may sit in `Contents/Resources/versions/` instead; the launcher looks in both. The reason is below.

The agent's own state (its state, last-result and baseline files, the lock, the pause switch, the eligible commit) is
**not** in the app and **not** in the browser's profile directory: it is in `~/Library/Application Support/LucinaNetUpdate/`
(README.md lists the files). SPEC-lucinanet-update-core.md names the Mac `state_root` as the profile's `update/`
subdirectory; the project lead's decision for this revision is the separate directory above, so that no agent, launcher,
plist or document ever names the profile directory, and the spec's Mac row should follow. The pointers `current`,
`previous`, `refused` and `start-count` stay beside the launcher in this revision (the spec moves them to the state root
when the Rust launcher exists, see "Where the Rust launcher replaces launcher.sh").

## The launcher

`launcher.sh` is `Contents/MacOS/lucinanet` (the bundle's `CFBundleExecutable`). Before it execs, it keeps what the
installed launcher does (a change from the first revision, which only reproduced `--desktop`):

* creates `~/Library/Logs/LucinaNet`;
* first removes every `LUCINA*` and `LUCINANET_*` variable of the caller's environment (LN-C116: no script, preference or start
  door reaches the engine from outside; `docs/harness-doors.md`), then exports `LUCINANET_CONSOLE=1`, the only one it sets, with
  `stamp=$(date +%Y%m%d-%H%M%S)` naming the session log (no `LUCINANET_MEDIA_YUV`; `LUCINANET_JS_MISSING_LOG` was dropped: nothing read it);
* appends the stdout and stderr of the browser to `"$logs/session-<stamp>.log"`;
* runs `<binary> --desktop "$@"`.

Then it reads `current`, and:

1. `current` is a serial and is not on `refused`, and `versions/<serial>/lucinanet-servo` is executable: `exec` it with `--desktop "$@"`.
2. else the same for `previous` (it must not be on `refused` either).
3. else, **when no version is usable** (current refused or missing and previous refused, missing or absent), and `lucinanet-bin` exists: `exec lucinanet-bin --desktop "$@"` (the bootstrap; also when `current` does not exist at all).
4. else it prints `no usable version` to stderr and exits 1.

It writes nothing of `current`, `previous`, `refused` or `start-count`. `refused` matches whole lines only. It is tested on
Linux with a temp tree (`tests/test-launcher.sh`). The session log holds what the page writes to stdout and stderr; the
update system never reads it.

## The swap is a rename

To make `<new>` current (`swap-version.sh /path/Lucinet.app <new>` is the reference):

1. check `versions/<new>/lucinanet-servo` is an executable file and `<new>` is not on `refused`;
2. write the old `current` into `previous.new`, then `mv -f previous.new previous`;
3. write `<new>` into `current.new`, then `mv -f current.new current`;
4. re-sign the bundle ad hoc: `codesign --force --sign - Lucinet.app` (the install's own command, ad hoc: no identity).

A rename is atomic on one volume, so a launcher that starts during the swap sees the old `current` or the new one. Nothing
is deleted (`swap-version.sh` contains no `rm`): `versions/<previous>` stays, so a rollback is the same swap with the two
names exchanged. Which older versions are pruned is U3's decision.

## Fallback

U4 counts starts that did not reach a healthy state and adds the serial to `refused`; the launcher then runs `previous`
without any other step. The launcher only reads `refused`; the counter, the file `start-count` and the rule that fills
`refused` are U4's.

## Where the Rust launcher replaces launcher.sh

SPEC-lucinanet-update-core.md section 7 specifies the launcher as Rust code of the update core (take `run.lock`, call
`on_start`, start `plan.exec` as a child with `LUCINANET_START_SEQ` and `LUCINANET_UPDATE_STATE`, wait for the first-frame
marker). **It is not written here.** When it exists, it replaces `launcher.sh` as the bundle executable
`Contents/MacOS/lucinanet`, and at that point: the pointers and the `refused` file move to the state root; `refused`
lines become `<serial> <unix_s> <why>`; `versions/<serial>/` carries `.lucina-verified`; and this file's launcher section is
replaced by the spec's. Until then `launcher.sh` is the reference of the fallback rule, and the session-log lines above
move to the Rust launcher (or stay in a small wrapper) as the owner decides. The swap and the re-sign after
`stage` and `cleanup` stay as written above.

## The source bundle (plan, stubs only)

The Mac builds from `~/LucinaNet-mac/src`. Interim: the project lead refreshes it by hand and the agent builds it when the
Mac is idle. Planned: the source is a **signed manifest entry** (kind `source`, platform `mac`) downloaded over the update
channel, verified by the update client; the agent holds no ssh, rsync or credential. The two interfaces that stay stubs
until then are the eligible commit (`read_eligible`) and `stage_bundle`. README.md has the same text.

## What was assumed (not seen on a Mac: look at these first)

* **The installed launcher was not read.** Nothing runs on the Mac for this change. The four things above (log directory,
  `LUCINANET_CONSOLE`, `LUCINANET_JS_MISSING_LOG` (since dropped), the session log) are the project lead's description of it. Compare
  `launcher.sh` with the installed one before replacing it; `tests/test-launcher.sh` asserts them and, since LN-C116, the scrub.
* **The codesign command** is the spec's `codesign --force --sign -`, not a copy of the install's script (not visible
  from here).
* **Directories inside `Contents/MacOS`.** codesign treats `Contents/MacOS` as the place of the main executable and
  unsealed subdirectories there can be rejected ("code object is not signed at all ... in subcomponent"). If
  `codesign` on a bundle with `Contents/MacOS/versions/` fails, move `versions/` to `Contents/Resources/versions/` (files
  there are sealed as resources, which the re-sign after every swap refreshes): the launcher already looks there second.
  Binaries under `versions/` must themselves carry a valid signature (rustc's linker signs arm64 binaries ad hoc;
  the re-sign covers the rest).

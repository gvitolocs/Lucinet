# Release checklist

The ordered steps to take LucinaNet from a tree to something that is pushed publicly or installed
on a machine. Every step below is either an existing procedure in this repository (the file that
documents it is cited) or, for step 2, the LN-C111 nightly gate added by that change, or, for steps 0
and 3's name check, the CO-C125 visible-names gate added by CO-R273. Nothing here invents a
procedure: it collects the ones that already exist into one list and adds the nightly blocker.

## 0. Build-free checks on the tree (before anything is pushed)

Two shell checks, no cargo, no network, no display — the tier the repository has for anything that
must be answered before a build is worth ten minutes of. Run them from the repo root:

```sh
sh tests/name/test-check-visible-names.sh        # the name gate tested on its own fixtures: exit 0
sh tests/name/check-visible-names.sh             # the sweep: no person-visible string says Servo or LucinaNet
```

`tests/name/README.md` is the procedure (what counts as visible, the two allowlists and the reason of
each exception). The second command is the one that keeps the owner's complaint — *"its lucinet why
you still write lucinanet"* — from coming back with the next build: it reads the inside of string
literals, plist `<string>` elements, HTML text and `manifest.app` values, and fails on
`Welcome to LucinaNet` or `About Servo` wherever a person would read it.

## 1. Build the desktop binary

Linux, on nezopt as the build user (never root, never `--privileged`):

```sh
tools/release/build-linux-desktop.sh [OUT_DIR]   # default OUT_DIR=$HOME/scratch/lucinanet/public-release/linux-build
```

This runs `cargo build --release --offline --locked -j "$JOBS" -p lucinanet-servo --features
desktop,media` inside the Debian 12 image and prints the glibc floor. Details and the mount rules are
in `tools/release/build-linux-desktop.sh` (LN-C068) and `tools/release/Dockerfile.linux-desktop`.
The binary the nightly (step 2) and the packager (step 3) consume is the one this produces.

The shipped binary is built **without** the cargo feature `harness` (the test and measurement doors, `docs/harness-doors.md`).
Before anything is pushed or installed, `tests/harness-gate/check-release-binary.sh <binary>` must pass on it (no door name is in the
file); the build script and the packager refuse a harness build themselves (`tools/release/README.md`).

## 2. Nightly zero-network result must be GREEN for this commit  **(required — LN-C111)**

`tests/zero-network/run.sh` proves a real start of the binary makes no network request until the user
acts. The coordinator put it in the **nightly** tier, not the merge gate, and made the nightly result
**non-optional**: a red or stale nightly **blocks the next public push and the next Mac install**.

The nightly runs `tests/zero-network/run.sh all --record <log>` and appends one line per run to the
record (default: `$HOME/scratch/lucinanet/nightly/zero-network.log`, newest last). Before you push a
commit publicly, and again before you install a Mac build, the newest line of that log must be a PASS
**for the exact commit you are shipping** and **recent enough** (default window 26 h = one nightly cycle
plus slack):

```sh
tests/zero-network/release-check.sh "$HOME/scratch/lucinanet/nightly/zero-network.log" <commit>
# exit 0 = GREEN, ship; any other exit = RED, do not push and do not install
```

`<commit>` is the full sha or a prefix. A missing, empty, stale, FAIL or ERROR newest line, or a newest
PASS for a different commit, is RED and prints one line saying why. See
`tests/zero-network/README.md` for how the nightly obtains the binary and what it costs.

**This step gates both (a) a public push and (b) a Mac install.** Do it after the build (step 1) and
before the packager (step 3).

## 3. Package the macOS `.app` (Mac installs only)

On the build Mac, from an already-built arm64 engine binary:

```sh
tools/release/package-macos.sh --executable <arm64 binary> --fonts <dir> \
  --output <staging>/Lucinet.app --version <0.1.0> --source "<provenance line>" [--zip <out.zip>]
```

The packager writes nothing outside `--output`/`--manifest`/`--zip`, refuses to clobber an existing
install, ad-hoc signs. `--source` is copied verbatim into the manifest — the operator states what
the binary is; a tree with uncommitted changes must not be labelled "main". Details:
`tools/release/package-macos.sh` and `packaging/macos/README.md`.

Then the bundle itself is checked, because the sources no longer say what a person reads once
`$(PRODUCT_NAME)` and `@BUNDLE_ID@` have been substituted:

```sh
sh tests/name/check-visible-names.sh --bundle <staging>/Lucinet.app
# exit 1 lists each: the folder name Finder shows, CFBundleName, CFBundleDisplayName, the copyright
# line, every NS*UsageDescription, every .strings value. CFBundleIdentifier is exempt.
```

**This is the step that used to be RED on one line.** `tools/release/package-macos.sh` took its bundle name from
`--output`, and every call in this repository passed `LucinaNet.app` — the folder name Finder shows. CO-R273 round 2
moved the call sites to `Lucinet.app` (here, `packaging/macos/README.md`, `tools/release/README.md`) and made the
`.icns` follow the folder, so a bundle staged as the checklist says now passes. The packager itself takes no default:
**a call that still passes `LucinaNet.app` produces a bundle that fails this gate**, which is the point of running it
on the staged `.app` rather than trusting the sources. Nothing else moved: `CFBundleIdentifier` stays
`io.github.gvitolocs.lucinanet`, the profile and log folders keep their name, and `crates/lucinanet-ui/src/fonts.rs`
keeps reading `/Apps/LucinaNet.app/Contents/...` — that is the LucinaOS install tree on another system, not this bundle.
The bundle's own name keys already said Lucinet: `packaging/macos/Info.plist.in` carries `CFBundleDisplayName Lucinet`.

## 4. Real Mac staging, required before release

The stub test suite (`packaging/macos/tests/test-package.sh`) proves the packager's logic, not that
macOS accepts the bundle. Run the staging procedure in `packaging/macos/README.md` ("Real Mac staging
(required before release)") on the build Mac: verify the engine hash, stage under a unique dir, lint /
codesign / `file` the result, and record the manifest for review. Step 2 above must be GREEN for the
commit staged here.

## 5. Root's review and install

Per `packaging/macos/README.md`, only Root installs (`cp` to `~/Applications/`, `open`) after reviewing
the staged bundle and manifest — never the packager, never a lane script.

## Preconditions wired into the release scripts

`tools/release/build-linux-desktop.sh` and `tools/release/package-macos.sh` each carry step 2 as a
documented **precondition comment in their headers**. It is a comment only — those scripts do not call
`release-check.sh` and their behaviour is unchanged; the check is run by the person pushing or
installing. Step 0 is the same kind of precondition, run by the person. Neither is a call inside a
script: the packager names no default bundle folder, so it would be refusing the operator's own `--output` rather than
checking a name, and
`scripts/mac-build-agent/tests/test-flow.sh:39` asserts the exact list of checks the build agent runs,
which an existing test's expectation makes CO's to change rather than this gate's.

## Known issues to name in the release notes

Say both in the notes, in these words (`tools/release/README.md`, "Known issues for the next build", holds the evidence):

* **WebGPU buffer mapping panics the page's pipeline at unmap** until the engine pays the free owner at detach (follow-ups C2, C3 of
  the H2 review: GLUE-06/GLUE-07; Servo `datablock.rs`). WebGPU is off by default in our builds and `navigator.gpu` is not exposed to
  an ordinary page, so no page reached by normal browsing hits this.
* **Memory: the JS heap starts at 256 MB on desktop.** The glue defaults the engine's minimum heap to 256 MB on macOS and Linux
  x86_64 (elsewhere, and for a context with a parent runtime, the engine's 64 MB). It is reserved, not committed: the pages become
  resident only as the heap is used. A memory complaint after an install should first check this default;
  `LUCINANET_JS_MIN_HEAP_MB=64` restores the old figure only when the engine binary (`lucinanet-servo`, or the bootstrap
  `lucinanet-bin`) is started directly, not through the launcher or the app bundle: the launchers scrub every `LUCINA*` and
  `LUCINANET_*` variable out of the environment before starting the engine (LN-C116). For a normally started app the heap minimum is
  known, not adjustable from the app. A real setting for it is planned (the settings wiring of the Search-study item 1);
  no date is promised.

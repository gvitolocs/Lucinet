# The Mac path checked from Linux

`scripts/check-darwin` runs `cargo +1.99.1 check --target aarch64-apple-darwin --offline --keep-going`
per entry over the crates whose dependency tree is pure Rust: name resolution, types, trait
resolution and the `cfg(any(target_os = "macos", ..))` arms are all compiled for Apple silicon, on
this Linux host, with nothing installed and nothing run on a Mac. It is not a link and not a test:
an external symbol a Mac would lack, or behaviour, only a Mac run shows. A git dependency is
selectable with `-p` from the lock, so the LucinaOS crates are checked directly and no
`Cargo.toml` grew a dependency to reach them.

An entry is a crate, and after its name whatever flags to pass to cargo. `lucinanet-ui --features
desktop` and its `--all-targets` twin are the second kind, and they matter: `desktop.rs` is
`cfg(feature = "desktop")`, so the plain `lucinanet-ui` entry never compiled it for darwin at all —
the macOS-only `error[E0382]` where the left-inset block moved `browser` out of `Core::new`'s reach
stayed invisible here until the Mac release build hit it. With the feature on, the block and its
tests are checked too.

Checked this way:

- `lucinanet-ax`, `lucinanet-ui`, `lucinanet-history`, `lucinanet-find`, `lucinanet-zoom`,
  `lucinanet-historydb`, `lucinanet-bookmarks`, `lucinanet-blocklist`, `lucinanet-omnibox`,
  `lucinanet-permissions`, `lucinanet-shortcuts`, `lucinanet-settings`
- `lucinanet-ui --features desktop` and `lucinanet-ui --features desktop --all-targets` — the
  desktop window and its unit tests
- `lucina-ax`, `lucina-events`, `lucina-glass`, `lucina-video`, `lucina-audio-decode` — the LucinaOS
  side of the same path

`lucinanet-ui` joined at the LucinaOS pin 5bd41b051d: `swgl` and `rav1d` turn out not to be in its
tree at all (they reach the build through `lucinanet-media` and Servo, not through the UI), and the
one Rust error that did block it — `lucina-app`'s `libc::pipe2` call — is what 5bd41b051d fixed.

Left out, with the reason:

- `lucinanet-media`, `lucina-video-play` — their tree builds `rav1d`, whose build script hands
  `-arch arm64 -mmacosx-version-min=11.0` to the host `cc`, which answers *unrecognized command-line
  option*. It needs Apple clang and the macOS SDK, not a linker variable: unsetting
  `CARGO_TARGET_APPLE_DARWIN_LINKER` changes nothing, the failure is in the compile step and is real.
- `lucina-app` — as a library it checks clean now, and `-p lucinanet-ui` proves it, because a
  dependency is built as a library. The crate itself does not: its `lucina-sendkeys` bin is the
  Linux evdev ABI, `crates/lucina-app/src/bin/lucina-sendkeys.rs:78` `error[E0422]` and `:90` and
  `:91` `error[E0425]` on `libc::input_event`, which macOS has not. A `-p` entry in the script
  checks every target of the crate, so `lucina-app` stays out and the bin is what the reason is
  about; the `pipe2` the earlier version of this file named was 5bd41b051d's own fix.
- `lucinanet-servo` — `mozjs_sys` and Servo's own build, which configure SpiderMonkey with the macOS
  SDK; also `swgl` and `rav1d` underneath. Probed directly, with `--features desktop`, on the warm
  darwin tree: it fails before any Rust error can show, and only for that reason — `swgl`'s build
  script gets `c++: error: unrecognized command-line option '-arch'` (and the same for
  `-mmacosx-version-min=11.0`) from the host compiler, and `tikv-jemalloc-sys`'s configure answers
  "C compiler cannot create executables" to the same flags; `mozjs_sys` sits behind them, not
  reached. Zero `error[E..]` in the whole log. It therefore stays out of the script, and the
  desktop entry of `lucinanet-ui` above is what covers the window code on the Mac path.

## What it cannot say about media

`--features media` is not reachable from this host on any entry. `media` is a feature of
`lucinanet-servo` itself (`crates/lucinanet-servo/Cargo.toml:12`, `media = ["dep:lucinanet-media"]`),
and turning it on pulls `lucinanet-media` into the tree: over `cargo tree --offline -e normal,build
--target aarch64-apple-darwin -p lucinanet-servo`, `rav1d` is in the graph with `--features
desktop,media` and absent with `--features desktop` alone. `rav1d` is the reason of the first bullet
above — its build script assembles with `-arch arm64` through the host `cc` and needs the macOS SDK —
so an entry that carries `media` stops in that build script, and the same holds for `lucinanet-media`
itself: the crate cannot be checked, so nothing inside it is typed for darwin here.

**Media on the Mac is therefore proven only by a Mac build**, the command in `docs/mac-tree.md`. What
the media crate does have behind it from here is these three, all run on Linux and none of them on the
darwin target (`cargo test --offline -p lucinanet-media --lib`):

- the wake-pipe helper and its one test: `crates/lucinanet-media/src/sys.rs:12` is one `pipe2` on
  Linux and `pipe()` then `fcntl` on both ends where there is no `pipe2`, and the test at `:74`
  asserts the flags the two ends come back with, a byte round the pipe, `EAGAIN` on an empty read and
  `EBADF` after close. Run here it covers the `pipe2` arm; the arm a Mac takes is the same assertions
  over the other calls, which only a Mac run shows.
- the ring: nine tests, `crates/lucinanet-media/src/ring.rs:303-433` — room and blocking at a full
  queue, whole frames only, the callback's conversion and gain against the device ceiling, silence
  not counted as played, a flush keeping the counts in step, `played` never exceeding `written`, the
  mixer's lead arithmetic, the wrap keeping order. `coreaudio.rs` is written against exactly this
  queue and says so (`crates/lucinanet-media/src/coreaudio.rs:14`), so what these cover is what the
  two platforms share.
- the sink logic: six tests, `crates/lucinanet-media/src/mixer.rs:613-740` — two over a fake device
  that records what it got and plays when told (two streams summed with each one knowing its
  position, a pause holding its position while volume scales), one over the stand-in `Nowhere`
  (plays at real time, stops when empty, does not count the time it had nothing), and three over what
  `LUCINANET_MEDIA_SINK=none` selects: the value parsed for none/null/unset/garbage, the stand-in
  taking a whole ring at real time with no device asked, and the WAV tee holding the frames the page
  had while nothing was played.

What none of them reaches is the macOS-specific part: `crates/lucinanet-media/src/coreaudio.rs` is
`#[cfg(target_os = "macos")]` (`crates/lucinanet-media/src/lib.rs:32-33`), cpal is a macOS-only
dependency (`crates/lucinanet-media/Cargo.toml:38-39`) and so is the CoreAudio arm of `base_sink`
(`crates/lucinanet-media/src/mixer.rs:431`). A Linux build never compiles them and check-darwin never
types them.

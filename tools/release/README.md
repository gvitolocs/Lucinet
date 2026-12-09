# tools/release

The two scripts that turn a tree into a shipped build, and the checklist that orders them.

| Path | What it does |
|---|---|
| `build-linux-desktop.sh` | Builds the Linux x86_64 desktop binary (`--release --offline --locked -p lucinanet-servo --features desktop,media`) inside Debian 12 for a low glibc floor, offline, on nezopt. LN-C068. |
| `package-macos.sh` | Builds a macOS `.app` from an already-built arm64 engine binary: stages, copies fonts and the mark licence, ad-hoc signs, verifies, writes a manifest, optional zip. Runs on a Mac. A release passes `--output <staging>/Lucinet.app`; the `.icns` takes that folder's stem. |
| `Dockerfile.linux-desktop` | The Debian 12 build image `build-linux-desktop.sh` runs cargo inside. |

## Release / install steps

See **[`../../docs/release-checklist.md`](../../docs/release-checklist.md)** for the ordered release
checklist. Step 2 there is the LN-C111 nightly gate: before a public push and before a Mac install,

```sh
tests/zero-network/release-check.sh "$HOME/scratch/lucinanet/nightly/zero-network.log" <commit>
```

must exit 0. A red or stale nightly zero-network result blocks the push and the install. Both scripts
carry that as a documented precondition comment in their headers; neither runs it (behaviour
unchanged) — the operator does.

Until the nightly timer ([`../nightly/`](../nightly/), LN-C115) is installed on the build host and has
produced a PASS line for the commit, `release-check.sh` finds nothing to read — it exits red with
`no nightly log at $HOME/scratch/lucinanet/nightly/zero-network.log` — so this checklist step is not yet
enforceable, only documented.

## Harness builds are never shipped (LN-C116)

The shipped browser has no test and measurement doors (`--render`, `LUCINANET_USER_JS` and the rest: `docs/harness-doors.md`). They exist
only in a build made with the cargo feature `harness` (`tools/build-harness.sh`), which says so in `lucinanet --version` and in its
window title and carries the marker `LUCINANET-HARNESS-BUILD`.

* `build-linux-desktop.sh` builds with `FEATURES=desktop,media`, refuses a feature list that names `harness`, and refuses the binary it
  built if it carries the marker. `build-linux-desktop.sh --verify-binary <file>` runs only that refusal.
* `package-macos.sh` refuses an `--executable` that carries the marker (exit 1, before anything is written), and says so differently
  when `--output` is an installed app path (`/Applications`, `~/Applications`): **a measurement build is never installed over the
  owner's app.** `scripts/mac-build-agent/build-agent.sh` refuses the same way before it stages a bundle.
* `harness-guard.sh` is the shared code; `packaging/macos/tests/test-package.sh` and `tests/harness-gate/test-check-release-binary.sh`
  test the refusals on stub binaries (no build).
* Before a release, `tests/harness-gate/check-release-binary.sh <binary>` must pass on the binary you ship (none of the doors'
  names is in it); `--harness <binary>` is the positive control on a harness build.
* Before a release, the visible-names gate runs twice: `sh tests/name/check-visible-names.sh` on the tree (step 0 of
  `docs/release-checklist.md`) and, once the bundle exists, `sh tests/name/check-visible-names.sh --bundle <staging>/Lucinet.app` —
  the folder name Finder shows, `CFBundleName`, `CFBundleDisplayName`, the copyright line, every `NS*UsageDescription` and every
  `.strings` value must say Lucinet, not the old names. `CFBundleIdentifier` is exempt. `package-macos.sh` takes the folder stem
  from `--output` and names the `.icns` with it, so a release passes `--output <staging>/Lucinet.app`; a call that still passes
  `LucinaNet.app` produces a bundle this gate fails. `/Apps/LucinaNet.app` in `crates/lucinanet-ui/src/fonts.rs` is unrelated:
  the LucinaOS install tree on another system, pinned with that reason in `tests/name/lucinanet-allowlist.txt`.
  `tests/name/README.md` is the procedure.
* `.github/workflows/release.yml` is named by `package-macos.sh` as the reference for ad-hoc signing but is not in this tree; if the
  public repository has one, it must build without `harness` and run `check-release-binary.sh` on the result.

## Known issues for the next build (LN-C124)

* **WebGPU buffer mapping panics the page's pipeline at unmap** until the engine pays the free owner at detach (follow-ups C2, C3 of
  the H2 review: GLUE-06/GLUE-07; Servo `datablock.rs`). WebGPU is **off** by default in our builds and `navigator.gpu` is not
  exposed to an ordinary page, so no page reached by normal browsing hits this.

<!-- LN-C124, verified 2026-11-21 against the pinned fork 6080fb8315 and glue d4b6752.
     The pref: the fork's `components/config/prefs.rs:513` defaults `dom_webgpu_enabled: false`; our
     `crates/lucinanet-servo/src/engine.rs:815-830` (`WEB_FEATURES`, applied at :874-876) does not name it and nothing else in the
     tree sets it. `LUCINANET_PREFS` could set it only in a `harness` build (`crates/lucinanet-servo/src/doors.rs:25`, the
     non-harness `extra_prefs` at :41-46 returns nothing), so a shipped build cannot turn it on.
     The exposure: `navigator.gpu` is `[SecureContext, Pref="dom_webgpu_enabled"]`
     (fork `components/script_bindings/webidls/WebGPU.webidl:81`), so with the pref false the page sees no `gpu` at all.
     Not compiled in either: `crates/lucinanet-servo/Cargo.toml:54` asks the fork's `servo` for
     `default-features = false, features = ["bundled","js_jit","brimstone"]` and the fork's `webgpu` feature
     (`components/servo/Cargo.toml:112-117`) is not among them; `Cargo.lock` carries no `wgpu`, `script_webgpu` or `webgpu_traits`
     package. The unmap panic itself: fork `components/script_webgpu/datablock.rs:122-123`
     (`Arc::into_inner(self.data).expect("No view should be alive")`), called from the unmap step at
     `components/script_webgpu/gpubuffer.rs:262`; the `Arc` is returned by the free callback at `datablock.rs:85-92`.
     The engine pays that callback at the collection, not at the detach: glue-side Brimstone
     `src/js/runtime/embed/api.rs:310-316` (`ExternalOwner::Free` frees "after the buffer has been detached or has died and been
     collected"), the callback runs in `finalize_external_free_cell` (`src/js/runtime/embed/mod.rs:1150-1155`), and
     `detach_external` (`src/js/runtime/intrinsics/array_buffer_object.rs:327-332`) only drops the owner.
     The C2/C3/GLUE-06/GLUE-07 numbering is the JS lead's (review-h2-opus.md); that file is not on this host and was not re-read. -->

* **Memory: the JS heap starts at 256 MB on desktop.** The glue defaults the engine's minimum heap to 256 MB on macOS and Linux
  x86_64 (elsewhere, and for a context with a parent runtime, the engine's 64 MB). It is reserved, not committed: the engine takes
  the whole 256 MB in one allocation when the context is made and writes nothing into it there, so the pages become resident only as
  the heap is used — the resident cost of a light page is not measured here. **A memory complaint after an install should first check
  this default**; `LUCINANET_JS_MIN_HEAP_MB=64` restores the old figure only when the engine binary is started directly
  (`lucinanet-servo`, or the bootstrap `lucinanet-bin`), not through the launcher or the app bundle: both launchers scrub every
  `LUCINA*` and `LUCINANET_*` variable out of the caller's environment before exec'ing the engine (LN-C116), so a variable set in a
  shell, an rc file or `launchctl setenv` never reaches it. For a normally started app the heap minimum is
  **known, not adjustable from the app**. A real setting for it is planned (the settings wiring of the Search-study item 1);
  no date is promised.

<!-- LN-C124, verified 2026-11-21. The constant: glue `mozjs-sys/src/engine/cx.rs:418-426` (`default_min_heap_mb`, `Some(256)` at
     :421), applied to the context at :455-458 and fed to the engine options at :491-494; JS repo commit d1985f8, merged by 8676ca7.
     It is a live default in this build: the pin of LN-C120 (workspace `Cargo.toml:98-99`, glue d4b6752) carries that merge. The figure is
     checked by `mozjs/tests/servo_sizes.rs:61-63` (`gcHeapUnused > 64 MiB` on those targets).
     Reserved, not committed: Brimstone `src/js/runtime/context.rs:200` builds the heap with `Heap::new(options.min_heap_size)`, and
     `src/js/runtime/gc/heap.rs:196-232` is one `std::alloc::alloc` of that size, uninitialised, with only the `HeapInfo` header
     written; `src/js/runtime/gc/sizing.rs:332-336` makes the allocation window half of it (the ~126 MB "window" of the d1985f8
     message). The environment knob: `cx.rs:455-458` reads `LUCINANET_JS_MIN_HEAP_MB` before the default and is not behind any build
     feature. Freeing pages back to the operating system (`heap.rs:691-700`, `release_pages` at :177-189) is a `madvise` on Linux and
     Android only; on macOS it does nothing (`src/js/common/options.rs:130`), so what a Mac heap has touched it keeps until the heap
     itself shrinks or the context goes. Peak RSS after the change (641 MB against 667 MB with the old 64 MB default, YouTube home
     page, 30 s on the Mac build) is the JS lead's measurement, quoted from the d1985f8 message; not repeated here. -->

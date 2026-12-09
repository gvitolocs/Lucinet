# Secure development, as it actually is

Written for Apple's EU condition "Commit to secure development processes", which names supply-chain monitoring and
threat modelling among them (EU requirements page,
[alternative-browser-engines](https://developer.apple.com/support/alternative-browser-engines/); addendum §2.3).

The rule for this file: **every practice below is cited to a path in this repository, and everything we do not do is
in Gaps.** No aspirational present tense. Where something exists but is not yet enforced, it says so, because an
evaluator who finds that out later costs us more than the admission.

## 1. Where the code comes from

| Fact | Evidence |
|---|---|
| Upstream behaviour is ported from named, dated revisions, and the rule is "Behaviour and numbers only, no code taken" | `docs/upstreams.toml:1-2`, 5 entries (measured: `grep -c '^\[\[upstream\]\]' docs/upstreams.toml`), each with `pin` and `pin_date` (e.g. `:12-14`) |
| The engine forks are pinned by full git revision, not a branch | Servo `rev=3d50b0982afee9b7e3df41ae4c16ddfa29740e6a` (`crates/lucinanet-servo/Cargo.toml:67`); the JS glue and its `mozjs_sys` at `676201a598f4f509f336557cf2a4ee16badb9c6e` (`Cargo.toml:101-102`); a local patch series in `patches/servo/` (55 patches) and `patches/blitz/` (2) |
| Dependency versions are locked, and the release build resolves offline | `tools/release/README.md:7` — `--release --offline --locked` |
| Our own vendoring is visible and marked | `Cargo.toml:3` `exclude = ["blitz", "swgl", "raster/core"]`, `[patch.crates-io]` at `:31` and following; `crates/zune-jpeg` is the one vendored crates.io crate |
| 972 packages take part in the resolution | measured: `grep -c '^name = ' Cargo.lock` |

**We do not** run a supply-chain gate over that graph today (Gaps G2, G3).

## 2. How a change is reviewed and merged

| Practice | Evidence |
|---|---|
| The merge gate is `diffgate`, and the reason cargo is off is written down rather than hidden: a cargo check compiles all of Servo and blows the 10-minute limit, so "run the build and those tests yourself on the exact tree first and put the proof in the merge commit message" | `.lucina/pipeline.toml:1-9` (`diffgate = true`, `cargo = "off"`, `timeout_min = 10`) |
| Oracle data is protected against the branch that would be tempted to move it: files under the listed paths may be added, never changed, deleted or renamed away, and the list is read from the base revision "so a branch cannot narrow it" | `.diffgate-oracle:1-9` (`raster/core/tests/oracle/`, `raster/core/oracle/`, `tools/sitecheck/tests/data/`) |
| Sensitive areas get a stronger model family: "network, cookie, TLS, IPC trust and sandbox code is Sonnet or Opus only, while scaffolding, UI and tests may be Qoder" | `docs/architecture/multiprocess-sandbox-plan.md:582-584` |
| A second family reviews unsafe code, and a human coordinator checks the reviewer's findings before they are believed | `docs/research/unsafe-audit/README.md:1-26` — the rasterizer audited with Google's `unsafe_rust_review_experimental` prompt at `4b4f8b25`, the Claude CLI lane as reviewer, "coordinator checked F1"; findings carry UNSOUND / UNPROVED / PROVED verdicts with fix commits |
| A release step is a human decision by name: "Root's review and install" | `docs/release-checklist.md:72-75` |

**We do not** record which model produced a given commit, and no gate enforces the tier rule — it is a convention
(Gaps G6).

## 3. What runs in CI

Honestly: **there is no CI pipeline in this repository.** Measured: `git ls-files | grep -c "^\\.github"` → 0. What
`tools/ci/README.md:3` describes — "Baselines read by the ratchet jobs of .github/workflows/ci.yml" — is a job list
that has never existed in this tree; the file documents how to regenerate `tools/ci/fmt-baseline.txt` (97 files, not
rustfmt-clean) and says `clippy-baseline.txt` is "not generated yet" (`:13-20`).

The checks themselves do exist and are run by hand or from the lane scripts:

| Check | Where | Security relevance |
|---|---|---|
| Test suites by area | `tests/` — `acceptance`, `crash`, `css`, `edge-wrap`, `fonts`, `harness-gate`, `media`, `mp`, `profile`, `sweep`, `web`, `wpt`, `zero-network` | `crash` and `mp` cover the process path; `profile` the storage durability |
| Power-cut model of the store | `components/profile_store/tests/power_cut.rs`: 1,920 images over 12 seeds, every write and sync logged, torn at 512-byte sectors (`docs/rust-store.md:61-63`); 12 real QEMU cuts on Juno losing 0 durable commits after patches 0033-0034 (`docs/rust-store.md:81-89`) | a commit reported durable is durable |
| Proofs of the rules that ship | `scripts/verify-shipped.sh:27-29` fails with "what Verus reads is not the shipped code"; `verification/mutants.sh:2-4`, 58 planted bugs all refused (my count: `grep -c "^[[:space:]]*try " verification/mutants.sh`) | the proofs can fail, so they mean something |
| Shipped binary holds no test doors | `tests/harness-gate/check-release-binary.sh:2-8`, positive control included | see §6 |
| No network before the user acts | `tests/zero-network/run.sh:2-6` | the app does not phone home |
| Formatting / lint ratchets | `tools/ci/README.md:9-20` | hygiene only |

## 4. Formal verification we actually have

Verus is pinned: `verification/verus.version:1` = `0.2026.11.02.8bf68ee`. The repository's rule D-011 requires proofs
of *shipped* files and labels anything that is only a model — `verification/registry/model.rs:1` opens "MODEL, not the
shipped code (D-011)", while `verification/servo-ax.rs:1-3` says it proves "the SHIPPED code in our Servo fork", and
`scripts/verify-shipped.sh:27-29` makes that claim checkable.

Proved rules that sit on the web-content path (`docs/rust-store.md:50-55`): a record field lies inside its record and a
length prefix past the end or over 1 GiB is refused, and no record grows past 2 GiB (`bounds.rs`); eviction always ends,
never underflows and drops the fewest oldest entries (`evict.rs`); an accepted zstd header needs at most 8 MiB and lies
in the bytes given, with the RFC 8878 window formula, reserved bit, dictionary id and magic checked (`window.rs`); the
registry order that Servo got wrong (`registry/model.rs`, model).

Not proved, and said plainly: redb itself, the byte reads around the bounds, ruzstd's block decoding
(`docs/rust-store.md:57`). No proof covers IPC, TLS or the sandbox — those designs are in a plan, not in code
(`docs/architecture/multiprocess-sandbox-plan.md:570-572`).

## 5. Differential testing against the C we removed

| Against | What | Result |
|---|---|---|
| libzstd | `components/zstd/tests/parity.rs`: 1,775 corpus cases, 2,802 truncations, 1,612 hostile streams, each through the sync core in 4 chunkings and the async decoder at 3 buffer sizes (`docs/rust-store.md:64-67`) | all agree; four bit flips libzstd refuses decode in ruzstd to exactly the original content, and that is asserted rather than assumed |
| SQLite engines | an independent review of the IndexedDB and registry engines against the SQLite ones (`docs/rust-store.md:71-74`) | no range, order, id or count difference; four issues found, all fixed |
| The C++ rasterizer | `LUCINANET_RASTER=swgl` is the oracle (`raster/DESIGN.md:3`), the oracle shim is a dev-dependency only (`raster/core/Cargo.toml:15-16`) and its data is gate-protected (`.diffgate-oracle:7-8`) | bit-exactness is tested, not claimed |
| Servo's own suites, ported | `servo-storage` 31+19 pass, `servo-net` 391/392, `servo-base` 38 (`docs/rust-store.md:69-70`) | the one failure is a set-once runtime handle in Servo's tests, and the file says so |
| Real sites | `tools/sitecheck`, `tools/sweep-score`, `tests/sweep`, `tools/wpt-reftest` | the rendering bar behind `REQUIREMENTS.md` C1 |

## 6. The one class of hole we closed by removing the code

Test and measurement doors — environment names that let an outside script hand the engine a user script or an
unattended page load — are compiled in **only** under the cargo feature `harness`, which is off by default and off in
every build that can reach a user. The reason is stated as a threat, not a convenience: "A door a normal launch can
open is a hole (a shell rc, `launchctl setenv` or a wrapper could hand the engine a script that fetches something
nobody asked for)" (`docs/harness-doors.md:3-8`; feature comment at
`crates/lucinanet-servo/Cargo.toml:15-17`).

Enforcement is by artifact, not by trust: the marker lives in the binary's own version line "and nowhere else, so a
file that holds it is a harness build whatever it was named" (`tools/release/harness-guard.sh:7-8`), the build and
packaging scripts refuse such a binary (`tools/release/README.md:35-39` — "**a measurement build is never installed
over the owner's app**"), and `tests/harness-gate/check-release-binary.sh` proves the names are absent from the
shipped file.

## 7. Memory-safety posture of the code as it stands

| Measurement | Number | Command (run from the repo root; all three reproduce) |
|---|---|---|
| Lines holding `unsafe {` in our crates | 80 (140 with the vendored `crates/zune-jpeg` included) | `grep -rn 'unsafe {' crates --include=*.rs --exclude-dir=zune-jpeg \| wc -l` |
| Lines holding `unsafe fn` | 3 | `grep -rn 'unsafe fn' crates --include=*.rs --exclude-dir=zune-jpeg \| wc -l` |
| Lines holding a `SAFETY` comment over those blocks | 73 | `grep -rn 'SAFETY' crates --include=*.rs --exclude-dir=zune-jpeg \| wc -l` |
| Crates that forbid unsafe outright | 12 of ours: blocklist `:9`, bookmarks `:11`, errlog `:50`, find `:38`, historydb `:9`, omnibox `:13`, passwords `:23`, permissions `:9`, settings `:24`, shortcuts `:11`, vpn `:98`, zoom `:26`; plus the vendored `crates/zune-jpeg/src/lib.rs:280`, whose `forbid` is a `cfg_attr` that switches itself off under its `x86`/`neon` SIMD features | `grep -rn "forbid(unsafe_code)" crates/*/src/lib.rs` |
| Non-Rust on the web-content path | swgl C++ (compiled, not default), jemalloc C, glslopt C/C++ at build time, `ring` on non-Apple TLS, rav1d asm under the off `media` feature | the table and commands in `REQUIREMENTS.md` §D5 |
| C/C++ libraries already gone | freetype, harfbuzz, fontsan, libsqlite3-sys, rusqlite, libzstd, zlib-sys, aws-lc, mozjpeg, libwebp, libpng-sys, openh264, ffmpeg, icu4c — **0 hits** in `Cargo.lock` | `grep -ic <name> Cargo.lock` |

The audit of the largest unsafe concentration, the Rust rasterizer, is `docs/research/unsafe-audit/README.md`; five of
its findings (F10, F15, F16, F17, F18) were still UNPROVED when that file was written (`:1-26`), which is the honest
state rather than a closed one.

## 8. Release and distribution today

| Step | Evidence |
|---|---|
| Ordered checklist: build the desktop binary → the nightly zero-network result must be GREEN for this commit → package the macOS `.app` → real Mac staging before release → Root's review and install | `docs/release-checklist.md:9`, `:26-40`, `:50`, `:64`, `:72-75` |
| Known issues must be named in the release notes | `docs/release-checklist.md:84` |
| The nightly gate is documented but not yet enforced: until the nightly timer is installed and has produced a PASS line for the commit, `release-check.sh` "finds nothing to read — it exits red", and this step "is not yet enforceable, only documented" | `tools/release/README.md:24-27` |
| Builds are reproducible in part: offline and `--locked` inside a Debian 12 image for a low glibc floor | `tools/release/README.md:7`, `:9` |

There is no iOS release path at all yet: the app links a Rust static library built by hand
(`ios/LucinaNet/project.yml:47`, `:51-53`; `ios/LucinaNet/README.md:9-10`), and nothing in the tree has ever compiled
the engine for an Apple target (`docs/darwin-check.md:34-37`, `:44-51`).

## 9. Handling a vulnerability

The publishable policy is `VULNERABILITY-DISCLOSURE-POLICY.md`: acknowledge within 3 working days, a verdict within
10, an actively exploited issue fixed within 30 days (Apple's own example number), safe harbour, no bounty, 90-day
disclosure window. `SECURITY-UPDATES.md` is the per-engine-version CVE table, deliberately empty.

What we do **not** have, stated where Apple will look for it: no security contact address in any repo
(`docs/support.md:22` offers only "the support link on the app's App Store page"), no published URL for either page,
no rota, no runbook, and nothing that measures the 30-day clock.

## 10. Gaps, each with a work item

| # | Gap | Concrete work item | Owner |
|---|---|---|---|
| G1 | No CI pipeline exists; the checks in §3 are run by hand and the merge gate deliberately skips the build (`.lucina/pipeline.toml:2-3`) | a workflow that runs `cargo test --workspace --locked --offline` plus `scripts/verify-shipped.sh` on every branch, with the fmt/clippy ratchets of `tools/ci/README.md` | `[code]` |
| G2 | No supply-chain gate: `ls deny.toml` → absent, and `grep -rn "cargo-deny\|cargo-audit" tools docs` → nothing, over 972 locked packages | add `cargo-deny` (advisories, licences, bans, unknown sources) to the G1 pipeline; publish the resulting policy file | `[code]` |
| G3 | No fuzz targets in this repo: `find . -maxdepth 3 -name "*fuzz*"` → nothing outside vendored `crates/zune-jpeg`, which only carries `cfg(fuzzing)` (`crates/zune-jpeg/Cargo.toml:70`); `libfuzzer-sys` appears (`Cargo.lock:3733`) as a dependency of `rav1e` only | fuzz the parsers a page reaches first: HTML, CSS, the font reader, image decoders, the zstd/brotli paths, and the IPC codec once it exists; keep a corpus per target in-tree | `[code]` |
| G4 | No SBOM and no published dependency list | generate one per release (`cargo locked-deps` or a `cargo lock`-derived CycloneDX file) and attach it to the artifact | `[code]` |
| G5 | No iOS build path, no signing of engine artifacts, no device-side test rig | an `aarch64-apple-ios` build of the engine plus the three extension targets; until then the harness-door and zero-network proofs are desktop-only | `[code]` |
| G6 | The model-tier rule (§2) is a convention: nothing records which model wrote a commit, and nothing blocks a sensitive file changed by the wrong tier | state the reviewer tier in the merge-commit trailer and have diffgate refuse a sensitive-path change without it | `[code]` |
| G7 | The unsafe inventory has had one audit pass (rasterizer only); the FFI, network and storage crates have had none | extend the §2 audit to `crates/lucinanet-ios/src/ffi.rs` (38 lines mentioning `unsafe`, 10 entry points) and every remaining `unsafe {` block, keeping the UNSOUND/UNPROVED/PROVED form | `[code]` |
| G8 | No security contact, no published pages, no rota, no clock measurement (§9) | the owner: an address, two URLs, one named person per clock (`OWNER-STEPS.md` steps 0b, 2) | `[owner]` |
| G9 | No incident path for the Apple-side case: if Apple "modify, remove, or reissue[s]" the engine APIs (§5.1 of the addendum), the break is silent until a build fails | a pre-release check on a pinned WebKit-free build that the BrowserEngineKit symbols we call still exist, and a documented rollback to the WebKit shell (`REQUIREMENTS.md` A7) | `[code]` |
| G10 | This threat model has no review cadence | add "re-read `THREAT-MODEL.md` §7 triggers" to the release checklist | `[code]` |
| G11 | No telemetry of security-relevant failures: a caught panic at the FFI answers an inert value and says nothing (`crates/lucinanet-ios/src/ffi.rs:26-34`) | a local, off-by-default error log the user can choose to send (the `lucinanet-errlog` crate is where it would go), never a silent swallow | `[code]` |

# Threat model: LucinaNet on LucinaEngine, EU app

First threat model of this app. It is written for the entitlement's "Commit to secure development processes"
condition, which names threat modelling explicitly (EU requirements page,
[alternative-browser-engines](https://developer.apple.com/support/alternative-browser-engines/); same condition in
§2.3 of the addendum), so it is a document Apple may read, not an internal note.

Scope: the **EU app** — LucinaNet with our own engine, on iOS, distributed in the EU only. The rest-of-world app
differs in one way that matters here: its engine is WebKit's, so boundary 1 below becomes Apple's problem and the
app's own Rust stores stay the same. Where a threat is only about the engine, say so.

Everything marked **today** is the code in this tree, with `file:line`. Everything marked **with the engine** is
the architecture `docs/store/IOS-ENGINE-PLAN.md:223-256` describes, which nothing here has built yet
(`ios/LucinaNet/README.md:66-68`: "**Not an engine.** Pages are WebKit's").

## 1. Assets

| Asset | Where it lives | Why an attacker wants it |
|---|---|---|
| Session cookies, HTTP auth cache, HSTS state | the profile: `crates/lucinanet-servo/src/engine.rs:1360`, written as `cookie_jar.json` / `auth_cache.json` / `hsts_list.json` (`docs/rust-store.md:14`) | log in as the user to any site they visit |
| localStorage and IndexedDB, one redb file per origin or database | `docs/rust-store.md:10-11` | the same, plus whatever a web app keeps there (mail drafts, tokens) |
| Passwords | `crates/lucinanet-passwords` (`#![forbid(unsafe_code)]` at `src/lib.rs:23`) | direct account takeover |
| History, bookmarks, the storage registry | `crates/lucinanet-historydb`, `crates/lucinanet-bookmarks`, `docs/rust-store.md:12` | who the user is, where they go |
| VPN state and endpoints | `crates/lucinanet-vpn` (`Cargo.lock:4153`: its only dependency is `serde_json`); the tunnel itself is `ssh`/`tailscale` (`docs/architecture/multiprocess-sandbox-plan.md:175-176`) | decrypt or de-anonymise the user's traffic |
| The entitlement profile and the signing identity | Apple-issued, held in the account and Keychain | an attacker with it can ship our engine to others; we cannot rotate it ourselves |
| The user's trust in what they see | the UI: address and origin display, permission prompts | the cheapest path to a credential: no memory bug needed |
| Availability of the app itself | a crash in any process | a browser that dies on one site loses the user's session |

## 2. Attackers

| # | Who | What they can do | What they cannot |
|---|---|---|---|
| AT1 | **A malicious web page** (the main threat) | serve any HTML/CSS/JS/WASM-shaped bytes, images, fonts, compressed streams, video; drive every parser and decoder we own; make many requests; attempt timing and cache side channels | read another process's memory (with the engine), bypass the sandbox, or use our debug doors in a shipped build |
| AT2 | **A network attacker** | on-path position on the user's traffic; strip TLS where the app allows cleartext; serve a hostile certificate chain | read TLS 1.3 traffic; forge a chain that SecTrust rejects |
| AT3 | **A compromised dependency** | ship a malicious crate, a build script that runs during our build, or a backdoored upstream | our release build if the supply-chain gate exists — see Gaps |
| AT4 | **Another app, or a person with the unlocked device** | read files this app may read; attach to processes where iOS allows it; use the passcode-less unlock window | escape the app sandbox or read Keychain items from another app |
| AT5 | **A site that is honest but slow to clean up** | XSS a real site, phish with a real certificate | nothing memory-unsafe; this is a UX/consent problem, not a Rust problem |
| AT6 | **Apple's platform changes** | "modify, remove, or reissue" the engine APIs, at our cost (addendum §5.1, `docs/store/IOS-ENGINE-PLAN.md:131`) | — |

## 3. Trust boundaries

### B1. Web content → the content extension

The only boundary an engine really defends. Everything a page controls arrives here: markup, CSS, JS, images,
fonts, compressed bodies, video, and the shape of every storage or network request a script can cause.

*Today:* it is not a boundary at all. "LucinaNet is one process"
(`docs/architecture/multiprocess-sandbox-plan.md:171`) and "any engine bug already reaches the whole browser
process" (`docs/js-engine-plan.md:157`) — so a page that wins here owns the profile, the cookies, the VPN and the
UI at once. `crates/lucinanet-servo/Cargo.toml:18-20`: the `mp` feature is off by default and says "No sandbox yet";
`crates/lucinanet-servo/src/mp.rs:11` repeats it for the child: "the child is an ordinary process of the same user".

*With the engine:* the content extension runs under `applyRestrictedSandbox(revision:)` before it touches remote
bytes, and after that it cannot create processes or work queues, duplicate or write file descriptors, install POSIX
signal handlers or reach shared dyld caches
([limiting-resource-access](https://developer.apple.com/documentation/BrowserEngineKit/limiting-resource-access-in-content-extensions),
quoted in `docs/store/IOS-ENGINE-PLAN.md:248-253`). A win there costs a tab, not the profile.

*What we hold on this boundary:* the content path is Rust. HTML parsing (`html5ever`), CSS (`stylo`), layout, paint,
JS (Brimstone), image decode, font read and shaping, compression and storage all have **0** C libraries in
`Cargo.lock` (the counts and the commands are in `REQUIREMENTS.md` §D5). Brimstone is "written from scratch in Rust"
(`LucinaNet-brimstone` rev `0d2c9e6`, `README.md:3`); our `mozjs_sys` glue is "SpiderMonkey host API compatibility
implemented in Rust" (`LucinaNet-js` rev `676201a`, `mozjs-sys/Cargo.toml:7`) and pulls no C compiler
(`Cargo.lock:4377`).
*What we do not:* process separation itself, a sandbox, PAC, and any proof that the Rust runtime survives the
locked-down extension (`docs/store/IOS-ENGINE-PLAN.md:258-261` says this needs a device spike, not a memo).

### B2. The network → the networking extension

*In today:* rustls 0.23.46 (`Cargo.lock:6273`) with the Rust provider `rustls-graviola` (`Cargo.lock:6287`,
`crates/lucinanet-servo/Cargo.toml:49-50`) and safe default protocol versions
(`crates/lucinanet-servo/src/probes.rs:60`). On Apple targets the certificate chain goes to the OS:
`rustls-platform-verifier` 0.7.1 (`Cargo.lock:6318`) uses `security-framework` for `target_vendor = "apple"`
(`rustls-platform-verifier-0.7.1/Cargo.toml:102-112`) and only uses `rustls-webpki` — and with it `ring`'s C/asm —
where `not(target_vendor = "apple")` (`:94-100`). Lead decision Q6 (2026-12-05) keeps it that way.

The soft spot is deliberate: `ios/LucinaNet/Info.plist:59-63` sets `NSAllowsArbitraryLoads` true, because a browser
opens whatever the user types and "most of the web is still http on the way to https" (`:57-58`). AT2 therefore gets
a cleartext path whenever the user types an `http://` address. That must be stated to Apple, not hidden
(`REQUEST-FORM-ANSWERS.md` §4).

*With the engine:* the networking extension is a separate process holding the socket, so a parsing bug in HTTP/2 or
in a compressed body can no longer reach the DOM, and vice versa. Files reach it only as bookmarks the app made
(`docs/store/IOS-ENGINE-PLAN.md:246-247`).

### B3. Page-supplied drawing input → the rendering extension

WebRender's display lists, the page's own pixels, gradients, YUV frames and glyph runs all arrive here.

*Today:* the paint path is Rust by default since 2026-11-11 — `raster/DESIGN.md:3` — and the Rust core is 19,747
lines of `raster/core/src` with SIMD as Rust `core::arch` intrinsics, not asm (`raster/core/src/composite.rs:782`).
The C++ `swgl` is **still compiled in** and still selectable: `swgl/build.rs:177-178` builds `src/gl.cc` (`:266`) and
`swgl/src/lib.rs:18` names `LUCINANET_RASTER=swgl` as the switch, kept "as the oracle and the benchmark"
(`swgl/src/rust_backend.rs:6-8`). A page cannot set an environment variable, but a shipped binary that reads one is a
surface, and `REQUIREMENTS.md` §D5 asks for a decision on exactly that.

Three shipped Verus proofs sit on this boundary (`docs/rust-store.md:52-55`): a record field must lie inside its
record, and a length prefix past the end or over 1 GiB is refused (`bounds.rs`); the cache eviction rule never
underflows and never loops (`evict.rs`); and a zstd header is accepted only if the window needs at most 8 MiB, with
the reserved bit, dictionary id and magic checked (`components/zstd/window.rs`, the rule behind
`docs/rust-store.md:44`). Those are the classes of bug a hostile compressed body or font uses.

*With the engine:* rendering is its own process using Metal, with a cap on what it may allocate until memory is
attributed to a content extension (`docs/store/IOS-ENGINE-PLAN.md:236-238`).

### B4. Extensions ↔ the app: the IPC surface

The highest-value new surface this change creates, because it is ours to get wrong.

*Design rules, from the plan (`docs/architecture/multiprocess-sandbox-plan.md:570-572`):* ipc-channel serializes with
postcard (`:261`); hostile bytes can be *decodeable but huge*, and Servo `unwrap`s many receive results — "Every
`recv` on a channel fed by a renderer must handle an error by killing that renderer, never by panicking the receiver."
Apple requires XPC for this transport and forbids `xpc_main(_:)` in an extension
(`docs/store/IOS-ENGINE-PLAN.md:242-245`), and today ipc-channel "falls back to an in-process backend" on iOS
(`docs/architecture/multiprocess-sandbox-plan.md:262-263`) — so there is no iOS message path in the tree at all.

*Threats on this surface:* a content process forging a URL-bar string (user-verified origin spoofing); forging another
site's storage key (cross-site read); requesting a file the user never granted; a size-bomb allocation from a valid
but enormous frame; a message ordering race that commits a visit to a private tab; a restart loop that keeps respawning
a crashing content process and pins the CPU.

*What is measured:* `grep -rn "unwrap()" crates/lucinanet-servo/src/mp.rs` → 0 today (our own file is careful); the
risk sits in Servo's channels, which is why the rule is written down rather than assumed.

### B5. Swift ↔ Rust: the app's own FFI

Ten exported functions make up the whole boundary today: `lucinanet_ios_init`, `_record_visit`,
`_list_history_json`, `_resolve_input`, `_clear_history`, `_set_incognito`, `_is_incognito`,
`_vpn_status_json`, `_free`, `_string_free` (`crates/lucinanet-ios/src/ffi.rs:85`, `:98`, `:111`, …).

Two rules already hold there, and they are the right shape for every future boundary: nothing unwinds into Swift —
`guard_or` catches a panic and answers the same inert value the function answers for a bad argument
(`crates/lucinanet-ios/src/ffi.rs:26-34`) — and an inbound C string is `None` if it is null or not UTF-8
(`:36-43`). 48 lines in `crates/lucinanet-ios/src` mention `unsafe`, 38 of them in `ffi.rs` (measured:
`grep -c unsafe crates/lucinanet-ios/src/*.rs`), all of it the price of a C ABI over 10 entry points, and the
crate's own description is honest about what it is: "the four store crates behind one flat C ABI"
(`crates/lucinanet-ios/src/lib.rs:6-8`, deps at `Cargo.lock:4007-4013`).

### B6. The profile on disk, and its last state

Any process that can write the profile directory can rewrite cookies, history and IndexedDB. Two of the classes this
produced are already closed with proofs and tests: a registry row naming a directory that never exists (Servo's order
committed the row first; a cut between them left an IndexedDB database unopenable — now the synced directory comes
first and orphans are swept, `docs/rust-store.md:36-39`, model in `verification/registry/model.rs`), and a torn commit
(`components/profile_store/tests/power_cut.rs`, 1,920 images over 12 seeds, and 12 real power cuts on Juno losing 0
durable commits after patches 0033-0034, `docs/rust-store.md:81-89`). Cookies, HSTS and auth JSON are now written
atomically — temp file, fsync, rename, fsync of the directory — instead of only at exit (`docs/rust-store.md:14`).

What that does not buy: it makes state *coherent*, not *trustworthy*. A file-level adversary who can write the profile
can install a cookie for a site the user never visited. On iOS the app sandbox is the mitigation, not our code; note
that nothing in `ios/LucinaNet/Sources` sets file protection (measured:
`grep -rn "FileProtection" ios/LucinaNet/Sources` → no match), which is a decision to revisit for passwords.

### B7. The build and its dependencies

AT3 matters more for us than for most apps: 972 packages in `Cargo.lock` (measured: `grep -c '^name = ' Cargo.lock`),
and the tree pins forks by git revision —
Servo `3d50b098…` (`crates/lucinanet-servo/Cargo.toml:67`), the JS glue `676201a5…` (`Cargo.toml:101-102`). Build
scripts run code as part of a build (`swgl/build.rs:177`, `raster/glsl-to-rust/src/build.rs:117`, and upstream ones
for `tikv-jemalloc-sys`, whose build drives `configure`/`make` — `build.rs:179`, `:310`, and passes `--with-lg-page=14`
for iOS at `:207-210`).

Two guardrails exist: `.diffgate-oracle` protects the oracle paths so a branch cannot move the goalposts
(`.diffgate-oracle:1-9`, add-only, waiver is the lead's), and the release gate refuses a harness build
(`tools/release/harness-guard.sh:2-6`: a harness build "is never packaged, published, installed or put over the
owner's app"). What is missing is the automated part: no `deny.toml`, no `cargo-deny`/`cargo audit` run, no CI file
(`git ls-files | grep -c "^\\.github"` → 0), the merge gate has `cargo = "off"` (`.lucina/pipeline.toml:7-8`) and the
release gate is "not yet enforceable, only documented" (`tools/release/README.md:24-27`). Details in
`SECURE-DEVELOPMENT.md`.

### B8. The harness doors, closed on purpose

A concrete self-inflicted risk we already removed, and which belongs in a model because it is exactly what a
reviewer looks for: environment names that let an outside script hand the engine a page load or a user script.
"A door a normal launch can open is a hole (a shell rc, `launchctl setenv` or a wrapper could hand the engine a script
that fetches something nobody asked for)" — so since LN-C116 the doors exist only under the cargo feature `harness`
(`docs/harness-doors.md:3-8`), which is off by default (`crates/lucinanet-servo/Cargo.toml:15-17`), and
`tests/harness-gate/check-release-binary.sh:2-8` proves from the built binary that the names are absent, with a
positive control that a harness build contains every one of them.

B6's `LUCINANET_JS_FN_CACHE` is the same class: opt-in, names no directory, and "The engine reads no environment
variable for it in this build" (`crates/lucinanet-servo/src/engine.rs:2262-2268`).

## 4. What a page can do today, with no memory bug at all

The engine's memory safety is not the whole risk, and saying only that would be a weak model.

| Threat | Status today | What closes it |
|---|---|---|
| Cross-site tracking via cookies | **not measured** whether third-party cookies are blocked by default; nothing in this repo does it (`REQUIREMENTS.md` E1) | default block, plus a test that fails if the default flips |
| Cross-site read of storage, caches and the JS function cache | keyed by origin, not per top-level site; the function cache is opt-in precisely because it is not partitioned yet (`crates/lucinanet-servo/src/engine.rs:2266-2268`) | per-site partitioning (E2) |
| Timing side channels from a framed site (cache, load events, `performance.now`) | unmeasured | the same partitioning work, then a two-site measurement |
| Fingerprinting | the blocklist crate exists (`crates/lucinanet-blocklist`, `#![forbid(unsafe_code)]` at `src/lib.rs:9`); no iOS fingerprint test | `[measure]` cover a fingerprint set on a device |
| Origin spoofing in the address bar | a UI property of the app, not the engine; the omnibox resolves input in Rust (`crates/lucinanet-omnibox`) | keep the origin read from the *committed* document, and test a navigation race |
| Permission fatigue (camera, microphone, location prompts) | the three usage strings say a website is asking and the user chooses (`ios/LucinaNet/Info.plist:24-29`); the gate is `crates/lucinanet-permissions` (`src/lib.rs:9`) | never promote a grant across sites; per-site management UI |
| No network before the user acts | proven on the desktop binary: zero `connect`/`sendto`/`sendmsg`/`sendmmsg` off-loopback at idle, with a positive control that a blind observer could not pass (`tests/zero-network/run.sh:2-6`) | the same run on iOS once the engine builds |
| Downloads naming a file the user did not choose | not implemented for the engine path (the plan needs `BEDownloadMonitor`, `docs/store/IOS-ENGINE-PLAN.md:284-285`) | name sanitising and a `.html`/`.app` guard at implementation time |

## 5. Mitigations we have, and what they are worth

| Mitigation | Evidence | Boundary it serves | Honest limit |
|---|---|---|---|
| Memory-safe content path, C decoders removed | 0 hits for freetype, harfbuzz, libsqlite3-sys, libzstd, aws-lc, mozjpeg, libwebp, openh264, ffmpeg, icu4c in `Cargo.lock`; `docs/freetype-report.md:1-6`, `docs/rust-store.md:75` | B1, B3 | `swgl` C++ and jemalloc C remain (§D5 of `REQUIREMENTS.md`) |
| `#![forbid(unsafe_code)]` in 12 of our crates | bookmarks `:11`, blocklist `:9`, errlog `:50`, find `:38`, historydb `:9`, omnibox `:13`, passwords `:23`, permissions `:9`, settings `:24`, shortcuts `:11`, vpn `:98`, zoom `:26` (each at `crates/<name>/src/lib.rs`; measured: `grep -rn "forbid(unsafe_code)" crates/*/src/lib.rs` → those 12 plus the vendored `crates/zune-jpeg/src/lib.rs:280`, whose `forbid` is switched off by its own x86/neon SIMD features) | B4, B6 | the engine crates are not in that list; 80 lines hold `unsafe {`, 3 hold `unsafe fn`, 73 hold a `SAFETY` comment (measured, excluding the vendored `crates/zune-jpeg`: `grep -rn 'unsafe {' crates --include=*.rs --exclude-dir=zune-jpeg \| wc -l`, and the same two patterns; including it the counts are 140, 26, 106) |
| Proofs of shipped rules, not of models | `verification/servo-ax.rs:1-5` proves fork code; models are labelled (`verification/registry/model.rs:1-2`); `scripts/verify-shipped.sh:27-29` fails when Verus reads other code | B1, B3, B6 | redb, ruzstd's block decoding and the byte reads around the bounds are not proved (`docs/rust-store.md:57`) |
| Mutation testing so the proofs can fail | `verification/mutants.sh:2-4`; 58 planted bugs, all refused (my count: `grep -c "^[[:space:]]*try " verification/mutants.sh`) | B1, B3 | covers the proved rules only |
| Unsafe audit with a second model family | `docs/research/unsafe-audit/README.md:1-26` (Google's `unsafe_rust_review_experimental` at `4b4f8b25`; still UNPROVED: F10, F15-F18) | B3 | one crate audited; the FFI and engine crates have had no equivalent pass |
| Differential tests against the C behaviour we replaced | zstd parity: 1,775 corpus + 2,802 truncations + 1,612 hostile streams, four chunkings and three buffer sizes (`docs/rust-store.md:64-67`) | B1, B3 | ruzstd accepted 4 streams libzstd refuses; those four are asserted, not explained |
| Crash-consistency tests | `components/profile_store/tests/power_cut.rs`, 1,920 images / 12 seeds; 12 QEMU cuts on Juno, 0 durable commits lost after the directory-sync fix (`docs/rust-store.md:81-89`) | B6 | models one file, not a filesystem's other failures |
| Panic cannot cross the FFI | `crates/lucinanet-ios/src/ffi.rs:26-34` | B5 | catches; it does not tell the user anything went wrong |
| No test doors in a shipped binary | `docs/harness-doors.md:3-8`, `tools/release/harness-guard.sh:2-6`, `tests/harness-gate/check-release-binary.sh:2-8` | B8 | desktop path proved; no iOS binary has ever been checked this way |
| Review-tier rule for sensitive code | "network, cookie, TLS, IPC trust and sandbox code is Sonnet or Opus only" (`docs/architecture/multiprocess-sandbox-plan.md:582-584`) | all | a convention, not a gate; nothing records which model wrote a given commit |
| Apple's own isolation, once built | three extension processes, restricted sandbox, per-extension entitlements (`docs/store/IOS-ENGINE-PLAN.md:223-256`) | B1-B4 | not built; nothing in this repo has ever compiled the engine for iOS |

## 6. Gaps, in the order they block the app

1. **No process separation, no sandbox** (B1, B4) — the single item that makes every other boundary weaker. Owner: `[code]`.
2. **Nothing has been built for iOS at all**: no `#[cfg(target_os = "ios")]` in the tree (measured: `grep -rn 'target_os = "ios"' crates ios` → nothing), and the Apple-target build fails in `swgl`, `tikv-jemalloc-sys` and `rav1d` (`docs/darwin-check.md:34-37`, `:44-51`). Owner: `[code]`.
3. **No XPC transport, so no validated IPC** (B4): the receive rule exists only as prose (`docs/architecture/multiprocess-sandbox-plan.md:570-572`). Owner: `[code]`.
4. **No PAC/`arm64e`, no memory tagging** (B1, B3): no `arm64e` in any build setting, and tagging needs a decision about jemalloc. Owner: `[code]`.
5. **No supply-chain gate and no fuzz targets** (B1, B7): the first automated defence an evaluator will ask for. Owner: `[code]`.
6. **Privacy defaults unmeasured** (§4, rows 1-4): third-party cookies and per-site partitioning are the two Apple names as ongoing conditions. Owner: `[measure]` then `[code]`.
7. **No released engine version, so no CVE page content** (B7 and `SECURITY-UPDATES.md` gap 1): we cannot yet say "fixed in engine X". Owner: `[code]` versioning, `[owner]` hosting.
8. **Nothing on the 30-day clock, and nobody on it** (all): the commitment is written in `VULNERABILITY-DISCLOSURE-POLICY.md`; there is no address, no rota, no runbook. Owner: `[owner]`.

## 7. How to keep this model alive

Re-read it when any of these changes, and put the answer in this file rather than in a commit message: a new
non-Rust crate reaches the content path (`REQUIREMENTS.md` §D5's commands re-run); a process boundary is added or
removed; the IPC message set grows; a new asset appears in the profile; Apple changes the requirements; or a report
arrives at the VDP address that shows a threat this model missed. Owner: `[code]`, as part of the release checklist.

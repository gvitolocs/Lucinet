# Draft answers for Apple's entitlement request

For the Web Browser Engine Entitlement (EU) request at
[developer.apple.com/contact/request/web-browser-engine/](https://developer.apple.com/contact/request/web-browser-engine/).

**Read this first.** Apple's request page redirects to a sign-in before showing the form (checked 2026-12-05: it
lands on `idmsa.apple.com`), so the exact field labels were not read for this pack — the research rule for
`docs/store/IOS-ENGINE-PLAN.md` was no sign-ins. What follows is organised by Apple's own published requirement list,
which the EU page tells us to "review the requirements below, then submit your request"
([alternative-browser-engines](https://developer.apple.com/support/alternative-browser-engines/)), plus the things the
pages say we must provide. Match each block to the field in front of you; where a label differs, the answer does not
change.

Two rules for the person sending it: **never send a number we have not measured**, and every `[OWNER: …]` blank must be
filled by the owner — the company's legal details appear in no repo, so nothing here guesses them. Anything marked
**[needs the lead's sign-off]** is a commitment the lead has not made yet.

## 1. Who is asking

| Field, as we expect it | Answer |
|---|---|
| Organisation / legal entity name | `[OWNER: company legal name]` |
| Country of establishment | `[OWNER: country of establishment]` — the addendum requires the entity be "established" in the European Union under Article 1(2) of Regulation (EU) 2022/1925 ([web_browser_engine.pdf](https://developer.apple.com/contact/request/download/web_browser_engine.pdf), LYL232) |
| Company registration number, D-U-N-S | `[OWNER: company registration number]`, `[OWNER: D-U-N-S number]` |
| Apple Developer Program team id | `[OWNER: Apple Developer team id]` — the organisation account, not a personal one (`OWNER-STEPS.md` step 1) |
| Contact name, work email | `[OWNER: contact name]`, `[OWNER: work email on the company domain]` |
| Websites where Apple can verify us | `[OWNER: company website]` |

## 2. Which entitlement, and for which app

| Field | Answer |
|---|---|
| Entitlement requested | **Web Browser Engine Entitlement**, `com.apple.developer.web-browser-engine.host`, for a **browser app** — not the Embedded Browser Engine Entitlement (`docs/store/IOS-ENGINE-PLAN.md:49-52`). |
| App name | `[OWNER: app name in the store]` (working name "LucinaNet EU") |
| Bundle identifier | `[OWNER: EU app bundle id]`. The existing rest-of-world app keeps `com.lucina.lucinanet` (`ios/LucinaNet/project.yml:34`). |
| Extension bundle ids | `[OWNER: …]` for the three extension targets: content, networking, rendering (`docs/store/IOS-ENGINE-PLAN.md:225-228`). |
| Default browser entitlement | **Yes, we also request it** (owner's decision, 2026-12-05, answering the plan's Q3). The host entitlement requires it, and it is a separate form: the Default browser entitlement request form at [developer.apple.com/contact/request/default-browser-entitlement/](https://developer.apple.com/contact/request/default-browser-entitlement/). |
| Distribution | EU only, iOS and iPadOS, as its own App Store record with availability set to Specific Countries or Regions (`OWNER-STEPS.md` step 7). |
| Rest of the world | A separate listing on the system WebKit engine, which is what ships today (`ios/LucinaNet/README.md:66-68`). No engine code in it. |

## 3. The engine, described as it is

> Draft text; shorten to whatever the field allows.

LucinaEngine is a browser engine in Rust: a fork of Servo with our own JavaScript engine (Brimstone), our own
software rasterizer and our own storage and network stack. Web content is processed entirely in Rust — HTML parsing,
CSS, layout, painting, JavaScript, image and font decoding, compression, and storage — and the C/C++ decoders that
Servo normally uses are gone from our dependency graph: no FreeType, no HarfBuzz, no OTS, no SQLite, no libzstd, no
zlib, no libwebp, no libjpeg-turbo, no openh264, no ffmpeg, no ICU4C, no aws-lc (`REQUIREMENTS.md` §D5 lists the
measurement, per library, with the command).

Three parts of the tree are not Rust and we name them rather than leave them to be found:
`swgl`, Mozilla's C++ software rasterizer, still compiles into the desktop build but is no longer the default path —
since 2026-11-11 the Rust rasterizer is, and the C++ is kept as the oracle it is checked against; the process
allocator is jemalloc (C); and a Mesa GLSL optimizer (C/C++) runs at build time on our own shader sources, never on
page data. Each has a work item in `REQUIREMENTS.md` §D5: keep as an oracle outside the shipped engine, prove, or
remove.

The app runs the engine in three extension processes — content, networking, rendering — over XPC, with
`applyRestrictedSandbox(revision:)` called by the content extension before it touches remote bytes.

## 4. Security conditions, answered

| Condition | Our answer |
|---|---|
| Secure development processes | `SECURE-DEVELOPMENT.md` in this pack describes the process as it actually runs: the diffgate merge gate, proofs of shipped code with Verus (a pinned version, and a check that refuses a proof of code that is not what ships), mutation testing of those proofs, differential tests against the C libraries we replaced, an `unsafe` audit of our largest unsafe concentration done by a different model family, and a release path that refuses to ship a build containing test doors. It also lists what we do not yet have — no CI workflow file, no supply-chain gate, no fuzz targets — with a work item each. We judged that the honest version reads better than the complete-sounding one. |
| Vulnerability disclosure policy | `[OWNER: public URL of the VDP page]`, text in `VULNERABILITY-DISCLOSURE-POLICY.md`. Acknowledgement within 3 working days, a verdict within 10, actively exploited issues fixed within 30 days, safe harbour, no bounty. |
| CVE-per-engine-version page | `[OWNER: public URL of the CVE page]`, template in `SECURITY-UPDATES.md`. It is empty today because no engine version has been released; the first row lands with the first release. |
| Memory-safe languages | §3 above, and `REQUIREMENTS.md` §D5 for the per-library evidence. |
| Latest mitigations, e.g. PAC | The engine builds for `arm64` today. An `arm64e` build with pointer authentication, and enabling hardware memory tagging, are open work items (`REQUIREMENTS.md` D6, D10). **[needs the lead's sign-off]** on any date offered for them. |
| Process separation, IPC validation | Three extension processes as described in §3, and our rule for the message path is that a decode error on a channel fed by a content process kills that process rather than panicking the receiver (`docs/architecture/multiprocess-sandbox-plan.md:570-572`). Today our own tree runs one process (`:171`); the extension architecture is what this entitlement lets us build. |
| TLS | TLS 1.2 and 1.3 only, through rustls with a Rust crypto provider; no deprecated version is enabled. |
| Root store | We use the system's: `SecTrust` via the Network framework / Security framework on iOS. **We therefore do not operate our own root program**, and no CA/Browser Forum participation or public CA policy applies to us. |
| Cleartext HTTP | Our `Info.plist` sets `NSAppTransportSecurity` → `NSAllowsArbitraryLoads` = true, because a browser must open the address a person types and much of the web still redirects from http. We would rather state it here than have it found in review. |
| Memory tagging | We intend to enable it. **[needs the lead's sign-off]**: it is a recommendation in the EU and a requirement in Japan, and our allocator is C. |

## 5. The functional bar — send this only with real numbers

Apple's numbers: 90% of Web Platform Tests, counted as a percentage of the highest number of subtests executed by any
browser on the wpt.fyi front page; 80% of Test262 on an iOS device, an iPadOS device or a Mac with Apple silicon; and
the same bar when JIT is unavailable, as under Lockdown Mode.

**What we can state today**, and what must be measured before it is sent:

| Suite | Number we hold | Where it was measured | What Apple asks for | Status |
|---|---|---|---|---|
| Test262 | 44,946 pass, 1,090 fail (97.6% of the tests that ran) | Linux x86-64 desktop build (`docs/js-jit-plan.md:117`) | on an iOS/iPadOS device or an Apple-silicon Mac | **not measured on the required platform yet** |
| Test262, JIT off | the same run — our JavaScript engine has no JIT at all today; the interpreter is the shipping configuration (`docs/js-jit-plan.md:40`) | Linux x86-64 | the same bar under Lockdown Mode | **not measured on a device**; the run to send is the Lockdown-mode one, with timeouts reported separately from failures |
| WPT | no percentage exists. What we have is a reftest runner for CSS/SVG/fonts/masking (`tests/wpt/run-reftests.sh:2-12`) | desktop Linux | 90% of the full suite, with the wpt.fyi denominator | **not measured yet** |

Draft wording for the free-text field, to be replaced with figures once the runs above exist:

> Our JavaScript engine passes 44,946 of the Test262 tests it runs (1,090 failing) on a Linux desktop build, measured
> 2026-11. We have not yet run either suite on iOS hardware or produced a full Web Platform Tests percentage, and we
> would rather say so than quote a number we cannot show you. The engine has no JIT: the interpreter is the shipping
> configuration, so our Test262 result is, today, also our Lockdown-Mode result. We will send the device runs and the
> WPT percentage with the first build, together with the harness and the raw results. `[needs the lead's sign-off]`
> before any date is offered.

## 6. Questions and statements to put in the free text

These are the ones the research left open; all of them cost one sentence each.

1. **TestFlight and the region check** (the plan's Q2, `docs/store/IOS-ENGINE-PLAN.md:190-192`): does the EU region
   check apply to TestFlight builds, and can an EU tester install an engine build on a device whose storefront is
   outside the EU? Our reading of the addendum is that the profile is licensed on "Authorized Test Units; Registered
   Devices" (§2.6(b)), which points at device registration rather than a public TestFlight link, but no page says so.
2. **The 15-day rule does not apply to us.** The requirement to name the engine and version with each submission, and
   to submit an update within fifteen calendar days of an engine change, sits under the **embedded** entitlement's
   Additional requirements (`docs/store/IOS-ENGINE-PLAN.md:130-134`). We are applying as a browser app under
   `com.apple.developer.web-browser-engine.host`, whose ongoing update duty is the actively-exploited fix commitment
   (30 days for the simplest classes). Please confirm that reading, so the wrong clock is not attached to this app.
3. **One listing, or per-region binaries.** We read availability as a property of the app record — "All Countries or
   Regions, Specific Countries or Regions" — so one record cannot carry an EU engine build and a rest-of-world WebKit
   build. We are therefore requesting the entitlement for a separate EU app. Confirm if Apple offers anything else.
4. **Japan is a later step**, not part of this request (the project's decision, answering the plan's Q8). If we come
   back for it, we understand it means a third app, iPhone only, with Memory Integrity Enforcement.
5. **State does not move between our two apps** without the person's explicit permission, and they have different
   bundle identifiers and separate stores (`REQUIREMENTS.md` E3).
6. **iOS 17.4 / iPadOS 18 minimum** for the engine build, and a universal binary if we ship iPad (`REQUIREMENTS.md`
   A3, G6).
7. A question we can only ask on a device: whether a Rust runtime is compatible with a locked-down content extension —
   no signal handlers, no new work queues, no `dup`, no shared dyld cache. We are treating it as a spike, not a
   assumption (`docs/store/IOS-ENGINE-PLAN.md:258-261`), and we will report the result.

## 7. Privacy conditions, answered

| Condition | Our answer |
|---|---|
| Third-party cookies blocked by default | **[needs the lead's sign-off]** — this is the intended default and it is not yet the implemented one; `REQUIREMENTS.md` E1 records that we have not even measured today's default. Do not send "yes" until the code and a test say so. |
| Storage partitioned per top-level site | Not yet. Origin-keyed today for cookies, localStorage, IndexedDB and the storage registry (`docs/rust-store.md:8-13`); the one partitioning-aware component is the JavaScript function cache, which we deliberately left opt-in because it is not partitioned yet (`crates/lucinanet-servo/src/engine.rs:2266-2268`). Work item in `REQUIREMENTS.md` E2. |
| No state sync without explicit permission | Agreed and designed for: two apps, two stores, no shared container (`REQUIREMENTS.md` E3). |
| No device identifiers to sites | We request no identifier: nothing in the app reads `advertisingIdentifier`, and a browser app cannot (`REQUIREMENTS.md` E4). |
| App Privacy Report labelling | **[needs the lead's sign-off]** — our networking extension will issue its requests through the labelled APIs; not implemented, because the engine has never run on iOS. |
| Privacy manifest | `ios/LucinaNet/PrivacyInfo.xcprivacy`: `NSPrivacyTracking` false (`:7`), no declared collected data or tracking domains (`:8-11`), three required-reason API entries (`:13-44`); the bundle is checked at build time by `ios/LucinaNet/scripts/check-app-bundle.sh:25-36`. |
| Default-browser forbidden keys | The app declares `NSCameraUsageDescription`, `NSMicrophoneUsageDescription` and `NSLocationWhenInUseUsageDescription` (`ios/LucinaNet/Info.plist:24`, `:26`, `:28`). **None of these is a key the default-browser requirements forbid** — the forbidden set is photo-library read, always-on location, HomeKit, health share/update and background Bluetooth ([preparing-your-app-to-be-the-default-browser](https://developer.apple.com/documentation/xcode/preparing-your-app-to-be-the-default-browser)); ours is the when-in-use location key. What we do not have yet is the positive requirement: `CFBundleURLTypes` declaring http and https (`Info.plist` has no URL types at all) — `REQUIREMENTS.md` B2. |

## 8. Before it is sent

| Check | Who |
|---|---|
| Every `[OWNER: …]` filled, and the company's EU establishment confirmed against DMA Article 1(2) | `[owner]` |
| §5's three rows replaced with numbers from a device run, or the draft sentence left as it is | `[measure]` |
| Every **[needs the lead's sign-off]** either approved or cut | `[code]` lead |
| The two security URLs live, public, no sign-in, and carrying the contact address that will actually be read | `[owner]` |
| Nothing promised that `REQUIREMENTS.md` does not trace to a file, a command or a number | the lead, once more, last |

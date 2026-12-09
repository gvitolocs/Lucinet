# Can LucinaNet ship its own engine on iPhone? (CO-R262, CO-C137)

Read-only research, 2026-12-05. Nothing in `ios/`, `crates/` or the build changed.

Answered from Apple's own pages, all read 2026-12-05: the alternative-browser-engine support pages for the
EU and Japan, the App Review Guidelines, the BrowserEngineKit and BrowserEngineCore documentation, the
entitlement pages, the required-device-capabilities page, App Store Connect Help, and the two public
entitlement-addendum PDFs Apple links from those pages. No sign-ins, no account data. Where Apple has no
page the line is marked **inference** and says what it rests on. Quotes are Apple's own words, each under
15 words.

Today in this repo: the iPhone app's engine is Apple's WKWebView (`ios/LucinaNet/Sources/BrowserTab.swift:17`),
1,909 lines of Swift in `ios/LucinaNet/Sources/`, deployment target iOS 17.0
(`ios/LucinaNet/project.yml:15`).

## The short answer

Apple allows a non-WebKit engine on iPhone in two regions only: the European Union and Japan. It is not an
entitlement you can add — Apple hands out an **entitlement profile** after a written request and after you
accept a signed addendum. A dedicated browser app gets JIT and multiple processes; an in-app-browsing app
gets neither: of the embedded engine Apple says "It can't include any web browser extensions or use
just-in-time (JIT) compilation"
([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)).
The engine build must be sold **only** in that region, so the rest of the world needs a
separate app on WebKit. Both are consistent with the owner's rule: LucinaEngine in Rust everywhere it is
allowed, WebKit where it is not, and Swift only in the small places Apple forces.

## 1. Regions, the entitlement, and its conditions

### 1.1 Which regions

| Region | Devices | Minimum OS | Apple's words | Source (read 2026-12-05) |
|---|---|---|---|---|
| European Union | iPhone and iPad | iOS 17.4, iPadOS 18 | "available to EU users on devices running a minimum of iOS 17.4" | [support/alternative-browser-engines](https://developer.apple.com/support/alternative-browser-engines/) |
| Japan | iPhone only | iOS 26.2 | "In iOS 26.2 and later, browser engines other than WebKit can be used" | [support/alternative-browser-engines-jp](https://developer.apple.com/support/alternative-browser-engines-jp) |

Everywhere else WebKit stays mandatory: "Apps that browse the web must use the appropriate WebKit framework"
and "You may apply for an entitlement to use an alternative web browser engine" —
[App Review Guidelines 2.5.6](https://developer.apple.com/app-store/review/guidelines/). Apple's two
entitlement pages list only the EU and Japan as request routes
([host entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.host)),
and no Apple page names the UK, the US or any other region.

### 1.2 The two entitlements and their exact names

Two different entitlements, for two different kinds of app
([support/alternative-browser-engines](https://developer.apple.com/support/alternative-browser-engines/)):

| What you are | Entitlement | Key |
|---|---|---|
| A browser app (LucinaNet) | Web Browser Engine Entitlement | `com.apple.developer.web-browser-engine.host` |
| Any other app doing in-app browsing | Embedded Browser Engine Entitlement | `com.apple.developer.embedded-web-browser-engine` |

The host entitlement is "An entitlement that enables your browser app to implement an alternative browser
engine", added "to your browser app's code signature" and it "includes separating tasks such as rendering,
network traffic, and web content"
([entitlement page](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.host),
availability "iOS: 17.4.0 -", "iPadOS: 17.4.0 -").

Each extension carries its own key, all set to `true`
([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)):

| Key | Goes on | Apple's words |
|---|---|---|
| `com.apple.developer.web-browser-engine.rendering` | rendering extension | "the ability to render web content" |
| `com.apple.developer.web-browser-engine.networking` | networking extension | "the ability to use the network" |
| `com.apple.developer.web-browser-engine.webcontent` | content extension | "the ability to manage web content" |
| `com.apple.security.cs.allow-jit` + `com.apple.developer.kernel.extended-virtual-addressing` | content extension only | "To allow JIT compilation of website scripts" |
| `com.apple.developer.memory.transfer_accept` / `.transfer_send` | content / rendering | "To transfer memory attribution between extensions" |
| `com.apple.developer.web-browser-engine.restrict.notifyd` | content extension, optional | "restricts access to system notifications" |
| `com.apple.security.hardened-process.checked-allocations` | required in Japan | "required to enable hardware memory tagging" |
| `com.apple.developer.web-browser` | the app | "whether the app can act as the user's default web browser" |

There is **no** key called `com.apple.developer.web-browser-engine.jit`; that path returns 404 on
developer.apple.com (checked 2026-12-05). JIT is `com.apple.security.cs.allow-jit` plus
extended-virtual-addressing, and Apple restricts it: "You can't give this entitlement to your browser app,
rendering extension, or networking extension."

Requests go through Apple's forms, not App Store Connect: "review the requirements below, then submit your
request" ([EU page](https://developer.apple.com/support/alternative-browser-engines/)), for the host
entitlement at `/contact/request/web-browser-engine/`.

### 1.3 Conditions

**Distribution scope.** The app must "Be distributed solely on iOS and/or iPadOS in the European Union"
(EU page; same words in §2.2 of the addendum), and in Japan "Be distributed solely on iOS in Japan". Both
add the escape clause "except for any other jurisdiction or Apple platform expressly permitted by Apple".
The EU addendum also gates *who* may ask: "You must be 'established' in the European Union" under Article
1(2) of Regulation (EU) 2022/1925 — the DMA definition, so a non-EU company cannot sign it
([web_browser_engine.pdf](https://developer.apple.com/contact/request/download/web_browser_engine.pdf),
LYL232, dated 2025-12-17, read 2026-12-05).

**It must be a real browser and the default-browser app.** The host entitlement requires you to "Have the
default web browser entitlement" (EU page), i.e. `com.apple.developer.web-browser`, requested separately
([preparing-your-app-to-be-the-default-browser](https://developer.apple.com/documentation/xcode/preparing-your-app-to-be-the-default-browser)),
which in turn requires that "Your app must specify the HTTP and HTTPS schemes in its `Info.plist` file".
The embedded entitlement requires the opposite: "Not have the default browser entitlement".

**Functional bar, measured on public suites** (EU page and Japan page, identical numbers):

- "90% of Web Platform Tests", counted "as a percentage of the highest number of subtests executed" by any
  browser on the wpt.fyi front page, "on an operating system that the test suite is compatible with";
- "80% of Test262 on an iOS device, iPadOS device, or Mac with Apple silicon";
- and "Meet the above test suite requirement" even when JIT is unavailable, "if Lockdown Mode is enabled by
  the user".

**Security, ongoing** (EU page; §2.3 and §3.1 of the addendum):

- "Commit to secure development processes" including supply-chain monitoring and threat modelling;
- "Provide a URL to a published vulnerability disclosure policy";
- fix what is exploited "e.g., 30 days for the simplest classes of vulnerabilities being actively exploited";
- "Provide a URL to a publicly available webpage" listing which CVEs are fixed in which engine version;
- "Use memory-safe programming languages" — "at a minimum for all code that processes web content";
- "Adopt the latest security mitigations (for example, Pointer Authentication Codes)";
- "Use process separation to limit the effects of exploitation" and validate IPC;
- TLS: "TLS 1.2 and 1.3" are the versions "that have not been deprecated"; a non-SDK root store needs a
  public policy and CA/Browser Forum participation;
- Japan adds, in §3.1 of its addendum, "Memory Integrity Enforcement (MIE)" for allocators in content,
  network and rendering extensions
  ([web_browser_engine_jp.pdf](https://developer.apple.com/contact/request/download/web_browser_engine_jp.pdf),
  LYL234, dated 2025-12-17) — in Xcode that is the Enhanced Security capability, "Enable Hardware Memory
  Tagging" ([checked-allocations](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.hardened-process.checked-allocations)).
  In the EU it is only recommended: Apple "strongly recommends that browser apps enable memory tagging".

**Privacy, ongoing** (EU page, §3.2 of the addendum): "Block cross-site cookies (i.e., third-party cookies)
by default"; "Partition any storage or state observable by websites per top level website"; no state sync
"unless the user has explicitly given permission"; no device identifiers to sites without consent; and
"Label network connections using the APIs provided to generate an App Privacy Report".

**Update obligations.** For a browser app there is no fixed clock: the duty is the 30-day exploit-fix
commitment above, and Apple may "modify, remove, or reissue" the APIs at will, at your cost (§5.1). For an
*embedded* engine the clock is explicit: "You must submit with each binary submission the name and version"
of the engine, and after an engine change you must "submit an update to your app with that new version"
within fifteen calendar days (EU page, Additional requirements).

**Separate binary or app.** Apple's wording is about the *app*, not the binary: the profile "may only be
used with Applications solely distributed within the EU" on devices running iOS 17.4 or later (§2.4).
The profile is tied to the one app you asked for — you may use it "only with the Alternative Web Browser
Engine App (EU)" you requested (§2.5) — and for a non-browser app that adds browser entitlements, "App Store Connect won't
accept your app"
([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)).

**What the app must do outside the EU, and on the way out.** Nothing may ship the engine outside the
region: it is the same "distributed solely" clause, and the profile is licensed only "on Authorized Test
Units; Registered Devices" (§2.6(b)). Building is allowed from anywhere — engine development "can occur
anywhere in the world" — but installs are region-checked: an
embedded third-party engine "can only install on devices in the European Union"
([engine-association](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.embedded-web-browser-engine.engine-association)),
and device support "varies by region": "European Union: Alternative browser engines support iPhone and iPad",
"Japan: Alternative browser engines support iPhone". If LucinaNet ever drops the engine, §5.4 applies:
"removing Your Entitlement Profile and the use of the Alternative Web Browser Engine APIs" in an update
before the term ends. Apple may also "block updates of, hide, or remove" the app if we fall out of
compliance (§2.9).

## 2. One listing, or two?

**Two apps. Apple has no page that says this in one sentence; it follows from three that do** (so this
section is partly **inference**, marked per line).

- The engine app must be "distributed solely on iOS and/or iPadOS in the European Union" (EU page, §2.2 of
  the addendum). A listing that is also on sale in the US or the UK is not distributed solely in the EU.
- Availability in App Store Connect is a property of the app record, chosen as "All Countries or Regions,
  Specific Countries or Regions" — not a per-territory choice of binary
  ([manage availability](https://developer.apple.com/help/app-store-connect/manage-your-apps-availability/manage-availability-for-your-app-on-the-app-store/),
  read 2026-12-05). **Inference:** one record therefore carries one build, so an EU engine build and a
  rest-of-world WebKit build cannot be the same listing. No Apple page describes per-region binaries.
- The profile is per app and per region (§2.5 above), and the EU and Japan clauses each carve out only
  "any other jurisdiction or Apple platform expressly permitted by Apple" — a permission to ask for, not a
  general right. **Inference:** a third region means a third app or an express permission.
- Storefronts are what a customer sees: "A customer's Apple Account country or region setting determines the
  App Store country or region where they can purchase apps" (availability page). So an EU traveller's
  account buys the EU app; a US account cannot reach it at all.

Practical shape: `LucinaNet` (world, WebKit, all regions) and `LucinaNet EU` (LucinaEngine, EU regions only),
different bundle IDs, and the state between them must not sync "unless the user has explicitly given
permission" (EU page, privacy). That last line is a product decision we have to build, not assume.

**TestFlight.** Apple's pages say nothing about TestFlight and the browser-engine region gate, so treat
what follows as the documented parts plus one open question.

- Beta builds belong in TestFlight, not the App Store: "Demos, betas, and trial versions of your app don't
  belong on the App Store" ([Guidelines 2.2](https://developer.apple.com/app-store/review/guidelines/)).
- Testers get builds by "Email" or by "Public links" ([TestFlight](https://developer.apple.com/testflight/));
  you can "set criteria, such as device type and OS version" for a public link, and a tester may install on
  "up to 30 devices". No country or storefront criterion is offered — **inference** from that page's list.
- TestFlight is not the licensed route for engine testing. The addendum licenses the profile "to Your
  Authorized Developers for testing and developing" (§2.6(a)) and Apple first issues it "solely for testing
  and development purposes" (§2.8), on "Authorized Test Units; Registered Devices" (§2.6(b)). **Inference:**
  that is device registration, not a public TestFlight link.
- **Open question for Apple:** does an EU TestFlight build with the engine entitlement install on a device
  whose storefront is outside the EU, and does the region check apply to TestFlight builds at all? No Apple
  page answers this. Ask on the request form before we promise EU testers a build.

## 3. Technical limits of a third-party engine, and how much Swift that means

### 3.1 JIT

JIT is allowed, in the content extension only, and it is not a free switch:

- Apple grants "access to technologies within the system" that "include just-in-time compilation,
  multiprocess support, and more" (EU page).
- The entitlements are `com.apple.security.cs.allow-jit` and
  `com.apple.developer.kernel.extended-virtual-addressing`, content extension only, never the app or the
  other two extensions ([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)).
- Memory is W^X by hardware: "either writable, or executable, but not simultaneously both (W^X)"
  ([protecting-code-compiled-just-in-time](https://developer.apple.com/documentation/BrowserEngineKit/protecting-code-compiled-just-in-time)).
  The compiler must flip it itself, through the C calls `be_memory_inline_jit_restrict_rwx_to_rw_with_witness()`
  and `..._to_rx_with_witness()` in BrowserEngineCore
  ([BrowserEngineCore](https://developer.apple.com/documentation/BrowserEngineCore)).
- Those calls "must be inlined into the critical section", and Swift's `@inlinable` "isn't suitable" for it.
- Pointers that steer control flow must be PAC-signed, and the JIT "needs to emit `arm64e` code"; the toggle
  functions "don't use PAC" on `arm64`-only devices.
- Loop counters and values held across the toggle must live "in registers, or in heap memory" accessed by
  PAC-protected pointers, not on the stack; Apple tells us to disassemble the binary to check
  (`xcrun llvm-objdump --disassemble-symbols=...`).
- The simulator cannot be used for this: "The iPhone Simulator doesn't run `arm64e` code."
- The engine must still pass WPT and Test262 with JIT off, i.e. under Lockdown Mode.

For LucinaEngine this is real work on Brimstone's code generator, not a flag: an explicit W^X toggle in the
critical section, PAC-signed pointers, register- or heap-only live state across the toggle, and a
interpreter/baseline path good enough to pass 80% of Test262 with JIT disabled.

### 3.2 Processes

The engine is not one library in one process. Apple requires "a browser app and a collection of extensions",
with "a separate target ... for each of the three kinds of extension" and extension point identifiers
`com.apple.web-browser-engine.content`, `.rendering`, `.networking`
([creating-browser-extensions-in-xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode)).

- "The system runs your app and each of its extensions in separate processes", each with "their own
  sandboxed access to system resources"
  ([designing-your-browser-architecture](https://developer.apple.com/documentation/BrowserEngineKit/designing-your-browser-architecture)).
- Content: "Create as many content extensions as your app needs" — one per tab, or per document and iframe.
- Networking: "Your browser can create one instance of a networking extension", using "URLSession or socket APIs".
- Rendering: "Your browser can create one instance of a rendering extension, which uses Metal".
- GPU memory is capped: the system "maintains a low level for the maximum memory that the rendering extension
  may allocate", lifted by attributing memory to the content extension through `task_create_identity_token`
  and `IOSurfaceSetOwnershipIdentity` ([attributing-memory](https://developer.apple.com/documentation/BrowserEngineKit/attributing-memory-to-a-content-extension)).
- The host owns the process graph: "You need to include the code to launch each extension" in the app, and
  "one extension can't load another extension"
  ([managing-the-browser-extension-lifecycle](https://developer.apple.com/documentation/BrowserEngineKit/managing-the-browser-extension-lifecycle)).
- IPC is XPC: "Communicate between your app and its extensions ... using XPC", and "It is recommended that
  you use this API for browser apps and their extensions"
  ([using-xpc](https://developer.apple.com/documentation/BrowserEngineKit/using-xpc-to-communicate-with-browser-extensions));
  "Don't call `xpc_main(_:)` from a browser extension".
- Files reach an extension only as a bookmark made by the app and resolved by the extension, valid for that
  process's life ([accessing-files](https://developer.apple.com/documentation/BrowserEngineKit/accessing-files-in-browser-extensions)).
- Before touching remote bytes the content extension must lock itself down with `applyRestrictedSandbox(revision:)`:
  "Once your web content extension is locked down, it's unable to" "Create new processes", "Create new work
  queues", "Change its working directory", "Duplicate file descriptors", "Write to file descriptors",
  "Install POSIX signal handlers", "Access shared dyld caches", among others
  ([limiting-resource-access](https://developer.apple.com/documentation/BrowserEngineKit/limiting-resource-access-in-content-extensions)).
  Apple's instruction: design the extension "so that it doesn't need to do any of the above".
- The app itself is sandbox-restricted as a browser: "A browser app has a restricted app sandbox", it
  "can't get the" `advertisingIdentifier`, and "can't detect the presence of other apps" with
  `canOpenURL(_:)`.

The signal-handler and dyld-cache lines are the ones to test first with a Rust core. The Rust half of this
is our own knowledge of `std`, not an Apple statement: Rust's runtime installs signal handlers and an
alternate signal stack to report stack overflow, so a Rust binary in a content extension must be proven to
work after `applyRestrictedSandbox`. **Needs a spike on a device, not a memo.**

### 3.3 What must stay in Swift or Objective-C

Small, but it is not zero, and it is not optional:

- The extension's entry point must be Swift. `WebContentExtension` is a Swift protocol
  (`protocol WebContentExtension : RestrictedSandboxAppliable, AppExtension`) and Apple says to "annotate the
  conforming object with `@main`" so it "is the entry point for your extension"
  ([WebContentExtension](https://developer.apple.com/documentation/BrowserEngineKit/WebContentExtension)).
  Same for `NetworkingExtension` and `RenderingExtension`. A Rust crate cannot conform to a Swift protocol,
  so each of the three extensions needs a thin Swift shell that conforms, receives
  `handle(xpcConnection:)` and calls into Rust.
- The host side has Objective-C forms too: `BEExtensionProcess : NSObjectProtocol`, `BEWebContentProcess`,
  `BENetworkingProcess`, `BERenderingProcess`, `BEProcessCapability`, `BEMediaEnvironment`,
  `BEDownloadMonitor` ([extension-lifecycle](https://developer.apple.com/documentation/BrowserEngineKit/extension-lifecycle)),
  so the app can drive processes from Swift or through objc2 from Rust.
- The UI is Apple's, not ours: "Use SwiftUI or UIKit to display user interface and handle input", and if the
  engine lays out its own text, "your browser app needs to adopt `UITextInput` and `BETextInput`".
- Input, scrolling, drag, menus and accessibility are BrowserEngineKit UIKit types to be subclassed or
  delegated in Swift: `BEScrollView`, `BEDragInteraction`, `BEContextMenuConfiguration`,
  `BETextInteraction`, `BEAccessibilityRemoteElement`
  ([BrowserEngineKit](https://developer.apple.com/documentation/BrowserEngineKit)).
- Downloads need `BEDownloadMonitor` and a `Progress` object in the networking extension
  ([downloading-files](https://developer.apple.com/documentation/BrowserEngineKit/downloading-files-in-a-web-browser)).
- The W^X and kqueue helpers are plain C (`be_kevent`, `be_memory_inline_jit_*`), so Rust calls them directly.
- The app delegate, `Info.plist` extension attributes, `UIRequiredDeviceCapabilities` with
  `web-browser-engine`, and the `arm64e` build settings are Xcode/plist work, no language involved.

So the honest count for "very necessary" Swift: three extension shells, the UIKit/SwiftUI chrome we already
have (1,909 lines today, of which the WebKit-specific parts are `BrowserTab.swift`, `BrowserView.swift` and
the `WKWebViewConfiguration` in `BrowserModel.swift`), the text-input and scroll/drag/menu/adaptation glue a
Rust engine must now supply itself, and the download monitor. Everything else — parse, layout, paint, JS,
network stack, storage — stays Rust, and Apple's own security rule pushes that way: "Use memory-safe
programming languages" for "all code that processes web content".

## 4. iPadOS

Same rules, wider device support, one extra build wrinkle.

- iPad is in scope in the EU: "European Union: Alternative browser engines support iPhone and iPad", and the
  EU page covers "iOS and iPadOS". The entitlement pages list "iPadOS: 17.4.0 -"; BrowserEngineKit and
  BrowserEngineCore list "iPadOS: 18.0 -"
  ([BrowserEngineKit](https://developer.apple.com/documentation/browserenginekit)).
- The device-capabilities note is explicit: "Requires iPhone running a minimum of iOS 17.4, or iPad running a
  minimum of iPadOS 18" in the EU ([required-device-capabilities](https://developer.apple.com/support/required-device-capabilities/)).
- Japan is iPhone-only: "Japan: Alternative browser engines support iPhone", and the app must be "distributed
  solely on iOS in Japan" — iPadOS is not mentioned in either clause.
- Many iPads that support the engine do not advertise `arm64e`. Counted in Apple's own capability table on
  2026-12-05: all 33 iPhone entries that list `web-browser-engine` also list `arm64e`, and none of the 84
  iPad entries that list it do. So on iPad we must ship a universal binary — "Build your browser app as a
  universal binary" — "to target iPad models that support alternative browser engines and don't support
  `arm64e` instructions". On those devices the toggles "don't use PAC", so the JIT's pointer protection
  degrades and the mitigation burden shifts into our own code.
- `UIRequiredDeviceCapabilities` is what keeps the engine build off old hardware: add `web-browser-engine`
  so people download the app only "on devices that support browser apps with alternative browser engines",
  plus `arm64e` if we ship only that slice.

Nothing in Apple's pages makes iPad harder in principle; it is harder in the build matrix.

## 5. Recommendation

- **EU build: LucinaEngine, yes, if we can sign for it.** Take the Web Browser Engine Entitlement
  (`com.apple.developer.web-browser-engine.host`) plus the default-browser entitlement, as a separate
  EU-only app. The price: an EU-established contracting entity, 90% WPT and 80% Test262 with and without
  JIT, a public VDP and CVE page, a 30-day exploit-fix commitment, third-party-cookie blocking and
  per-site storage partitioning, memory tagging, PAC, `arm64e`, three extensions with a Rust core behind
  Swift shells, and an inlined W^X toggle inside Brimstone's JIT.
- **Rest of the world: WebKit, kept as small as possible in Swift.** Guideline 2.5.6 leaves no choice. Cut
  the WebKit surface to one seam — the `WKWebView` in `BrowserTab.swift` behind the same Rust decisions the
  EU app uses — so the engine swap is a build target, not a rewrite, and so Japan (iPhone, iOS 26.2, MIE)
  becomes a third listing rather than a fourth codebase.

### Open questions for the lead

1. Are we "established in the European Union" under Article 1(2) of Regulation (EU) 2022/1925? If not, the
   EU addendum is unsignable and the whole EU branch closes until we find a contracting route.
2. Does Apple's region check apply to TestFlight builds, and can EU testers install an engine build on a
   non-EU storefront device? No Apple page; ask on the entitlement request form.
3. Do we want the default-browser entitlement at all? The host entitlement requires it, and it forbids
   several `NS*UsageDescription` keys (photo library read, always-on location, HomeKit, health, background
   Bluetooth) — check which LucinaNet features today depend on them.
4. Can a Rust `std` runtime live inside a locked-down content extension — no signal handlers, no new
   processes or work queues, no `dup`, no dyld-cache access? Needs a spike on a real device before any
   commitment.
5. Does Brimstone's JIT survive the W^X rules (inlined toggle, PAC-issued code, no stack-held live state),
   and what does it score on Test262 with JIT disabled? Our `docs/js-jit-plan.md` work predates these rules.
6. Does our own root/TLS path stay on the iOS SDK ("Network framework and/or SecTrust"), or do we take on a
   public CA policy and CA/Browser Forum participation? The first is cheaper and Apple recommends it.
7. Two listings means two review tracks and two update streams. Who owns the rule that state must not sync
   between them without explicit user permission, and what does the migration UX look like?
8. Is Japan worth a third app — iPhone only, iOS 26.2, MIE required — or do we treat it as a later step?

## Sources, all read 2026-12-05

Apple, primary:

- [Using alternative browser engines in the European Union](https://developer.apple.com/support/alternative-browser-engines/)
- [Using alternative browser engines in Japan](https://developer.apple.com/support/alternative-browser-engines-jp)
- [App Review Guidelines](https://developer.apple.com/app-store/review/guidelines/) (2.2, 2.5.6)
- [BrowserEngineKit](https://developer.apple.com/documentation/browserenginekit) and its articles:
  [designing your browser architecture](https://developer.apple.com/documentation/BrowserEngineKit/designing-your-browser-architecture),
  [creating browser extensions in Xcode](https://developer.apple.com/documentation/BrowserEngineKit/creating-browser-extensions-in-xcode),
  [managing the browser extension life cycle](https://developer.apple.com/documentation/BrowserEngineKit/managing-the-browser-extension-lifecycle),
  [protecting code compiled just in time](https://developer.apple.com/documentation/BrowserEngineKit/protecting-code-compiled-just-in-time),
  [using XPC](https://developer.apple.com/documentation/BrowserEngineKit/using-xpc-to-communicate-with-browser-extensions),
  [limiting resource access](https://developer.apple.com/documentation/BrowserEngineKit/limiting-resource-access-in-content-extensions),
  [accessing files](https://developer.apple.com/documentation/BrowserEngineKit/accessing-files-in-browser-extensions),
  [attributing memory](https://developer.apple.com/documentation/BrowserEngineKit/attributing-memory-to-a-content-extension),
  [downloading files](https://developer.apple.com/documentation/BrowserEngineKit/downloading-files-in-a-web-browser),
  [WebContentExtension](https://developer.apple.com/documentation/BrowserEngineKit/WebContentExtension)
- [BrowserEngineCore](https://developer.apple.com/documentation/BrowserEngineCore)
- Entitlements: [web-browser-engine.host](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.host),
  [.rendering](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.rendering),
  [.networking](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.networking),
  [.webcontent](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.webcontent),
  [.restrict.notifyd](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser-engine.restrict.notifyd),
  [embedded-web-browser-engine](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.embedded-web-browser-engine),
  [engine-association](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.embedded-web-browser-engine.engine-association),
  [com.apple.developer.web-browser](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.web-browser),
  [hardened-process.checked-allocations](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.hardened-process.checked-allocations)
- [Preparing your app to be the default web browser](https://developer.apple.com/documentation/xcode/preparing-your-app-to-be-the-default-browser)
- [Required Device Capabilities](https://developer.apple.com/support/required-device-capabilities/)
- [Manage availability for your app on the App Store](https://developer.apple.com/help/app-store-connect/manage-your-apps-availability/manage-availability-for-your-app-on-the-app-store/)
- [TestFlight](https://developer.apple.com/testflight/)
- Contract text: [Web Browser Engine Entitlement Addendum for Apps in the EU](https://developer.apple.com/contact/request/download/web_browser_engine.pdf)
  (LYL232, 2025-12-17), [for Apps in Japan](https://developer.apple.com/contact/request/download/web_browser_engine_jp.pdf)
  (LYL234, 2025-12-17), and the embedded variants linked from the two support pages.

Non-Apple, and only where Apple has no page: none. Every claim above is from an Apple page or an Apple
contract PDF. The lines marked **inference** are my reading of those pages, with the pages named.

Repo facts (not Apple): `ios/LucinaNet/Sources/BrowserTab.swift:17` (WKWebView), 1,909 lines of Swift in
`ios/LucinaNet/Sources/`, `ios/LucinaNet/project.yml:15` (iOS 17.0 target).

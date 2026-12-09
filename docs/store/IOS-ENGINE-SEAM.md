# The iPhone app's WebKit behind one seam, and a second (EU) app target (CO-R266, CO-C140)

Two iPhone apps from one code base, as the owner decided on 2026-12-05: the rest of the world on Apple's
WebKit (App Review Guideline 2.5.6 leaves no choice there), and an EU-only app on LucinaEngine under Apple's
Web Browser Engine Entitlement. `docs/store/IOS-ENGINE-PLAN.md` §3.3 counts the Swift that is really
necessary and §5 asks for this change: "Cut the WebKit surface to one seam ... so the engine swap is a build
target, not a rewrite."

This change does the seam and the second target. Round 1 touched no Rust; round 2 moved four decisions out of
Swift and into `crates/lucinanet-ios`, with tests (§8), because the review measured that the seam had made the
Swift side bigger.

## 0. Result at a glance

| | Before | After |
|---|---|---|
| Files naming WebKit in `Sources/*.swift` | 4 — `BrowserTab`, `BrowserModel`, `BrowserView`, `Sheets` | `BrowserTab.swift` alone (the gate in §2) |
| WebKit named in another file | 12 sites: the configuration, the data store, the message handler, `webView` reach-through | 0 |
| Swift that touches a `lucinanet_ios_*` symbol | 1 file, `RustBridge.swift` | unchanged: that one file, 12 calls where it was 10 |
| Decisions the Swift makes | 6: the bar's collapse rule, which failed loads stay silent, the history row's label, the VPN pill's label, the refusal's wording, the clock's colour | 2: the refusal's wording and the clock's colour. The other four went to Rust this round (§8); the seam itself added none |
| Swift lines | 1,896 | **1,893** (§4) |
| Swift code lines (comment and blank excluded) | 1,589 | 1,637 — +48: 41 seam declarations plus the adapter they need (§4) |
| Second app target | none | `LucinaNet EU`: same sources, `com.lucina.lucinanet.eu`, `LUCINA_ENGINE_EU`, `LucinaNet-EU.entitlements` (§5) |
| `tools/native-budget` on this branch | absent, and no `// native:` markers in any Swift file | gate does not apply (§6) |
| New Swift file | — | none. One new non-Swift file: the EU entitlements plist |

## 1. Inventory: every WebKit use in `ios/LucinaNet/Sources`, before the change

Counted from `Sources/*.swift` at the merge base (`9ea913f`). The last column is where it goes.

### Sources/BrowserTab.swift — `import WebKit` at :7

| Line | Use | Kind | Goes to |
|---|---|---|---|
| 17 | `let webView: WKWebView` | the web view itself, published to nobody | `WebKitEngine` |
| 43 | `private var observations: [NSKeyValueObservation]` | KVO tokens | `WebKitEngine` |
| 56 | `init(owner:configuration:isPrivate:)` takes `WKWebViewConfiguration` | configuration hand-off | `EngineSession` |
| 60-62 | `WKUserContentController`, set on the configuration | icon script carrier | `WebKitEngine` |
| 61 | `WKUserScript(source: IconScript.source, injectionTime: .atDocumentEnd, forMainFrameOnly: true)` | injected JS | `WebKitEngine` |
| 63 | `WKWebView(frame: .zero, configuration:)` | construction | `WebKitEngine` |
| 66-69 | `navigationDelegate`, `uiDelegate`, `allowsBackForwardNavigationGestures`, `isFindInteractionEnabled` | wiring | `WebKitEngine` |
| 75 | `webView.observe(\.url)` | KVO | `WebKitEngine`, reported as `WebEngineEvent.url` |
| 85 | `webView.observe(\.title)` | KVO | `WebEngineEvent.title` |
| 89, 93 | `webView.observe(\.canGoBack)`, `(\.canGoForward)` | KVO | `WebEngineEvent.history` |
| 97 | `webView.observe(\.isLoading)` | KVO | `WebEngineEvent.loading` |
| 101 | `webView.scrollView.observe(\.contentOffset)` (with `adjustedContentInset`, `isDragging`, `isDecelerating`, `contentSize`, `bounds`) | KVO on the engine's scroll view | `webEngine(_:didScrollTo:byHand:atEnd:)` |
| 109 | `webView.observe(\.estimatedProgress)` | KVO | `WebEngineEvent.progress` |
| 118 | notice wording names WebKit | text | reworded (see §3.6) |
| 121 | `webView.load(URLRequest(url:))` | operation | `WebEngine.load(_:)` |
| 146-151 | `webView.window`, `WKSnapshotConfiguration` (`rect`, `snapshotWidth`), `takeSnapshot` for the top strip | off-screen guard + snapshot | `WebEngine.snapshot(width:top:)` |
| 174-177 | `goBack`, `goForward`, `reload`, `stopLoading` | operations | `goBack`/`goForward`/`reload`/`stop` |
| 182-188 | `webView.window`, `WKSnapshotConfiguration(snapshotWidth: 420)`, `takeSnapshot` for the tab grid | snapshot | `snapshot(width:top:)` |
| 203 | `webView.findInteraction?.presentFindNavigator(showingReplace: false)` | find in page | `presentFind()` |
| 207 | `webView.configuration.userContentController.removeScriptMessageHandler(forName:)` | teardown | `teardown()` |
| 210-212 | `stopLoading`, `navigationDelegate = nil`, `uiDelegate = nil` | teardown | `teardown()` |
| 216-236 | `extension BrowserTab: WKNavigationDelegate` — `didCommit` (217), `didFinish` (222, reads `webView.url`, `webView.title`), `didFail` (230), `didFailProvisionalNavigation` (234), error filter at 241 (`NSURLErrorCancelled`, code 102) | navigation hooks | `WebKitEngine` as delegate, reported as `WebEngineEvent.committed`, `.arrived`, `.failed`, with the code judged in Rust (§8) |
| 246-262 | `extension BrowserTab: WKUIDelegate` — `createWebViewWith` (248, `WKWebViewConfiguration`, `WKNavigationAction`, `WKWindowFeatures`, returns `WKWebView?`), `runJavaScriptAlertPanelWithMessage` (252), `runJavaScriptConfirmPanelWithMessage` (256), `runJavaScriptTextInputPanelWithPrompt` (260), each with `WKFrameInfo` (`frame.request.url`) | UI hooks | `webEngine(_:didOpen:)` and `webEngine(_:asked:origin:field:cancellable:)` |
| 298-307 | `IconMessageHandler: NSObject, WKScriptMessageHandler`, `userContentController(_:didReceive:)` with `WKUserContentController`/`WKScriptMessage`, `message.body` | the icon bridge | `WebKitEngine`'s handler, reported as `didReceiveIconMessage` |

### Sources/BrowserModel.swift — `import WebKit` at :7

| Line | Use | Goes to |
|---|---|---|
| 35 | `private var privateStore: WKWebsiteDataStore?` — one non-persistent store for every private tab | `EngineSession` (fileprivate store) |
| 41-43 | `WKWebViewConfiguration()`, `websiteDataStore = .default()`, `allowsInlineMediaPlayback = true` for the first tab | `WebKitEngine.init(session:)` |
| 98-109 | `makeConfiguration(isPrivate:)` → `WKWebViewConfiguration`, `WKWebsiteDataStore.nonPersistent()` (101), `.default()` (105) | `EngineSession` + `WebKitEngine` |
| 114, 150 | configuration passed into `BrowserTab(...)` | `WebEngines.make(session:)` |
| 122-123 | `adopt(configuration:from:)` — a pop-up's tab takes the opener's configuration, "which is what WebKit requires" | `adopt(opened:from:)`, the configuration stays inside `WebKitEngine` |
| 148 | `privateStore = nil` when the last private tab closes | `privateSession = nil` |
| 121 | comment says "what WebKit requires" | reworded |

### Sources/BrowserView.swift — `import WebKit` at :7

| Line | Use | Goes to |
|---|---|---|
| 399 | `PageHost.updateUIView` reads `tab.webView` and re-parents it | `tab.engine.view` |
| 411-414 | `view.scrollView`: `contentInsetAdjustmentBehavior = .always`, `contentInset.bottom`, `verticalScrollIndicatorInsets.bottom` | `WebEngine.setBottomInset(_:)` |
| 386 | comment: "iOS wants a `UIView` for WebKit" | reworded |

### Sources/RustBridge.swift

| Line | Use | Goes to |
|---|---|---|
| 48 | comment names `WKWebView`'s delegate callbacks as main-thread work | reworded to the engine |

### WebKit assumptions outside the Swift API surface (found by reading, not by the `WK` grep)

| File:line | What it assumes | Status |
|---|---|---|
| `Sources/IconStore.swift:164` | the injected script posts through `window.webkit.messageHandlers.lnIcons` — WebKit's message bridge, in a JS string, so `WK[A-Z]` never matches it | the EU engine must answer the same message; `didReceiveIconMessage` is the seam for it |
| `Sources/BrowserTab.swift:241` | error code 102, a WebKit-domain code, filtered as "not a failure" | now inside `WebKitEngine`, where it belongs |
| `UITests/LucinaNetUITests.swift:72` | `app.webViews.firstMatch` — XCUI reaches the page through WebKit's accessibility class | outside `Sources/`, and tests are frozen; the EU target's placeholder is not a `webView`, so these UI tests stay a rest-of-world-only harness |

`tools/native-budget` is **not** on this branch (`ls tools` has no such entry, and no `// native:` line exists
in any Swift file), so its gate and marker rule do not apply here.

## 2. The seam

`BrowserTab.swift` holds the whole WebKit surface now, in five pieces, and nothing else names a WebKit type.

- `protocol WebEngine` — the operations the app drives, plus the two things an engine can only answer on demand
  (`view`, `snapshot`). It has no state getters: page state arrives as events and the tab publishes it.
- `enum WebEngineEvent` — one case per thing that changes, each carrying the value that changed.
- `protocol WebEngineDelegate` — the five things an engine reports; `BrowserTab` is the only conformer.
- `EngineSession` — what one mode shares, opaque to the app: for WebKit a `WKWebsiteDataStore`, made when the
  session is, so a private mode keeps one session's cookies and nothing is written to disk.
- `WebEngines.make(session:)` — the one place an engine is chosen, and the one `#if LUCINA_ENGINE_EU` reads it.
- `WebKitEngine` — the old tab's `WKWebView` code, moved and renamed, with no new decision in it.

After the change the required grep lists BrowserTab.swift alone:

```
$ grep -lE "import WebKit|WK[A-Z][A-Za-z]+" Sources/*.swift
Sources/BrowserTab.swift
```

## 3. The protocol's members, and why each one is there

Each member is a thing the app did to or with `WKWebView` before, with its old call site named. Nothing here is
spare for a later engine. This is also where the reasoning lives: the Swift carries one line per member at most.

### `WebEngine` — operations

| Member | Reason (old call site) |
|---|---|
| `delegate: (any WebEngineDelegate)?` | replaces `webView.navigationDelegate = self` / `uiDelegate = self` (`BrowserTab.swift:66-67`): the engine reports to the tab that owns it, and holds it weakly, as the message handler was weak to the engine. |
| `view: UIView` | `PageHost` re-parented `tab.webView` (`BrowserView.swift:399`). A `UIView` because iOS insists on one for a page (plan §3.3); the app may not look past it. |
| `load(_ url: URL)` | `webView.load(URLRequest(url:))` (`:121`). It takes a `URL`, not a string, because the tab's `URL(string:)` check and its notice (`:117-119`) are app policy, not engine policy — the notice says what the app refused, and it is now shown whatever engine is in front. |
| `goBack` / `goForward` / `reload` / `stop` | `:174-177`, called through the tab today from `BrowserView.swift:155`, `:297` and `Sheets.swift:58,66`. |
| `setBottomInset(_:)` | `PageHost`'s three scroll-view lines (`BrowserView.swift:411-414`), including WebKit's `contentInsetAdjustmentBehavior = .always`. The app says how much glass there is; the engine decides how a page avoids it. |
| `snapshot(width:top:)` | both `takeSnapshot` calls: `:147-151` (top 60 pt at 32 pt wide, for the clock's colour) and `:183-186` (420 pt wide, for the tab grid). `top: nil` is the whole page. It answers `nil` when the view is out of a window, which is what both `webView.window != nil` guards (`:146`, `:182`) meant — a plan §3.3 rule, since an out-of-window view cannot be drawn. Asked rather than observed because both callers ask once, after a delay. |
| `presentFind()` | `webView.findInteraction?.presentFindNavigator(...)` (`:203`), asked for by the menu's Find tile (`Sheets.swift:47`). |
| `teardown()` | `:206-213`: remove the script handler, drop the observations, stop loading, detach the delegates. The tab's own `iconTask` cancel stays with the tab. |

### `WebEngineEvent` — what the page reports

One enum, one case per reported thing, so a new engine adds a case rather than a protocol method.

| Case | Reason (old call site) |
|---|---|
| `url`, `title`, `history(back:forward:)`, `loading`, `progress` | the six value KVO blocks (`:75-112`). The values come with the event because the seam has no getters: `history` carries both flags, which is the pair `canGoBack`/`canGoForward` KVO both read. |
| `committed` | `didCommit` (`:217`): the bar is put back when a new document takes the screen. |
| `arrived(title:)` | `didFinish` (`:222`, which read `webView.title`): the tab samples the page's top and records the visit here, as before. |
| `failed(code:detail:)` | `didFail` and `didFailProvisionalNavigation` (`:230`, `:234`). The engine's code and words travel together because **Rust** judges them (§8) — a seam that filtered them would have to know WebKit's `NSURLError` numbers, and a second engine has different ones. |

### `WebEngineDelegate` — what a tab is told

| Member | Reason (old call site) |
|---|---|
| `webEngine(_:reported:)` | every `WebEngineEvent`, delivered to the tab that publishes it. This is the duplication the review asked to remove: the state used to be readable twice, from the protocol's getters and from the tab's `@Published` copies. |
| `webEngine(_:didScrollTo:byHand:atEnd:)` | the `contentOffset` KVO (`:101-108`). The tab asks Rust for the bar's action and applies it (§8). |
| `webEngine(_:didOpen:)` -> `(any WebEngine)?` | `createWebViewWith` (`:248-250`) and `BrowserModel.adopt` — `target=_blank` and `window.open` become a tab, and returning the engine that should carry the page is what returning a `WKWebView` meant. Returning `nil` refuses. The new engine is made by `WebKitEngine` itself from the configuration WebKit handed it, so the handover names no WebKit type outside this file. |
| `webEngine(_:didReceiveIconMessage:)` | `IconMessageHandler` → the icon task (`:304-306`, `:191-200`); `Any` is what it already was. |
| `webEngine(_:asked:origin:field:cancellable:) async -> String?` | the three JS panels (`:252-262`) are three shapes of one ask: alert is `field: nil, cancellable: false`, confirm `field: nil, cancellable: true`, prompt `field: defaultText ?? "", cancellable: true`. `origin` is the frame's request URL, and `displayHost` stays app-side. |

Not in the protocol, on purpose: `WKWebViewConfiguration` (now `EngineSession`, which the app holds and drops
without looking inside), the user script, the data stores, KVO, the navigation delegate conformance and the
error codes — all WebKit's own business, inside `WebKitEngine`. And no state getters, since a second engine
would have to answer them a second way.

The tab (`BrowserTab`) is unchanged in what it owns: the `@Published` page state the views read, the snapshot and
icon the grid and the bar show, the `barCollapsed`/`pageIsLight` answers, and the notice it asks Rust for.

## 4. Swift line counts, per file

`Sources/*.swift`. "before" = the merge base `9ea913f`, "round 1" = `f624c52` (the state the review measured),
"now" = this round's head. "Code" excludes lines that are blank or start with `//`.

| File | lines before | lines round 1 | lines now | code before | code round 1 | code now | what moved |
|---|---|---|---|---|---|---|---|
| BrowserTab.swift | 307 | 584 | 369 | 249 | 430 | 307 | the seam (41 code lines), `WebKitEngine` (139), the EU placeholder (23, `#if`-gated) |
| BrowserModel.swift | 210 | 211 | 202 | 162 | 160 | 160 | `makeConfiguration` gone, `EngineSession` + `makeTab` in, `adopt` through the seam |
| BrowserView.swift | 416 | 412 | 400 | 366 | 362 | 362 | `PageHost` onto `engine.view` / `setBottomInset`, `import WebKit` dropped |
| RustBridge.swift | 117 | 117 | 100 | 76 | 76 | 72 | two wrappers for the Rust decisions; the labels it computed became decoded fields |
| IconStore.swift | 198 | 198 | 191 | 163 | 163 | 163 | comments only |
| LucinaNetApp.swift | 65 | 65 | 58 | 47 | 47 | 47 | comments only |
| Theme.swift | 124 | 124 | 119 | 102 | 102 | 102 | comments only |
| Sheets.swift | 187 | 187 | 185 | 173 | 173 | 173 | three calls now go to `tab.engine` |
| TabOverview.swift | 178 | 178 | 176 | 165 | 165 | 165 | comments only |
| StartPage.swift | 94 | 94 | 93 | 86 | 86 | 86 | comments only |
| **total** | **1,896** | **2,170** | **1,893** | **1,589** | **1,764** | **1,637** | |

Against the owner's rule, honestly:

- **The total Swift is 1,893 lines, three under the merge base's 1,896** — the number the review asked for. The
  file the reviewer named, `BrowserTab.swift`, is 369 lines of which 31 are comments and 31 blank (round 1: 584
  lines, 85 of them comments); its design prose is in §2 and §3 above, and each type and member carries at most
  one line.
- **The code (comment-free) lines still grow, by 48: 1,589 → 1,637.** That is the seam itself — 41 declaration
  lines for two protocols, one event enum, `EngineSession` and the factory — and nothing else: `BrowserTab`'s own
  code went 249 → 307 while `BrowserModel` and `RustBridge` gave back 6, and the other seven files moved by at
  most 4 (comments). Excluding the 23 EU-only lines, the shipping build's code grows by 58 lines over a file,
  once, to hold every `WK` name in the app.
- **Nothing in the seam decides anything.** The bar's collapse rule, the failure wording, the history row's
  label and the VPN pill's label are Rust's, asked through `RustBridge.swift` (§8). The omnibox
  (`bridge.resolve`), the record (`recordVisit`) and incognito (`bridge.isIncognito`) were Rust's already.
  `RustBridge.swift` is still the only Swift that names a `lucinanet_ios_*` function.
- **What did shrink is the WebKit surface**, which is what the plan asked for: files naming a WebKit type went
  from 4 to 1, and the engine-specific code a second engine replaces is 139 `WebKitEngine` lines plus the
  placeholder, out of 1,637.
- A protocol plus its implementation cannot be free in lines. Had the run reached the number by folding the
  engine back into the tab behind `#if`s, the seam would have been a name and not a boundary.
- `tools/native-budget` is not on this branch, so there is no budget to pass; had it existed, these +48 code
  lines are what it would have to allow. The Swift the EU target alone pays for (24 lines) is
  `#if LUCINA_ENGINE_EU`, so it never enters the shipping binary.

Against the owner's rule, honestly:

- **The rest-of-world build grows by 126 code lines** — the file goes from 246 code lines to 372 once the
  55 EU-only lines are excluded. 53 of those are the seam's declarations: two protocols, two enums,
  `EngineSession`, `WebEngines`. The remaining ~73 are adapter code, not new behaviour: `WebKitEngine`'s
  getters, which forward to the `WKWebView` properties the tab used to read directly, and the doubled dispatch
  where a report goes engine → tab → engine. That is the price of the seam as specified ("the operations and
  the state the app reads"), and it is paid once, in one file.
- **Nothing was added that decides anything.** No new policy, no new UI, no new Rust call: the omnibox
  (`bridge.resolve`), the record (`recordVisit`), the bar's collapse rule (`scrolled`) and incognito
  (`bridge.isIncognito`) are where they were, and `RustBridge.swift` is still the only Swift that names a
  `lucinanet_ios_*` function. The 141 `WebKitEngine` lines are the old tab's `WKWebView` code, moved.
- **What did shrink is the WebKit surface**, which is the thing the plan asked for: files naming a WebKit type
  went from 4 to 1, and the engine-specific lines the EU app must one day replace are 141 out of 1,734.
- A protocol plus its implementation cannot be free in lines. Had the run hit a smaller number by folding the
  engine back into the tab behind `#if`s, the seam would have been a name and not a boundary.
- `tools/native-budget` is not on this branch, so there is no budget to pass; had it existed, these +53
  declaration lines are what it would have to allow. The Swift the EU target alone pays for (55 lines) is
  `#if LUCINA_ENGINE_EU`, so it never enters the shipping binary.

## 5. The second (EU) target

`ios/LucinaNet/project.yml` now has three targets: `LucinaNet` (unchanged, byte for byte), `LucinaNet EU`
(new) and `LucinaNetUITests` (unchanged). Two schemes, `LucinaNet` (unchanged, still the only one with UI
tests) and `LucinaNet EU`.

`LucinaNet EU` is the same app on our own engine:

| Setting | Value | Why |
|---|---|---|
| `sources` | `Sources`, `PrivacyInfo.xcprivacy` | the same sources, as decided: one code base, two listings |
| `PRODUCT_BUNDLE_IDENTIFIER` | `com.lucina.lucinanet.eu` | the current id plus `.eu`, so both apps install side by side |
| `PRODUCT_NAME` | `LucinaNetEU` | no space in the built `.app` name, though the target is `LucinaNet EU` |
| `SWIFT_ACTIVE_COMPILATION_CONDITIONS` | `$(inherited) LUCINA_ENGINE_EU` | the one switch; `WebEngines.make` is the only place it is read |
| `CODE_SIGN_ENTITLEMENTS` | `LucinaNet-EU.entitlements` | that target only; `LucinaNet` has no entitlements key at all, as today |
| `deploymentTarget` | 17.0 | same as the rest of the project today (see the caveat below) |
| the rest | id, team, plist, bridging header, search paths, `-l"lucinanet_ios"` | copied so the two targets compile and link alike |

`ios/LucinaNet/LucinaNet-EU.entitlements` holds `com.apple.developer.web-browser-engine.host` and
`com.apple.developer.web-browser`, both `true` (the host entitlement is only issued to an app that can be the
default browser, plan §1.2-1.3).

Under `#if LUCINA_ENGINE_EU` the factory returns `LucinaEnginePlaceholder` — the minimum the seam can be given an
engine-shaped answer: a `UILabel` that says "LucinaEngine is not wired in yet.", which is its own `view`, reports
`.url` for a load so the bar leaves the start page and the line is actually visible, and answers `nil`/nothing to
everything else. 24 lines, all inside the `#if`. It never reports `arrived`, so **a page that never loaded is
never recorded as visited**. Wiring the real engine — the three BrowserEngineKit extensions with Swift shells and
the Rust core behind them (plan §3.2, §3.3) — is a later run, and it replaces only this class and the factory
line.

The existing target is untouched: same bundle id `com.lucina.lucinanet`, same team, same `Automatic` signing,
no entitlements key, same scheme and same UI tests. `git diff` for `project.yml` is additions only.

Two user-visible things change, both small:

- The bar's refusal when a tab is handed text that is not a loadable address now reads "That is not an address
  we can load." instead of "WebKit cannot load that." The seam cannot promise a WebKit word for a page that is
  not on WebKit. Rust's own refusals (`RustBridge.resolve` returning `nil`) keep their wording.
- On the EU target, `Back` and `Forward` never light up and `Stop`/`Reload` do nothing, because the placeholder
  reports no history and no load. The rest of the interface — tabs, sheets, history, incognito — runs.

`arrived` carries an optional title, and that optionality is kept all the way to Rust: `WebKitEngine` reports
`webView.title` as it is, and `nil` reaches `lucinanet_ios_record_visit(state, url, NULL)` — which is what the
old code did, and what distinguishes a page with no title from a page whose title is the empty string. The
placeholder reports no `arrived` at all, so it records nothing.

### Caveats the Mac build and the lead should know

1. **The EU target will not sign until Apple grants the entitlement.** Both keys are issued per app and per
   region, after the EU addendum is signed and an entitlement profile is issued (plan §1.1-§1.3), and the
   profile is tied to the one app named in the request. Until then `xcodebuild` for `LucinaNet EU` fails in
   `codesign` with "The entitlement ... is not supported by its embedded profile" (wording varies). That is
   expected: the seam and the target land now, the grant comes from Apple later. Everything else —
   `xcodegen generate`, compiling, and building for a signed-optional destination — works.
2. **The EU target will need iOS 17.4.** The host entitlement's availability is "iOS: 17.4.0 -" (plan §1.2) and
   Apple's device list is "iPhone running a minimum of iOS 17.4, or iPad running a minimum of iPadOS 18"
   (plan §4), while `project.yml` says 17.0 for both targets today. The placeholder uses no API newer than
   17.0, so this builds as it is; the run that wires the real engine must raise the EU target to 17.4 and add
   `UIRequiredDeviceCapabilities` `web-browser-engine` (and the `arm64e`/universal-binary decisions, plan §4).
   The rest-of-world target stays at 17.0.
3. **The Info.plist is shared, and it carries three `NS*UsageDescription` keys** (camera, microphone,
   location-when-in-use). The default-browser entitlement forbids a list of usage strings; the plan's open
   question 3 asks which features depend on them, and that answer decides whether the EU target needs its own
   plist. Nothing here changes `Info.plist`.
4. **Both apps name themselves Lucinet** (`CFBundleDisplayName`), so two listings show the same home-screen
   label. A distinct EU display name is a product call, not taken here.
5. **The UI tests stay a rest-of-world harness.** `UITests/LucinaNetUITests.swift:72` reaches the page through
   `app.webViews`, which only exists while the engine is WebKit; the new scheme deliberately has no test
   target. Tests are not changed by this run.
6. **Japan** (iPhone, iOS 26.2, MIE) is a third listing on this same seam: another target, another
   compilation condition, another entitlements file — no new code base (plan §5).

## 6. Checks run here, and what CO runs on the Mac

Checked on Linux, where Swift cannot be compiled:

- `grep -lE "import WebKit|WK[A-Z][A-Za-z]+" Sources/*.swift` → `Sources/BrowserTab.swift`, alone.
- `grep -rni webkit Sources/*.swift` outside BrowserTab.swift → one hit, the injected JS string
  `IconStore.swift:158` (lowercase, and the icon bridge the EU engine must answer).
- Every edited file re-read in full; braces, parentheses and brackets balance in all ten (BrowserTab
  124/124, 220/220, 17/17; BrowserModel 56/56; BrowserView 100/100; IconStore 57/57; RustBridge 29/29;
  Sheets 51/51; StartPage 21/21; TabOverview 45/45; Theme 24/24; LucinaNetApp 12/12); `BrowserTab.swift` is the
  only file with a conditional block, `#if`/`#endif` 1/1, and every `engine.` use in Sources is a `WebEngine`
  member — `delegate`, `view`, `load`, `goBack`, `goForward`, `reload`, `stop`, `setBottomInset`, `snapshot`,
  `presentFind`, `teardown`.
- The eight files this round trimmed for comments alone were checked mechanically: with `^\s*//` and blank
  lines removed, each is byte-identical to its `f624c52` self. Only `BrowserTab.swift` (the `EngineSession`
  store, one-line delegate members) and `RustBridge.swift` (the two wrappers, the decoded labels) differ in code.
- No name from the old API survives: `tab.back()`, `tab.forward()`, `tab.reload()`, `tab.stop()`,
  `tab.presentFind()`, `tab.webView`, `WebEngineChange`, `WebEnginePhase`, `LucinaEngineView`,
  `makeConfiguration`, `privateStore`, `adopt(configuration:from:)` and `receiveIcons` are all gone, and the
  only `BrowserTab(owner:` call sites pass `engine:`.
- The ABI agrees three ways: the 12 `lucinanet_ios_*` names in `RustBridge.swift`, in `src/ffi.rs` and in
  `include/lucinanet_ios.h` are the same 12, and `the_header_and_the_abi_agree_on_every_name` reads the shipped
  header and fails if one is missing.
- `project.yml` passes `yamllint` (relaxed, line-length off) and the `LucinaNet`/`LucinaNetUITests` blocks are
  unmodified; `LucinaNet-EU.entitlements` has balanced `plist`/`dict`/`key`/`!--` pairs. Neither was touched
  this round.

On the Mac, in order:

```
cargo test -p lucinanet-ios --offline                                                          # 18 tests, 3 of them new (§8)
cargo build --release --target aarch64-apple-ios -p lucinanet-ios --offline
cd ios/LucinaNet && xcodegen generate
xcodebuild -project LucinaNet.xcodeproj -scheme LucinaNet -destination 'generic/platform=iOS' build
xcodebuild -project LucinaNet.xcodeproj -scheme "LucinaNet EU" -destination 'generic/platform=iOS' build   # compiles; signs only once Apple grants
xcodebuild -project LucinaNet.xcodeproj -scheme LucinaNet -destination 'id=<device>' test
```

Then the app itself, on a device: a page loads, the bar collapses on scroll down and returns on scroll up,
the clock follows the page's colour, the tab grid has thumbnails, `target=_blank` opens a tab, a JS
`alert`/`confirm`/`prompt` answers, find in page appears, history records what arrived and not what was
typed, and incognito keeps nothing. Those are the behaviours the seam must not change, and the UI tests cover
most of them.

The three rules earlier Linux-written runs broke on the Mac build, checked by hand:

- **No `@MainActor`-isolated expression in a default argument.** No protocol member and no new method has a
  default argument at all. The only defaults left in the touched files are plain literals and `nil`, as before
  (`top: CGFloat? = nil`, `minSide: CGFloat = 120`, `strong: Bool` passed at every call).
- **No API newer than the deployment target without `if #available`.** Nothing newer than iOS 17 was
  introduced. `isFindInteractionEnabled` (16.0), `WKSnapshotConfiguration` (13.0), `MainActor.assumeIsolated`
  (17.0, already used) and `UILabel`/`NSLayoutConstraint` (ancient) are all inside the 17.0 target, and the
  `#available` gates that were there (`LucinaNetApp.swift`) were not touched.
- **Every type the views use stays `@MainActor` where it was.** `BrowserTab`, `BrowserModel`, `IconStore`,
  `Sheets` and `BrowserView` are unchanged in that respect; the new `WebEngine`, `WebEngineDelegate`,
  `EngineSession`, `WebEngines`, `WebKitEngine` and `LucinaEnginePlaceholder` are `@MainActor` too, so no view
  gains an isolation complaint. `LucinaEnginePlaceholder` inherits `UILabel`'s main-actor isolation, like the
  shell views in `BrowserView.swift`.

The things a Mac compile is most likely to flag, all in `BrowserTab.swift`, with why they should be fine:

- `WebKitEngine` being `@MainActor` while conforming to the `@objc` `WKNavigationDelegate` / `WKUIDelegate` —
  the same shape `BrowserTab` had before, in the same Swift 5 mode.
- `MainActor.assumeIsolated` inside the KVO handlers — today's `observe()` already asserted it.
- `weak var delegate` satisfying `WebEngine`'s `var delegate: { get set }`.
- `EngineSession`'s `fileprivate let webKitStore`, assigned in `init(isPrivate:)` and reached from
  `WebKitEngine.init(session:)` in the same file.
- `convenience init(session:)` delegating to a `private init(configuration:)`, which is what a pop-up's view is
  built with too.
- `LucinaEnginePlaceholder: UILabel, WebEngine` — a `UIView` subclass that is its own `view`, so `var view: UIView { self }`.
- The `#if LUCINA_ENGINE_EU` block must compile in the EU target only; the rest-of-world build never sees
  `WebEngines.make`'s EU branch, and `EngineSession.init(isPrivate:)` is compiled in both.

## 7. What this deliberately did not do

- No test of another crate, no golden file, no UI test, nothing under `ios/LucinaNet/UITests`. The only Rust
  this touches is `crates/lucinanet-ios`, the iOS crate, and only to take over decisions Swift was making (§8).
- No new Swift file: the seam lives inside `BrowserTab.swift`, as asked, and the one new file of the whole
  change is the entitlements plist the target needs.
- `project.yml`, `LucinaNet.entitlements` and `LucinaNet-EU.entitlements` were not touched this round, as asked;
  no Swift change needed one.
- The real engine is not wired. `LucinaEnginePlaceholder` is what the plan's §5 lets a seam look like on day
  one: the swap is a build target, and the wiring is a later run.

## 8. Round 2: the seam made smaller, and the decisions it held given back to Rust

The review measured the seam as +277 Swift lines with 85 comment lines in `BrowserTab.swift` alone, against the
owner's rule that Swift shrinks or holds and decisions stay in Rust. This round did both, in the four allowed
ways.

**1 · The duplication the seam itself introduced is gone.** `WebEngine` no longer carries
state getters: `url`, `title`, `canGoBack`, `canGoForward`, `isLoading` and `progress` left the protocol, so the
`WebKitEngine` lines that forwarded each one to the `WKWebView` property the tab could read directly are gone,
and so is the doubled dispatch where a KVO report went engine → tab → engine to re-read a getter. One
`WebEngineEvent` now carries the five values plus the three navigation moments (`committed`, `arrived`,
`failed`), where there were two enums and two delegate methods; the delegate went from six methods to five.
`WebEngineChange` and `WebEnginePhase` no longer exist.

**2 · The design text moved here.** Every type and member in the Swift carries at most one comment line; the
"why this member and not another" prose is §2 and §3 above. The eight files around the seam got the same pass
(`LucinaNetApp.swift` 65 → 58, `IconStore.swift` 198 → 191, `Theme.swift` 124 → 119, `BrowserModel.swift`
210 → 202, `BrowserView.swift` 416 → 400, `Sheets`/`TabOverview`/`StartPage` −1 or −2), and they are comment and
blank changes only: strip comments and blanks from each and it is byte-identical to its `f624c52` self.
`RustBridge.swift` (117 → 100) is the ninth and it changed code too — item 4's two wrappers and the two decoded
labels, which replaced the ones its own `HistoryItem` and `VpnStatus` computed.

**3 · The EU placeholder is the minimum** (`BrowserTab.swift:346-369`): 24 lines, 23 of them code, for one
`UILabel` that is its own `view`, says one line, reports the address it was asked to load and answers nothing at
all to everything else. It was 71 lines, 55 of them code, across a placeholder and its own `LucinaEngineView`.

**4 · Four decisions went to Rust**, in `crates/lucinanet-ios`, each behind `RustBridge.swift` with a unit test.

| Was Swift | Now | Rust | Test |
|---|---|---|---|
| `BrowserTab.scrolled`: `guard byHand`, `y < 24 \|\| atEnd` → show, `abs(delta) > 6` → hide/show | one call, `action == 1` / `-1` | `bar_action(y, last, by_hand, at_end) -> i8`, with `BAR_TOP_EDGE` / `BAR_SLOP` and a non-finite guard, over `lucinanet_ios_bar_action` | `only_a_persons_scrolling_moves_the_bar` — a page that scrolls itself, both directions, the 6-point slop at 6 and 7, the top edge at 23 and 24, the last screenful, and `NaN` |
| `WebKitEngine.failed` + the tab: filter `NSURLErrorCancelled`/102, else the engine's `localizedDescription` | `bridge.loadErrorText(code:detail:)`, shown when it answers | `load_error_text(code, detail) -> Option<String>` — the two silent codes, eight codes with a sentence of their own, anything else the engine's trimmed words, nothing when there are no words, over `lucinanet_ios_load_error_text` | `a_replaced_load_is_silent_and_a_broken_one_has_words` — both silent codes, `-1009` and `-1200` named, a detail trimmed, whitespace-only / null / non-UTF-8 arguments |
| `HistoryItem.label`: `title ?? url` in Swift | a `label` field Rust emits and Swift decodes | `history_json`'s rows carry `label`, the title when it has one and the address when it has none | `a_row_is_labelled_with_its_title_and_the_pill_with_the_tunnel_state`, through the `labels` helper |
| `VpnStatus.label`: a `switch` on the state string in Swift | a `label` field Rust emits | `vpn_json` carries `label` ("VPN · *country*", "VPN · connecting", "VPN · down", "VPN off") | same test, plus the pill assertion in `the_vpn_pill_reports_a_tunnel_this_build_cannot_raise` |

The bar rule was copied number for number, so behaviour is unchanged; the difference is where it can be
re-used and tested. `include/lucinanet_ios.h` states both new calls and the `label` in the two JSON contracts,
and `the_header_and_the_abi_agree_on_every_name` fails if a declared name is missing from the ABI.

**Rust lines, and their tests.** `git diff --numstat` for the crate: 4 files, **203 insertions, 10 deletions** —
`src/lib.rs` +89/−4 (the two functions, the two label fields, two crate-doc bullets), `src/tests.rs` +72/−2,
`src/ffi.rs` +23/−0 (the two entries), `include/lucinanet_ios.h` +19/−4. Test functions **15 → 18**, assertion
lines **54 → 78**.

**The check the brief named was refused here, verbatim:**

```
$ ~/.local/bin/bq run --class long -- cargo test -p lucinanet-ios --offline
lane shim: run qoder-20261205T143114-0903 is `--cost light`, mis-classed (it may read and edit, not build): resubmit with --cost build
```

This lane is `--cost light`; there is no sanctioned escalation in it, and the lane configuration was not
modified. So the Rust is unread by a compiler, exactly as the Swift is: both are for CO to build on the Mac, and
`cargo test -p lucinanet-ios --offline` is the first thing to run there.

**One formatting flag for CO.** `tools/ci/fmt-baseline.txt` does not list `crates/lucinanet-ios` — the baseline
predates the crate — and the crate's files are not default-rustfmt-clean at the merge base either (`rustfmt
--edition 2021 --check` reports findings in lines this run did not touch; the house style here is one long line
where the default would break it, up to 138 columns). The fmt ratchet will therefore want either the crate added
to that baseline or a `cargo fmt` run over it, which is a decision of its own and outside what this round may
change. What this round did hold to: no line it wrote exceeds the crate's existing 138 columns.

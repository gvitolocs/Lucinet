# LucinaNet on iPhone

The Swift half of a browser: a `WKWebView`, a bar, and controls, with every decision made in Rust. There is no
build script here on purpose — the project's rule is that a step that needs one is a step the README should
state instead — and the two commands below are the whole of it.

```sh
# 1. The core, from the repository root, on a Mac with the iOS target installed.
rustup target add aarch64-apple-ios
cargo build --release --target aarch64-apple-ios -p lucinanet-ios --offline

# 2. The project, from this directory. Then open LucinaNet.xcodeproj and run it on a device.
xcodegen generate
```

`xcodegen` is [yonaskolb/XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`). Its input
is `project.yml`, which is why no `.xcodeproj` is committed: the project is one text, and the text is reviewable.

## What is where

| File | What it is |
| --- | --- |
| `project.yml` | The project: bundle id `com.lucina.lucinanet`, the team in the file, iOS 17.0, iPhone only, and the two paths that find the Rust archive. |
| `DESIGN.md` | The glass design: tokens, screens, iPhone conventions. |
| `Info.plist` | Launch screen, orientations, and `NSAllowsArbitraryLoads`, because a bar that cannot open http is not a browser. |
| `Sources/LucinaNet-Bridging-Header.h` | Includes `crates/lucinanet-ios/include/lucinanet_ios.h`. Nothing else crosses. |
| `Sources/RustBridge.swift` | The C ABI wrapped into Swift types: strings copied and freed, JSON decoded, the state released in `deinit`. |
| `Sources/BrowserModel.swift`, `Sources/BrowserTab.swift` | The tabs and the window's state; one `WKWebView` per tab, its delegates, snapshots for the grid. Visits go to Rust with the tab's own mode. |
| `Sources/BrowserView.swift` | The page seam (`UIViewRepresentable`), the bottom address pill and dock, suggestions. |
| `Sources/StartPage.swift`, `Sources/TabOverview.swift`, `Sources/Sheets.swift` | The start page, the tab grid, the menu and history sheets. |
| `Sources/Theme.swift` | The glass tokens, the material, the backdrop. |
| `Sources/LucinaNetApp.swift` | `@main`, because iOS insists on an entry point. |

The core is `crates/lucinanet-ios`: `lucinanet-historydb` for the record, `lucinanet-bookmarks` for keyword
searches, `lucinanet-omnibox` for what Enter means, `lucinanet-vpn` for the pill. Cargo's output is
`target/aarch64-apple-ios/release/liblucinanet_ios.a`; `project.yml` points `LIBRARY_SEARCH_PATHS` at that
directory and asks the linker for `-l"lucinanet_ios"`.

## Three rules the shell keeps

The header states them; they are what makes the bridge short.

- **One thread.** All calls come from the main thread, which is where SwiftUI draws and where `WKWebView`
  delivers its delegate callbacks. The Rust state holds no lock because there is no second caller.
- **Ownership.** A `char *` Rust returns is copied into a Swift `String` and then given back to
  `lucinanet_ios_string_free` (`RustBridge.take` does both, in that order, on every one of them). The state is
  released once, in `deinit`.
- **`nil` is an answer.** A refused address, a null title, an inert state: the core does nothing and says so
  rather than trapping, so the Swift side has no crash-handling path to write.

## The profile

`Application Support/profile/history.json` and `bookmarks.json` — the desktop's file names, and the desktop's
format, so the two directories hold the same kind of data. History is written whole through a temporary name
each time a visit lands, so an app killed mid-write keeps the record it had. `bookmarks.json` is read, not
written: nothing in the ABI adds a bookmark yet, and a keyword bookmark (`w lucina`) reaches the bar through
`lucinanet-omnibox`'s keyword engines.

Incognito is Rust's switch, and the web view obeys it twice over: `lucinanet_ios_set_incognito` stops
recording, listing and clearing, and a private tab is built with `WKWebsiteDataStore.nonPersistent()` because a
data store cannot be swapped after construction. Private tabs share one such store, dropped with the last of
them, and the switch follows the tab in front (a visit is recorded under its own tab's mode).

## What this is not yet, and why

- **Not an engine.** Pages are WebKit's. The Rust engine on this branch — `lucinanet-servo`, Servo painted by
  swgl — needs WebRender, `mozjs_sys` and a C++ rasterizer, none of which is in this archive; the same
  constraint `docs/darwin-check.md` records for the Mac path.
- **No VPN in the UI.** `LubmiTunnel::connect` starts an `ssh`, which is not a thing a phone does, so the pill could
  never leave `off` and is not shown. The Rust code and its ABI call stay; a real tunnel here would be a
  NetworkExtension provider, and its state is what would fill a pill again.
- **Tabs live for the session only, suggestions are a filter, no trim.** Open tabs are not restored after a
  relaunch. The suggestion rows filter the history Rust lists, in Swift; `lucinanet-omnibox`'s `suggest` and the
  desktop's 20 000-page history cap are wired on the desktop and not here.
- **Device only.** The archive above is `aarch64-apple-ios`. The simulator needs a second build into its own
  directory — `--target aarch64-apple-ios-sim`, and a `LIBRARY_SEARCH_PATHS` for it.

## What the first build on a Mac owes

Written from Linux, where `--cost light` forbids cargo, so none of this has been run:

- `cargo test -p lucinanet-ios`, which is where the FFI contract above is actually checked.
- `Cargo.lock` gains `lucinanet-ios`, and `lucinanet-vpn` too — that entry was owed by the run that added the
  crate (`ln-r015`) and cargo has not been able to write it since. Nothing else in the lock moves: the four
  path dependencies and `serde_json 1.0.154` are all already in it, and no package outside the lock is used.
- A `lucinanet-ios` entry in `scripts/check-darwin` would name the same tree for
  `aarch64-apple-darwin`; the crate is pure Rust, so it would check the way `lucinanet-omnibox` does. Not
  added here, being outside this change's files.
- The Swift has not been compiled: no Mac toolchain on this host. A first Xcode build is expected to have
  something to say about it.

# Spec: tabs, pop-ups as tabs, JavaScript dialogs and `<select>` menus in LucinaNet

Work in `/home/user/Projects/.worktrees/LucinaNet/tabs-dialogs` (branch `tabs-dialogs`, LucinaNet main). Commit there; do not merge.
Never touch `/home/user/Projects/Lucina/LucinaNet` (the main checkout) or the Servo fork (`/home/user/Projects/Lucina/LucinaNet-servo`):
everything here is embedder code, Servo already has the hooks.

## Why

The owner wants LucinaNet as his daily browser on Juno (the Galaxy Book Go laptop). Today it has one page, no tabs; a
`target=_blank` link or `window.open` does nothing; `alert/confirm/prompt` do nothing (pages that wait on `confirm()` hang);
`<select>` drop-downs cannot be opened (sign-in and settings forms use them).

## Where the code is

- `crates/lucinanet-ui/src/lib.rs`: `Cmd` (window → engine), `News` (engine → window), `Engine`, `Page` (the shared frame).
- `crates/lucinanet-ui/src/browser.rs`: the window (lucina-app `App`): the bar (back, forward, reload, address field) over the page.
  `view()` draws; `page_input()` forwards input; `message()` takes `News`.
- `crates/lucinanet-ui/src/desktop.rs`: the same browser in a winit window on the build host (feature `desktop`) — keep it compiling.
- `crates/lucinanet-servo/src/engine.rs`: the engine thread. One `WebView` built with `WebViewBuilder`, a `Delegate`
  implementing `WebViewDelegate`, the loop that applies `Cmd`s, spins Servo, paints the webview and copies the frame into `Page`.
- Reference (read, do not copy blindly): servoshell in `/home/user/Projects/Lucina/LucinaNet-servo/ports/servoshell/`:
  `running_app_state.rs` (several webviews, `request_create_new`, `show_embedder_control`), `desktop/dialog.rs` (dialogs,
  select, file picker), `desktop/gui.rs` (tab strip). Servo's API: `components/servo/webview_delegate.rs`
  (`request_create_new`, `show_embedder_control`, `EmbedderControl::{SelectElement, SimpleDialog, FilePicker, ContextMenu, ...}`).

## What to build

1. **Tabs.** The engine keeps several `WebView`s (one Servo, one rendering context). Exactly one is shown and focused; only it is
   painted into `Page` (`webview.show()/hide()` and `set_focused`; paint only the active one).
   - `Cmd::NewTab(Option<Url>)` (none = the start page `about:home`, written by the engine, with the address field focused), `Cmd::SelectTab(u32)`, `Cmd::CloseTab(u32)`.
   - `News::Tabs { tabs: Vec<TabInfo { id: u32, title: String, url: String, loading: bool }>, active: u32 }` whenever any of these change.
     Existing `News::{Url, Title, Loading, History, Crashed, Frame}` stay and refer to the active tab only (ignore other tabs' events
     for those, but keep `Tabs` current).
   - The bar gets a tab strip above it (a row of tab buttons with title, ellipsised, and a close ×; a + button). Height and
     colours from the theme as the bar uses (`ui.theme()`, `ui.px`). Keep the page area below.
   - Keys: Ctrl+T new tab, Ctrl+W close tab, Ctrl+Tab / Ctrl+Shift+Tab next/previous, Ctrl+L stays (address field).
     Closing the last tab opens a fresh `about:blank` tab instead of exiting.
   - A memory cap: at most 8 tabs; a 9th replaces nothing — refuse with a short note in the bar.
2. **Pop-ups.** `request_create_new` (target=_blank, `window.open`) opens the new webview as a new tab and makes it active,
   as servoshell does. Keep the opener relationship Servo gives (`NewWebViewDetails`).
3. **Simple dialogs.** `EmbedderControl::SimpleDialog` (alert/confirm/prompt): a modal box drawn over the page by the window
   (not by the page), with the page's origin shown as the title so a page cannot pretend to be the system, the message, an
   input for prompt, OK / Cancel. Enter = OK, Escape = Cancel. Answer through Servo's API (`PromptResponse` etc., see
   servoshell `dialog.rs`). While a dialog is open, page input is blocked. A dialog for a tab that is not active waits until that tab
   is shown.
4. **`<select>`.** `EmbedderControl::SelectElement`: a list drawn at the element's position (`position()`), scrollable, options and
   optgroups, the current one marked; click or Enter selects, Escape cancels; answer with the chosen index.
5. **Others.** `ColorPicker`, `FilePicker`, `ContextMenu`, `InputMethod`: dismiss/answer "none" cleanly (no hang), with a
   `log::info!`/eprintln line naming what was refused. (File picker comes later with downloads.)

## Constraints

- Rust only; no new C dependencies. Keep `cargo build -p lucinanet-ui --features desktop` and the Juno build compiling.
- Messages between threads stay `Cmd`/`News`; Servo objects stay on the engine thread.
- Do not change how frames are paced (`soft.rs`) or the accessibility code paths other than keeping them working for the
  active tab (`set_accessibility_active` on the active webview; move it when the tab changes).
- Comments: plain English, say why. No TODO/FIXME, no stubs (`todo!`, `unimplemented!`): a diffgate check refuses them.

## Tests and checks (run them; they must pass)

- `cd /home/user/Projects/.worktrees/LucinaNet/tabs-dialogs && cargo test -p lucinanet-ui` — add unit tests for the tab list
  logic (open, close last, select, cap at 8, keys) and for dialog key handling, written against plain data (no Servo needed).
- `cargo check -p lucinanet-servo` and `cargo check -p lucinanet-ui --features desktop`.
- A headless check with the existing script hook: extend `script()` in `browser.rs` with `newtab <url>`, `tab <n>`, `closetab`,
  `dialog ok|cancel|text <s>` lines so tests can drive it (`LUCINANET_SCRIPT`).
- Finish with `git add -A && git commit` (message: what and why, ending with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`), and print a short summary of what you built and how you tested it.

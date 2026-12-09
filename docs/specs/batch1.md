# LucinaNet batch 1: nine pure crates

Nine independent crates, cut from main 58acc9f. None depends on another, none has a Servo dependency, and none
is wired into the browser yet. Each is pure logic with times and inputs passed as arguments.

| Crate | What it is for | Consumed later by |
|---|---|---|
| `lucinanet-find` | Find in page: text folding, match search, current match, counter text. | Servo text search and highlight in `lucinanet-servo/src/engine.rs` (`Cmd::Find`, `News::FindResult`); find bar in `lucinanet-ui/src/browser.rs` (Ctrl+F). |
| `lucinanet-zoom` | Page zoom level tables (Firefox, Chromium), Ctrl +/-/0 step rules, per-host zoom memory. | `Cmd::Zoom` to `WebView::set_page_zoom` in `engine.rs`; zoom label in `browser.rs`; per-site file in the profile dir. |
| `lucinanet-historydb` | Visited-page store modelled on Firefox places, with frecency and prefix/substring queries. | `engine.rs` URL/title change to `record_visit`; history list (Ctrl+H) in `browser.rs`; disk persistence in the profile dir. |
| `lucinanet-bookmarks` | Bookmark tree and rules, own JSON format, Netscape HTML and Firefox places JSON import/export. | Star button, bookmarks bar, manager page, import/export menu in `browser.rs`; `bookmarks.json` in the profile dir. |
| `lucinanet-blocklist` | Adblock-style network filter parser and matcher (no list bundled). | `load_web_resource` in `engine.rs`; list fetch/update and the toggle in settings. |
| `lucinanet-omnibox` | Address bar decisions: classify typed text, rank suggestions, history score. | Replaces `to_url` and the address field in `browser.rs` (dropdown, Esc revert, inline completion); fed by bookmarks, historydb and a search-suggest fetch. |
| `lucinanet-permissions` | Per-origin permission store, prompt/allow/block decision, embargo after repeated dismissals, file format. | `Delegate::request_permission` in `engine.rs`; permission prompt and site-info panel in `browser.rs`; `permissions.json`. |
| `lucinanet-shortcuts` | Browser key bindings as data: default tables per engine on Linux, matcher from physical key plus modifiers. | Key handling in `browser.rs` (replaces `tab_key` and the Ctrl+L test) and `desktop.rs`; a command executor in `lib.rs` `Cmd`. |
| `lucinanet-settings` | Typed settings schema, defaults, versioned file format, tolerant loader, migration, diff. | Settings page (`about:preferences`) in `browser.rs`; `engine.rs` env vars become settings; supplies defaults for find, zoom, omnibox, permissions, blocklist. |

## Open wiring items (shared values that must agree)

These were deliberately left unreconciled between crates. Settle each before the wiring pieces land.

1. **Zoom range.** `lucinanet-zoom` follows the originals: keyed by host (not origin), Firefox table starting at
   20% and running to 500%. `lucinanet-settings` clamps 30..500. Pick one range (20..500 is what zoom has now)
   and make settings agree.
2. **Key codes.** `lucinanet-shortcuts` uses its own evdev-based key codes. They must be reconciled with
   `lucina_app::keys` before key handling in `browser.rs` is switched over.
3. **Default search engine template.** `lucinanet-omnibox` and `lucinanet-settings` each carry a default search
   URL template. One source of truth is needed (settings owns it; omnibox takes it as input).
4. **Permission feature names.** The feature names in `lucinanet-permissions` must be mapped to Servo's
   `PermissionFeature` in `engine.rs`; no mapping exists yet.

Also: the Verus-with-mutants model in this repo is `crates/lucinanet-media/src/rules/*.rs`. None of batch 1 is
Verus-checked; `lucinanet-zoom` is written so its step functions can join that list later.

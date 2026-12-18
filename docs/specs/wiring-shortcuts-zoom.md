# Wiring: shortcuts and zoom

`lucinanet-shortcuts` and `lucinanet-zoom` (batch 1) connected to the browser. Originals are the source of truth:
Firefox `33abb900fc1646fef2e5ffed2d6b22e806ae10c1`, Chromium `e9a46735de970a8e31217f2233efa3a47a1c337d`. Where a
choice was a judgement, it is listed below with adopt / adapt / reference / reject.

## What runs where

| Piece | File | Does |
|---|---|---|
| Matcher call | `crates/lucinanet-ui/src/keymap.rs` `command` | evdev code + modifiers + `Context { loading, find_bar_open, text_field_focused }` to `lucinanet_shortcuts::lookup`, profile Firefox |
| Command executor | `keymap::plan` and `browser.rs` `Browser::run` | `Command` to `Action` (pure), then `Action` to `Cmd` / focus / the window's own overlays (the bar's and the panel's flags) |
| Zoom command | `lucinanet-ui/src/lib.rs` `Cmd::Zoom(ZoomStep)`, `News::Zoom(u16)` | window asks, engine answers with the shown tab's level |
| Zoom state | `crates/lucinanet-servo/src/zoom.rs` `ZoomState` | `SiteZoom` over `<profile>/zoom.json`, bounded, atomic writes |
| Engine glue | `crates/lucinanet-servo/src/engine.rs` | `Browser::zoom` (step), `notify_url_changed` (apply on commit), `switched` (tell the window) |
| Zoom label | `browser.rs` `view` | a button at the right end of the address field, drawn only when the level is not 100, click resets |

`tab_key` / `TabKey` and the two Ctrl+L tests are gone; Ctrl+T, Ctrl+W, Ctrl+Tab and Ctrl+Shift+Tab are table entries
now. `desktop.rs` only forwards presses to the toolkit, so it needed no change.

## Commands

Wired: new tab, close tab, next/previous tab, select tab 1-8 (by position in the strip) and last tab, focus address
bar, focus search (same place), back, forward (both only where the buttons would work), reload, reload bypassing cache
(a plain reload), zoom in / out / reset, bookmark page (Ctrl+D, the star: `wiring-bookmarks.md`), quit (Ctrl+Q, which
takes the path a window close already takes: `ui.quit()` sets the flag `desktop.rs` answers with the same
`event_loop.exit()` as a `CloseRequested`, so the same exit hooks and the same rc 0 follow), find (Ctrl+F: puts up the find strip, a row along the top
of the page in both chromes, with its field focused, and asks the engine for the page's text - `Cmd::PageText`, answered by
`News::PageText`, a walk of the engine's own DOM structs that runs no page script and fires no event the page could see
(`tests/web/page-text-unobserved.sh`) - at most 2 MiB of it, "(partial)" after the counter when the limit cut it; typing
runs `lucinanet_find::Finder::search` over those blocks, the counter is the finder's Firefox wording ("2 of 5 matches",
"Phrase not found", the wrap message after it), Enter / F3 go to the next match and Shift+Enter / Shift+F3 to the previous
one, Esc closes. The blocks are held by the open bar and nowhere else: dropped when the bar closes, the address or the tab
changes, a load starts or the page crashes, and replaced by each new request; no log line carries text, only counts. A bar
left up over a changed page shows nothing until the next keystroke asks again. **No highlight in the page and no scroll to
the match yet**: that needs the matches' text nodes handed back to the page, which is the next change), find next and find
previous (Ctrl+G, F3, Shift+F3: `Action::FindNext` / `FindPrev`, which do nothing while there is no bar to search in),
downloads panel (Ctrl+Shift+Y, Firefox's `key_openDownloads` on Linux -
its Ctrl+J is the search bar, which is the address field here: `Action::ShowDownloads` toggles the chrome's own rows
over the page, and opens them on demand with a plain "No downloads" line when there is nothing to show),
history panel (Ctrl+H, Firefox's `key_gotoHistory`: `Action::ShowHistory` toggles a list over the page and asks the engine
(`Cmd::ListHistory`, answered by `News::HistoryList`) for up to 200 pages from its local store, newest first; Up/Down move,
Enter opens the row in the shown tab like an address-bar row, Esc closes, "No history" when empty; one panel at a time),
bookmarks panel (Ctrl+Shift+O and Ctrl+B: `Action::ShowBookmarks`, the same panel over the bookmarks - `Cmd::ListBookmarks`, answered by
`News::BookmarkList`, up to 200 from the local store, last added first; no deletion, folders or search in it).

Matched, taken and ignored (`keymap::UNWIRED`, tested): reopen closed tab, new window, new private window, close
window, clear browsing
data, home, full screen, print, save page, view source, dev tools. A matched press never reaches the page: Ctrl+F in
the page would otherwise be a page key, and both browsers reserve their own shortcuts the same way.

Not taken: Esc while loading (`Stop`), unless the find bar or the downloads panel is up. The engine has no stop
command, so with neither overlay up the page keeps the key; with the bar up the key is the bar's own close, as
Chromium's `IDC_CLOSE_FIND_OR_STOP` runs its `CanCloseFind` branch ahead of the stop and Firefox's findbar handles the
key in its widget rather than in a `<key>`. The panel is closed next (`CanCloseDownloads` after `CanCloseFind`) and,
unlike the bar, it takes the key with no load in flight too: `keymap::command` answers `Stop` for a bare Esc while the
panel is up, because a panel opened by the command has nothing to stop and the table gates `Stop` on `Context::loading`
alone. When a stop exists, `Command::Stop` changes arm in `plan`.

## Key codes reconciled

`lucinanet-shortcuts::code` against the kernel's `include/uapi/linux/input-event-codes.h` (the build host
`/usr/include/linux/input-event-codes.h`, all 78 constants checked by script on 2026-11-11): every number agrees, **the
crate's table was right and is unchanged**. The crate's test `every_code_is_the_kernels` now writes the header's numbers
out, so a wrong code fails. `lucina_app::keys` at the pinned LucinaOS rev (`a3a68008`) names 24 of the same keys and
agrees on all of them; `keymap::tests::the_shortcut_codes_are_the_toolkits` pins that. The only side that was
missing something is `lucina_app::keys`, which has no `KEY_L`, `KEY_K` and others the tables use; the window needs none
of them, since the tables carry their own constants. The desktop window passes winit's scan code, which on Linux is the
kernel code.

## Records

| Decision | Source | Verdict |
|---|---|---|
| Profile for keys and zoom table is Firefox | Firefox `browser-sets.inc.xhtml`, `all.js:3028` @33abb90 | adopt. Its zoom table (20..500) is what `batch1.md` item 1 settled on. Chromium stays in the crates for a later setting. |
| A new tab starts at the zoom of its address's host; a blank tab at the default | Firefox `browser-fullZoom.js` / Chromium `host_zoom_map_impl.cc`, as read for `lucinanet-zoom` PORTING.md | adopt. Both look the level up by site when the page commits and use the default when there is no row. An `about:blank` tab is 100 until it navigates. |
| Applied on the URL commit (`notify_url_changed`), for every tab, shown or not | same files; the exact hook names were not re-read for this wiring | adapt. Servo keeps the page zoom per web view across navigations, so the new host's level is also written when it is 100 (this is what drops the last host's zoom). A hash or `pushState` change to the same host applies the same level again, which is a no-op. |
| Ctrl+0 resets to the site default, removes the host's row | Firefox `browser-fullZoom.js` reset / Chromium `components/zoom/page_zoom.cc`, as in PORTING.md deviation 6 | adopt, through `SiteZoom::default_percent()`, not through `reset()` (PORTING.md deviation 6 of `lucinanet-zoom`). |
| A row equal to the default is not stored | Chromium `host_zoom_map_impl.cc` | adopt (it is `SiteZoom::set`). Firefox keeps the row until Ctrl+0; we follow Chromium. |
| Key is the host, not the base domain | Chromium `host_zoom_map_impl.cc` | adopt (`lucinanet-zoom` deviation 2). |
| Pages with no host (`about:`, `data:`, `file:`, `blob:`) zoom but are not remembered | Firefox has no site to group them under | adopt. The step works from the level shown and the next navigation puts the tab back to the host's level. |
| Ctrl+K / Ctrl+E / Ctrl+J focus the address bar | table entries `IDC_FOCUS_SEARCH` and `key_search`; that both end in the address field is from memory of current builds, not re-read | adapt. LucinaNet has one field that searches. |
| Reload bypassing cache is a plain reload | table entries `key_reload_skip_cache`, `IDC_RELOAD_BYPASSING_CACHE` | adapt, as a limitation. Servo's `WebView::reload` has no cache switch in the pinned fork; the shortcut reloads. |
| Alt+digit / Ctrl+digit select by position, a missing position does nothing | table entries `key_selectTab*`, `IDC_SELECT_TAB_*` | adopt. |
| The zoom label is a button that resets | Firefox's zoom button in the address bar | reference (from memory, not re-read). The glass design comes later; this is the toolkit's own button, no new design. |
| Chromium's `kTextSizeMultiplierRatio` / pinch zoom / per-frame zoom | `lucinanet-zoom` PORTING.md | reject, as there. |

## Persistence

`<profile>/zoom.json`, a top-level file in `profile_dir()`, in `lucinanet-zoom`'s own format (`SiteZoom::to_json`,
version 1). Written on change only, through `write_atomic`: temp file in the same directory, `sync_all`, `rename`,
`sync_all` of the directory (the fsync-the-file-then-the-directory order of the ext4 patches 0033/0034). Not written
when `LUCINANET_PROFILE_DIR=none` (no profile directory reaches `ZoomState::load`, so it holds `file: None`) or when
the profile directory could not be created.

Bounds: at most `MAX_SITES` = 2000 rows (a site past it still zooms and is not kept; a site with a row can still
change); a file over 1 MiB is not read; a file with more rows is cut to the first 2000 hosts on load; an unreadable or
foreign-version file starts empty and is replaced by the next change. The profile directory's other stores (redb) are
not used: the file is tiny and `SiteZoom` already owns its format.

## Engine hunks

`crates/lucinanet-servo/src/engine.rs` (line numbers of the branch head, for the engine chat's review): imports
(`ZoomStep`, `ZoomState`), the `zoom` field of `Delegate`, `notify_url_changed`, `Browser::switched` (one news line),
the new `Browser::zoom`, `shown_percent`, `let profile` after the profile directory is made, the field in the
`Delegate { .. }` literal, the `Cmd::Zoom` dispatch and the empty arm in `apply`. `lib.rs` and `main.rs` of the
servo crate have no hunk beyond `mod zoom;`.

## Tests

`lucinanet-shortcuts`: every code against the kernel's. `lucinanet-ui` `keymap`: codes against the toolkit, press to
command, command to action for tab, navigation, zoom, find and downloads commands, the wired/unwired lists cover the
whole Firefox table. `browser.rs`: shortcuts through the window (zoom keys, reload, Alt+digit, back/forward gating,
taken versus passed-through keys, the zoom label and its click, the find bar's and the downloads panel's own Esc, the
panel over the page in both chromes and its "No downloads" line). `lucinanet-servo` `zoom`: steps, round trip through
the file, no-change writes nothing, no-profile writes nothing, bounds, bad and oversized files, `write_atomic`.

## Not done

Reopen closed tab, find, history, bookmarks, full screen, home, print, save, view source, dev tools,
new/private/close window have no feature behind them. The downloads panel shows only what the chrome already holds -
the rows that are running or ended in the last ten seconds - so a download from an hour ago is not there, and the
panel has no keys of its own beyond Esc: the list, its navigation and its actions are a later change. Stop on Esc
needs a stop command in the engine. The
settings crate's zoom clamp (30..500) still differs from the table (`batch1.md` item 1).

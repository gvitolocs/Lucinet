# Wiring: bookmarks

`lucinanet-bookmarks` (batch 1) connected to the browser: a star in the address field and Ctrl+D bookmark the shown page,
the engine keeps the bookmarks in `<profile>/bookmarks.json`, and the address bar suggests them. Originals are the source of
truth: Firefox `33abb900fc1646fef2e5ffed2d6b22e806ae10c1` (`@33abb90`), Chromium `e9a46735de970a8e31217f2233efa3a47a1c337d`
(`@e9a4673`). The conventions are those of `wiring-omnibox-history.md` (a pure file for the glue, tested without Servo;
atomic coalesced writes off the engine thread; a flush at exit; nothing written under `LUCINANET_PROFILE_DIR=none`).
A source is named as read only where it was fetched at the pinned revision for this wiring.

## What runs where

| Piece | File | Does |
|---|---|---|
| Saving | `crates/lucinanet-servo/src/persist.rs` `Saver<T>` | the coalescing rule (`save_due`), the one write in flight on a short-lived worker thread, the retry after a failed write, the flush at exit. Factored out of `visits.rs`, which now uses it too; the history's behaviour and tests are unchanged. |
| Store | `crates/lucinanet-servo/src/marks.rs` `Marks` | the tree over `bookmarks.json`; the star's rule (`toggle`), `is_bookmarked`, the omnibox's candidates (`entries_for`), the bounds, the unusable-file rule |
| Window to engine | `crates/lucinanet-ui/src/lib.rs` `Cmd::ToggleBookmark`, `News::Bookmarked(bool)`, `News::BookmarkHits`, and a `bookmark` step in `LUCINANET_LOADS` | the star pressed; the shown page's state; the second half of the answer to `Cmd::HistoryQuery` |
| Keys | `keymap.rs` `Action::ToggleBookmark` | `Command::BookmarkPage` (Ctrl+D) moved out of `UNWIRED`; the test `every_command_in_the_table_is_wired_or_listed_unwired` holds the list truthful |
| Star, classic bar | `browser.rs` `view` places it, `Browser::star_button` is the control | a button at the right end of the address field, `\u{2605}` when the page is bookmarked and `\u{2606}` when not; the zoom label sits left of it |
| Star, glass bar | `chrome.rs` `star_box` (the dp box) and `Part::Star`, `glass.rs` `star` (the drawing), `Browser::star_glass` (the press) | the same control in the glass top bar: the kit's `Icon::Star` / `Icon::StarFill` drawn at the address capsule's right end (the zoom label gives way to it), the click a `Cmd::ToggleBookmark`. It is laid out in dp once, so drawing and hit testing agree, and a field narrower than `FIELD_MIN` sheds it as it sheds forward |
| Shot | `crates/lucinanet-ui/src/shot.rs` `Recorded::Bookmarked` | `LUCINANET_CHROME_SHOT` replays the engine's answer, so a rendered window shows the star as the page has it, in either chrome |
| Dropdown | `address.rs` `rows`, `Omnibox::bookmarks_answered` | `suggest` is handed the bookmarks (`bookmarks: &[]` is gone); a visited page that is also bookmarked is starred by the crate |
| Engine glue | `crates/lucinanet-servo/src/engine.rs` | see "Engine hunks" |

## The star

- **Toggle.** On a page with no bookmark the star adds one; on a bookmarked page it removes **every** bookmark of the address
  (`Marks::toggle`). The window never guesses the outcome: the engine answers every press with `News::Bookmarked(state)` (and a
  `News::Note` with the reason when it refused), and the star shows that.
- **Both chromes.** The classic address bar and the glass top bar show the same thing, because both only show what the engine
  answered: the classic bar draws a toolkit button with the star glyphs, the glass bar draws the kit's vector star on its own
  canvas. Ctrl+D is the third way in, and it is chrome-independent (`keymap.rs`). Each chrome's part is one small function —
  `star_box`, `glass::star`, `star_button`, `star_glass` — called from one line of the bar, so the redesign of the top bar that
  is coming rewrites the bars and leaves the bookmark wiring where it is.
- **State** is sent when the shown tab's address commits (`notify_url_changed`), when another tab is shown (`Browser::switched` (the news it sends when another tab is shown))
  and after each press. The question is `Bookmarks::is_bookmarked(url)`, an exact match of the normalised address (a fragment is
  a different address, as in both browsers).
- **Where.** `NEW_BOOKMARK_FOLDER` = `OTHER` ("Other Bookmarks"), added last. One constant, so the bookmarks-bar piece changes one
  line; see the first row of the records.
- **Title.** The page's, trimmed; the address when the page has none or its title is a Servo error page's.
- **Address stored.** Without user name and password; web and file pages only (`http`, `https`, `ftp`, `file`).
- **Refusals** (a note in the bar, nothing changes): not a web or file page, an address over 8192 bytes, or 20000 bookmarks kept.
  Removing always works, so a full store can be emptied by the star.

## Persistence and bounds

`<profile>/bookmarks.json`, a top-level file in `profile_dir()`, in the crate's own format (`Bookmarks::to_json`, version 1),
written through `zoom::write_atomic` (temp file, `sync_all`, `rename`, `sync_all` of the directory) by `Saver`.

- **Coalescing**: the same rule as the history's (`persist::save_due`), with a 2 s interval instead of 10 s: a bookmark is a
  deliberate act and a crash should lose almost none, while a burst (a script, a future import) is still one write. At most one
  write is in flight; while it runs the store stays dirty and is due again afterwards. The snapshot is a clone of the tree; the
  JSON and the disk wait are on the worker.
- **At exit**: a second `lucinanet_ui::on_exit` hook flushes the store (`Saver::flush` joins a write in flight, then writes the
  latest state inline if it changed since that snapshot). A closed command channel flushes too.
- **Bound**: `MAX_BOOKMARKS` = 20000. It stops growth only: a person's bookmarks are never expired or cut, so a file that already
  holds more is kept whole and cannot take new ones. A file over `MAX_FILE` = 32 MiB is not read.
- **An unusable file is not overwritten.** The history starts empty and lets the next write replace a file it cannot read; that
  is fine for pages visited and wrong for bookmarks. A `bookmarks.json` that is too big, is not JSON, is not the crate's format
  or is a newer version is moved to `bookmarks.json.unreadable` (once; a second one replaces the first) and the store starts
  empty. A missing file is a new profile and moves nothing.
- **None**: with `LUCINANET_PROFILE_DIR=none` the bookmarks live in memory for
  the session (the star and the dropdown work) and nothing is written — tested in `marks.rs`
  (`no_profile_writes_nothing_and_still_remembers_the_session`) and in the real browser, where the run also gets an
  `XDG_DATA_HOME` that would catch any fallback write and stays empty. The same holds when the profile directory cannot be made:
  `engine.rs` prints that there is no profile and passes none at all (`opts.config_dir = None`), the history's rule, unchanged
  here, and the store's `Marks::load(None)`.

## Address bar

`Cmd::HistoryQuery` is answered with two messages carrying the same query id: `News::HistoryHits` (as before) and
`News::BookmarkHits`. The window re-ranks on each, in either order, and ignores both once the text has moved on (the query id)
or the dropdown is closed; typing clears the old bookmarks. The engine hands the ranker the bookmarks that contain every typed
word anywhere in title, address, tags or keyword (`Bookmarks::search`, the widest the ranker narrows from; a typed `https://`
or `www.` is dropped from the words first), at most 200, as `lucinanet_omnibox::BookmarkEntry { url, title, folder_path }`
with the folder path ("Bookmarks Toolbar/Work/Docs") for display. Ranking is the omnibox crate's.

## Records

| Decision | Source | Verdict |
|---|---|---|
| New bookmark goes to "Other Bookmarks" | Firefox `browser/components/places/PlacesUIUtils.sys.mjs` `defaultParentGuid` @33abb90 (lines 1930-1951): pref `browser.bookmarks.defaultLocation` empty gives `PlacesUtils.bookmarks.toolbarGuid`; `unfiled` only when the pref says so. Chromium `components/bookmarks/browser/bookmark_utils.cc` `GetParentForNewNodes` @e9a4673: the client's suggested save location, else the most recently modified user folder | adapt, **and a deviation from Firefox**: its default is the Bookmarks Toolbar. There is no bar yet to show that folder, so the page would vanish into a folder nobody can see; Other is the folder the manager and the dropdown can show. When the bar exists, `NEW_BOOKMARK_FOLDER` becomes `TOOLBAR`. |
| Added last in the folder | Chromium `AddIfNotBookmarked`: `model->AddNewURL(parent, parent->children().size(), title, url)` @e9a4673 | adopt |
| Press on a bookmarked page removes it | Firefox `PlacesCommandHook.bookmarkPage` (`browser/base/content/browser-places.js` @33abb90): an existing bookmark opens the edit panel (`showEditUI = !isNewBookmark \|\| StarUI.showForNewBookmarks`), whose Remove button is `removeBookmarkButtonCommand`; Chromium `components/bookmarks/browser/bookmark_utils.cc` @e9a4673: `AddIfNotBookmarked` returns without adding when `IsBookmarkedByUser` | adapt. Both browsers open an edit panel or bubble for Ctrl+D and the star; there is no panel here (glass design comes later), so the press is a toggle and pressing again undoes it. |
| Remove takes every bookmark of the address | Firefox `StarUI` hidden-popup handler (`PlacesTransactions.Remove(guidsForRemoval)`, comment "Remove all bookmarks for the bookmark's url") and `updateStarState` (`fetch({ url })` collects all guids) @33abb90; Chromium `RemoveAllBookmarks` (every non-managed node of `GetNodesByURL`) @e9a4673 | adopt |
| Star state follows the address | Firefox `BookmarkingUI.onLocationChange` / `updateStarState` @33abb90 | adopt: sent on commit, on tab switch and after a press |
| Stored address is the exposable one (no user info) | Firefox `bookmarkPage`: `URL.fromURI(Services.io.createExposableURI(browser.currentURI))` @33abb90 | adopt. `is_bookmarked` asks with the same form, so a page with and without the password is one bookmark. |
| Title is the page's, else the address | Firefox `info.title = info.title \|\| url.href` @33abb90 | adopt. An error page's title is not the page's (Firefox takes the history's title for `about:neterror`); here the address stands in, because the error page's title is the engine's own text. |
| Any URL can be bookmarked | Firefox `bookmarkPage` makes no scheme check; Chromium's `IsValidBookmarkURL` was not read | reject, as a limitation: only web and file pages. `about:blank`, `data:`, `blob:` and `javascript:` are not worth keeping and `javascript:` is dangerous in a list. |
| Entry cap | none in either browser | ours: 20000, growth only, see above |
| Coalescing, atomic write, flush at exit, none-profile | `wiring-omnibox-history.md` | adopt, through the shared `Saver` |
| Bookmarks in the dropdown, `bookmarked` flag on a visited row | `lucinanet-omnibox` (its PORTING.md; Chromium `bookmark_provider.cc`) | adopt the crate's decisions; the wiring only feeds the crate. The candidate filter (substring) is wider than the crate's rule (word starts), so nothing the crate would rank is lost. |
| `Bookmarks::search` as the candidate filter | the crate's own (title 3, tags and keyword 2, address 1) | adopt as a filter only; the omnibox crate ranks |
| Firefox's `Ctrl+D` also stores the page's character set | `bookmarkPage` `setCharsetForPage` @33abb90 | reject; nothing in the engine uses it |

## Engine hunks

Line numbers of the branch head, for the engine chat's review (`git diff main -- crates/lucinanet-servo/src/engine.rs`); the
decisions are all in `marks.rs`. See the commit message of the final commit for the exact ranges.

`crates/lucinanet-servo/src/engine.rs`: import `Marks`, `Toggled`; the `marks` field of `Delegate`; `Delegate::marks()` and
`is_bookmarked()` helpers; `News::Bookmarked` at the end of `notify_url_changed` and in `Browser::switched` (the news it sends when another tab is shown);
`Browser::toggle_bookmark`; `Delegate` built with `Marks::load(profile)` and a second exit hook; the loop's `Cmd::ToggleBookmark`
arm and the `News::BookmarkHits` after the history's answer; the flush when the command channel closes; `tick`; the `apply`
no-op arm. `main.rs`: `mod marks; mod persist;`. `Cargo.toml`: `lucinanet-bookmarks`.

## Proof, headless

`--render` alone writes the page; the star is in the bars, so the run also asks for the window:

```
env LUCINANET_CHROME=classic LUCINANET_PROFILE_DIR=<dir> LUCINANET_CHROME_SHOT=<window.png> \
    LUCINANET_LOADS=<file: a `bookmark`, or a `click <x> <y>` on the star, then a `wait`> \
    target-fullrust-x86/probe/lucinanet-servo --render http://127.0.0.1:8177/star.html <page.png> 1280x800
```

Every star state the picture can show comes from the engine's own `News::Bookmarked`, replayed by `shot.rs`; the log line
`render: bookmark N on true` is the engine's answer, not the window's guess. The runs (plain, pressed by click, pressed by the
step, read back from the same profile, `none`, both chromes) are in `~/scratch/lucinanet/land-bookmarks/proof.sh`, and
`stars.py` there reads the PNGs and prints the accent-pixel box that changed in the bar — the pictures and their numbers are the
landable evidence, the script only makes them repeatable.

## Not done (follow-ups)

What `lucinanet-bookmarks` already supports and this piece does not use:

- **Bookmarks bar** under the address bar: `Bookmarks::children(TOOLBAR)`, `walk` for the tree, `move_to` for dragging (Chromium's
  `BookmarkModel::Move` index rules), `add_separator`, `add_folder`. Then `NEW_BOOKMARK_FOLDER` becomes `TOOLBAR`.
- **Manager page** (`show bookmarks`, Ctrl+B / Ctrl+Shift+O, still `keymap::UNWIRED`): `walk`, `rename`, `set_url`, `set_tags`,
  `set_keyword` (Firefox keyword = Netscape `SHORTCUTURL`; the omnibox crate can take keyword engines), `remove` (subtree),
  `move_to`, `search`, `dedupe(folder, recursive)`.
- **Import and export**: `import_netscape_html(html, into, ImportOptions { skip_duplicates }, now_us)` and
  `export_netscape_html()` (Firefox's and Chromium's HTML file), `import_places_json` / `export_places_json` (Firefox's backup
  JSON), each with an `ImportReport`. Needs a file picker and the downloads/save path; both importers are bounded (folder nesting
  capped at 48) but a file-size cap belongs in the wiring.
- **An edit panel** on the star (name, folder, tags) and a "removed - undo" line: the glass design.
- **Edit of a bookmark's title when the page title arrives late** (a bookmark made before the title loaded keeps the address as
  its title); Firefox updates a bookmark's title only through the panel.
- **Private windows**: nothing is bookmarked there once they exist (the star must not write); `Marks` has no per-tab key, so the
  window must not send `ToggleBookmark` from a private tab.
- **Sync, favicons, tags UI, "Bookmark all tabs"** (Chromium `IDC_BOOKMARK_ALL_TABS`).
- **Settings**: the `suggest_bookmarks` flag of `lucinanet-settings` is not honoured until the settings wiring (like `suggest_history`).
- **The star glyph** (U+2605 filled, U+2606 empty) is the *classic* bar's, and depends on the font: checked on nezopts DejaVu
  only. It must be checked on Junos fonts, and replaced by a drawn shape if it is missing there. The glass bar has no such
  dependency: it draws the kit's vector `Icon::Star` / `Icon::StarFill`.
- **The star with one bar for both chromes**, which main is doing: `chrome::Layout` will lose the `Mode` choice and the classic
  bar's own placement, so `view` will call `star_box` for the box and one of `star_button`/`star_glass` for the press according to
  what it draws. Both are one-line calls; the rule, the drawing and the press are in the four functions and move with them.
- **Private-window guard for the omnibox rows**: once private windows exist, bookmark rows (and the star) must not be offered or
  written from a private tab, as for the history.

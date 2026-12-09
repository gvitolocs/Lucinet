# Wiring: omnibox and history

`lucinanet-omnibox` and `lucinanet-historydb` (batch 1) connected to the browser: the address bar classifies what Enter
does with `lucinanet-omnibox`, shows a suggestions dropdown from the pages the engine has recorded, and the engine records
visits into `<profile>/history.json`. Originals are the source of truth: Firefox
`33abb900fc1646fef2e5ffed2d6b22e806ae10c1`, Chromium `e9a46735de970a8e31217f2233efa3a47a1c337d`. The conventions are those of
`wiring-shortcuts-zoom.md` (a pure file for the glue, tested without Servo; `zoom::write_atomic` for the file; nothing
written under `LUCINANET_PROFILE_DIR=none`). Where a choice was a judgement it is in the table below with adopt / adapt /
reference / reject, and a source is named as read only where it was fetched at the pinned revision for this wiring.

## What runs where

| Piece | File | Does |
|---|---|---|
| Enter | `crates/lucinanet-ui/src/address.rs` `go_for`, `to_url` | `lucinanet_omnibox::classify` to `Go { url, search }`; `to_url` is the old function's replacement (browser.rs no longer has one) |
| Rows | `address.rs` `rows`, `Omnibox`, `Dropdown` | `lucinanet_omnibox::suggest` over the pages the engine answered, bookmarks from the engine (`wiring-bookmarks.md`), remote `&[]`, plus a "search for" row under host-like text |
| Keys, mouse, drawing | `crates/lucinanet-ui/src/browser.rs` `omnibox_keys`, `omnibox_click`, `omnibox_draw`, `complete_inline`, `go`, `open` | Up/Down/Esc while the field has the keyboard, a click on a row, the dropdown over the page, the inline completion |
| Window to engine | `crates/lucinanet-ui/src/lib.rs` `Cmd::LoadTyped`, `Cmd::HistoryQuery`, `News::HistoryHits`, `on_exit`, `exit_now` | a load from the bar is a typed load; a query for pages and its answer; a hook for the engine's flush at exit |
| Recording | `crates/lucinanet-servo/src/visits.rs` `Visits` | the rules of a visit, the file, the bound, the coalescing; no Servo in it |
| Engine glue | `crates/lucinanet-servo/src/engine.rs` | `notify_url_changed` / `notify_page_title_changed` / `notify_load_status_changed` call `Visits`; `Cmd::LoadTyped`, `Back`, `Forward`, `HistoryQuery` in the loop; `tick` each pass; flush on disconnect and at exit |

## Recording a visit

A visit is recorded when a top-level load **completes** (`LoadStatus::Complete`), under the address that committed
(`notify_url_changed`), with the title the web view shows then. Rules (`visits::worth_recording`, `Visits::committed`):

- Web and file pages only (`http`, `https`, `ftp`, `file`); `lucinanet-historydb` refuses the rest (`about:`, `data:`, `blob:`,
  URLs over 2000 bytes, URLs with user info) itself.
- Not an error page. Servo's net error pages keep the failed address; the embedder sees only their title (`Error loading
  page`, `Certificate error`, from `resources/neterror.html` and `badcert.html` of the pinned Servo fork). That title is the mark
  (`is_error_title`). The same titles never overwrite a recorded page's title.
- Not a Back or Forward (the window sends them through `Cmd::Back` / `Cmd::Forward`, which the engine notes as `How::Traversal`).
- Not the same address again (reload, `pushState` to the same URL): no second visit.
- Not a load that never completed (the person navigated away first).
- Sub-frames never reach `notify_url_changed`: the delegate hears only the top-level web view. A pop-up is a tab of its own
  and is a visit like any other tab's page. An incognito session is no visit at all (LN-C014): the window starts its engine
  with `Starting::incognito` and can change it later with `Cmd::SetIncognito`, and the engine answers by switching
  `Visits::set_recording` off, so neither the address nor the title of those tabs reaches `history.json`. Its profile is a
  temp directory removed at exit (`engine.rs` `ephemeral_profile_dir`), not the persistent one, so the HTTP cache and the
  cookies go there and nowhere else.
- Typed or link: a load that began in the address bar (`Cmd::LoadTyped`) is `Transition::Typed`; the first committed address
  after it takes the flag, so a redirect target is the typed visit (the source is not visible to the embedder). Everything
  else is `Transition::Link`. A typed text that became a search is stored with `Source::Search`, as in Firefox, which keeps
  result pages out of the typed boost of the frecency (`lucinanet-historydb` PORTING.md, deviation 1).
- Visit time is the commit time; the title is read at completion, and a title that arrives later is set on the recorded page.

## Persistence and bounds

`<profile>/history.json`, a top-level file in `profile_dir()`, in `lucinanet-historydb`'s own format (`HistoryDb::to_json`,
version 1; the redb `Store` of the profile was not used: the crate already owns a deterministic JSON and a whole-file
rewrite is what a 20000-page history costs on this hardware, a few MB). Written through `zoom::write_atomic` (temp file,
`sync_all`, `rename`, `sync_all` of the directory), never a copy of it.

- **Coalescing** (`visits::save_due`, a pure function): the file is written when something changed and at least 10 s have
  passed since the last write (or, before the first write, since the first change); the engine loop asks every pass
  (`Visits::tick`). A failed write is retried at the next interval.
- **Off the engine thread**: `Visits::tick` only decides. When the file is due and no write is in flight it clones the
  history and hands the snapshot to a short-lived worker thread, which serialises it and does the two fsyncs; at most one
  write is in flight, and while it runs the history stays dirty and is due again afterwards. The clone is a memory copy;
  the JSON and the disk wait are not on the thread that drives frames.
- **At exit**: the process ends with `_exit` (SpiderMonkey's destructors abort otherwise), so the engine registers a hook
  (`lucinanet_ui::on_exit`) that `lucinanet_ui::exit_now` runs before `_exit`. Both `main` (`--render`) and `desktop::run` end
  through it; a closed command channel flushes too. `flush` joins a write in flight, then writes the latest state inline if it
  changed since that snapshot. A crash or a kill loses at most the last 10 s of visits.
- **Bound**: at most `MAX_PAGES` = 20000 pages. Past it, `trim` cuts back to `TRIM_TO` = 18000 (so the next few hundred
  visits do not each cut again), removing the pages whose last visit is oldest. `MAX_VISITS_PER_PAGE` = 100 is the crate's.
  A file with more pages than the limit is cut the same way on load. A file over 32 MiB is not read; an unreadable or
  foreign-version file starts an empty history and is replaced by the next write.
- **None**: with `LUCINANET_PROFILE_DIR=none` (or a profile directory that could not be made) `Visits` holds the session in
  memory (the dropdown still works) and writes nothing.

## Address bar

- **Enter.** `classify` decides. Plain URLs and search terms read as before (the old `to_url` tests moved to `address.rs`
  unchanged and pass: `https://example.com/a`, `example.com`, `lucina os` to `https://duckduckgo.com/html/?q=lucina+os`,
  blank is none). The crate is wider: `localhost:3000`, IP literals, `?terms`, file paths, scheme typos and `javascript:`
  (searched, not run) now follow the originals.
- **Default engine.** `SearchEngine::duckduckgo_html()`, the same template as `lucinanet-settings`' built-in `duckduckgo`
  engine (`https://duckduckgo.com/html/?q={searchTerms}`). The settings crate is not a dependency yet: nothing reads a
  `prefs.json`, so the choice, the keyword engines and the `suggest_history` / `suggest_bookmarks` / `suggest_remote` flags
  are not honoured until the settings wiring.
- **Dropdown.** Rows come from `suggest` (max `MAX_SUGGESTIONS` = 8, the heuristic row first). For host-like text that Enter
  opens as an address (`Action::Navigate { typed_scheme: false }`) a last row "`text` — search" is added, with the crate's
  `Kind::KeywordSearch`, which the crate defines as exactly "the plain default-engine search of the whole typed text".
  Rows show at once from the search and address rules; the history comes when the engine answers `Cmd::HistoryQuery` (the
  window never waits). A late answer for text that has moved on is ignored (a query id).
- **Candidates.** The engine answers with up to 200 pages matching every typed word anywhere in address or title
  (`MatchBehavior::Anywhere`), best frecency first, as `lucinanet_omnibox::HistoryEntry`; the ranking itself is the crate's.
- **Keys.** Down/Up move over the rows and stop at the ends; the field shows the highlighted row's text (the typed text on the
  first row). Enter opens the highlighted row if the person moved off the first, else classifies the field. Esc puts the
  page's address back and closes. A click on a row opens it, and the page gets no part of the click. Losing the keyboard
  (a click on the page, a tab switch, Ctrl+T) closes the dropdown.
- **Inline completion.** The crate puts it on the first row only, when the caret is at the end and the last edit did not
  delete. It is applied when the history answers, only if the field still holds exactly the typed text with the caret at its
  end: the tail is appended and selected, so the next key replaces it. Enter then opens the completed address.
- **Drawing.** The toolkit's own rectangles and text (the `<select>` list's look: accent border, panel fill, `selection`
  highlight). No new design; `docs/design/browser-glass.md` comes later.

## Unfocused address display: what the wiring needs

`lucinanet_omnibox::display` is landed and pure, and nothing calls it yet, so the bar still shows the address whole: a long
Google sign-in query buries the site name exactly as before. Two functions wait in `crates/lucinanet-ui`:
`display::unfocused_display(url, registrable_domain, max_chars)`, called on the page's committed address while the field has
no keyboard (`address.rs`' display text, `browser.rs`' `omnibox_draw` for the two colours — `Display::domain` in the strong
one, the rest dimmed, `Display::elided` telling the field it is short of the full address), and
`display::focused_scroll(text_chars, caret_chars, max_chars)` for the offset in characters while it does. `max_chars` comes
from the caller's own glyph measurement: the crate counts Unicode scalar values and knows nothing of fonts.

The third input is not the UI's to invent. `registrable_domain` is the host's eTLD+1 from the Public Suffix List, and the
engine side has to compute it, because Servo already embeds the whole list and this crate deliberately embeds none (its
`PORTING.md`, choice 14): `net_traits::pub_domains::reg_suffix(host)` (`components/shared/net/pub_domains.rs:147` of the
pinned fork, backed by the `Resource::DomainList` data resource `public_domains.txt`). It returns a suffix of the host, not
an `Option`, and when the host has no registrable domain the registrable suffix **is** the public suffix, so the glue says:

```rust
let host = url.host_str()?;
let public = net_traits::pub_domains::pub_suffix(host);
let registrable = net_traits::pub_domains::reg_suffix(host);
let registrable_domain = (registrable != public).then_some(registrable);
```

which is `None` for `localhost`, a single-label host, a bare `co.uk` and a host the list cannot place. Send it with the
address over the existing window channel (a `News::` beside `HistoryHits`, or the current-page state `address.rs` already
reads) rather than recomputing it in the UI: the value must describe the same host the display is built from. Pass it in the
canonical form `url::Url::host_str()` gives — punycode for an international host — since the crate maps that onto the host as
displayed by label. `None` is an answer, not a failure: the whole host is then what the strong colour covers and the `www.`
stays, neither being knowable without the list. An IP literal needs nothing special: `reg_suffix` does run on a numeric host,
but the crate ignores a value for a host that is not a domain name.

## Records

| Decision | Source | Verdict |
|---|---|---|
| A visit is not added for Back/Forward, and not for an error page | Firefox `docshell/base/nsDocShell.cpp` `ShouldUpdateGlobalHistory` (`LOAD_BYPASS_HISTORY`, `LOAD_ERROR_PAGE`, `LOAD_CMD_HISTORY` return false), read @33abb90; Chromium `chrome/browser/history/history_tab_helper.cc` `if (!navigation_handle->ShouldUpdateHistory()) return;`, read @e9a4673 | adopt. Both rules are the originals'. Servo gives no load type for an error page, so the page title stands in for `LOAD_ERROR_PAGE`. |
| A reload is a visit | `nsDocShell.cpp` (the reload branch around `AddURIVisit(aURI, previousURI ...)` sets the previous URI to the same address), read @33abb90 | reject, as a limitation. Servo's `notify_url_changed` does not fire for a reload of the same address, and `Transition::Reload` does not count in `visit_count` (`lucinanet-historydb`), so nothing is lost for ranking. |
| Visit added when the load starts | Firefox `nsDocShell.cpp` calls `AddURIVisit` in the commit path (the call at ~11050, in the function that also decides `updateGHistory`, @33abb90; the function was not read through), the title is set later | adapt. We add at load complete so that an error page is known by its title and an abandoned load leaves nothing. A page that never completes is not recorded. |
| Redirect sources are recorded as `Redirect*` visits with `from` | `lucinanet-historydb` PORTING.md deviation 3 | reject, as a limitation. Servo reports only the final address; the typed flag goes to the redirect target. `recompute_frecency(.., is_redirect)` is not called. |
| Same-document navigations (hash, `pushState`) | Chromium records them (`history_tab_helper.cc` handles `IsSameDocument`, read @e9a4673); Firefox has an `AddURIVisit(aNewURI, aCurrentURI, 0)` for the pushState path (`nsDocShell.cpp` ~11431, seen in a search, not read through) | reject for now: a changed hash is not a visit here (it has no completion). Same address again is never a second visit. |
| Entry limit, oldest first | Firefox `toolkit/components/places/PlacesExpiration.sys.mjs` @33abb90: the limit is the database budget (`DATABASE_MAX_SIZE` 75 MiB) over the average row size, 100000 pages if unknown; `QUERY_FIND_VISITS_TO_EXPIRE` takes the oldest visits first when over the limit. Chromium `expire_history_backend.h` @e9a4673: "more than 90 days old" | adapt. A fixed 20000 pages, because the file is rewritten whole and Juno has 4 GB and no swap. Oldest page first. |
| Firefox spares the last 7 days when over the limit | `QUERY_FIND_VISITS_TO_EXPIRE` (`visit_date < ... '-7 days'`), same file | reject. It protects bookmarks, which are not wired yet; the hard bound matters more. Revisit now that bookmarks exist (`wiring-bookmarks.md`). |
| No age limit; Chromium's 90 days | `expire_history_backend.h` | reject. Firefox's frecency decays old visits (30 day half-life in the crate); a page stays until the limit pushes it out. |
| File format | `lucinanet-historydb` `to_json` | adopt. The profile's redb store was weighed and not used: nothing here needs transactions, and `zoom.json` already sets the convention. |
| Search typed in the bar is a typed visit from the search source | `lucinanet-historydb` PORTING.md (deviation 1, `source NOT IN (1, 3)` in the frecency SQL) | adopt. |
| "Search for" row under host-like text | Chromium's omnibox keeps the verbatim search under a URL-like input; the task asked for the row | adapt, using `Kind::KeywordSearch` (see above). |
| Up/Down move over rows and put the row's text in the field; Esc reverts and closes; click opens | Firefox urlbar and Chromium omnibox behaviour, as remembered; not re-read for this wiring | reference. |
| Inline completion on the first row only | `lucinanet-omnibox` `Suggestion::inline_completion` (crate PORTING.md, Chromium `url_prefix.cc`, Firefox autofill) | adopt the crate's decision; the wiring only applies the tail. |
| Remote search suggestions | `lucinanet-omnibox` takes them as an argument | reject for now: nothing is fetched over the network in this piece. The `remote` argument is `&[]`. |
| Bookmarks in the dropdown | `lucinanet-bookmarks` | wired by `wiring-bookmarks.md`: the engine answers `Cmd::HistoryQuery` with `News::BookmarkHits` too, and `rows` is handed them. |

## Engine hunks

Line numbers are of the branch head, for the engine chat's review (`git diff main -- crates/lucinanet-servo/src/engine.rs`).
Everything with a decision in it is in `visits.rs`.

`crates/lucinanet-servo/src/engine.rs`: import `Visits`, `How`, `now_us` (30); the `visits` field of `Delegate` (104-105);
`Delegate::visits()` helper (184-189); `notify_url_changed` first line (200); `notify_page_title_changed` (228);
`notify_load_status_changed` Complete (236-238); `Browser::close` forgets the tab (430); `Delegate` built with
`Visits::load(profile)` (805) and the exit hook (807-811); the loop's new arms `LoadTyped`, `HistoryQuery`, `Back`/`Forward`
(887-898); the flush when the command channel closes (904-907); `tick` (975); the `apply` no-op arms (1023-1029).

`crates/lucinanet-servo/src/main.rs`: `mod visits;`. `crates/lucinanet-servo/Cargo.toml`: `lucinanet-historydb` and
`lucinanet-omnibox`.

## Credentials in addresses

An OAuth redirect puts a secret in the address: `https://app/cb?code=...` (authorization-code flow) or
`https://app/cb#access_token=...` (implicit flow). `history.json` is a cleartext file on `/data`, so what is recorded is the
address passed through `lucinanet_historydb::redact_url`. Firefox and Chromium record such addresses as they are (their
stores sit in the OS account's profile); this is our adaptation for a cleartext store.

- Names (whole name, case-insensitive, after percent-decoding, so `%63ode` is `code` and `codeX` is not): `code`, `token`,
  `access_token`, `id_token`, `refresh_token`, `oauth_token`, `oauth_verifier`, `code_verifier`, `auth`, `authorization`,
  `session`, `sessionid`, `session_id`, `sid`, `key`, `api_key`, `apikey`, `password`, `secret`, `client_secret`, and
  Google's sign-in flow state `ifkv`, `dsh`, `tl`, `rapt`, `gxf`, `osid` (one-time flow, form and session tokens on
  `accounts.google.com/v3/signin`; `cid` is a client id, `authuser` an account index, `hl`, `flowName`, `flowEntry`, `service`,
  `ec`, `pstMsg` are flow labels: none is a secret, so they are not listed and are kept outside sign-in paths)
  (`SECRET_PARAMS`). `state` is not a credential on its own; it travels with `code`, which already triggers.
- A name in the query: the whole query and the fragment are dropped. A name in the fragment (`#a=b&c=d`, also after a `?`
  inside it, `#/cb?code=...`): the fragment is dropped and the query kept. Anything else, `#/settings` included, is unchanged.
- Sign-in pages: when the path (lower-cased, host excluded) contains `/signin/`, `/login`, `/oauth`, `/authorize`, `/auth/` or
  `/sso` (`FLOW_PATHS`), the whole query and the fragment are dropped whatever the parameters are called, because the page is
  itself a credential flow and its parameter set changes without notice. Host and path stay, so the place is still recorded.
  This over-matches on purpose (`/login.php`, `/oauth2/...`); a path like `/blog/author` or a host like `login.example.com` does not match.
- URL-valued parameters (`continue`, `redirect_uri`, `redirect`, `url`, `next`, `return_to`, `returnurl`, `return_url`): the
  value is decoded and, if it is an `http(s)` address that the same rules would change, that parameter alone is dropped
  (`?continue=https%3A%2F%2Fapp%2Fcb%3Fcode%3Dx&hl=da` becomes `?hl=da`). It nests up to 3 levels, and beyond that any such
  address is dropped. A harmless inner address (`continue=https://www.youtube.com/signin?...`) stays.
- Only `http`/`https` addresses, and text with no scheme (which cannot be parsed); it never panics and is linear in the input.
- Credentials in the authority (`https://user:pass@host/`) are not redacted but never stored: `can_store` refuses any
  `http(s)` address with a `@` before its path, which is Firefox's rule as well. `tests::REAL_ADDRESSES` pins both halves.
- `HistoryDb` applies it itself (`record_visit`, `page`, `set_title`, `recompute_frecency`, `remove_url`), so the redacted
  form is what is stored, indexed, shown as a suggestion and looked up, and two logins to the same page are one place. A
  `history.json` written before this is cleaned as it loads; a page whose cleaned address is already loaded is dropped.
- The live navigation is untouched; titles are not scrubbed.

### Where else an address could be written

`HistoryDb` is the only way into `history.json`, and `Visits` (engine: `committed`, `titled`, `completed`) is the only way
into `HistoryDb`; the expiry path (`visits::trim`) and the suggestion path (`candidates`) read addresses back out of the
store, so they see only the redacted form. The other places the browser writes something an address was derived from were
checked and need nothing:

- `zoom.json` (`lucinanet-servo/src/zoom.rs`) keys its rows by host (`SiteZoom::set`), never by an address.
- `errors.jsonl` (`lucinanet-errlog`) keeps `host` and the last path segment (`host_of`, `file_of`), and cuts a URL inside
  a message at its first `?` or `#` and drops its user info (`redact_detail`); a query cannot survive into the file.
- The history-depth ledger (`lucinanet-history::ledger`, `engine.rs` `HistoryDepth`) holds the tab's own back/forward
  addresses to count them; it never writes, and those addresses must stay whole for Back and Forward to work.
- `persist.rs` (`Saver`) moves whatever bytes a store hands it; it has no address of its own.
- `bookmarks.json` (`lucinanet-servo/src/marks.rs`) stores the address **as it is**, deliberately: a bookmark is a place the
  person chose to keep, and redacting it would break the destination it points at. History is the opposite — it is written
  without anyone choosing — which is why the rule sits there and not here. Firefox and Chromium keep bookmarks verbatim too.
- A page dump (`Cmd::Dump`) writes what the person asked for, to a path they chose; it is not history.

## Not done

- Known gap: error pages are recognised **by title only** (`Error loading page`, `Certificate error`). A real page with
  exactly such a title is not recorded, and an error page whose title differs would be. Servo gives the embedder no load
  type for an error page; when it does, `visits::is_error_title` is replaced by that.
- Remote search suggestions (needs the network piece and `suggest_remote`), the keyword engines and
  the default-engine choice from `lucinanet-settings` (needs `prefs.json`), the `suggest_*` flags.
- A history page and "clear browsing data" (`show history`, `clear browsing data` are still `keymap::UNWIRED`); the crate has
  `remove_url` and `remove_range` for them.
- Redirect chains, reloads and same-document navigations as visits (Servo reports none of them to the embedder).
- A private window: nothing records there once it exists.
- The glass look of the dropdown.

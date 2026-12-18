# Wiring: the session error log, and `about:errors`

`lucinanet-errlog` (merged, pure) connected to the browser: every script exception, missing API, failed document, engine panic
and page that never finished loading is one line of `<profile>/errors.jsonl`, and `about:errors` is those lines as a page. The
conventions are `wiring-bookmarks.md` and `wiring-omnibox-history.md`: a pure crate for the rules and a small glue module for the
clock, the threads and the environment; nothing written under `LUCINANET_PROFILE_DIR=none`; a flush at exit. Every decision below
that is about a running process is in the glue; the three that are about the log itself are in the library, named as such below.

Nothing here is the page's secret. The log is hosts, file names, line numbers, symbol names and counts; it holds no page content,
no cookie, no query string and no form value, because the constructors that could take them (`host_of`, `file_of`,
`redact_detail`) take nothing else. That is the design, not a setting.

The library was changed by the polish, and only in the three places a decision belongs to it rather than to a browser: the
`Target` a `Clear` control names and the `Log::clear` that acts on it, the `Page` the list page is drawn from (the per-host
links, the `Clear all` link, the notice line and `Lines`, which is what the footer needs in order to say where the lines
actually are), and `render_clear_ask` for the page that asks before it takes anything away. Minting a link, spending a token
and reading the settings file stay in the glue, because they are about a running process.

## What runs where

| Piece | File | Does |
|---|---|---|
| Library | `crates/lucinanet-errlog` | the five kinds, the redaction, the dedupe key and the doubling, the caps and generations, `read_sessions`, `group_by_host`, `render_html`; and since the polish the `Target`/`Log::clear`/`clear_files` pair and the `Page` the controls are drawn from |
| Glue | `crates/lucinanet-servo/src/errlog_glue.rs` | the clock, the session number, the queue and the writer thread, what each engine hook *means*, the 30-second timer, the missing-API counts, the panic hook, the `about:errors` document and its three addresses, the token book, the switch read from the settings, the Juno line |
| Settings | `crates/lucinanet-settings` | the `privacy.error_log` field, its default (`true`), its place in `prefs.json` and its lenient read. Read by the glue at start; nothing in LucinaNet writes that file yet |
| Engine | `crates/lucinanet-servo/src/engine.rs` | see "Engine hunks" |
| Window | `crates/lucinanet-ui` | nothing. `about:errors` is an address, and an address is already wired: `lucinanet-omnibox/src/classify.rs:83` lists `about` among the navigable schemes, `Cmd::LoadTyped` carries it, and `display.rs:54` keeps a host-less scheme's text in the field, so the bar shows `about:errors` as typed |

## The five events

| Kind | Recorded from | What the line holds |
|---|---|---|
| `ScriptException` | `Delegate::show_console_message` at level `Error`; the message is read with `parse_console` | page host, the script's file name, the line, the message redacted |
| `MissingApi` | the same hook, when `missing_name` knows the shape | page host, the name, how often this page asked for it |
| `ResourceFailed` | `Delegate::notify_page_title_changed` with one of the engine's error titles (`visits.rs:37`) | page host, the class (`tls`, `unreachable`) |
| `EnginePanic` | `std::panic::set_hook`, chained, and `notify_crashed` (`engine.rs:347`) | the tab's address host, the source file's last two segments, the message's first line |
| `PageNeverLoaded` | `NeverLoaded<WebViewId>`, ticked from the loop (`engine.rs:1166`, 250 ms) | the address, the budget in seconds |

- **The exception, and its shape.** `components/script/dom/globalscope/globalscope.rs:2482` sends the embedder
  `format!("Error at {}:{}:{} {}", filename, lineno, column, message)` at `ConsoleLogLevel::Error`. `parse_console` cuts that back
  into script, line and message — the location is cut at its last two `:`-separated numbers, so `http://127.0.0.1:8177/app.js`
  keeps its port. A fault the engine reports with no usable location is still logged: an
  opaque/cross-origin source arrives as `Error at :<line>:<col> …` with an empty script, and an unhandled
  rejection or a parse/link failure may arrive with no `Error at …` prefix at all — `parse_console` also
  accepts a message that *starts* with `Uncaught`, `Unhandled`, `Script error`, or an error-constructor name
  (`TypeError:`, `ReferenceError:`, `SyntaxError:`, `CompileError:`, `LinkError:`, …), with script empty and
  line 0 standing for "the engine did not say where". A level-`Error` line that is neither — a page's own
  `console.error("some sentence")` — is its opinion and is not logged: one line per exception, never two.
- **The missing API.** `LUCINANET_JS_MISSING_LOG` is not produced anywhere — not by this tree, not by the engine fork; it is only
  planned (`~/Projects/Lucina/LucinaNet-js/docs/missing.md:102`). The fork was therefore not touched, and the event is derived
  from the messages the engine already reports: ``X is not defined``, `X is not a function` and
  `Cannot read properties of undefined (reading 'y')` / `Cannot read property 'y' of undefined`. The engine puts the name it does
  not know between backticks (``ReferenceError: `fetch` is not defined``, as the built binary prints it), so the quotes come off
  before the name is read. `missing_name` returns the name for those and `None` for everything else, so a message is one event or
  the other. `MissingCounts` counts per (page host, redacted name) — the library's own dedupe key, so the number written is the
  number the log means.
- **The failed document.** The only load failure that reaches an embedder of this fork is the engine's own error page: the title
  says `Error loading page` or `Certificate error` (`error_class` → `unreachable` / `tls`), and the address that failed is still
  the webview's. See "Not done" for the 4xx/5xx and dns/reset classes the spec asked for and this build cannot see.
- **The panic.** `install_panic_hook` chains rather than replaces: it keeps the hook that was there (a debugger,
  `LUCINA_APP_TRACE`, a test's own capture) and then writes one `EnginePanic` line and flushes, because after a panic the next
  hook may be the last chance. The sink it writes to is the queue alone, cloned before the delegate exists — a panic can happen
  on a thread that has no delegate to ask. `notify_crashed` is the same kind with the tab it killed.
- **The page that never loaded.** `LoadStatus::Started` comes from the *script* thread
  (`components/script/dom/document/document.rs:1624`), so it exists only once a document does; a DNS lookup that never answers
  would produce no hook at all. The wait is therefore armed twice: when the bar asks for the address (`Cmd::LoadTyped`) and again
  when the document begins, the later call winning. It is cancelled by `Complete` or `Stopped` and by the tab closing, and the
  loop's 250 ms pass asks `expired` for whatever has used up its 30 seconds. One event per navigation: an expired entry is
  dropped, and a reload re-arms.
- **The tab.** Servo's `WebViewId` is not a number a person can use, so `Browser::tabs_changed` hands the log the whole map from
  the strip (`remember_tabs`) and every event carries the strip's number. A pop-up's first error can arrive before the strip is
  rebuilt, and is filed under tab 0 rather than under a guess.

## Session, queue and file

One `Log` per run, in `profile_dir()`. `next_session` reads the directory's own lines and takes the highest session above zero
plus one; with nothing readable it takes the clock in seconds, so a first run has a number no two runs of one machine share.

The engine thread never waits for a disk. `ErrLog::start` makes a `sync_channel(64)` and one thread named `errlog` that owns the
`Log`; a hook builds the event and `try_send`s it, and a full queue drops the event with one line to stderr. A log that costs a
frame is a log that gets turned off, and the lines it would have missed are the ones the console printed anyway.
`Sink::flush` is the only wait: `about:errors` and the exit hook send a token and wait at most 500 ms for it back.

- **`<profile>/errors.jsonl`**, one JSON object per line, appended. The library's bounds, not the wiring's: 256 KiB per
  generation and three generations kept (`GENERATIONS`), 500 lines per session and then one `Truncated` line saying how much it
  left out. An exact repeat is counted and written again only when its count reaches the next power of two.
- **`LUCINANET_PROFILE_DIR=none`**: `Log::memory(session)` behind the same `Mutex`, appended on the engine thread — there is no
  disk to keep off, and `about:errors` still answers for as long as the run lives. The same fallback covers a profile directory
  that cannot be written (the writer thread says so once on stderr) and a profile with no thread to spawn.
- **`LUCINANET_ERRLOG=0`**, or `privacy.error_log` false in the profile's `prefs.json`: nothing starts. No queue, no thread, no
  file, no Juno line. `about:errors` still answers from the file that is already there, with a notice above the tables saying
  that this run writes nothing and naming which of the two switches said so — a person who turns the log off usually wants to
  read what it caught, and to delete it, and the page must not go blank on them for the first and lie for the second. See "The
  switch" below.
- **At exit**: the process ends through `libc::_exit`, so a third `lucinanet_ui::on_exit` hook flushes the log, as the history and
  the bookmarks do; a closed command channel flushes too. A run that is killed outright loses what was still on the queue.
- The first lines on stderr say which of these is in force and what session the run is, so that "the lines are mine" is
  answerable from the file.

## The switch

Two ways to stop the log, and one of them wins. `errlog_glue::start` reads both, once, before the queue exists — a switch that
is checked per event is a switch that can be turned off only by a rebuild:

| Says | Where | Wins |
|---|---|---|
| `LUCINANET_ERRLOG` | the environment | yes: `=0` is off whatever the file says, and `=1` is on whatever the file says |
| `privacy.error_log` | `<profile>/prefs.json`, the settings crate's own file and the settings crate's own read | no, but it is the one a person *sets* rather than the one a person types once |
| `true` | `Privacy::default()` | only when neither spoke |

- **The env wins because the variable is the emergency exit.** The settings file is the durable choice; `LUCINANET_ERRLOG=0` is
  what you type when the browser is not doing what you asked, including in a run whose `prefs.json` you cannot open. `=1` in
  front of a file that says false is therefore not a contradiction but a feature, and it is the only way to answer "is it off
  because I set it, or because something set it" until there is a settings page.
- **The default is `true`, with no Firefox behind it.** Every other field in `Privacy` copies a Mozilla pref and cites it; this
  one has none, and the reason is in the schema: the alternative to a record the person can read is no record at all, and what
  the record holds is a host, a name and a count. `about:errors`'s footer points at the field by name for the same reason: a
  page that says "turn it off in the settings" when there is no setting is the bug this section exists to close.
- **A file that cannot be read leaves the log on.** `Settings::from_json` answers `TooNew` for a file from a newer LucinaNet and
  `Syntax` for one that is not JSON; both land in `error_log_in_prefs`' `Err` arm, which is the default. A damaged settings file
  silencing the diagnostics would be a damaged settings file hiding its own damage. A field of the wrong shape is the settings
  crate's own lenient case: it costs that field, says so as a `Warning`, and the default — on — comes back.
- **Read once, at start, and never again.** Nothing in LucinaNet writes `prefs.json` yet — `lucinanet-settings` had no consumer at
  all before this slice, and there is no settings UI to notice a change — so there is nothing mid-run to reload; a `SIGHUP`-style
  reload belongs with the settings page, not here.
- **The reason is kept** (`ErrLog::why`, a `Reason`) and said twice: on stderr at start and as the page's notice, from the same
  `words()`. The two places must not disagree about which switch is responsible.

## `about:errors`

Typing it — with Cmd/Ctrl+L or by clicking the field — is the only way in, and it is the same path as any other address. The
document is `render_html_with(read_sessions(profile_dir, 5), page)`, i.e. the five newest sessions in the profile, grouped by
host, read at the moment of asking after a flush; with no profile it is this session's memory lines instead. The `page` carries
the controls of the next section, the notice line, and `Lines::File(dir)` or `Lines::Memory` — the footer's last sentence is a
fact the wiring hands in, because a run with no profile has no file to delete. It is served by the engine:

`WebViewDelegate::load_web_resource` (`components/servo/webview_delegate.rs:1099`) is called for every request of a webview,
*before* the fetch dispatches on the scheme: `components/net/request_interceptor.rs:25` runs at
`components/net/fetch/methods.rs:556`, and only if the embedder answered nothing does the scheme fall through to
`components/net/fetch/methods.rs:620`, which is where an unhandled `about:` becomes `Unsupported scheme`. Interception is thus the
one patch-free way to serve an internal page, and it is not an accident that it is the only one: `about` is in `FORBIDDEN_SCHEMES`
(`components/net/protocols/mod.rs:36`, refused at `:109`), so a protocol handler cannot take it either.

The page is not a visit and not a bookmark: `visits.rs:85` records `http`/`https`/`ftp`/`file` only, and the bookmarks ask for a
page the same way. The address field shows `about:errors` as typed (`display.rs:54` keeps a host-less scheme).

## The `Clear` controls, and what a web page can reach

The page says "both ask first", so the controls have to exist, and the page is internal HTML with no script: not a
`<button onclick>` over a `fetch`, which would be a page that needs JavaScript to obey it and a state-changing request with no
user gesture at all. They are links, served by the same interception as the list. Four addresses, three of which change nothing:

| Address | What it does | State changed |
|---|---|---|
| `about:errors` | the tables, with a `Remove` column and a `Clear all` line | none |
| `about:errors/clear-all` | the page that asks about the whole log | one token minted |
| `about:errors/clear?host=<host>` | the page that asks about one host | one token minted |
| `about:errors/confirm?token=<n>` | takes the lines its token was minted for, once | the log, and the token |

- **Can a web page reach them? Yes — and that is the finding that decides the design.** `about` being in `FORBIDDEN_SCHEMES`
  (`components/net/protocols/mod.rs:36`) only refuses an embedder *registering a handler* for it; it says nothing about a
  navigation. `components/script/navigation.rs` gates `javascript:` and nothing else (`:500`, `:554`), so an
  `<a href="about:errors/clear-all">` on an https page is a normal navigation, and the embedder is asked about the request
  before the fetch dispatches on the scheme (`request_interceptor.rs` from `methods.rs`, ahead of the arm that would otherwise
  end it as `Unsupported scheme`). So the link arrives. A `GET` that changes state is acceptable here — internal scheme, the
  person's own machine, nothing of theirs lost but a diagnostics file they can already delete with a shell — but only for a
  click the person made, and the run has to be able to tell the two apart.
- **The three signals that might have told, and why none of them does.** `is_for_main_frame` is this rev's own
  `matches!(request.destination, Destination::Document)` (`request_interceptor.rs:33`), and an `<iframe>`'s document is a
  `Document` too. The referrer cannot help either, and not merely because a page can suppress it with `rel="noreferrer"` or a
  `no-referrer` policy: `about:` is a local scheme (`components/url/lib.rs:104`), and a local-scheme referrer is dropped before
  it can be sent (`components/net/http_loader.rs`, `strip_url_for_use_as_referrer:293`), so *our own page's* click arrives with
  no referrer at all — indistinguishable from the bar, and from a site that asked not to be named. What is left is the web view's
  id, which names a tab, not an initiator. So the request itself cannot prove a person pressed the link, and the gate is moved
  to something a page cannot forge.
- **The token.** Minting is `Asks::mint`, spending is `Asks::spend`: a `u64` from `RandomState`'s own randomly keyed hash of
  (this run's counter, the process id), so two links of ours share no visible arithmetic, and holding one says nothing about the
  next. It is bound to the one `Target` it was minted for — the confirm URL carries no host, so a token cannot be pointed at
  something else — it is removed the moment it is spent, and the number lives only in memory: a restart, or `ASKS_KEPT` (8)
  further ask pages, and a stale link says so rather than clearing. Nobody mints for the list page; nothing on the list is a
  consequence.
- **Why that is enough.** The two addresses a page can guess change nothing, so a drive-by costs the person a page they did not
  ask for. The address that changes something needs a number that exists only on the screen and in this map, and the screen is a
  document the asking page cannot read: ours is cross-origin to anything on the network, it has no script of its own, and the
  token is never in a URL the person did not just load. What is left is the person who presses `Clear`, then `Yes, clear it` on
  a page they did not read, which is the same exposure as any "are you sure" — and the ask page names exactly what goes, in the
  same words the removal later reports.
- **The cheap gates stay, beside the token and not instead of it**: `route()` must recognize the address at all (a link to
  `https://example.com/errors/clear-all` is a request to a server, not to us), and the confirm step is refused unless it is a
  top-level `GET` with no other site's document in front of it. A refusal does not spend the token, so a page on the network
  that fires the same link in the background cannot use up the one click the person was about to make.
- **A host is a query value, so it is escaped like one.** `host_of` answers with a DNS name, but the field can say anything a
  hand-edited `errors.jsonl` said, and `page.rs` matches a link to its row by that field: `href_clear_host` percent-encodes
  everything outside RFC 3986's unreserved set — `+` included, so nothing decodes into a space — and `route` reads it back with
  `query_pairs`. The test walks `127.0.0.1:8443`, the empty host (the row of pages with none, which is a real target: `?host=` is
  not the same as no `?host`), `exa mple.com&x=1=y#%+~`, a punycode host, a non-ASCII one and `example.com/../../etc/passwd`.
  The page then escapes the href again on its way into the `href` attribute, as it escapes every other byte from the file.
- **Who does the clearing.** The writer thread owns the open handle, so a clear goes to it as `Msg::Clear` and is answered on a
  channel: in queue order, which means every line a hook said before the click is in the file before the file is rewritten, and
  the handle left behind is the rewrite's own. `Sink::Memory` does the same under the lock that stands in for the thread, and a
  run with logging off has no writer to ask and no handle open, so `clear_files` takes the directory directly — which is the
  case that matters most, the person who turned the log off and now wants its old lines gone. `clear_order` is that choice as one
  function, and it is `pub` only because reaching the third branch any other way means setting the process's environment from a
  test. `CLEAR_WAIT` is 5 s, not the flush's 500 ms: this is a person's click rewriting up to three generations and fsyncing
  each. A timeout is reported as a timeout, and the page then re-reads the file, so the table beside the sentence is the truth
  either way.
- **What the library guarantees underneath it** (its own tests): the rolled-away generations are rewritten too and removed when
  empty; the dedupe map and the session's 500-line budget start over, so an error that comes back after a clear is written again
  from one; a line the reader cannot make an event out of survives a per-host clear and goes under a clear-all.
- **No keyboard or menu entry point changed**: the controls are links, so they are in the tab order and need no new command, and
  `about:errors/clear-all` is a thing a person can also type. The footer's "both ask first" is now the second half of a true
  sentence rather than a promise.

## Juno event log

Juno has one durable event log, `lucina-evlog`, and this browser does not write it. The heading the polish asked for is here: what
the hook would be, what it would cost, and why the answer is not "just add the dependency".

### The hub, already wired: `lucina-events`

`lucina-events` is already a dependency of this tree — `crates/lucinanet-ui` takes `lucina-app`, which takes `lucina-events`
(`Cargo.lock`, LucinaOS `5bd41b05`, the rev this workspace already pins). So the integration is real rather than written down, and
every event that passes `Sink::emit` is also one line on the hub, at the one point all events pass — per occurrence, before the
file's doubling fold, because a live channel that a follower throttles is built for exactly that:

| Kind | Hub kind | Subject | Fields |
|---|---|---|---|
| `ScriptException` | `browser.script_exception` | page host | `session`, `tab`, `count`, `host`, `file`, `line` |
| `MissingApi` | `browser.missing_api` | page host | as above, plus `name` |
| `ResourceFailed` | `browser.resource_failed` | page host | `session`, `tab`, `count`, `host` |
| `EnginePanic` | `browser.engine_panic` | page host | `session`, `tab`, `count`, `file` |
| `PageNeverLoaded` | `browser.page_never_loaded` | page host | `session`, `tab`, `name` (the seconds) |

- The exception's and the panic's **message stays off the hub**: a hub line is readable by anything on the machine that may watch
  events, and an exception message quotes the page's own source. `Emit::private("detail")` says the omission is on purpose. The
  file keeps them, redacted, because it is in the person's own profile.
- `Kind::Truncated` is not on the hub: the library writes it at `finish`, which is not a path an event passes.
- The emit is `#[cfg(target_os = "linux")]` and its own dependency is a Linux target dependency, so a darwin build does not see
  the crate; `LUCINANET_ERRLOG_JUNO=0` turns it off, and `LUCINANET_ERRLOG=0` turns off both it and the file. So does
  `privacy.error_log` false: `Sink::Off` returns before the emit, because a person who turned the record off did not ask for the
  same lines on a different channel.
- It cannot slow the engine: `lucina_events::client` connects lazily, writes non-blocking and drops a line it cannot send, with a
  one-second pause after a failure. Off a Juno machine it is one failed connect per second at most; the hub need not exist.

### The durable event log, `lucina-evlog`: the plan, not the dependency

Juno's event log is `lucina-evlog` — typed records with a provider, an ID, a level and typed fields, kept on `/data` with
retention. It is *not* a dependency of this tree, and the condition the spec set for making it one is not met. Read at the pin
`5bd41b051d594a1b77b99b015c0c92ecf126aebb`, the rev this workspace's `Cargo.lock` already resolves `lucina-events` to, read-only
(`git show`, never a checkout of it):

| What the crate is | Where | What it would mean for a browser build |
|---|---|---|
| A library *and* a daemon's CLI | `Cargo.toml`: `[[bin]] name = "lucina-evlog"` | taking the crate takes a binary target along with it |
| Its dependencies are path deps inside its own workspace | `[dependencies] lucina-watchd`, `lucina-pon`, `lucina-events`, all `{ path = "../…" }` | they resolve only from a LucinaOS checkout, and a browser build then compiles a watchdog daemon and a PMIC decoder |
| Its target dependency is the C library | `[target.'cfg(all(target_os = "linux", target_env = "gnu", target_arch = "aarch64"))'.dependencies] eyra`, i.e. `third_party/eyra-stack` with its own `build.rs` | inert on x86-64; on Juno it *is* the libc and the program start, and this browser already has one |
| It writes a system directory under an exclusive lock | `store.rs:23` `DEFAULT_DIR = "/data/lucina/events"`, `store.rs:188-196` a `libc::flock` taken by `Store::open`, `store.rs:234-266` an fsync per `append` | the app becomes a second writer of the log the whole machine shares, and waits for a disk per line |
| Its records are registry-gated | `providers.rs`: `NET = "Juno-Net"` with exactly one id, `LINK_STOPPED = 4201`; `DEFS` rows carry name, level, channel, meaning and the Windows event each stands for; `known()` is the check | five new kinds are five rows in **another repository** before a record here reads as anything to a reader |

So: no `evlog` dependency, and the hook stays a plan. **The finding that matters for whoever picks it up is that the sanctioned
path is not a LucinaNet hook at all.** `lucina-evlog follow` (`main.rs:392-437`) already reads the hub and appends what it
recognises — and it does not recognise ours: `follow.rs:347` is `_ => None`, the arms being `proc.*`, `net.down`, `power.*`. A hub
line today is live (devd's `events` tool, the `browser` panel, `lucina-trace --json`) and is *not* a record in `/data/lucina/events`.
The Juno-shaped change is therefore one `browser.script_exception` arm in `on_hub` plus the `DEFS` rows: the browser keeps to the
hub it is already wired to, one process goes on owning the log and its lock, and the folding is the follower's Verus-checked one
(`rules::throttle`, one event per signature per hour, "N more like it in the last hour"). That is a LucinaOS change, and it is
where it belongs — the same relationship the modem, the battery and the saved crash log have.

**The alternative, if the browser must be self-contained** — the exact code the spec asked for, and the reason each piece of it is
shaped that way:

```toml
# crates/lucinanet-servo/Cargo.toml. Off by default: no build anyone ships compiles any of it.
[features]
evlog = ["dep:lucina-evlog"]

[target.'cfg(target_os = "linux")'.dependencies]
lucina-evlog = { git = "file:///home/user/Projects/Lucina/LucinaOS", rev = "<a pin whose siblings are libraries>", optional = true }
```

```rust
// crates/lucinanet-servo/src/errlog_glue.rs, the whole thing inside
// #[cfg(all(target_os = "linux", feature = "evlog"))]. Pure, like every other function here, so the
// mapping is testable with no /data and no hub. The fields are exactly the redacted ones the file and
// the hub carry; an exception's message stays off, because a record on /data outlives the run that
// read the page, and the log directory is not the person's own profile.
pub fn evlog_record(event: &Event) -> Option<lucina_evlog::Event> {
    use lucina_evlog::{Channel, Event as Record, Level};
    let (id, level) = match event.kind {
        Kind::ScriptException | Kind::EnginePanic => (id::NET_SCRIPT_EXCEPTION, Level::Error),
        Kind::MissingApi | Kind::ResourceFailed | Kind::PageNeverLoaded => (id::NET_PAGE_BROKE, Level::Warning),
        Kind::Truncated => return None, // the log about itself, as on the hub
    };
    let mut record = Record::new(providers::NET, id, level, Channel::Apps, words(event))
        .field("session", i64::from(event.session))
        .field("tab", i64::from(event.tab))
        .field("count", i64::from(event.count))
        .field("host", event.page_host.clone());
    if !event.file.is_empty() { record = record.field("file", event.file.clone()); }
    if event.line > 0 { record = record.field("line", i64::from(event.line)); }
    if !event.host.is_empty() { record = record.field("origin", event.host.clone()); }
    if !event.detail.is_empty() && matches!(event.kind, Kind::MissingApi) {
        record = record.field("name", event.detail.clone()); // a symbol name, as on the hub
    }
    Some(record)
}
```

- `Channel::Apps` at `Level::Error` puts it in the Reliability Monitor's "App failures" (`event.rs:229-236`) — a page that broke
  is an app failing, which is the category Windows would use for exactly that record.
- **No `key`** — deliberately. The store's key means *never again*: `Added::Known` writes nothing for a key already in the log
  (`store.rs:234-238`), so a page that fails every session would be recorded once, ever. The fold wanted here is the library's
  doubling, which writes at 1, 2, 4, 8, and that happens *inside* `Log::record`.
- Which means the hook goes on the **writer thread, after the fold**, not in `Sink::emit`: `emit` runs caller-side once per
  occurrence, which is right for a non-blocking hub line and wrong for an fsynced record. The library's one change for this is
  `pub fn record(&mut self, event: Event) -> bool` — whether the event was written or folded away — and the writer loop calls
  `evlog_record` and `Store::append` only for the `true`s.
- `Store::open` once, in `writer_loop`, next to `Log::open`: it takes the flock and reads `meta.json`, both of which wait. A
  machine with no `/data/lucina/events` gets one stderr line and no retry storm; a failed `append` loses the record, says so once,
  and keeps writing `errors.jsonl`, because the file is the record a person reads on `about:errors` and the event log is the one
  the machine reads. `LUCINANET_ERRLOG=0` turns off all three, since it means "stop recording this".
- Before any of it, in LucinaOS: five `id` constants and five `DEFS` rows under `Juno-Net` — script exception, missing API,
  resource failed, engine panic, page never loaded — each naming the Windows event it stands for. `known()` and `export` read that
  table, and an unregistered ID is a record whose description cannot be found.

Re-read the crate at whatever pin is current before acting on any of this; the table above is the pin of 2026-11-13.

## Records

| Decision | Source | Verdict |
|---|---|---|
| Where the log lives, and the none rule | `wiring-omnibox-history.md`, `wiring-bookmarks.md` (`profile_dir()`, `XDG_DATA_HOME`, none = memory) | adopt; same profile, same rules, a file of the run's own |
| A writer thread with a bounded queue, not `persist::Saver` | `persist.rs` snapshots a whole store on a coalescing timer | adapt, differently: an error log is append-only and each line matters on its own, so a timer would be a window of forgotten lines and a snapshot a rewrite of the file. The queue is the coalescing, and its cap is what the frame budget allows |
| The exception's shape read from the console hook | `components/script/dom/globalscope/globalscope.rs:2482`; `webview_delegate.rs` `show_console_message` | adopt as the only source there is |
| `MissingApi` from the message shapes | `LUCINANET_JS_MISSING_LOG`, planned at `~/Projects/Lucina/LucinaNet-js/docs/missing.md:102` and produced by nothing | adapt as the spec's fallback; the fork is untouched. When the log lands, this becomes one more parse in the same hook |
| A page's own `console.error` is not an error | the spec's "one per occurrence"; `Error at` is the engine's prefix and a page can print it | adopt. A page that forges `Error at x:1:1 boom` writes a line about a file that is not there: it costs one line, in a file the person opens to find out what broke, and the host it names is the host of the page they are on, which they already know |
| The failed-document signal is the error page's title | `visits.rs:37` (`Error loading page`, `Certificate error`), the only per-load failure signal this fork sends | adopt, and the class stops there. See "Not done" |
| `Stopped` cancels the 30-second wait | `engine.rs:729` counts `Stopped` as done for the bar's reload button | adopt: a page the person stopped is not a page that never loaded |
| The 30 seconds are armed at the bar as well as at the document | `document.rs:1624` (Started is the script thread's, so a hung lookup has no hook) | ours, forced by the engine |
| The tab number comes from the strip | `Browser::tabs_changed`, and `WebViewId`'s display is `TopLevel(...)` — nothing a person counts | ours |
| The session is a counter, with the clock as the first value | the library stamps `session` on every line and `about:errors` lists sessions newest first | ours: the page says "session 12" beside "session 11", which reads as the order the browser was opened |
| `about:errors` by interception | `methods.rs:556` before `:620`; `protocols/mod.rs:36` refuses an `about` handler | adopt, and it is the only way without a patch |
| Five sessions on the page | the spec | adopt |
| The hub line carries no message | `lucina-events` `client.rs` `Emit::private`, `rules.rs` field visibility | ours: the hub is a shared channel, the file is the person's own |
| The panic hook chains | a replaced hook would take `LUCINA_APP_TRACE`, a debugger and the tests' capture with it | adopt |
| `privacy.error_log` as the switch | `lucinanet-settings/src/schema.rs` (`Privacy` holds the toggles and `clear_on_exit`) | ours, and on: Firefox has no pref for a log it never wrote, so the default is ours to set. It goes in `privacy` because that is where the toggles live and where a person who wants less recorded will look |
| The environment beats the file | the spec's rule, and the shape of every other env override in this tree | adopt: a person who cannot get a setting changed often enough is the person who needs the log off, and `LUCINANET_ERRLOG=0` is the only switch that works before a profile is read |
| The prefs are read with `lucinanet_settings::Settings::from_json`, not a second parser | `load.rs` (`bool_field` → `Warning::Dropped`), the `TooNew` rule in `lib.rs` | adopt: one file, one set of rules, and its leniency is what makes a damaged prefs file leave the log on rather than off. `Privacy::node` now writes the field, or the switch would be read and never saved |
| Clearing by a link, with an ask page and a one-time token | the spec's fallback, executed: `methods.rs:556` before `:620`, `browser/mod.rs:801`, `webview_manager.rs:707`/`:674`, `is_for_main_frame`'s own comment | forced, not decoration — nothing available at the interception tells a typed address or a click on our own page from a web page's click, so the only thing that can is a value a web page cannot guess |
| `lucina-evlog` stays out of the tree | the pin's `Cargo.toml` (three workspace path deps, an `[[bin]]`, the eyra target dep), `store.rs:23` and `providers.rs` | refuse, per the spec's own condition: it is not a plain library. The `browser.*` arm `follow::on_hub` does not have (`follow.rs:347` is `_ => None`) is where a durable record for a browsing error belongs |

## Engine hunks

`git diff main -- crates/lucinanet-servo/src/engine.rs`, all of it calling into `errlog_glue`: the `errlog: RefCell<ErrLog>`
field of `Delegate`; `Delegate::url_of`; `failed_document` at the end of the titles of `notify_page_title_changed`;
`load_started`/`load_finished` in `notify_load_status_changed`; the console hook's `console()`; the new `load_web_resource`;
`tab_closed` in `Browser::close`; `remember_tabs` in `Browser::tabs_changed`; `crashed` in the `Event::Crashed` arm;
`ErrLog::start`, the panic hook and the stderr notice in `run`; the delegate built with the log, a third exit hook on its sink;
`load_started` in `Cmd::LoadTyped`; the flush when the channel closes; `check_never_loaded` beside the `tick` calls.
`main.rs`: `mod errlog_glue;`. `Cargo.toml`: `lucinanet-errlog`, `lucinanet-settings` (the one field read at start), and
`lucina-events` under `[target.'cfg(target_os = "linux")'.dependencies]`.

The polish's two engine hunks are small, deliberately: `load_web_resource` now asks `errlog_glue::route` for the address instead
of comparing one string, works out `click` (main frame, `GET`, no http(s)/ftp/file referrer) and hands both to `ErrLog::serve`,
which returns the list page, the ask page or the answer; and the off branch of `run`'s startup says which switch turned it off
(`errlog.why().words()`). Everything else — the routing, the tokens, the clearing, the wording — is in `errlog_glue`, so the
engine stays a caller.

`lucinanet-servo` is a binary, so its unit tests run through `cargo test -p lucinanet-servo`. They were also run before the
engine was built at all, by a scratch crate that compiles this one module against the real library with a stub for
`servo::WebViewId` (`~/scratch/lucinanet/errlog-wire/gluecheck/run.sh`) — the timer, the parser and the page are worth iterating
on in seconds, not in engine builds.

## Proof, headless

The parser, the counts, the timer and the page are the glue's tests. The end of the proof is the real binary on a page that
breaks in the two ways that have a hook, with a profile of its own:

```
env LUCINANET_PROFILE_DIR=<fresh dir> LUCINANET_LOADS=<file> \
    target-fullrust-x86/probe/lucinanet-servo --render http://127.0.0.1:<port>/star.html <page.png> 800x600
env LUCINANET_PROFILE_DIR=<the same dir> target-fullrust-x86/probe/lucinanet-servo --render about:errors <errors.png> 800x600
```

The page's script throws `new Error("boom https://a.example/x?token=SECRET")` and calls a function that is not there, served by
`python3 -m http.server <port> --bind 127.0.0.1` started with `9>&-` (the binary's fd-leak rule) and killed by its PID. The
`errors.jsonl` afterwards holds a `ScriptException` with host `127.0.0.1`, file `star.html` and the line, and a `MissingApi` with
the name — and no `SECRET`, no `?token=`, no query anywhere in the file. `--render about:errors` from the same profile is the
picture of the same lines. The scripts are `~/scratch/lucinanet/errlog-wire/proof.sh` and `page/star.html` there.

The polish adds four runs on the same page — a script that throws `new Error("boom …")` and calls a name that is not there — and
each one's whole answer is whether `errors.jsonl` exists and what the page's notice says:

| Run | `prefs.json` | Environment | Expected |
|---|---|---|---|
| on, default | none | — | `errors.jsonl` written; the page lists the session, its footer names `error_log` and `LUCINANET_ERRLOG=0`, and has `Clear` links |
| off by the setting | `{"privacy":{"error_log":false}}` | — | no `errors.jsonl` at all, the lines of the run before still there if there were any, and stderr: `error log off (privacy.error_log is false …)` |
| off by the environment | the same false file | `LUCINANET_ERRLOG=0` | no file — and stderr says *the environment*, not the file, which is the precedence proved |
| on over the setting | the same false file | `LUCINANET_ERRLOG=1` | `errors.jsonl` written again: the env wins both ways |

`--render` cannot show the ask page or the confirm page: it ends the run after one load, and a token is random per render, so the
confirmation step is proved in the glue's tests rather than by a PNG.

## Not done

What this slice could not do, and where exactly it stops:

- **The class of a failed subresource, and 4xx/5xx.** `WebResourceLoad` carries a `WebResourceRequest` and nothing else
  (`components/servo/webview_delegate.rs:241`, `components/shared/embedder/lib.rs:724`): no response, no status, and the
  interceptor is called once, before the fetch (`request_interceptor.rs:25`). So an embedder of this rev cannot see a 404 or a
  connection reset at all — not for a document (its 404 renders the server's page, which arrives as a successful load) and not for
  a script or an image. What the spec asks for needs either a patch to the fork (`webview_delegate.rs`, a response on the
  intercept side or a second hook) or the engine's own `net_error` reaching the delegate, and neither exists at this rev.
- **dns/tls/reset as distinct classes.** The reason is the same, one step earlier: the failure the embedder does see arrives as a
  *title*, and the paragraph of the engine's neterror page that names the reason never crosses to the embedder. Hence
  `error_class`'s two answers (`tls`, `unreachable`), which is the whole of what a title says.
- **A page-initiated navigation that never commits** is filed under the tab's previous address: `url_of` reads `webview.url()`,
  which is the committed document. The 30-second timer has the address it was asked for, because `Cmd::LoadTyped` and
  `LoadStatus::Started` are both armed with the request's URL, but the `notify_crashed` and console hooks do not.
- **Tab 0 for a pop-up's first events**, until `tabs_changed` runs (`remember_tabs`). A `NewWebView` that loads is a real tab by
  the time anything of it is logged in practice; the number is not guessed at before then.
- **`Kind::Truncated` on the hub**, as said above.
- **The library's `render_text`** has no caller: `--render about:errors` is a page, and a terminal reader of the file can read
  JSONL. A `--errors` dump would be the place for it.
- **The page's last sentence says what the run is** (`Lines::File(dir)` / `Lines::Memory`, so a profile-less run no longer points
  at a file it has no). What it cannot say is where to *click* to turn the log off, because there is nowhere to click: see the next
  item.
- **Nothing writes `prefs.json` yet.** `lucinanet-settings` has the whole file's schema and `error_log` is in it, and the browser
  reads the field at start — but no settings UI exists, so today the switch is set by editing the file or by the environment. The
  page says exactly that, which is the truest thing it can say until the settings page lands.
- **The confirmation step is proved by the glue's tests, not by a picture**: `--render` gives one PNG of one page, and a token is
  random per render, so `about:errors/confirm?token=…` cannot be in the script's output. The ask page, the spend, the second
  spend, the web-initiated refusal and the notice are unit tests.
- **The token is not from a CSPRNG.** `ask_token` hashes `(counter, pid)` with `RandomState`, whose key is per-process random —
  enough that nothing outside this process can guess one, and the threat is a page that cannot read the browser's memory. A
  version that wants cryptographic strength should take the value from the operating system rather than from a hasher.
- **No record in `/data/lucina/events`**: the `lucina-evlog` hook above is a plan, not code, and the durable record of a browsing
  error today needs the `browser.*` arm `lucina-evlog follow` does not have.
- **No entry point in the chrome**: no menu item, no key, no button — the spec asks for the address, and `keymap.rs` has no
  command for it. The Command list's `UNWIRED` is unchanged, so its test stays truthful.
- **The Truncated marker and a hard kill**: lines still on the queue when the process reaches `libc::_exit` without the exit hook
  having run are lost, and so is the marker `finish` would have written.
- **Private windows**: once they exist, `about:errors` must show the session's own lines and nothing from a profile — the memory
  `Log` is already the right thing for that, and the page must not read the file.

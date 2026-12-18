/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The session error log, wired: what the engine's hooks saw, turned into `lucinanet_errlog::Event`s
//! and written off the engine's thread.
//!
//! `lucinanet-errlog` is the half that can be tested without a browser — it takes its clock, its
//! session number and its directory as arguments. This module is the other half: it reads the clock,
//! owns the queue and the writer thread, decides what a console line and a load status *mean*, and
//! renders `about:errors`. Nothing here is worth a page's content: a host, a file name, a line, a
//! name that was not there and a count. What a hook hands over is redacted by the library's own
//! constructors before it leaves this file, so a leak would have to be built on purpose.
//!
//! The engine thread never waits for a disk. A hook builds an event and puts it on a bounded queue;
//! one thread takes the queue, does the JSON and appends. A full queue drops the event rather than
//! holding Servo: a log that costs a frame is a log that gets turned off, and the errors it would
//! have missed are the same ones the console already printed.
//!
//! `LUCINANET_ERRLOG=0` turns the whole thing off: no queue, no thread, no file, no `about:errors`
//! lines from this session. `privacy.error_log` in the profile's `prefs.json` says the same, and the
//! environment wins over the file because the variable is what a person reaches for when they want it
//! quiet *now* — including in a run whose settings file they cannot open. The file is
//! `<profile>/errors.jsonl`, capped by the library at 256 KiB per generation and 500 lines per
//! session. `about:errors` also carries the controls that empty it: one host's `Clear` and a
//! `Clear all`, each of which asks first with a token only this run can mint, because a link on any
//! web page can reach an `about:` address in this build (see `docs/specs/wiring-errlog.md`). On Juno
//! every event is also one `browser.*` line on the semantic event hub; `LUCINANET_ERRLOG_JUNO=0`
//! skips that and keeps the file.
//!
//! The same queue and the same thread carry the daily telemetry (`lucinanet_errlog::DailyLog`,
//! `<profile>/daily-YYYY-MM-DD.jsonl`): a slow load, a janked frame, a minute of the machine's
//! memory. It rides here rather than being written from the engine loop because a line taken on the
//! frame path must cost that path nothing, and because the writer's `DailyLog` is the one place that
//! knows the day rolled over. `incognito` reaches it as an argument: such a run owns a log that
//! records nothing, and the flag is the first question, before any directory is made. Turning the
//! error log off turns this off too — a person who said keep nothing did not ask for a second file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use servo::WebViewId;

use lucinanet_errlog::{ClearLink, DailyEvent, DailyLog, Event, Lines, Log, Page, SessionErrors, Target, clear_files, group_by_host, host_of,
    read_sessions, redact_detail, render_clear_ask, render_html_with};
#[cfg(target_os = "linux")]
use lucinanet_errlog::Kind;

/// The internal page that shows the log, and the root the two controls hang under. Typing any of
/// them in the address bar is the only way to them; the engine serves them itself, see
/// `engine.rs`'s `load_web_resource`.
pub const ABOUT_ERRORS: &str = "about:errors";
/// `about:errors/clear-all`: the page that asks about the whole log.
pub const CLEAR_ALL: &str = "about:errors/clear-all";
/// How many sessions that page lists.
pub const SESSIONS_SHOWN: usize = 5;
/// How long a navigation may take before the log says the page never loaded.
pub const NEVER_LOADED_SECS: u64 = 30;
/// How many events may wait for the writer thread. Past these the newest ones are dropped.
const QUEUE: usize = 64;
/// How long a flush waits for the writer thread, at `about:errors` and at exit.
const FLUSH_WAIT: Duration = Duration::from_millis(500);
/// How long a `Clear` waits. Longer than a flush on purpose: this is a person's click rewriting up
/// to three generations and fsyncing each, on the one path in this module where waiting costs a
/// second of attention rather than a frame of a page.
const CLEAR_WAIT: Duration = Duration::from_secs(5);
/// How many ask pages stay good at once. Older than these is a link that says it has gone stale
/// rather than one that works forever, so nothing minted is kept for the life of the run.
const ASKS_KEPT: usize = 8;
/// The settings file, in the same profile directory as the log. Read for one field, at start only.
const PREFS_FILE: &str = "prefs.json";
/// The file the log lives in, under the profile directory.
pub use lucinanet_errlog::FILE_NAME as LOG_FILE;
/// How far apart two `MemSample` lines are. The loop owns the clock and the answer to "is it time";
/// this is only the number, so that the interval is not written twice.
pub use lucinanet_errlog::MEM_SAMPLE_MS;

/// Whether a frame's paint and present together are a jank worth a line. The loop asks this before it
/// looks anything up about the page — `WebView::url` is a call into Servo, and a frame that painted
/// fast should not pay one — and the answer is the library's threshold, not a second copy of it here.
pub fn is_jank(paint_us: u64, present_us: u64) -> bool {
    DailyEvent::is_jank(paint_us, present_us)
}

/// What `LUCINANET_ERRLOG` says, when it says anything: `None` is the variable not in the environment,
/// `Some(false)` is `=0`, `Some(true)` is every other value.
pub fn env_says() -> Option<bool> {
    std::env::var("LUCINANET_ERRLOG").ok().map(|value| value != "0")
}

/// The environment wins over the file, everywhere and every time: `LUCINANET_ERRLOG=1` puts the log
/// back on for a run whose `prefs.json` says off, which is the only way to answer "is it off because
/// I set it or because something set it" without a settings page.
pub fn wanted(env: Option<bool>, setting: bool) -> bool {
    env.unwrap_or(setting)
}

/// What `privacy.error_log` says in the text of a `prefs.json`, with the settings crate's own rules:
/// no file, unreadable file, or a file that is not a settings file at all is the default, which is on.
/// A broken settings file silencing the diagnostics would be a broken settings file hiding its own
/// damage, and `Err` here is precisely that case: [`lucinanet_settings::Settings::from_json`] reports
/// a file from a newer LucinaNet rather than rewriting it.
pub fn error_log_in_prefs(text: Option<&str>) -> bool {
    match text {
        Some(text) => lucinanet_settings::Settings::from_json(text).map(|(settings, _)| settings.privacy.error_log).unwrap_or(true),
        None => true,
    }
}

/// The same, from the profile directory the engine handed this run. `None` profile has no file to ask.
pub fn error_log_setting(profile: Option<&Path>) -> bool {
    let bytes = match profile {
        None => return true,
        Some(dir) => std::fs::read_to_string(dir.join(PREFS_FILE)).ok(),
    };
    // `Err` is no file, an unreadable one or one that is not a settings file: the default either way,
    // and no disk error here is worth a message, because the log itself says on its own page whether
    // it is being written.
    error_log_in_prefs(bytes.as_deref())
}

/// Why this run writes the log or does not, so that the first line on stderr and the page's own notice
/// say the same thing about which of the two switches is responsible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Writing.
    On,
    /// `LUCINANET_ERRLOG=0`, whatever the settings file says.
    ByEnv,
    /// `privacy.error_log` false, with nothing in the environment about it.
    BySetting,
}

impl Reason {
    /// The reason, in the words both places use.
    pub fn words(self) -> &'static str {
        match self {
            Reason::On => "nothing says otherwise",
            Reason::ByEnv => "LUCINANET_ERRLOG=0",
            Reason::BySetting => "privacy.error_log is false in the profile's prefs.json",
        }
    }
}

/// The whole answer, from the two inputs the run read: which switch is in force.
pub fn reason(env: Option<bool>, setting: bool) -> Reason {
    if wanted(env, setting) {
        Reason::On
    } else if env == Some(false) {
        Reason::ByEnv
    } else {
        Reason::BySetting
    }
}

/// One of the addresses this page owns, read out of a URL the engine was asked to load. Two of the
/// three change nothing at all: the list, and the question the `Clear` link opens. Only
/// [`Route::Confirm`] takes anything away, and it is worth nothing without a token this run minted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// `about:errors`.
    List,
    /// `about:errors/clear-all`, `about:errors/clear?host=<host>`: the page that asks first.
    Ask(Target),
    /// `about:errors/confirm?token=<n>`: the answer to that question, and the only state in the run
    /// this module changes.
    Confirm { token: u64 },
}

/// Is this address one of ours? `None` for anything else, including `about:errors/clear` with no host
/// and `about:errors/confirm` with no token: a link this page never wrote is not a page of ours, and
/// the engine's answer to it is the answer it gives to any address it does not serve.
pub fn route(url: &str) -> Option<Route> {
    let parsed = url::Url::parse(url).ok()?;
    if parsed.scheme() != "about" {
        return None;
    }
    // An `about:` path is opaque and carries no leading slash; a hand-typed address may have one, and
    // both mean the same page.
    let path = parsed.path().trim_start_matches('/');
    match path {
        "errors" => Some(Route::List),
        "errors/clear-all" => Some(Route::Ask(Target::All)),
        "errors/clear" => {
            let (_, host) = parsed.query_pairs().find(|(key, _)| key == "host")?;
            Some(Route::Ask(Target::Host(host.into_owned())))
        },
        "errors/confirm" => {
            let (_, token) = parsed.query_pairs().find(|(key, _)| key == "token")?;
            Some(Route::Confirm { token: token.parse().ok()? })
        },
        _ => None,
    }
}

/// The `Clear` link beside one host's row. The host is escaped because it is a query value, and it
/// comes from a file a person may have edited rather than from [`host_of`].
pub fn href_clear_host(page_host: &str) -> String {
    format!("about:errors/clear?host={}", encode_query_value(page_host))
}

/// The link the ask page carries: the only address that takes anything away, and only for as long as
/// [`Asks`] remembers the number.
pub fn href_confirm(token: u64) -> String {
    format!("about:errors/confirm?token={token}")
}

/// Percent-encode a query value: RFC 3986's unreserved set and nothing else, so that `%`, `+`, `&`,
/// `=`, `#` and a space come back as the characters they were. [`url::Url::query_pairs`] decodes every
/// byte this escapes, and because `+` is escaped rather than passed through, nothing in a host name
/// can turn into a space on the way back.
fn encode_query_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A' ..= b'Z' | b'a' ..= b'z' | b'0' ..= b'9' | b'-' | b'.' | b'_' | b'~' => out.push(*byte as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// The ask pages this run handed out: a number nobody outside the process can guess, bound to the one
/// thing it was minted for, and spent the first time it is used.
///
/// The token is the whole of what makes a `Clear` safe, because nothing else in the request can tell
/// an address bar from a click on somebody else's page. In this rev a web page *can* navigate to an
/// `about:` address: `components/script/navigation.rs` gates only `javascript:`, and the embedder is
/// asked about the request before the fetch dispatches on the scheme
/// (`components/net/fetch/methods.rs`, `request_interceptor.rs`), so an `<a href="about:errors/clear-all">`
/// reaches us. The three signals that might have said otherwise all fail: `is_for_main_frame` is
/// `destination == Document` (`request_interceptor.rs:33`), which a subframe's document is too; the
/// referrer of a page on a local scheme is dropped (`http_loader.rs`, `strip_url_for_use_as_referrer`,
/// `url/lib.rs:104` `is_local_scheme`), so our own page's click looks exactly like an address-bar load
/// and like a `rel="noreferrer"` one; and `target_webview_id` names the web view, not who asked.
///
/// What a web page cannot do is read the number off the page it cannot see: the ask page is a document
/// of ours, cross-origin to anything on the network, and the link with the token in it exists only in
/// this map and on the screen. So the forgeable request is the one that changes nothing, and the one
/// that changes something is unforgeable.
#[derive(Default)]
pub struct Asks {
    counter: u64,
    /// token -> (the count it was minted at, what it authorises).
    pending: BTreeMap<u64, (u64, Target)>,
}

impl Asks {
    /// Mint a token for `target` and hand back its number, for the link the ask page carries.
    pub fn mint(&mut self, target: Target) -> u64 {
        self.counter = self.counter.wrapping_add(1);
        let token = ask_token(self.counter);
        self.pending.insert(token, (self.counter, target));
        // A question asked and left unanswered stops working rather than staying good for the rest of
        // the session: the oldest by the count it was minted at goes first.
        while self.pending.len() > ASKS_KEPT {
            let Some(oldest) = self.pending.iter().min_by_key(|(_, (order, _))| *order).map(|(token, _)| *token) else { break };
            self.pending.remove(&oldest);
        }
        token
    }

    /// Spend a token: what it was minted for, once, and nothing at all the second time.
    pub fn spend(&mut self, token: u64) -> Option<Target> {
        self.pending.remove(&token).map(|(_, target)| target)
    }

    /// How many links are good, for the tests and for `about:errors` when it says nothing about them.
    pub fn outstanding(&self) -> usize {
        self.pending.len()
    }
}

/// The number for the `n`th ask page: `n` and this process's id through a hasher whose keys are random
/// to the process. Both inputs are guessable and the keys are not, which is the only property a token
/// needs — and it is the reason this is a hash rather than `n`: a person who has seen one link of ours
/// must not be able to write the next.
///
/// It is not a secret the person has to keep: it authorises one click, once, and is forgotten when it
/// is spent or when the run ends.
fn ask_token(counter: u64) -> u64 {
    use std::hash::BuildHasher;
    std::hash::RandomState::new().hash_one((counter, std::process::id()))
}

fn now_secs() -> u64 {
    unix_ms() / 1000
}

fn unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_millis() as u64).unwrap_or_default()
}

/// The number this run's lines carry: one past the highest session in the profile's log, or the clock
/// in seconds for a first run. A counter and not a timestamp, because the page lists "session 12"
/// next to "session 11" and a person reads that as the order they opened the browser in.
pub fn next_session(dir: Option<&Path>, now_secs: u64) -> u32 {
    let previous = dir.map(|dir| read_sessions(dir, usize::MAX)).unwrap_or_default();
    let highest = previous.iter().map(|session| session.session).filter(|session| *session > 0).max();
    match highest {
        Some(highest) => highest.saturating_add(1),
        // No readable session: the clock, which is a number no two runs of one machine share. A
        // session 0 from a file that is there but unreadable is not a session and does not count.
        None => u32::try_from(now_secs).unwrap_or(u32::MAX).max(1),
    }
}

/// The most a page's own text may add to one line of the log. A bundle's stack trace, a `data:` URL,
/// a page's `console.log` of its own state: the first thousand bytes say what happened, and the rest
/// is the bundle. The budget is the page's share of the line rather than the whole line's, so that
/// the browser's own few words ride along under a kilobyte.
pub const PAGE_TEXT_MAX_BYTES: usize = 1_000;

/// `text` — what a page wrote, and so what a page can be made to write as long as it likes — ready to
/// sit inside one log line. Control characters, its own line breaks above all, become spaces, and a
/// string over `max_bytes` is cut on a character boundary and ends with a marker naming how many bytes
/// went. The marker is paid for out of the same budget, so the result is at most `max_bytes` long and
/// one error of any size is one short line. A budget under the marker's own width buys the marker
/// alone, which is the whole of what can be said in it.
///
/// The cut is measured on the bytes the page sent, before the flattening: one control character
/// becomes one space, so nothing about the count depends on the mapping.
///
/// This is the cap for every page-written string the browser prints, and it is deliberately not
/// applied to what the error log *stores* — see [`ErrLog::console`].
pub fn cap_page_text(text: &str, max_bytes: usize) -> String {
    let mut keep = text.len().min(max_bytes);
    loop {
        while keep > 0 && !text.is_char_boundary(keep) {
            keep -= 1;
        }
        // `keep == text.len()` is a message that fits and is handed back as it came; `keep == 0` is a
        // budget with no room left for text once the marker is counted.
        if keep == 0 || keep == text.len() {
            break;
        }
        let marker = format!(" [cut {} bytes]", text.len() - keep);
        if keep + marker.len() <= max_bytes {
            break;
        }
        // Only a digit or two of the marker's width moves between rounds, so a few of them settle it.
        keep = max_bytes.saturating_sub(marker.len());
    }
    let cut = text.len() - keep;
    let mut out: String = text[..keep].chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if cut > 0 {
        out.push_str(&format!(" [cut {cut} bytes]"));
    }
    out
}

/// Where a script said it broke, out of the engine's console line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleError<'a> {
    /// The script's URL, query and all — the reading of it drops the query.
    pub script: &'a str,
    pub line: u32,
    pub message: &'a str,
}

/// The words a *reported* fault starts with when the engine has no location to give it: `Uncaught` and
/// `Unhandled` are what the engine prefixes an uncaught exception or an unhandled rejection with, the
/// `Error`-constructor names (`TypeError:`, `ReferenceError:`, `SyntaxError:`, `CompileError:`,
/// `LinkError:`, …) are how a parse/link failure or a thrown error names itself, and `Script error` is
/// the cross-origin form the engine is allowed to print when it must not leak another origin's script
/// text. A line that says none of these — a page's own `console.error("boom")` — is its opinion, not a
/// fault, and stays out of the log (the existing contract; `docs/specs/wiring-errlog.md`).
const FAULT_MARKERS: &[&str] = &[
    "Uncaught",
    "Unhandled",
    "Script error",
    "TypeError:",
    "ReferenceError:",
    "SyntaxError:",
    "RangeError:",
    "EvalError:",
    "URIError:",
    "InternalError:",
    "CompileError:",
    "LinkError:",
    "DOMException:",
];

/// The shape script globalscope hands a console message for an uncaught exception:
/// `Error at <url>:<line>:<col> <message>`, cut back into script, line and message. The URL is cut at the
/// last two `:`-separated numbers, so an address with a port in it survives.
///
/// A fault the engine reports with no usable location is still a fault: an error whose script is opaque
/// (a `data:`/`blob:`/cross-origin script, an eval) arrives with an empty URL, and an unhandled rejection
/// or a parse failure may arrive with no `Error at …` prefix at all. Both are caught here — the first as
/// `Error at :<line>:<col> …` with an empty script, the second by [`FAULT_MARKERS`] — so they reach the
/// log rather than being dropped. A page's `console.error("some sentence")` matches neither shape.
///
/// Anything else — a page's own `console.log`, a warning, `console.error("boom")` — is not an error and
/// gives `None`.
pub fn parse_console(message: &str) -> Option<ConsoleError<'_>> {
    if let Some(found) = parse_console_location(message) {
        return Some(found);
    }
    // A fault the engine reports with no `Error at …` location at all. Take the first marker the message
    // starts with; a page's `console.error("boom")` starts with none of them and is not a fault.
    for &marker in FAULT_MARKERS {
        if message.starts_with(marker) {
            // Drop the engine's own `Uncaught `/`Unhandled ` wrapper (and the `(in promise)` that follows
            // it on a rejection) so the log reads the reason, not the wrapper. The marker names
            // (`TypeError:` …) and `Script error` are kept, being the useful part.
            let body = if marker == "Uncaught" || marker == "Unhandled" {
                message[marker.len() ..].trim_start_matches([' ', '(']).trim_start_matches("in promise) ")
            } else {
                message
            };
            return Some(ConsoleError { script: "", line: 0, message: body.trim() });
        }
    }
    None
}

/// The `Error at <url>:<line>:<col> <message>` location form, on its own so the fault-marker fallback in
/// [`parse_console`] runs only when it does not match. The location holds no space in any real address;
/// the message may hold anything, hence the split on the first space.
fn parse_console_location(message: &str) -> Option<ConsoleError<'_>> {
    let rest = message.strip_prefix("Error at ")?;
    let (location, text) = rest.split_once(' ')?;
    let (before, column) = location.rsplit_once(':')?;
    if column.is_empty() || !column.bytes().all(|digit| digit.is_ascii_digit()) {
        return None;
    }
    let (script, line) = before.rsplit_once(':')?;
    // An empty script is allowed: a fault from an opaque source (`data:`, `blob:`, a cross-origin script, an
    // eval) reaches us with no URL, and it is still a real uncaught exception worth a line.
    Some(ConsoleError { script, line: line.parse().ok()?, message: text.trim() })
}

/// The name a message says was not there, when it says so: `` `x` is not defined``, `y.x is not a
/// function`, `Cannot read properties of undefined (reading 'x')`. The shapes are the JS engine's
/// own (`components/script/dom/bindings/error.rs`), and they are the only place a missing API shows
/// up: this build has no hook that reports one. The engine quotes the name it does not know, in
/// backticks, so the quotes come off before the name is read.
///
/// `None` for every other message, which the caller logs as a script error instead — one line per
/// exception, never two.
pub fn missing_name(message: &str) -> Option<String> {
    let message = message.trim().trim_end_matches(['.', '!', '?']);
    for phrase in [" is not defined", " is not a function"] {
        if let Some(culprit) = message.strip_suffix(phrase) {
            return trailing_name(culprit.trim_end_matches(['`', '\'', '"']));
        }
    }
    // `Cannot read properties of undefined (reading 'x')`, and the older `Cannot read property 'x' of
    // undefined`: the name is the quoted property either way.
    for marker in ["(reading ", "property "] {
        if let Some(at) = message.find(marker) {
            let rest = message[at + marker.len() ..].trim_start_matches(['\'', '"', '`']);
            let name: String = rest.chars().take_while(|c| !matches!(c, '\'' | '"' | '`' | ')' | ' ')).collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// The last run of name characters in `text`: `ReferenceError: a.b is not defined` names `a.b`.
fn trailing_name(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let is_name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.');
    let mut start = bytes.len();
    while start > 0 && is_name(bytes[start - 1]) {
        start -= 1;
    }
    let name = &text[start ..];
    // A leading dot is the end of the ellipsis of a truncated message, not part of a name.
    if name.is_empty() || name.starts_with('.') || name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(name.to_owned())
}

/// The class of one of the engine's own error pages, from its title alone. `visits.rs` knows the two
/// titles the default neterror page is built with; the paragraph inside that page that names the
/// reason (`Could not load the requested page: <reason>`) is never sent to the embedder, so a plain
/// load failure has no class finer than "it did not arrive". A status code is not reachable here at
/// all: a 404 renders the server's own page, which the embedder sees as a loaded document.
pub fn error_class(title: &str) -> &'static str {
    match title.trim() {
        "Certificate error" => "tls",
        _ => "unreachable",
    }
}

/// How often a page host has reached for a name it does not have.
///
/// The count is the library's dedupe key's (`Kind`, page host, redacted name), so the number this
/// returns is the number the written line carries and the log's own doubling works from it.
#[derive(Default)]
pub struct MissingCounts(BTreeMap<(String, String), u32>);

impl MissingCounts {
    /// Count this occurrence and say how many there have been, which is what goes into the event.
    pub fn bump(&mut self, page_url: &str, name: &str) -> u32 {
        let key = (host_of(page_url), redact_detail(name));
        let count = self.0.entry(key).or_default();
        *count = count.saturating_add(1);
        *count
    }
}

/// Which navigations have used up their budget. Pure: the clock arrives at every call, so the thirty
/// seconds are testable without waiting for them.
#[derive(Debug)]
pub struct NeverLoaded<K> {
    budget_secs: u64,
    pending: BTreeMap<K, (u64, String)>,
}

impl<K: Ord + Clone> NeverLoaded<K> {
    pub fn new(budget_secs: u64) -> NeverLoaded<K> {
        NeverLoaded { budget_secs, pending: BTreeMap::new() }
    }

    /// A navigation began at `now_secs`. A second start for the same tab replaces the first: the
    /// person pressed reload, and the page they are waiting for is the new one.
    pub fn started(&mut self, tab: K, url: &str, now_secs: u64) {
        self.pending.insert(tab, (now_secs, url.to_owned()));
    }

    /// The load ended, however it ended: a page that stopped answering is not a page that never
    /// loaded, and an error page is told better by the failed-document hook.
    pub fn finished(&mut self, tab: &K) {
        self.pending.remove(tab);
    }

    /// The tab closed with the page still loading: nothing to say about it.
    pub fn closed(&mut self, tab: &K) {
        self.pending.remove(tab);
    }

    /// The tabs that have been loading for the whole budget, oldest wait first, and are forgotten here
    /// so that one navigation costs one event.
    pub fn expired(&mut self, now_secs: u64) -> Vec<(K, String)> {
        let mut fired: Vec<(K, String)> = self
            .pending
            .iter()
            .filter(|(_, (since, _))| now_secs.saturating_sub(*since) >= self.budget_secs)
            .map(|(tab, (_, url))| (tab.clone(), url.clone()))
            .collect();
        fired.sort_by(|a, b| self.pending.get(&a.0).cmp(&self.pending.get(&b.0)));
        for (index, _) in &fired {
            self.pending.remove(index);
        }
        fired
    }
}

/// What the writer thread is told to do. `pub` only because `Sink`'s variant holds it: the queue is
/// this crate's own, and nothing outside `ErrLog` and the panic hook puts anything on it.
pub enum Msg {
    Event(Event),
    /// One line of the daily telemetry, written by the same thread so that the engine's loop never
    /// opens a file. Not a Juno line: these are numbers about this machine, not events on a page.
    Daily(DailyEvent),
    /// Write what is owed and answer on the channel, so a page or an exit can wait for the file.
    Flush(mpsc::Sender<()>),
    /// Take a target's lines out of the files the writer owns, and answer with what went or with why
    /// nothing did. The writer holds the open handle, so it and only it may rewrite the log: a clear
    /// from anywhere else would leave this thread appending to bytes nobody can open again.
    Clear(Target, mpsc::Sender<std::io::Result<usize>>),
}

/// The log's other end, cheap to clone and safe to hold from a thread that is not the engine's.
///
/// The `AtomicBool` is the same switch in every clone of one sink, and it is what `privacy.error_log`
/// moves on the settings page: `LUCINANET_ERRLOG` and the file are read once, at the start, and say what
/// this session *has* — a thread, a file, a memory log — while the switch says what it is writing right
/// now. A panic hook holding a clone sees a change the instant the engine makes one.
#[derive(Clone)]
pub enum Sink {
    /// The lines go to the writer thread, which owns the file.
    Threaded(SyncSender<Msg>, Arc<AtomicBool>),
    /// `LUCINANET_PROFILE_DIR=none`: the lines are memory, so the engine thread appends them itself
    /// and `about:errors` reads them back from the same lock. There is no disk to keep off the path.
    Memory(Arc<Mutex<Log>>, Arc<AtomicBool>),
    /// The run's first answer said keep nothing (`privacy.error_log` false, or `LUCINANET_ERRLOG=0`
    /// whatever the file says), or the queue's writer is gone: this session has nowhere to put a line.
    Off,
}

/// Whether this run also talks to Juno's event hub. On by default: the client's own connection is
/// lazy and its writes are non-blocking, so a machine with no hub loses nothing.
#[cfg(target_os = "linux")]
fn juno_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LUCINANET_ERRLOG_JUNO").map_or(true, |value| value != "0"))
}

/// The hub's name for one kind: its alphabet is lower case, `_` and one dot between words, and a
/// reader filters on it (`browser.*` takes every one of them). `None` for [`lucinanet_errlog::Kind::Truncated`],
/// which the library writes when a session fills its share of the file — not something a page did.
#[cfg(target_os = "linux")]
fn juno_kind(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        Kind::ScriptException => "browser.script_exception",
        Kind::MissingApi => "browser.missing_api",
        Kind::ResourceFailed => "browser.resource_failed",
        Kind::EnginePanic => "browser.engine_panic",
        Kind::PageNeverLoaded => "browser.page_never_loaded",
        Kind::Truncated => return None,
    })
}

/// The same event, as one `browser.*` line on Juno's semantic event hub (`lucina-events`, already in
/// this tree through `lucina-app`). The hub is how Lucina follows the machine without reading a file,
/// and an error the browser knows about is exactly that.
///
/// What goes over it is what the log keeps, minus the message: the kind, the page host as the subject
/// so a reader can filter by site, and the numbers. A script exception's text may quote the page's
/// own source, and a hub line is readable by anything on the machine that is allowed to watch events.
#[cfg(target_os = "linux")]
fn juno_emit(event: &Event) {
    if !juno_on() {
        return;
    }
    let Some(kind) = juno_kind(event.kind) else { return };
    let mut line = lucina_events::emit(kind)
        .field("session", i64::from(event.session))
        .field("tab", i64::from(event.tab))
        .field("count", i64::from(event.count));
    if !event.page_host.is_empty() {
        line = line.subject(&event.page_host);
    }
    if !event.host.is_empty() {
        line = line.field("host", event.host.clone());
    }
    if !event.file.is_empty() {
        line = line.field("file", event.file.clone());
    }
    if event.line > 0 {
        line = line.field("line", i64::from(event.line));
    }
    match event.kind {
        // The detail of these two is a symbol name and a count of seconds, which is the useful part.
        Kind::MissingApi | Kind::PageNeverLoaded => line = line.field("name", event.detail.clone()),
        _ => line = line.private("detail"),
    }
    line.send();
}

/// No hub off Linux, and nothing to gate: the file is the only record.
#[cfg(not(target_os = "linux"))]
fn juno_emit(_event: &Event) {}

impl Sink {
    /// Whether this run has a log at all: a thread, a file or a memory list, started before the engine
    /// had a page to serve. [`ErrLog::set_error_log`] moves the switch inside it, which is the
    /// mid-session half of `privacy.error_log`.
    pub fn exists(&self) -> bool {
        !matches!(self, Sink::Off)
    }

    /// The switch every clone of this sink shares: off stops the lines on their way to the file.
    fn gate(&self) -> Option<&AtomicBool> {
        match self {
            Sink::Threaded(_, gate) | Sink::Memory(_, gate) => Some(gate),
            Sink::Off => None,
        }
    }

    /// Whether a line said now is kept.
    pub fn is_on(&self) -> bool {
        self.gate().is_some_and(|gate| gate.load(Ordering::Relaxed))
    }

    /// Hand a line over. Never waits.
    pub fn emit(&self, event: Event) {
        if !self.is_on() {
            // Off is the whole record off, hub line included — whether `LUCINANET_ERRLOG=0`,
            // `privacy.error_log` said so at the start, or the page turned it off a moment ago.
            // A person who turned the log off did not ask for the same lines on a different channel.
            return;
        }
        juno_emit(&event);
        match self {
            Sink::Threaded(tx, _) => {
                if tx.try_send(Msg::Event(event)).is_err() {
                    // Full, or the writer thread is gone. Either way the log loses a line and the
                    // browser keeps its frames.
                    eprintln!("lucinanet: the error log is not keeping up; an event was dropped");
                }
            },
            Sink::Memory(log, _) => {
                let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
                log.record(event);
            },
            Sink::Off => {},
        }
    }

    /// Hand one daily line over. Never waits, never reaches Juno, and says nothing when the log is
    /// off: a memory-only run has nowhere for a line to outlive the process, which is the same answer
    /// [`lucinanet_errlog::DailyLog::start`] gives for a run with no profile directory.
    pub fn emit_daily(&self, event: DailyEvent) {
        if !self.is_on() {
            return;
        }
        match self {
            Sink::Threaded(tx, _) => {
                if tx.try_send(Msg::Daily(event)).is_err() {
                    // The queue is full of errors, or the writer is gone. Losing a performance line
                    // is not worth a frame, and the next minute's sample says nearly the same thing.
                    eprintln!("lucinanet: the error log is not keeping up; a telemetry line was dropped");
                }
            },
            Sink::Memory(_, _) | Sink::Off => {},
        }
    }

    /// The file holds everything said so far, as far as the writer will let us wait.
    pub fn flush(&self) {
        match self {
            Sink::Threaded(tx, _) => {
                let (ack_tx, ack_rx) = mpsc::channel();
                if tx.send(Msg::Flush(ack_tx)).is_ok() {
                    let _ = ack_rx.recv_timeout(FLUSH_WAIT);
                }
            },
            Sink::Memory(log, _) => {
                log.lock().unwrap_or_else(|e| e.into_inner()).finish();
            },
            Sink::Off => {},
        }
    }

    /// This session's lines, for the page when there is no file to read.
    pub fn lines(&self) -> Vec<Event> {
        match self {
            Sink::Memory(log, _) => log.lock().unwrap_or_else(|e| e.into_inner()).events().to_vec(),
            _ => Vec::new(),
        }
    }

    /// Take the target's lines out and say how many went. `Err` is the reason the page shows, and it
    /// is never a guess: nobody to ask (`LUCINANET_ERRLOG=0` — the caller goes to [`clear_files`]
    /// itself, there being no handle open to fight), a writer that did not answer in [`CLEAR_WAIT`],
    /// or the rewrite refusing to work.
    pub fn clear(&self, target: &Target) -> Result<usize, String> {
        match self {
            Sink::Threaded(tx, _) => {
                let (ack_tx, ack_rx) = mpsc::channel();
                if tx.send(Msg::Clear(target.clone(), ack_tx)).is_err() {
                    return Err("the log's writer thread is gone".to_string());
                }
                match ack_rx.recv_timeout(CLEAR_WAIT) {
                    Ok(removed) => removed.map_err(|error| error.to_string()),
                    // The writer is alive but slow: the clear may still happen after this answer. The
                    // page reads the file again on its way out, so what it says about the timeout is
                    // about the wait and the table beside it is the truth either way.
                    Err(_) => Err("it did not answer within the wait".to_string()),
                }
            },
            // The same order the writer would take, under the lock that stands in for it.
            Sink::Memory(log, _) => {
                let mut log = log.lock().unwrap_or_else(|e| e.into_inner());
                log.clear(target).map_err(|error| error.to_string())
            },
            Sink::Off => Err("logging is off".to_string()),
        }
    }
}

/// One run's error log: its session number, the lines' other end, and the counts the hooks keep.
pub struct ErrLog {
    session: u32,
    profile: Option<PathBuf>,
    sink: Sink,
    /// What `LUCINANET_ERRLOG` said, so that a later `privacy.error_log` change is judged by the same
    /// rule the run started under rather than by a switch this one cannot reach.
    env: Option<bool>,
    /// The switch the sink and the panic hook read on every line, and the one
    /// [`ErrLog::set_error_log`] moves. The `Sink` holds a clone, not the only copy: off is a state of
    /// the run, not of one handle.
    recording: Arc<AtomicBool>,
    /// Which of the two switches, if either, said this run writes nothing.
    reason: Reason,
    /// The `Clear` links this run has handed out and not yet spent.
    asks: Asks,
    /// Per tab: the number the window knows it by, which is the number an event carries. `Tabs` owns
    /// these and Servo does not know them, so `Browser::tabs_changed` hands them over.
    tabs: BTreeMap<WebViewId, u32>,
    missing: MissingCounts,
    never: NeverLoaded<WebViewId>,
}

impl ErrLog {
    /// Start the run's log. `None` profile keeps it in memory; `LUCINANET_ERRLOG=0` and a
    /// `privacy.error_log` of false start nothing, the environment first.
    ///
    /// `incognito` is handed to the writer thread, which starts the daily log with it: an incognito
    /// run owns a `DailyLog` that records nothing, so the frames it drops and the pages that bore it
    /// leave no trace on the disk. The error log's own lines are already incognito-safe in that they
    /// say nothing about who was browsing, and an incognito run's profile is a temporary directory
    /// that this process deletes on the way out.
    pub fn start(profile: Option<PathBuf>, incognito: bool) -> ErrLog {
        let session = next_session(profile.as_deref(), now_secs());
        let setting = error_log_setting(profile.as_deref());
        let env = env_says();
        let reason = reason(env, setting);
        // The switch `privacy.error_log` moves later. A session starts on the answer the file and the
        // environment gave, so this is the same `wanted` that chose whether to make a sink at all.
        let recording = Arc::new(AtomicBool::new(matches!(reason, Reason::On)));
        let sink = if !matches!(reason, Reason::On) {
            Sink::Off
        } else if let Some(dir) = &profile {
            let (tx, rx) = mpsc::sync_channel(QUEUE);
            let dir = dir.clone();
            let gate = recording.clone();
            match std::thread::Builder::new().name("errlog".to_owned()).spawn(move || writer(rx, dir, session, incognito)) {
                Ok(thread) => {
                    drop(thread);
                    Sink::Threaded(tx, gate)
                },
                // No thread means no writer to own the file: fall back to memory rather than to a
                // queue nobody reads.
                Err(error) => {
                    eprintln!("lucinanet: no error log thread: {error}; this session is kept in memory");
                    Sink::Memory(Arc::new(Mutex::new(Log::memory(session))), gate)
                },
            }
        } else {
            Sink::Memory(Arc::new(Mutex::new(Log::memory(session))), recording.clone())
        };
        ErrLog {
            session,
            profile,
            sink,
            env,
            recording,
            reason,
            asks: Asks::default(),
            tabs: BTreeMap::new(),
            missing: MissingCounts::default(),
            never: NeverLoaded::new(NEVER_LOADED_SECS),
        }
    }

    /// Which switch said this run writes nothing: [`Reason::On`] when it writes.
    pub fn why(&self) -> Reason {
        self.reason
    }

    /// Whether anything this run says will be written down: a log that exists and a switch that is on.
    /// The two come apart only after `about:settings` has pressed the one, which is why the page's own
    /// notice says which of them it moved.
    pub fn is_on(&self) -> bool {
        self.recording.load(Ordering::Relaxed)
    }

    /// `privacy.error_log` moved on the settings page, while the run is going. `LUCINANET_ERRLOG`
    /// outranks the file and cannot be un-said from here, so with the variable set to `0` this changes
    /// nothing. Otherwise the switch flips on the one `Arc` that the sink's clones and the panic hook
    /// all read, and the lines stop or start with the next one said. What comes back is the words to
    /// say in the page's notice, because the honest answer is not always "it is on now".
    pub fn set_error_log(&mut self, setting: bool) -> &'static str {
        let wanted = wanted(self.env, setting);
        self.reason = reason(self.env, setting);
        if !self.sink.exists() {
            // Started off: this session has no writer thread and no file, and minting one now would be a
            // log appearing halfway through a run rather than one that was kept. The switch is for the
            // next start, which reads the file the page has just written.
            return if wanted {
                "it was off when this session began, so the next one keeps it"
            } else {
                "this session keeps nothing, and neither will the next"
            };
        }
        self.recording.store(wanted, Ordering::Relaxed);
        if wanted {
            "recording now"
        } else {
            "it stops growing now; what is in it stays"
        }
    }

    pub fn session(&self) -> u32 {
        self.session
    }

    /// The queue on its own, for the panic hook — which must not reach into the engine thread's data.
    pub fn sink(&self) -> Sink {
        self.sink.clone()
    }

    /// What has been said is in the file. Waits for the writer, so it belongs at an ending and on the
    /// way to a page, never on a hook.
    pub fn flush(&self) {
        self.sink.flush();
    }

    fn emit(&self, event: Event) {
        self.sink.emit(event);
    }

    /// The daily telemetry, which is the browser's own complaint and not a page's error: no Juno line,
    /// no `about:errors` row, only the file `--daily-digest` reads. Each hook hands the library the
    /// page's address and lets its own constructors take the host out of it, so what could be recorded
    /// is decided in one place and not at four call sites.
    fn daily(&self, event: DailyEvent) {
        self.sink.emit_daily(event);
    }

    /// A load that finished, and how long it took. Only the slow ones become a line, and the threshold
    /// is the library's — a fast page costs this hook a comparison.
    pub fn slow_load(&self, page_url: &str, load_ms: u64, available_mib: u64) {
        if let Some(event) = DailyEvent::slow_load(unix_ms(), &host_of(page_url), load_ms, available_mib) {
            self.daily(event);
        }
    }

    /// A frame whose paint and present together went over the jank line. `copy_us` comes along because
    /// a frame can be slow exactly there and nowhere else. Whether this is a jank at all is asked by
    /// the loop before it looks anything up about the page — see [`DailyEvent::is_jank`].
    pub fn jank_frame(&self, page_url: &str, paint_us: u64, present_us: u64, copy_us: u64) {
        if let Some(event) = DailyEvent::jank_frame(unix_ms(), &host_of(page_url), paint_us, present_us, copy_us) {
            self.daily(event);
        }
    }

    /// What the machine has left, once a minute. `0` for `available_mib` is the machine not saying,
    /// which the report skips rather than reading as an empty machine.
    pub fn mem_sample(&self, available_mib: u64, tabs: u32, history_depth: u64) {
        self.daily(DailyEvent::mem_sample(unix_ms(), available_mib, tabs, history_depth));
    }

    /// Which tab Servo's web view is, as the window numbers it. `0` for one the map has not seen yet:
    /// a pop-up's first error can arrive before the tab strip is rebuilt.
    pub fn tab_of(&self, id: WebViewId) -> u32 {
        self.tabs.get(&id).copied().unwrap_or(0)
    }

    /// The window's tab numbers, whole, because a closed tab leaves nothing behind.
    pub fn remember_tabs(&mut self, tabs: impl IntoIterator<Item = (WebViewId, u32)>) {
        self.tabs = tabs.into_iter().collect();
    }

    /// A page error, a missing API, or a line the log has no business with.
    ///
    /// The whole message arrives here and is not capped: what the log keeps of it is the library's own
    /// [`lucinanet_errlog::DETAIL_MAX_CHARS`] of it, taken after redaction by `Event::script` and
    /// `Event::missing_api`, and a [`cap_page_text`] in front of them would drop the cut's marker into
    /// the stored line. The unbounded thing is what gets printed, so that is where the cap runs.
    pub fn console(&mut self, id: WebViewId, page_url: &str, message: &str) {
        let tab = self.tab_of(id);
        self.report_console(tab, page_url, message);
    }

    /// A fault the engine raised with no web view to attach it to — a dedicated worker's uncaught exception, a
    /// message from outside any tab. There is no `WebViewId` for it and none is invented: it is filed as the
    /// unknown tab (`0`) on a blank page (no host), the same shape [`ErrLog::tab_of`] already gives a view the
    /// strip has not seen. The parse, the redaction, and the missing-API roll-up are the ones every other console
    /// line goes through, so a detached error is no more or less private than a tab's.
    pub(crate) fn console_detached(&mut self, message: &str) {
        self.report_console(0, "", message);
    }

    /// The reporting both console entry points share: the engine's console line, parsed for whether it is a
    /// fault at all, then filed as a missing API or a script exception under `tab` and `page_url`. A line that
    /// is not a fault — a page's own `console.log`, a warning, `console.error("boom")` — is dropped here.
    fn report_console(&mut self, tab: u32, page_url: &str, message: &str) {
        let Some(found) = parse_console(message) else { return };
        match missing_name(found.message) {
            Some(name) => {
                let count = self.missing.bump(page_url, &name);
                self.emit(Event::missing_api(unix_ms(), self.session, tab, page_url, &name, count));
            },
            None => {
                self.emit(Event::script(unix_ms(), self.session, tab, page_url, found.script, found.line, found.message));
            },
        }
    }

    /// A document that did not come back with a page in it: the class of the engine's own error page.
    /// Only pages with a host have one: an `about:` or `data:` that failed is a typed address, not a
    /// site that broke, and this is a log about sites.
    pub fn failed_document(&mut self, id: WebViewId, url: &str, reason: &str) {
        if host_of(url).is_empty() {
            return;
        }
        let tab = self.tab_of(id);
        self.emit(Event::resource_failed(unix_ms(), self.session, tab, url, url, reason));
    }

    /// A pipeline that died. `tab` arrives from `Browser`, which is the only one who knows the numbers.
    pub fn crashed(&mut self, tab: u32, url: &str, reason: &str) {
        self.emit(Event::engine_panic(unix_ms(), self.session, tab, url, "", reason));
    }

    /// A navigation began. Pages with no host — `about:`, `data:`, a new tab — are not waited for:
    /// they cannot be slow, and a budget spent on one would be a fault with nobody to fix it.
    ///
    /// Called twice over, and the later call wins: once when the bar asks for an address, which is the
    /// only moment a page that never resolves is known about at all, and once when the document
    /// arrives, after which the thirty seconds are about the rest of the page rather than the wait.
    pub fn load_started(&mut self, id: WebViewId, url: &str) {
        if host_of(url).is_empty() {
            return;
        }
        self.never.started(id, url, now_secs());
    }

    pub fn load_finished(&mut self, id: WebViewId) {
        self.never.finished(&id);
    }

    /// Forget a closed tab's navigation and its number.
    pub fn tab_closed(&mut self, id: WebViewId) {
        self.never.closed(&id);
        self.tabs.remove(&id);
    }

    /// Called from the engine's loop: the pages that were still loading when their budget ran out.
    pub fn check_never_loaded(&mut self) {
        let now = now_secs();
        for (id, url) in self.never.expired(now) {
            let tab = self.tab_of(id);
            self.emit(Event::page_never_loaded(unix_ms(), self.session, tab, &url, NEVER_LOADED_SECS as u32));
        }
    }

    /// The `about:errors` document with nothing to report on it: what the engine answers for a bare
    /// `about:errors`, and what the tests read.
    pub fn html(&self) -> String {
        self.page(self.off_note())
    }

    /// The document for one of the addresses this page owns.
    ///
    /// `top_level_click` is the engine's answer to "did a person press this, or did a page ask for
    /// it": a top-level GET whose referrer is not somebody else's document. Only [`Route::Confirm`]
    /// changes anything, so a `false` there refuses the confirm without spending its token — the
    /// cheap gate beside the token, not instead of it, because none of those three signals can tell
    /// the address bar from a link on a site (see [`Asks`]).
    pub fn serve(&mut self, request: &Route, top_level_click: bool) -> String {
        match request {
            Route::List => self.html(),
            Route::Ask(target) => {
                let confirm = href_confirm(self.asks.mint(target.clone()));
                render_clear_ask(target, &confirm, ABOUT_ERRORS)
            },
            Route::Confirm { token } => {
                if !top_level_click {
                    return self.page(Some(
                        "Nothing was cleared: that request did not arrive as a click on this page's own link.".to_string(),
                    ));
                }
                let notice = match self.asks.spend(*token) {
                    Some(target) => self.clear_words(&target),
                    None => "Nothing was cleared: that confirmation link has been used already, or the page that made it is \
                             older than the ones this run still remembers. Open about:errors again and press Clear."
                        .to_string(),
                };
                self.page(Some(notice))
            },
        }
    }

    /// The list, with a `Clear` for every host the page shows, one `Clear all`, where the lines came
    /// from and, when there is something to say, the line that says it.
    fn page(&self, notice: Option<String>) -> String {
        let sessions = self.sessions();
        let dir_name = self.profile.as_ref().map(|dir| dir.display().to_string());
        let lines = match &dir_name {
            Some(dir) => Lines::File(dir.as_str()),
            None => Lines::Memory,
        };
        let hosts: BTreeSet<String> = sessions.iter().flat_map(|session| group_by_host(session)).map(|group| group.page_host).collect();
        let links: Vec<ClearLink> =
            hosts.iter().map(|host| ClearLink { page_host: host.clone(), href: href_clear_host(host) }).collect();
        render_html_with(
            &sessions,
            &Page { clear_hosts: &links, clear_all: Some(CLEAR_ALL), notice: notice.as_deref(), lines },
        )
    }

    /// What the page lists: the profile's file read to the moment of asking, or this session's memory
    /// when there is no file. The flush first is what makes the page true about lines a hook queued a
    /// moment ago.
    fn sessions(&self) -> Vec<SessionErrors> {
        match &self.profile {
            Some(dir) => {
                self.sink.flush();
                read_sessions(dir, SESSIONS_SHOWN)
            },
            None => {
                let events = self.sink.lines();
                if events.is_empty() {
                    return Vec::new();
                }
                vec![SessionErrors { session: self.session, events, corrupt: 0 }]
            },
        }
    }

    /// The line that says nothing is being written, and which switch said so — a person who finds a
    /// page full of lines in a run that writes none is looking at an earlier run, and has to be told.
    fn off_note(&self) -> Option<String> {
        match self.reason {
            Reason::On => None,
            why => Some(format!(
                "Logging is off for this run: {}. What is below is from before it went off, and nothing new is being written.",
                why.words()
            )),
        }
    }

    /// Take the target's lines out and say what happened in the words the page shows.
    fn clear_words(&self, target: &Target) -> String {
        match clear_order(&self.sink, self.profile.as_deref(), target) {
            Ok(0) => match target {
                Target::All => "Nothing to clear: the log holds no lines.".to_string(),
                Target::Host(host) => format!("Nothing to clear: {} holds no lines.", shown_host(host)),
            },
            Ok(count) => {
                let lines = if count == 1 { "1 line".to_string() } else { format!("{count} lines") };
                match target {
                    Target::All => format!("{lines} cleared, out of every file the log keeps."),
                    Target::Host(host) => format!("{lines} of {} cleared, out of every file the log keeps.", shown_host(host)),
                }
            },
            Err(why) => format!("Nothing was cleared: the log would not answer ({why})."),
        }
    }
}

/// Which end owns the file decides who is asked: the writer thread for a log that is running, the
/// directory itself for a run with logging off (no handle open, so nothing to fight with), and the
/// lock for a memory log. `pub` for the tests, which would otherwise have to set a process-global
/// environment variable to reach the `LUCINANET_ERRLOG=0` branch; the only caller is
/// [`ErrLog::clear_words`].
pub fn clear_order(sink: &Sink, profile: Option<&Path>, target: &Target) -> Result<usize, String> {
    match sink {
        Sink::Off => match profile {
            Some(dir) => clear_files(dir, target).map_err(|error| error.to_string()),
            // No profile and no writer: whatever this run said in memory left with it.
            None => Ok(0),
        },
        sink => sink.clear(target),
    }
}

/// A page host as the notice names it, including the group of pages that have none — the same row the
/// table draws, said the same way.
fn shown_host(page_host: &str) -> String {
    if page_host.is_empty() { "the pages with no host".to_string() } else { format!("`{page_host}`") }
}

/// The writer thread: it owns the log, and with it the file, the JSON and the waits.
fn writer(rx: mpsc::Receiver<Msg>, dir: PathBuf, session: u32, incognito: bool) {
    // A profile this cannot write into is not a reason to lose the session's lines, nor to hold a
    // queue nobody drains: keep them in memory instead, as `LUCINANET_PROFILE_DIR=none` does.
    let mut log = Log::open(&dir, session).unwrap_or_else(|error| {
        eprintln!("lucinanet: no error log in {}: {error}; this session is kept in memory", dir.display());
        Log::memory(session)
    });
    // The daily telemetry, pruned and opened here rather than on the engine's thread: this is the
    // only place that holds the file, so it is the place that knows when the UTC date changed.
    // `incognito` is asked first, and a run that is incognito writes nothing and makes no directory.
    let mut daily = DailyLog::start(Some(dir.clone()), incognito, unix_ms());
    for msg in rx.iter() {
        match msg {
            Msg::Event(event) => log.record(event),
            // Its own flush on every line, which is what lets `--daily-digest` read a day that is
            // still being browsed. A dropped line is a day with one fewer number in it.
            Msg::Daily(event) => daily.record(event),
            Msg::Flush(ack) => {
                log.finish();
                let _ = ack.send(());
            },
            Msg::Clear(target, ack) => {
                // In queue order: everything a hook said before the click is in the file before the
                // file is rewritten, and the handle the log keeps is the one the rewrite left.
                let _ = ack.send(log.clear(&target));
            },
        }
    }
}

/// Where the panic hook writes. `OnceLock` because a hook is installed once, by `engine::run`, and a
/// panic can happen on any thread — including before the delegate exists.
static PANIC_SINK: OnceLock<Sink> = OnceLock::new();

/// The panic hook: the message first, exactly as the hook before it printed it, then one
/// `EnginePanic` line. Chaining rather than replacing keeps `LUCINA_APP_TRACE`, a debugger and the
/// tests' own capture of panics working.
pub fn install_panic_hook(sink: &Sink) {
    if PANIC_SINK.set(sink.clone()).is_err() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        previous(info);
        let sink = PANIC_SINK.get().expect("set just above");
        sink.emit(panic_event(unix_ms(), info));
        // The process is ending on a panic in most paths: say what was already said, while there is
        // still a thread to write it.
        sink.flush();
    }));
}

/// The event a panic gives: the message, and the source file it came from cut to its last two
/// segments by the library. No argument, no stack, no home directory.
pub fn panic_event(now_ms: u64, info: &std::panic::PanicHookInfo<'_>) -> Event {
    let path = info.location().map(|at| at.file().to_owned()).unwrap_or_default();
    Event::engine_panic(now_ms, 0, 0, "", &path, &panic_text(info.payload()))
}

/// The panic's own words: the payload's first line, with any absolute path in it shortened.
pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    let text = match (payload.downcast_ref::<String>(), payload.downcast_ref::<&str>()) {
        (Some(text), _) => text.clone(),
        (_, Some(text)) => (*text).to_owned(),
        _ => return "a panic this build could not read".to_owned(),
    };
    shorten_paths(text.lines().next().unwrap_or_default())
}

/// A message with no long paths in it: a word that reads as an absolute path deeper than a directory
/// and a file keeps only those two, which names the code without naming the person's directory or
/// their machine.
pub fn shorten_paths(message: &str) -> String {
    message
        .split_whitespace()
        .map(|word| {
            let parts: Vec<&str> = word.split('/').filter(|part| !part.is_empty()).collect();
            if !word.starts_with('/') || parts.len() <= 2 {
                return word.to_owned();
            }
            let mut tail = parts[parts.len() - 2 ..].join("/");
            if word.ends_with('/') {
                tail.push('/');
            }
            tail
        })
        .collect::<Vec<String>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LN-C168. A fault the engine reports with no `Error at <url>:<line>:<col>` location was dropped by
    /// the old filter, which left `errors.jsonl` empty for exactly the errors a person most wants to see:
    /// unhandled rejections, and uncaught `Uncaught …`/`TypeError:`/`ReferenceError:`/`SyntaxError:`/
    /// `CompileError:`/`LinkError:` from an opaque or cross-origin source that arrives with no usable URL.
    /// All of these are now recognised, with an empty script and line 0 standing for "the engine did not
    /// say where".
    #[test]
    fn an_uncaught_exception_or_rejection_without_a_location_is_still_recorded() {
        // The engine's `Uncaught`/`Unhandled` form, wrapper stripped so the line reads the reason.
        let uncaught = parse_console("Uncaught TypeError: x is not a function").expect("an uncaught exception");
        assert_eq!(uncaught.script, "");
        assert_eq!(uncaught.line, 0);
        assert_eq!(uncaught.message, "TypeError: x is not a function");

        let rejected = parse_console("Uncaught (in promise) TypeError: Cannot read properties of undefined (reading 'x')")
            .expect("an unhandled rejection");
        assert_eq!(rejected.message, "TypeError: Cannot read properties of undefined (reading 'x')");

        assert!(parse_console("Unhandled promise rejection RangeError: too much recursion").is_some());
        // The error-constructor names on their own, and the module parse/link failures.
        for shape in [
            "ReferenceError: `notThere` is not defined",
            "SyntaxError: unexpected token in expression",
            "CompileError: wasm validation error",
            "LinkError: requested module does not export",
            "EvalError: direct eval is disabled",
            "URIError: malformed URI sequence",
            "DOMException: The operation was aborted",
        ] {
            assert!(parse_console(shape).is_some(), "{shape} was dropped");
        }
        // A cross-origin script error keeps only the safe form; it is still a fault.
        assert!(parse_console("Script error: https://elsewhere.example, line 0, column 0").is_some());

        // A fault from a source the engine reports with an empty URL still keeps its line and column.
        let opaque = parse_console("Error at :3:1 Uncaught TypeError: boom").expect("an opaque-source fault");
        assert_eq!((opaque.script, opaque.line, opaque.message), ("", 3, "Uncaught TypeError: boom"));
    }

    /// The other half of the contract the broadening must not break: a page's own `console.error` of a
    /// sentence is its opinion, not a fault, and still lands nowhere. The filter is keyed on the words an
    /// *engine* report starts with, so ordinary prose - even prose that merely contains an error word - is
    /// not mistaken for one.
    #[test]
    fn a_pages_console_error_of_a_sentence_is_still_noised_out() {
        for benign in [
            "boom",
            "console.error says no",
            "the request failed with 404",
            "Failed to fetch",
            "loading the widget threw",
            "no TypeError here, just a log",
            "",
        ] {
            assert_eq!(parse_console(benign), None, "{benign:?} should not be a fault");
        }
    }

    /// a fault the engine raised with no web view (a worker's uncaught exception) reaches the log through
    /// `console_detached`, which shares the parse, the redaction, and the missing-API roll-up with the tabbed path but
    /// files it under the unknown tab (`0`) and a blank page — no `WebViewId` is invented. A line that is not a fault
    /// stays out, exactly as a tab's non-fault console line does.
    #[test]
    fn a_detached_error_is_filed_as_the_unknown_tab_on_a_blank_page() {
        let mut errlog = ErrLog::start(None, false);
        let sink = errlog.sink();
        assert!(errlog.is_on(), "the memory run records, so the detached path has somewhere to file");

        // A page's own `console.log` / a warning is not a fault and never reaches the detached log.
        errlog.console_detached("log: hello from the worker");
        assert_eq!(sink.lines().len(), 0, "a detached non-fault is dropped, as a tabbed one is");

        // An uncaught exception with a missing name is a missing-API line on the unknown tab, on a blank page.
        errlog.console_detached("Uncaught ReferenceError: `navigator.fooBar` is not defined");
        let lines = sink.lines();
        assert_eq!(lines.len(), 1, "one line, not two");
        assert_eq!(lines[0].kind, Kind::MissingApi);
        assert_eq!(lines[0].tab, 0, "the unknown tab — no WebViewId was invented for it");
        assert_eq!(lines[0].page_host, "", "a blank page has no host");
        assert_eq!(lines[0].detail, "navigator.fooBar");

        // A thrown error that is not a missing name is a script exception, still tab 0 / no host, and its detail
        // is capped by the library's own bound like a tabbed line's.
        errlog.console_detached(&format!("Uncaught Error: {}", "z".repeat(400)));
        let lines = sink.lines();
        assert_eq!(lines.len(), 2, "the second fault is its own line");
        assert_eq!(lines[1].kind, Kind::ScriptException);
        assert_eq!(lines[1].tab, 0);
        assert_eq!(lines[1].page_host, "");
        assert!(lines[1].detail.chars().count() <= lucinanet_errlog::DETAIL_MAX_CHARS, "detached lines are redaction-bound too");
    }

    #[test]
    fn a_script_error_line_holds_no_token_and_names_the_file() {
        // The library's own constructors are the redaction; this is the wiring's promise that it used
        // them with the page and the script it was given.
        let event = Event::script(
            1,
            1,
            2,
            "http://127.0.0.1:8177/star.html?user=nez",
            "http://127.0.0.1:8177/app.js?token=SECRET",
            42,
            "Error: boom https://a.example/x?token=SECRET",
        );
        let line = event.to_line();
        assert!(line.contains("\"host\":\"127.0.0.1\""), "{line}");
        assert!(line.contains("\"file\":\"app.js\""), "{line}");
        assert!(line.contains("\"line\":42"), "{line}");
        assert!(!line.contains("SECRET"), "{line}");
        assert!(!line.contains("user=nez"), "{line}");
        assert_eq!(event.page_host, "127.0.0.1");
    }

    /// The whole of what the engine asks about: three addresses are ours, and a URL that is not one of
    /// them is not an error page and not a clear either. The leading-slash case is here because a hand-
    /// typed `about:/errors/clear-all` is the same page as the one the bar writes.
    #[test]
    fn only_the_three_addresses_this_page_writes_are_ours() {
        assert_eq!(route("about:errors"), Some(Route::List));
        assert_eq!(route("about:errors/clear-all"), Some(Route::Ask(Target::All)));
        assert_eq!(route("about:/errors/clear-all"), Some(Route::Ask(Target::All)));
        assert_eq!(
            route("about:errors/clear?host=example.com"),
            Some(Route::Ask(Target::Host("example.com".to_string())))
        );
        // The row of pages with no host is a row, so `host=` is a target: it is the missing `host`
        // that is not ours, not the empty one.
        assert_eq!(route("about:errors/clear?host="), Some(Route::Ask(Target::Host(String::new()))));
        assert_eq!(route("about:errors/clear"), None);
        assert_eq!(route("about:errors/confirm?token=17"), Some(Route::Confirm { token: 17 }));
        assert_eq!(route("about:errors/confirm?token=not-a-number"), None);
        assert_eq!(route("about:errors/confirm"), None);
        assert_eq!(route("about:errors/clearer?host=example.com"), None);
        assert_eq!(route("about:errors/clear-all?host=example.com"), Some(Route::Ask(Target::All)));
        assert_eq!(route("about:blank"), None);
        // A site cannot borrow our path: the scheme is the whole of the claim, and a link to
        // `https://example.com/errors/clear-all` is a request for a page on a server, not one for us.
        assert_eq!(route("https://example.com/errors/clear-all"), None);
        assert_eq!(route("https://example.com/about:errors"), None);
    }

    /// The token is the only thing between a link on a web page and a log that is gone: one use, no
    /// number nobody minted works, and the numbers are not a counter a person who saw one can extend.
    #[test]
    fn a_confirmation_is_good_for_one_use_and_for_one_thing_only() {
        let mut asks = Asks::default();
        let first = asks.mint(Target::All);
        let second = asks.mint(Target::Host("example.com".to_string()));
        assert_ne!(first, second);
        assert!(first.abs_diff(second) > 1_000_000, "{first} and {second} are too close to be spread out");
        assert_eq!(asks.outstanding(), 2);
        assert_eq!(asks.spend(first), Some(Target::All), "the token authorises the thing it was minted for");
        assert_eq!(asks.spend(first), None, "and nothing at all the second time");
        assert_eq!(asks.spend(second), Some(Target::Host("example.com".to_string())));
        assert_eq!(asks.spend(42), None, "a number nobody minted authorises nothing");
        assert_eq!(asks.outstanding(), 0);
    }

    /// LN-C148. A minified bundle's whole stack arrives in one console message, and a page that throws
    /// in a loop wrote 2.2 MB of stderr in three seconds. One error of any size is under a kilobyte of
    /// log, and the marker says how much of the page's text the reader did not get.
    #[test]
    fn a_pages_message_of_two_hundred_kilobytes_is_cut_to_under_a_kilobyte() {
        let message = format!("TypeError: boom at {}", "x".repeat(200 * 1024));
        let capped = cap_page_text(&message, PAGE_TEXT_MAX_BYTES);
        assert!(capped.len() <= PAGE_TEXT_MAX_BYTES, "a capped message of {} bytes", capped.len());
        // The line exactly as `engine.rs`'s console hook prints it: the browser's own words ride along.
        let line = format!("console Error: {capped}");
        assert!(line.len() < 1024, "a printed line of {} bytes", line.len());
        assert_eq!(line.lines().count(), 1, "one error, one line: {line}");
        assert!(
            line.starts_with("console Error: TypeError: boom at xxx"),
            "the head that says what broke survives: {line}"
        );
        let (kept, cut) = cut_marker(&capped);
        assert!(cut > 0, "and it says how much went");
        assert_eq!(kept.len() + cut, message.len(), "the marker counts the page's bytes, not its own");
    }

    /// The kept part of a capped string and the byte count its marker gives.
    fn cut_marker(capped: &str) -> (&str, usize) {
        let (kept, marker) = capped.split_once(" [cut ").expect("a marker saying how much was cut");
        let count = marker.strip_suffix(" bytes]").expect("the marker's own unit").parse::<usize>().expect("a number of bytes");
        (kept, count)
    }

}

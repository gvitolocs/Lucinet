/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! LucinaNet's iOS core: the four store crates behind one flat C ABI, so the Swift half of the app is a
//! `WKWebView` and a row of buttons instead of a second implementation of the deciding.
//!
//! Built as an archive — `cargo build --release --target aarch64-apple-ios -p lucinanet-ios --offline` — and
//! linked by `ios/LucinaNet` (see its `README.md`). The `rlib` half of `crate-type` is what lets
//! `cargo test -p lucinanet-ios` run on any host, including this Linux one, and is why the tests below call
//! the C functions rather than only the Rust ones.
//!
//! What the shell may ask:
//! - turn typed text into an address ([`LucinaIosState::resolve`], which is `lucinanet-omnibox` deciding);
//! - record a page, list the record, clear it ([`LucinaIosState::record_visit`] and friends, i.e.
//!   `lucinanet-historydb`'s frecency over the profile's `history.json`, the same file the desktop keeps);
//! - keep all of that out of the record while Incognito is on ([`LucinaIosState::set_incognito`]);
//! - read the profile's `bookmarks.json` (`lucinanet-bookmarks`) so a bookmark keyword searches from the bar
//!   the way it does on the desktop;
//! - say what the residential tunnel believes ([`LucinaIosState::vpn_json`], `lucinanet-vpn`'s [`VpnState`]);
//! - judge what the person did to the page ([`bar_action`]) and what a load that did not arrive is worth
//!   saying ([`load_error_text`]), so the shell's UI rules are one place with tests rather than Swift literals.
//!
//! Two rules hold across the whole ABI:
//! - **One thread.** There is no lock, because there is no second caller: the state belongs to the SwiftUI
//!   shell, which touches it from the main thread, which is also where `WKWebView` delivers its delegate
//!   callbacks.
//! - **Ownership is spelled out.** A `char *` a `lucinanet_ios_*` call returns is the caller's and is released
//!   by `lucinanet_ios_string_free`; the state `lucinanet_ios_init` returns is released by `lucinanet_ios_free`.
//!   A null argument is accepted everywhere and answers the inert thing — null, false, nothing done — because
//!   a `nil` on the Swift side must not be a crash.
//!
//! What this core deliberately does not do: no engine and no network, which belong to WebKit here and to
//! Servo on the desktop. [`LubmiTunnel::connect`] is never called, because a phone has no `ssh` to spawn: the
//! pill reports the state the core actually holds — [`VpnState::Off`] until a NetworkExtension provider has
//! filled it — rather than pretending to raise a tunnel this build cannot raise.
//!
//! [`VpnState`]: lucinanet_vpn::VpnState
//! [`LubmiTunnel::connect`]: lucinanet_vpn::LubmiTunnel::connect

use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use lucinanet_bookmarks::Bookmarks;
use lucinanet_bookmarks::Kind;
use lucinanet_historydb::HistoryDb;
use lucinanet_historydb::NewVisit;
use lucinanet_historydb::Source;
use lucinanet_historydb::Transition;
use lucinanet_omnibox::Context;
use lucinanet_omnibox::SearchEngine;
use lucinanet_omnibox::to_url;
use lucinanet_vpn::LubmiConfig;
use lucinanet_vpn::LubmiTunnel;
use lucinanet_vpn::VpnState;
use serde_json::json;

/// The C ABI, and the only place in this crate with `unsafe` in it.
pub mod ffi;

/// The history file, named as the desktop profile names it (`crates/lucinanet-servo/src/visits.rs`) so one
/// profile directory is one browser's data whatever was last holding it.
pub const HISTORY_FILE: &str = "history.json";

/// The bookmark file, same reasoning, read here and never written: nothing in the C ABI adds a bookmark.
pub const BOOKMARKS_FILE: &str = "bookmarks.json";

/// The largest store file read. A full history is a few MB; a bigger file is not ours, and `from_json` parses
/// the whole text in one go, which on a phone is the difference between starting and being killed.
/// The same bound the desktop put on the same files (`visits.rs` `MAX_FILE`).
const MAX_FILE: u64 = 32 << 20;

/// The engine LucinaNet ships. The one value repeated here, rather than a fifth dependency: the built-in
/// lives in `Engine::builtin` in `crates/lucinanet-settings/src/schema.rs`, behind a `pub(crate)`, and the
/// phone has no prefs file to read an engine out of.
fn shipped_engine() -> SearchEngine {
    SearchEngine {
        name: "DuckDuckGo".to_owned(),
        keyword: Some("ddg".to_owned()),
        template: "https://duckduckgo.com/?q={searchTerms}&kae=d".to_owned(),
    }
}

/// The clock, which the store crates hand to their callers on purpose: times arrive as arguments.
fn now_us() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// How far from the top of the page the bar belongs back in.
const BAR_TOP_EDGE: f64 = 24.0;

/// The travel that counts as a direction, so a page jittering by a point does not move the bar.
const BAR_SLOP: f64 = 6.0;

/// What a scroll does to the bottom bar: `1` hides it, `-1` brings it back, `0` leaves it as it was.
///
/// Down hides the bar and up brings it back, and the top of the page or its last screenful bring it back
/// whatever the direction. Only a person's own scrolling moves it: a page that scrolls itself, or a layout
/// that shifts the offset, must not flicker the bar. `at_end` is measured by the shell because only it knows
/// how much of the page is on screen; the numbers the rule turns on are here, and nowhere else.
pub fn bar_action(y: f64, last: f64, by_hand: bool, at_end: bool) -> i8 {
    if !by_hand {
        return 0;
    }
    if y < BAR_TOP_EDGE || at_end {
        return -1;
    }
    let delta = y - last;
    if delta > BAR_SLOP {
        1
    } else if delta < -BAR_SLOP {
        -1
    } else {
        0
    }
}

/// `NSURLErrorCancelled`: a load the person replaced, rather than one that broke.
const LOAD_CANCELLED: i32 = -999;

/// `WebKitErrorFrameLoadInterruptedByPolicyChange`: a frame load that became a download or another navigation.
const LOAD_INTERRUPTED: i32 = 102;

/// The words for a load that did not arrive, in as many words as the reason deserves, or `None` when nothing
/// is to be said.
///
/// The two silent codes are the engine's own quirk to know, and they are the reason the judgement is here
/// rather than in the shell: a load that was replaced is not a failure, and saying so over the bar every time
/// a page redirects is noise. A code the core recognises answers with its own sentence, because
/// `The operation couldn’t be completed. (NSURLErrorDomain error -1009.)` is not an answer on a phone;
/// anything else answers with what the engine said, and a reason with no words in it says nothing.
pub fn load_error_text(code: i32, detail: &str) -> Option<String> {
    if matches!(code, LOAD_CANCELLED | LOAD_INTERRUPTED) {
        return None;
    }
    let named = match code {
        -1009 => "The device is offline.",
        -1003 => "That address cannot be found.",
        -1004 => "The server did not answer in time.",
        -1001 => "The page took too long to load.",
        -1012 => "The page's certificate is not trusted.",
        -1200 | -1202 | -1203 => "The connection to that address is not secure.",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_owned());
    }
    let detail = detail.trim();
    if detail.is_empty() {
        return None;
    }
    Some(format!("The page did not load: {detail}"))
}

/// A store file, read only if it is there and not bigger than [`MAX_FILE`].
fn read_store(path: &Path) -> Option<String> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE) {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// The app's whole Rust side: the two stores, the bar's engine, the tunnel's state and the Incognito switch.
///
/// Constructed by [`lucinanet_ios_init`](ffi::lucinanet_ios_init) and released by
/// [`lucinanet_ios_free`](ffi::lucinanet_ios_free); the methods are the same things, for Rust callers and tests.
pub struct LucinaIosState {
    data_dir: PathBuf,
    history: HistoryDb,
    bookmarks: Bookmarks,
    engine: SearchEngine,
    vpn: LubmiTunnel,
    incognito: bool,
}

impl LucinaIosState {
    /// The state of the profile in `data_dir`, created if it is not there. A file that cannot be read — none,
    /// junk, a newer version — starts that store empty, which is what the desktop does with the same files.
    pub fn open(data_dir: &Path) -> LucinaIosState {
        let _ = std::fs::create_dir_all(data_dir);
        let history = read_store(&data_dir.join(HISTORY_FILE)).and_then(|text| HistoryDb::from_json(&text).ok()).unwrap_or_default();
        let bookmarks =
            read_store(&data_dir.join(BOOKMARKS_FILE)).and_then(|text| Bookmarks::from_json(&text).ok()).unwrap_or_else(Bookmarks::new);
        LucinaIosState {
            data_dir: data_dir.to_path_buf(),
            history,
            bookmarks,
            engine: shipped_engine(),
            vpn: LubmiTunnel::new(LubmiConfig::default()),
            incognito: false,
        }
    }

    pub fn set_incognito(&mut self, on: bool) {
        self.incognito = on;
    }

    pub fn is_incognito(&self) -> bool {
        self.incognito
    }

    /// A page the person was shown. `false` and nothing stored when Incognito is on, and `false` for an
    /// address the store refuses (`about:`, `data:`, a credential in the authority), which is
    /// [`HistoryDb::record_visit`]'s list, not a second one.
    ///
    /// Stored as a link: one entry point covers a tap on a link, a reload and a page the bar asked for, and the
    /// type a navigation of mixed origin takes is `Link`. The bar's own text is what
    /// [`resolve`](Self::resolve) was handed, and nothing here re-derives it.
    pub fn record_visit(&mut self, url: &str, title: Option<&str>) -> bool {
        if self.incognito {
            return false;
        }
        let stored = self
            .history
            .record_visit(NewVisit {
                url,
                title,
                time_us: now_us(),
                transition: Transition::Link,
                source: Source::Organic,
                interesting: true,
                from: None,
            })
            .is_some();
        if stored {
            self.save_history();
        }
        stored
    }

    /// The record as a JSON array of `{"url": …, "title": …, "label": …}`, newest visit first, at most `limit` of
    /// them. `label` is what a row is worth showing under its own address: the title when the page had one.
    /// Empty while Incognito is on: the record on disk belongs to the normal session, and a private window
    /// should not read it out to whoever is looking at the screen.
    pub fn history_json(&self, limit: usize) -> String {
        if self.incognito {
            return "[]".to_owned();
        }
        let rows: Vec<_> = self
            .history
            .recent(limit, false)
            .iter()
            .map(|p| {
                let label = p.title.as_deref().filter(|t| !t.is_empty()).unwrap_or(&p.url);
                json!({ "url": p.url, "title": p.title, "label": label })
            })
            .collect();
        serde_json::to_string(&rows).unwrap_or_else(|_| "[]".to_owned())
    }

    /// Everything the person has visited, gone — file included. No-op in Incognito, for the same reason the
    /// list is empty there: a private window must not be able to destroy the record of the normal one.
    pub fn clear_history(&mut self) -> bool {
        if self.incognito {
            return false;
        }
        self.history.clear();
        self.save_history();
        true
    }

    /// The address typed text turns into: `example.com` gets a scheme, `rust bindings` becomes a search, a
    /// bookmark's keyword uses that bookmark, and text the bar refuses to act on gives `None`.
    pub fn resolve(&self, input: &str) -> Option<String> {
        let keywords = self.keyword_engines();
        let cx = Context {
            default_engine: Some(&self.engine),
            keywords: &keywords,
            // The desktop's answer too (`address.rs` `Engines::context`): a lone label is a search word.
            allow_single_label_hosts: false,
        };
        to_url(input, &cx).map(|url| url.as_str().to_owned())
    }

    /// The tunnel as the pill needs it: `{"state": …, "proxy": …, "exit_ip": …, "country": …, "detail": …,
    /// "label": …}`. `label` is the pill's own words, so a phone never invents them twice.
    pub fn vpn_json(&self) -> String {
        let (state, proxy, exit_ip, country, detail) = match self.vpn.state() {
            VpnState::Off => ("off", None, None, None, None),
            VpnState::Connecting => ("connecting", None, None, None, None),
            VpnState::Connected { proxy, exit_ip, country } => {
                ("connected", Some(proxy.as_str()), exit_ip.as_deref(), country.as_deref(), None)
            }
            VpnState::Error(why) => ("error", None, None, None, Some(why.as_str())),
        };
        let label = match state {
            "connected" => format!("VPN · {}", country.unwrap_or("residential")),
            "connecting" => "VPN · connecting".to_owned(),
            "error" => "VPN · down".to_owned(),
            _ => "VPN off".to_owned(),
        };
        let value = json!({
            "state": state,
            "proxy": proxy,
            "exit_ip": exit_ip,
            "country": country,
            "detail": detail,
            "label": label,
        });
        serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned())
    }

    /// Bookmark keywords as engines, which is the whole reason this core reads `bookmarks.json`: in Firefox a
    /// keyword belongs to a bookmark, and `omnibox`'s [`Context::keywords`] is where such a bookmark reaches
    /// the decision. A bookmark whose address holds `%s` or `{searchTerms}` takes the words there; one that
    /// holds neither is simply the page the keyword opens.
    fn keyword_engines(&self) -> Vec<SearchEngine> {
        self.bookmarks
            .walk()
            .into_iter()
            .filter_map(|(_, node)| {
                let Kind::Bookmark { url } = &node.kind else {
                    return None;
                };
                let keyword = node.keyword.clone()?;
                Some(SearchEngine { name: node.title.clone(), keyword: Some(keyword), template: url.clone() })
            })
            .collect()
    }

    /// The record written whole, through a temporary name so an app killed mid-write leaves the old file
    /// readable rather than half of a new one. A failure is kept quiet: the history in memory is still right,
    /// and the next visit tries again.
    fn save_history(&self) {
        let tmp = self.data_dir.join(format!("{HISTORY_FILE}.part"));
        let file = self.data_dir.join(HISTORY_FILE);
        if std::fs::write(&tmp, self.history.to_json()).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
}

#[cfg(test)]
mod tests;

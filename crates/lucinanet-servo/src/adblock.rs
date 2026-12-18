//! Content blocking wired into the engine.
//!
//! The rules themselves are not here: `lucinanet-blocklist` owns the clean-room uBOL engine and the built-in list, and
//! this module is only the seat they take inside a running browser. It answers one question — may this request go out —
//! for every fetch Servo is about to make, and it remembers enough to tell the bar what happened: the global switch, the
//! sites the person paused and how many requests each open tab has stopped.
//!
//! The engine decides on a bare URL string and a resource type; this module turns a live `net_traits` request into both.
//! The important translation is `Destination` (what the browser thinks the resource is *for*) into `ResourceType` (what a
//! filter's `$script`/`$image`/… option selects). A main-frame navigation is `Document` and never blocked here: the person
//! typed that address, and a blocker that eats the page you asked for is a blocker you turn off in a minute.
//!
//! Pausing is per registrable domain, so pausing `www.example.com` covers `example.com` and `cdn.example.com` alike — the
//! same unit the blocklist engine treats as one site — and it is keyed on the page that made the request (the referrer),
//! not the ad endpoint being stopped. Nothing here reaches the network; the whole module is a table lookup on strings it
//! is handed.

use std::collections::{HashMap, HashSet};

use lucinanet_blocklist::domain::{host_of, registrable_domain};
use lucinanet_blocklist::{Decision, Engine, ResourceType};
use lucinanet_ui::News;
use net_traits::request::Destination;
use servo::WebViewId;

/// The blocker's whole state for one session: the rules, the switch, the paused sites and the running counts.
///
/// It lives in a `RefCell` on the `Delegate`, so every method takes `&mut self` through a borrow rather than owning the
/// borrow site-wide; the engine consults it once per request and reads it once per state change.
pub struct AdblockState {
    engine: &'static Engine,
    enabled: bool,
    /// Registrable domains, lower-cased, where the blocker stands aside.
    paused_hosts: HashSet<String>,
    /// Requests stopped per tab, so the bar can say how much this tab is worth blocking.
    blocked_by_tab: HashMap<WebViewId, u64>,
}

impl AdblockState {
    /// A blocker carrying the built-in list, switched on or off by `enabled` (the profile's `privacy.content_blocking`).
    pub fn new(enabled: bool) -> AdblockState {
        AdblockState {
            engine: Engine::builtin(),
            enabled,
            paused_hosts: HashSet::new(),
            blocked_by_tab: HashMap::new(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// The site a request is attributed to: the page that made it (its referrer), as a paused-settable key. `None` for a
    /// request with no page behind it, which no pause can cover.
    fn source_host(referrer: &str) -> Option<String> {
        host_of(referrer).map(key)
    }

    /// Whether `host` (or the site it belongs to) is paused.
    pub fn is_paused(&self, host: &str) -> bool {
        !host.is_empty() && self.paused_hosts.contains(&key(host))
    }

    /// Judge one request Servo is about to make.
    ///
    /// It is allowed outright when the blocker is off, when the request *is* the page (a main-frame navigation), when it
    /// is not an `http`/`https` fetch, or when the page that asked for it is paused. Otherwise the built-in engine decides,
    /// and a `Block` or `Redirect` — anything that is not a plain `Allow` — raises this tab's count so the bar can show it.
    pub fn decide(
        &mut self,
        url: &str,
        referrer: &str,
        destination: Destination,
        is_main_frame: bool,
        webview_id: WebViewId,
    ) -> Decision {
        if !self.enabled || is_main_frame || !is_http(url) {
            return Decision::Allow;
        }
        if let Some(source) = Self::source_host(referrer) {
            if self.paused_hosts.contains(&source) {
                return Decision::Allow;
            }
        }
        let kind = resource_type(destination, is_main_frame);
        let decision = self.engine.decide(url, referrer, kind, is_main_frame);
        if !matches!(decision, Decision::Allow) {
            *self.blocked_by_tab.entry(webview_id).or_insert(0) += 1;
        }
        decision
    }

    /// Whether a window a page opened (`window.open`, a `target=_blank` the page clicked for itself) goes to an address the
    /// list refuses as a popup: `$popup` rules and every untyped rule, the ad-server domains, which name popups too. The
    /// click a popunder rides on is the reader's, so the press rule lets it through; this is the list's word on where it
    /// goes, as uBlock Origin and Brave judge it. Counted like any blocked request.
    pub fn blocks_popup(&mut self, url: &str, opener: &str, webview_id: WebViewId) -> bool {
        if !self.enabled || !is_http(url) {
            return false;
        }
        if let Some(source) = Self::source_host(opener) {
            if self.paused_hosts.contains(&source) {
                return false;
            }
        }
        let blocked = !matches!(self.engine.decide(url, opener, ResourceType::Popup, false), Decision::Allow);
        if blocked {
            *self.blocked_by_tab.entry(webview_id).or_insert(0) += 1;
        }
        blocked
    }

    /// A tab is at a fresh page: its count starts over, but the tab stays known.
    pub fn reset_tab(&mut self, id: WebViewId) {
        self.blocked_by_tab.insert(id, 0);
    }

    /// A tab is gone: forget its count so the map does not outlive the view that earned it.
    pub fn remove_tab(&mut self, id: WebViewId) {
        self.blocked_by_tab.remove(&id);
    }

    /// The bar's shield, or `about:settings`'s switch: block everywhere, or nowhere.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// Pause `host`, or lift the pause. Returns whether the host is paused now (so the caller can echo it without a
    /// second lookup). An empty host changes nothing.
    pub fn toggle_host(&mut self, host: &str) -> bool {
        let host = key(host);
        if host.is_empty() {
            return false;
        }
        if self.paused_hosts.contains(&host) {
            self.paused_hosts.remove(&host);
            false
        } else {
            self.paused_hosts.insert(host);
            true
        }
    }

    pub fn blocked_count(&self, id: WebViewId) -> u64 {
        self.blocked_by_tab.get(&id).copied().unwrap_or(0)
    }

    /// The cosmetic CSS for `host` — empty when the blocker is off, so a disabled blocker never injects a rule.
    pub fn cosmetic_css(&self, host: &str) -> String {
        if !self.enabled {
            return String::new();
        }
        self.engine.cosmetic_css(host)
    }

    /// What the bar and its popup should show for `host` in `webview_id`, as the one `News` that carries all four facts.
    pub fn state_for(&self, host: &str, webview_id: WebViewId) -> News {
        News::AdblockState {
            enabled: self.enabled,
            site_paused: self.is_paused(host),
            blocked_count: self.blocked_count(webview_id),
            host: host.to_owned(),
        }
    }
}

/// A pausable host key: the registrable domain, lower-cased, so a pause covers the whole site and a mixed-case address
/// still matches what the bar will ask to pause.
fn key(host: &str) -> String {
    registrable_domain(host).to_ascii_lowercase()
}

/// Whether a request address is on the web proper — the only scheme this blocker acts on. A `data:`, `blob:`, `file:` or
/// `about:` fetch is whatever the page it came from already holds, and blocking it here would be blocking the embedder.
fn is_http(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// Map what the browser thinks a resource is *for* into the resource type a filter option selects.
///
/// A main-frame request is `Document`; that one is handled by `decide` before it gets here (it is never blocked), but it
/// maps cleanly anyway. Workers and worklets load scripts, so they are judged as `Script` — a `$script` rule should stop a
/// tracker worker. Sub-frames are `Subdocument`; the frameless destinations the list does not name fall to `Other`.
pub fn resource_type(destination: Destination, is_main_frame: bool) -> ResourceType {
    if is_main_frame {
        return ResourceType::Document;
    }
    match destination {
        Destination::Document | Destination::Frame | Destination::IFrame => ResourceType::Subdocument,
        Destination::Script
        | Destination::Worker
        | Destination::SharedWorker
        | Destination::ServiceWorker
        | Destination::AudioWorklet
        | Destination::PaintWorklet => ResourceType::Script,
        Destination::Style => ResourceType::Stylesheet,
        Destination::Image => ResourceType::Image,
        Destination::Font => ResourceType::Font,
        Destination::Audio | Destination::Video | Destination::Track => ResourceType::Media,
        Destination::Embed | Destination::Object => ResourceType::Object,
        _ => ResourceType::Other,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A distinct `WebViewId` per `n`. The type is opaque and its constructors want crates this one does not depend on,
    /// so we build it from the same JSON shape `ax_switch_tests` builds a `TreeId` from: `WebViewId` is the tuple
    /// `[painter, {namespace_id, index:[n, null]}]`, and `n` picks the index so two calls give two different tabs.
    fn tab(n: u32) -> WebViewId {
        let json = format!("[{n},{{\"namespace_id\":{n},\"index\":[{n},null]}}]");
        serde_json::from_str(&json).expect("a WebViewId")
    }

    fn decide(
        state: &mut AdblockState,
        url: &str,
        referrer: &str,
        kind: Destination,
        main: bool,
        id: WebViewId,
    ) -> Decision {
        state.decide(url, referrer, kind, main, id)
    }

    #[test]
    fn the_switch_decides_whether_anything_is_stopped() {
        let mut off = AdblockState::new(false);
        assert!(matches!(
            decide(&mut off, "https://doubleclick.net/load.js", "https://www.example.com/", Destination::Script, false, tab(1)),
            Decision::Allow
        ));
        assert_eq!(off.blocked_count(tab(1)), 0, "a disabled blocker counts nothing");

        let mut on = AdblockState::new(true);
        assert!(matches!(
            decide(&mut on, "https://doubleclick.net/load.js", "https://www.example.com/", Destination::Script, false, tab(2)),
            Decision::Block { .. }
        ));
    }

    #[test]
    fn a_page_you_asked_for_is_never_blocked() {
        let mut on = AdblockState::new(true);
        // Even though `doubleclick.net` is a listed host, the main-frame navigation to it is the page itself.
        assert!(matches!(
            decide(&mut on, "https://doubleclick.net/", "", Destination::Document, true, tab(3)),
            Decision::Allow
        ));
        assert_eq!(resource_type(Destination::Document, true), ResourceType::Document);
    }

    #[test]
    fn pausing_the_site_you_are_on_lets_its_ads_through() {
        let mut on = AdblockState::new(true);
        let page = "https://www.example.com/";
        let ad = "https://doubleclick.net/load.js";
        assert!(matches!(
            decide(&mut on, ad, page, Destination::Script, false, tab(5)),
            Decision::Block { .. }
        ));

        // Pause `example.com`, and the very next request from it is allowed and uncounted.
        assert!(on.toggle_host("example.com"), "toggle returns paused");
        let before = on.blocked_count(tab(5));
        assert!(matches!(
            decide(&mut on, ad, page, Destination::Script, false, tab(5)),
            Decision::Allow
        ));
        assert_eq!(on.blocked_count(tab(5)), before, "a paused site is not counted");

        // Lifting the pause blocks again.
        assert!(!on.toggle_host("example.com"), "toggle returns unpaused");
        assert!(matches!(
            decide(&mut on, ad, page, Destination::Script, false, tab(5)),
            Decision::Block { .. }
        ));
    }

    #[test]
    fn the_empty_script_stub_is_served_not_cancelled() {
        let mut on = AdblockState::new(true);
        let id = tab(20);
        // The loader script an ad insists on having: redirected to a stub so the page paints around it.
        match decide(&mut on, "https://securepubads.g.doubleclick.net/gpt.js", "https://www.example.com/", Destination::Script, false, id) {
            Decision::Redirect { mime, body, .. } => {
                assert!(mime.contains("javascript"), "a script stub is served as javascript: {mime}");
                assert_eq!(std::str::from_utf8(body).unwrap().trim(), "(() => {})();");
            }
            other => panic!("expected a redirect stub, got {other:?}"),
        }
        assert_eq!(on.blocked_count(id), 1, "a redirected request still counts as stopped");

        // LN-C172, and the shape `Delegate::load_web_resource` has to keep: a `match` scrutinee's temporaries are
        // not dropped until the `match` ends, so matching on `adblock.borrow_mut().decide(..)` carries the `RefMut`
        // into every arm - and each arm reads the cell back to tell the bar what it shows. Binding the answer to a
        // name first is what stops a blocked advert on a shown tab panicking with `RefCell already mutably borrowed`.
        let adblock = RefCell::new(AdblockState::new(true));
        let id = tab(40);
        let decision = adblock.borrow_mut().decide("https://doubleclick.net/load.js", "https://www.example.com/", Destination::Script, false, id);
        match decision {
            Decision::Block { .. } => {
                let news = adblock.borrow().state_for("www.example.com", id);
                assert!(matches!(news, News::AdblockState { enabled: true, site_paused: false, .. }), "{news:?}");
            }
            other => panic!("expected a block, got {other:?}"),
        }
        assert_eq!(adblock.borrow().blocked_count(id), 1, "the answer was counted");
    }
}

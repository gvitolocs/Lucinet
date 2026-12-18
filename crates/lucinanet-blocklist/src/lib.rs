/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Content blocking: a matcher for the network-filter subset of the Adblock-style syntax, the cosmetic half that hides
//! elements with CSS, and the noop resources a redirect filter answers with. It parses filter lines and answers "block,
//! redirect or allow this request?" without scanning every rule. No list is fetched: the caller supplies the lines, and
//! [`Engine::builtin`] is the one ruleset this crate carries, written here and bundled at compile time.
//!
//! Nothing in this crate performs I/O. Not at build time, not in `builtin`, not in a test.

#![forbid(unsafe_code)]

pub mod cosmetic;
pub mod domain;
pub mod redirects;
mod builtin;
mod engine;
mod parse;
mod pattern;

pub use cosmetic::Cosmetic;
pub use engine::Engine;
pub use redirects::RedirectPayload;

/// What a request loads, as the filter options name it. The discriminant is the bit position used by type options.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceType {
    Document,
    Subdocument,
    Stylesheet,
    Script,
    Image,
    Font,
    Media,
    XmlHttpRequest,
    Ping,
    WebSocket,
    Object,
    Other,
    /// A navigation opened by a script rather than by a link the reader followed, which is what a popunder asks for.
    /// Chromium's `declarativeNetRequest` names the same class `popup`, and a filter option names it `$popup`.
    Popup,
}

/// One request to judge.
pub struct Request<'a> {
    /// Absolute http(s)/ws(s) URL, as the engine requests it.
    pub url: &'a str,
    /// Host of the page (top-level document or frame) that makes the request; `None` for the page load itself.
    pub source_host: Option<&'a str>,
    pub resource: ResourceType,
    /// Set when the caller already knows (it has a public-suffix list); `None` lets the engine decide with
    /// [`domain::is_third_party`].
    pub third_party: Option<bool>,
}

/// The answer to [`Engine::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No filter matched.
    Allow,
    /// Cancel the request; `rule` indexes [`Engine::rules`].
    Block { rule: usize },
    /// A block filter matched but the exception filter `rule` (`@@`) overrides block filter `overridden`.
    Exception { rule: usize, overridden: usize },
}

/// The answer to [`Engine::decide`]: what the network layer does with this one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Let the request go.
    Allow,
    /// Cancel it, with no answer at all. `rule_id` indexes [`Engine::rules`].
    Block { rule_id: usize },
    /// Cancel the network request and serve `body` under `mime` in its place: what a `$redirect` filter asks for. The
    /// payload is a constant from [`redirects`], so nothing is read to produce it. `rule_id` indexes [`Engine::rules`].
    Redirect { mime: &'static str, body: &'static [u8], rule_id: usize },
}

/// What loading a list found. Line numbers are 1-based.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParseReport {
    /// Filters added to the engine.
    pub accepted: usize,
    pub comments: usize,
    /// Cosmetic, scriptlet and HTML filters. The `##` and `#@#` ones also go to [`Engine::cosmetic_css`]; the rest are
    /// counted here and dropped, which is not an error but is not this browser's job either.
    pub cosmetic_skipped: usize,
    /// Filters left out because they use syntax this matcher does not implement (the reason names the option, or `regex`).
    pub unsupported: Vec<(usize, String)>,
    /// Lines that are malformed.
    pub invalid: Vec<(usize, String)>,
}

#[cfg(test)]
mod tests {
    use crate::{Decision, Engine, ResourceType as T, Verdict};

    fn eng(lines: &[&str]) -> Engine {
        Engine::from_lines(lines.iter().copied()).0
    }

    /// The classes a `$redirect`, an exception, an `important` rule and a `$badfilter` belong to are decided once, in
    /// this order, and a page that mixes them has to land on the answer the filter syntax documents rather than on
    /// whichever line was written first. A verdict names the rule that matched.
    #[test]
    fn rule_classes_are_decided_once_and_in_one_order() {
        let e = eng(&["@@||cdn.ads.test/x.js$script", "||cdn.ads.test/x.js$script,important"]);
        assert_eq!(e.decide("https://cdn.ads.test/x.js", "https://news.test/", T::Script, false), Decision::Block { rule_id: 1 });
        // Same two lines the other way round: order in the file is not what decides.
        let e = eng(&["||cdn.ads.test/x.js$script,important", "@@||cdn.ads.test/x.js$script"]);
        assert_eq!(e.decide("https://cdn.ads.test/x.js", "https://news.test/", T::Script, false), Decision::Block { rule_id: 0 });

        // A `$badfilter` takes the rule it names out of the engine.
        let e = eng(&["||ads.test^$script", "||ads.test^$badfilter"]);
        assert_eq!(e.decide("https://x.ads.test/a.js", "https://p.test/", T::Script, false), Decision::Allow);
        assert_eq!(e.len(), 0, "the cancelled rule is still listed: {:?}", e.rules());
        // Written the other way round it works the same, and the badfilter line never matches a request itself.
        let e = eng(&["||ads.test^$badfilter", "||ads.test^$script", "||b.test^"]);
        assert_eq!(e.len(), 1, "the badfilter line became a rule: {:?}", e.rules());
        assert_eq!(e.decide("https://x.ads.test/a.js", "https://p.test/", T::Script, false), Decision::Allow);
        assert_eq!(e.decide("https://x.b.test/a.js", "https://p.test/", T::Script, false), Decision::Block { rule_id: 0 });
        // Only the pattern part is compared, so the options a rule carries cannot save it from a badfilter.
        let e = eng(&["||ads.test^$script,domain=x.com", "||ads.test^$badfilter"]);
        assert_eq!(e.len(), 0, "{:?}", e.rules());
        // A badfilter written with `@@` cancels an exception, which is how a list takes back a hole it opened.
        let e = eng(&["@@||ads.test^", "@@||ads.test^$badfilter", "||ads.test^"]);
        assert!(matches!(e.decide("https://x.ads.test/a.js", "https://p.test/", T::Script, false), Decision::Block { .. }));

        let e = eng(&["||a.test^", "||b.test^", "||c.test/marker/"]);
        for (url, want) in [("https://a.test/x", "||a.test^"), ("https://b.test/x", "||b.test^"), ("https://c.test/marker/y", "||c.test/marker/")] {
            match e.decide(url, "https://p.test/", T::Script, false) {
                Decision::Block { rule_id } => assert_eq!(e.rules()[rule_id], want, "{url}"),
                other => panic!("{url} gave {other:?}"),
            }
        }
    }

    /// A `$redirect` cancels the request and serves a constant payload in its place, answered with the kind of thing it
    /// replaces; `$redirect-rule` is the timid spelling that steps aside for an exception; a payload this crate does not
    /// carry becomes a block rather than a guess.
    #[test]
    fn a_redirect_replaces_the_request_and_an_unknown_payload_becomes_a_block() {
        let e = eng(&["||ads.test/x.js$redirect=noopjs", "@@||ads.test/x.js"]);
        match e.decide("https://ads.test/x.js", "https://p.test/", T::Script, false) {
            Decision::Redirect { mime, body, rule_id } => {
                assert_eq!((rule_id, mime, body), (0, "application/javascript; charset=utf-8", &b"(() => {})();"[..]));
            }
            other => panic!("{other:?}"),
        }
        // `$redirect-rule` is the timid spelling of the same answer: it steps aside for the exception.
        let e = eng(&["||ads.test/x.js$redirect-rule=noopjs", "@@||ads.test/x.js"]);
        assert_eq!(e.decide("https://ads.test/x.js", "https://p.test/", T::Script, false), Decision::Allow);
        // With no exception to step aside for, `$redirect-rule` gives the same answer as `$redirect`.
        let e = eng(&["||ads.test/x.js$redirect-rule=noopjs"]);
        assert!(matches!(e.decide("https://ads.test/x.js", "https://p.test/", T::Script, false), Decision::Redirect { .. }));

        let e = eng(&[
            "||beacon.test^$empty",
            "||pixel.test^$redirect=1x1.gif,image",
            "||slot.test^$redirect=noopcss,stylesheet",
            "||interstitial.test^$redirect=noop.html,document",
        ]);
        for (url, kind, main, mime, body) in [
            ("https://beacon.test/ping", T::Ping, false, "text/plain; charset=utf-8", &b""[..]),
            ("https://pixel.test/a.gif", T::Image, false, "image/gif", &b"GIF89a"[..]),
            ("https://slot.test/s.css", T::Stylesheet, false, "text/css; charset=utf-8", &b"/* lucinet noop */\n"[..]),
            ("https://interstitial.test/", T::Document, true, "text/html; charset=utf-8", &b"<!doctype html><title></title>"[..]),
        ] {
            match e.decide(url, "https://p.test/", kind, main) {
                Decision::Redirect { mime: m, body: b, .. } => {
                    assert_eq!(m, mime, "{url}");
                    assert!(b.starts_with(body), "{url} gave {b:?}");
                }
                other => panic!("{url} gave {other:?}"),
            }
        }

        let e = eng(&["||ads.test/x.js$redirect=frobnicate"]);
        assert!(matches!(e.decide("https://ads.test/x.js", "https://p.test/", T::Script, false), Decision::Block { rule_id: 0 }));
        // The list asked for no network request either way, so refusing to guess the payload is the safe half-answer.
        assert_eq!(e.check(&crate::Request { url: "https://ads.test/x.js", source_host: None, resource: T::Script, third_party: None }), Verdict::Block { rule: 0 });
    }

    /// The options a rule carries decide what it matches: `$3p`/`$1p`/`$strict1p`/`$strict3p` against the page behind the
    /// request, `$document`/`$subdocument` against whether the reader typed the address, `$popup` as its own type, and a
    /// page-level `$document` exception carrying over to what that page loads.
    #[test]
    fn the_options_a_rule_carries_decide_what_it_matches() {
        let e = eng(&["||cdn.test/x.js$3p"]);
        assert_eq!(e.decide("https://cdn.test/x.js", "https://www.cdn.test/page", T::Script, false), Decision::Allow, "same site is first party");
        assert!(matches!(e.decide("https://cdn.test/x.js", "https://news.test/", T::Script, false), Decision::Block { .. }));
        // A main-frame load has no page behind it, so nothing can be third party about it.
        assert_eq!(e.decide("https://cdn.test/x.js", "https://news.test/", T::Script, true), Decision::Allow);

        let e = eng(&["||cdn.test/z.js", "@@||cdn.test/z.js$1p"]);
        assert_eq!(e.decide("https://cdn.test/z.js", "https://cdn.test/", T::Script, false), Decision::Allow, "the exception covers its own site");
        assert!(matches!(e.decide("https://cdn.test/z.js", "https://news.test/", T::Script, false), Decision::Block { .. }));

        // `strict1p` compares whole hosts, so a sibling subdomain is not "first party" any more than it is the same page.
        let e = eng(&["||cdn.test/y.js$strict1p"]);
        assert!(matches!(e.decide("https://cdn.test/y.js", "https://cdn.test/", T::Script, false), Decision::Block { .. }), "same host");
        assert_eq!(e.decide("https://cdn.test/y.js", "https://a.cdn.test/", T::Script, false), Decision::Allow, "sibling subdomain");
        let e = eng(&["||cdn.test/y.js$strict3p"]);
        assert!(matches!(e.decide("https://cdn.test/y.js", "https://a.cdn.test/", T::Script, false), Decision::Block { .. }), "different host, same site");
        assert_eq!(e.decide("https://cdn.test/y.js", "https://cdn.test/", T::Script, false), Decision::Allow);

        let e = eng(&["||ads.test^$document"]);
        assert!(matches!(e.decide("https://ads.test/", "", T::Document, true), Decision::Block { .. }), "top-level");
        assert_eq!(e.decide("https://ads.test/", "https://p.test/", T::Document, false), Decision::Allow, "a frame is not a document");
        let e = eng(&["||ads.test^$subdocument"]);
        assert_eq!(e.decide("https://ads.test/", "", T::Document, true), Decision::Allow);
        assert!(matches!(e.decide("https://ads.test/", "https://p.test/", T::Document, false), Decision::Block { .. }));

        let e = eng(&["||pop.test^$popup"]);
        assert!(matches!(e.decide("https://pop.test/entry", "https://p.test/", T::Popup, false), Decision::Block { rule_id: 0 }));
        assert_eq!(e.decide("https://pop.test/entry", "https://p.test/", T::Script, false), Decision::Allow);
        assert_eq!(e.decide("https://pop.test/entry", "https://p.test/", T::Subdocument, false), Decision::Allow);

        let e = eng(&["@@||p.test^$document", "||p.test/static/x.js"]);
        assert_eq!(e.decide("https://p.test/static/x.js", "https://p.test/", T::Script, false), Decision::Allow);
        // Without the exemption the same request is stopped by its own rule.
        let e = eng(&["||p.test/static/x.js"]);
        assert!(matches!(e.decide("https://p.test/static/x.js", "https://p.test/", T::Script, false), Decision::Block { .. }));
    }

    #[test]
    fn cosmetic_lines_from_the_same_file_answer_a_host() {
        let e = eng(&["##.ad-slot", "news.test##.promo", "a.news.test#@#.promo", "||x.test^"]);
        let generic = e.cosmetic_css("other.test");
        assert!(generic.contains(".ad-slot { display: none !important; }"), "{generic}");
        assert!(!generic.contains(".promo"), "{generic}");
        let scoped = e.cosmetic_css("news.test");
        assert!(scoped.contains(".ad-slot") && scoped.contains(".promo"), "{scoped}");
        let excepted = e.cosmetic_css("a.news.test");
        assert!(excepted.contains(".ad-slot") && !excepted.contains(".promo"), "{excepted}");
        // The network half of the file is untouched by the cosmetic half.
        assert_eq!(e.len(), 1);
        assert!(matches!(e.decide("https://x.test/a.js", "https://news.test/", T::Script, false), Decision::Block { .. }));
    }

    /// `decide` is a wrapper over the same pass `check` makes, so the two cannot disagree about whether a request lives;
    /// and nothing about a request is assumed to be well formed, whatever the caller passes.
    #[test]
    fn check_and_decide_agree_and_nothing_is_assumed_to_be_well_formed() {
        let e = eng(&["||a.test^$script", "||a.test/ok", "@@||a.test/ok", "||b.test^$redirect=noopjs", "||c.test^$image"]);
        for url in ["https://a.test/x.js", "https://a.test/ok", "https://b.test/p.js", "https://c.test/i.png", "https://d.test/"] {
            let r = crate::Request { url, source_host: Some("p.test"), resource: T::Script, third_party: None };
            let blocked = matches!(e.check(&r), Verdict::Block { .. });
            let decided = !matches!(e.decide(url, "https://p.test/", T::Script, false), Decision::Allow);
            assert_eq!(blocked, decided, "{url}");
        }

        let e = eng(&["||a.test^", "@@||a.test/keep", "##.x", "||b.test^$document,popup,important"]);
        for url in ["", "https://", "not a url", "https://a.test", "https://a.test/keep", "ftp://a.test/x", "https://\u{0}a.test/"] {
            for referrer in ["", "https://p.test/", "not a url", "https://a.test/"] {
                for main in [false, true] {
                    for kind in [T::Document, T::Script, T::Image, T::Popup, T::WebSocket] {
                        let _ = e.decide(url, referrer, kind, main);
                    }
                }
            }
        }
        for host in ["", "a", "A.TEST", "https://a.test/x", "a.test.", "]", "x".repeat(300).as_str()] {
            let _ = e.cosmetic_css(host);
        }
    }
}

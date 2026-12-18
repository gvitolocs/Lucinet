/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The ruleset this build carries, so a fresh profile blocks the well-known ad and tracker endpoints without anyone
//! choosing a list and without one byte crossing the network.
//!
//! Firefox ships tracking protection that way: a set built into the browser, applied on a first start, maintained by the
//! browser's own engineers rather than fetched at run time. The entries below were written from one fact each — that a
//! host exists and what it is for — which is not copyrightable material; no list file was opened, downloaded, diffed or
//! consulted while writing them. Nothing here reads a file, opens a socket or resolves a name: the text is a `const` in
//! the binary and [`Engine::builtin`] parses it once per process behind a `OnceLock`.
//!
//! Three shapes do the work.
//!
//! - A whole-domain rule (`||host^`) stops a resource request to an endpoint nobody loads on purpose. It deliberately does
//!   not select `document`, so a site the person typed still opens even if its name appears here.
//! - A `$redirect` rule answers a script an ad loader insists on having with the empty script from [`crate::redirects`]
//!   instead of cancelling it. That is the difference between a page that shows no advert and a page that shows an error,
//!   because the loader's own `onerror` path is what paints the rest of the article. Redirects are judged before blocks
//!   and before exceptions in [`crate::Engine::decide`], so a stub does not need to be written before the blunt rule for
//!   the same host — the classes are grouped by purpose instead.
//! - `$document,popup,important` on a popunder host. A popunder is a top-level window the reader never asked for, which
//!   needs both resource types and needs to survive the `@@` exception a page is otherwise entitled to.

use std::sync::OnceLock;

use crate::Engine;

/// What a fresh profile gets. Grouped by what the host does, not by how it is stopped.
const RULES: &str = r#"
! --- ad and auction endpoints ---
||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||googletagservices.com^
||adservice.google.com^
||adnxs.com^
||casalemedia.com^
||pubmatic.com^
||openx.net^
||rubiconproject.com^
||advertising.com^
||amazon-adsystem.com^
||criteo.com^
||criteo.net^
||taboola.com^
||outbrain.com^
||mgid.com^
||revcontent.com^
||adtng.com^
! --- measurement and visitor beacons ---
||google-analytics.com^
||googletagmanager.com^
||analytics.google.com^
||connect.facebook.net^
||facebook.com/tr?
||scorecardresearch.com^
||quantserve.com^
||hotjar.com^
||mixpanel.com^
||segment.io^
||histats.com^
||hentaitracking.com^
! --- the networks whose whole business is the popunder ---
||popads.net^
||popcash.net^
||propellerads.com^
||exoclick.com^
||juicyads.com^
||trafficjunky.net^
||adsterra.com^
||hilltopads.net^
||clickadu.com^
||realsrv.com^
||tsyndicate.com^
||trafficstars.com^
||monetag.com^
||onclkds.com^
||adsco.re^
||acscdn.com^
||isatissalaam.cyou^
! A page exception must not reopen a window the reader never asked for; a protection that can be switched off by the
! page it protects against is not a protection.
||popads.net^$document,popup,important
||popcash.net^$document,popup,important
||propellerads.com^$document,popup,important
||exoclick.com^$document,popup,important
||juicyads.com^$document,popup,important
||trafficjunky.net^$document,popup,important
||adsterra.com^$document,popup,important
||hilltopads.net^$document,popup,important
||clickadu.com^$document,popup,important
||realsrv.com^$document,popup,important
||tsyndicate.com^$document,popup,important
||trafficstars.com^$document,popup,important
||monetag.com^$document,popup,important
||onclkds.com^$document,popup,important
||adsco.re^$document,popup,important
||acscdn.com^$document,popup,important
||isatissalaam.cyou^$document,popup,important
! --- the loader scripts, answered with an empty script instead of a cancel ---
||pagead2.googlesyndication.com/pagead/js/adsbygoogle.js$script,redirect=noopjs
||googlesyndication.com/pagead/js/adsbygoogle.js$script,redirect=noopjs
||googleadservices.com/pagead/conversion.js$script,redirect=noopjs
||securepubads.g.doubleclick.net/gpt.js$script,redirect=noopjs
||doubleclick.net/gpt.js$script,redirect=noopjs
||googletagservices.com/gpt.js$script,redirect=noopjs
||googletagservices.com/tag/js/gpt.js$script,redirect=noopjs
||partner.googleadservices.com/gpt/pubads_impl_$script,redirect=noopjs
||imasdk.googleapis.com/js/sdkloader/ima3.js$script,redirect=noopjs
||criteo.com/js/ldp/loader.js$script,redirect=noopjs
||taboola.com/libtrc/$script,redirect=noopjs
||outbrain.com/wc/widget/$script,redirect=noopjs
||amazon-adsystem.com/aax2/amzn_ads.js$script,redirect=noopjs
"#;

/// The cosmetic half: the names an advert slot is given often enough to be worth hiding on every site. Plain CSS
/// selectors only, so applying them needs neither a scriptlet nor a second engine.
const COSMETICS: &str = r#"
##.adsbygoogle
##ins.adsbygoogle
##[id^="div-gpt-ad"]
##[id^="google_ads_iframe"]
##.taboola-widget
##.OUTBRAIN
##.ad-banner
##.ad-slot
##.sponsored-content
"#;

impl Engine {
    /// The built-in ruleset: Firefox's tracking protection is the model for shipping one. A fresh profile blocks the
    /// well-known endpoints with no list chosen and no request made, and a list the person adds is loaded on top of this.
    pub fn builtin() -> &'static Engine {
        static BUILTIN: OnceLock<Engine> = OnceLock::new();
        BUILTIN.get_or_init(|| Engine::from_lines(RULES.lines().chain(COSMETICS.lines())).0)
    }
}

#[cfg(test)]
mod tests {
    use super::{COSMETICS, RULES};
    use crate::{Decision, Engine, ResourceType as T};

    fn decide(url: &str, referrer: &str, kind: T, main: bool) -> Decision {
        Engine::builtin().decide(url, referrer, kind, main)
    }

    fn blocked(url: &str, referrer: &str) -> bool {
        matches!(decide(url, referrer, T::Script, false), Decision::Block { .. })
    }

    /// The shipped text parses with nothing left out, and the engine is built once and shared.
    #[test]
    fn the_shipped_text_parses_and_the_engine_is_built_once() {
        let (again, report) = Engine::from_lines(RULES.lines().chain(COSMETICS.lines()));
        assert_eq!(report.invalid, Vec::new(), "{:?}", report.invalid);
        assert_eq!(report.unsupported, Vec::new(), "{:?}", report.unsupported);
        assert_eq!(report.accepted, again.len());
        assert_eq!(report.cosmetic_skipped, COSMETICS.lines().filter(|l| l.contains("##")).count());
        assert_eq!(again.len(), Engine::builtin().len());
        assert_eq!(again.cosmetics().len(), 9);
        assert!(std::ptr::eq(Engine::builtin(), Engine::builtin()));
        assert!(Engine::builtin().len() > 40, "only {} rules", Engine::builtin().len());
    }

    /// The endpoints are stopped — a cancel, or the stub that keeps the loader running — on the host and on its
    /// subdomains, and the loader scripts themselves are answered with the empty script rather than cancelled, because
    /// the loader's own `onerror` path is what paints the rest of the article.
    #[test]
    fn the_endpoints_are_blocked_and_the_loaders_are_stubbed() {
        for host in [
            "doubleclick.net",
            "googlesyndication.com",
            "googletagservices.com",
            "googleadservices.com",
            "adservice.google.com",
            "google-analytics.com",
            "googletagmanager.com",
            "connect.facebook.net",
            "scorecardresearch.com",
            "quantserve.com",
            "criteo.com",
            "criteo.net",
            "taboola.com",
            "outbrain.com",
            "pubmatic.com",
            "openx.net",
            "rubiconproject.com",
            "adnxs.com",
            "casalemedia.com",
            "advertising.com",
            "amazon-adsystem.com",
            "mgid.com",
            "revcontent.com",
            "hotjar.com",
            "mixpanel.com",
            "segment.io",
            "histats.com",
            "popads.net",
            "popcash.net",
            "propellerads.com",
            "exoclick.com",
            "juicyads.com",
            "trafficjunky.net",
            "adsterra.com",
            "hilltopads.net",
            "clickadu.com",
            "adtng.com",
            "hentaitracking.com",
            "realsrv.com",
            "tsyndicate.com",
            "trafficstars.com",
            "monetag.com",
            "onclkds.com",
            "adsco.re",
            "acscdn.com",
            "isatissalaam.cyou",
        ] {
            assert!(blocked(&format!("https://{host}/load.js"), "https://www.example.com/"), "{host} went through");
            assert!(blocked(&format!("https://x.{host}/b.gif"), "https://www.example.com/"), "subdomain of {host}");
        }
        // The pixel endpoint, on a host that is otherwise the social site the reader signed into.
        assert!(blocked("https://www.facebook.com/tr?id=1&ev=PageView", "https://www.example.com/"));

        for url in [
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://securepubads.g.doubleclick.net/gpt.js",
            "https://www.googletagservices.com/tag/js/gpt.js",
            "https://imasdk.googleapis.com/js/sdkloader/ima3.js",
            "https://www.googleadservices.com/pagead/conversion.js",
            "https://ads.criteo.com/js/ldp/loader.js",
        ] {
            match decide(url, "https://news.example.org/article", T::Script, false) {
                Decision::Redirect { mime, body, .. } => {
                    assert_eq!(mime, "application/javascript; charset=utf-8", "{url}");
                    assert_eq!(body, b"(() => {})();", "{url}");
                }
                other => panic!("{url} gave {other:?}"),
            }
        }

        for url in [
            "https://www.google-analytics.com/analytics.js",
            "https://static.hotjar.com/c/hotjar-1234.js",
            "https://criteo.net/tag",
            "https://cdn.taboola.com/libtrc/x/loading.js",
            "https://pagead2.googlesyndication.com/bg/x.gif",
        ] {
            for page in ["https://pokoin.com/feed", "https://news.example.org/article"] {
                assert_ne!(decide(url, page, T::Script, false), Decision::Allow, "{url} from {page}");
            }
        }
    }

    #[test]
    fn a_popunder_cannot_open_a_window_or_a_top_level_page() {
        for host in [
            "popads.net",
            "exoclick.com",
            "adsterra.com",
            "clickadu.com",
            "realsrv.com",
            "tsyndicate.com",
            "trafficstars.com",
            "monetag.com",
            "onclkds.com",
            "adsco.re",
            "acscdn.com",
            "isatissalaam.cyou",
        ] {
            let url = format!("https://{host}/entry?t=1");
            assert!(matches!(decide(&url, "https://news.example.org/", T::Popup, false), Decision::Block { .. }), "{url} as a popup");
            assert!(matches!(decide(&url, "", T::Document, true), Decision::Block { .. }), "{url} as a top-level page");
        }
    }

    /// the hosts a live session walked into, on the streaming and video pages a reader typed. Each is stopped as
    /// the subresource it is — a script, a pixel, a frame — and its subdomains go with it. The eight that sell the popunder
    /// are stopped as a window and as a top-level page as well; the two that are only endpoints on somebody else's page
    /// leave the address the reader asked for alone.
    #[test]
    fn the_networks_a_live_session_walked_into_are_stopped() {
        for host in [
            "adtng.com",
            "hentaitracking.com",
            "isatissalaam.cyou",
            "realsrv.com",
            "tsyndicate.com",
            "trafficstars.com",
            "acscdn.com",
            "adsco.re",
            "monetag.com",
            "onclkds.com",
        ] {
            // A script, a pixel and a frame a video page pulls in from off-site.
            for (path, kind) in [("/load.js", T::Script), ("/pixel.gif", T::Image), ("/entry", T::Subdocument)] {
                let url = format!("https://{host}{path}");
                assert!(
                    matches!(decide(&url, "https://watch.example.org/live", kind, false), Decision::Block { .. }),
                    "{url} as {kind:?} went through"
                );
            }
            assert!(
                matches!(
                    decide(&format!("https://cdn.{host}/a.js"), "https://watch.example.org/live", T::Script, false),
                    Decision::Block { .. }
                ),
                "a subdomain of {host} went through"
            );
        }
        // The eight popunder hosts among them also answer a window and a typed-looking page.
        for host in [
            "isatissalaam.cyou",
            "realsrv.com",
            "tsyndicate.com",
            "trafficstars.com",
            "acscdn.com",
            "adsco.re",
            "monetag.com",
            "onclkds.com",
        ] {
            let url = format!("https://{host}/l?z=1");
            assert!(matches!(decide(&url, "https://watch.example.org/live", T::Popup, false), Decision::Block { .. }), "{url} as a popup");
            assert!(matches!(decide(&url, "", T::Document, true), Decision::Block { .. }), "{url} as a top-level page");
        }
        // The two that are only endpoints on somebody else's page stop their requests and leave the reader's page alone.
        for host in ["adtng.com", "hentaitracking.com"] {
            assert_eq!(decide(&format!("https://{host}/"), "", T::Document, true), Decision::Allow, "typing {host} is the reader's");
        }
    }

    #[test]
    fn first_party_and_unrelated_sites_are_left_alone() {
        for (url, src) in [
            ("https://pokoin.com/static/app.js", "https://pokoin.com/"),
            ("https://assets-cdn.github.com/x/y.js", "https://github.com/"),
            ("https://media.licdn.com/dms/image/a.png", "https://www.linkedin.com/"),
            ("https://linkedin.com/logo.png", "https://www.linkedin.com/feed/"),
            ("https://cdn.example.org/font.woff2", "https://example.org/"),
            ("https://www.wikipedia.org/wiki/Rust", "https://de.wikipedia.org/"),
            ("https://www.youtube.com/s/player/abc/www-player.css", "https://www.youtube.com/watch?v=x"),
            ("https://static-cdn.jtvnw.net/friends/a.png", "https://www.twitch.tv/"),
            ("https://www.google.com/gen_204?x=1", "https://www.google.com/"),
        ] {
            for kind in [T::Script, T::Image, T::XmlHttpRequest, T::Subdocument] {
                assert_eq!(decide(url, src, kind, false), Decision::Allow, "{url} from {src} as {kind:?}");
            }
        }
        // A page the person typed is not a resource request, even when its host also serves adverts.
        assert_eq!(decide("https://github.com/", "", T::Document, true), Decision::Allow);
        assert_eq!(decide("https://pokoin.com/", "", T::Document, true), Decision::Allow);
        assert_eq!(decide("https://www.linkedin.com/feed/", "", T::Document, true), Decision::Allow);
        // The streaming and video pages these networks slipped in on stay open, window and all: the ruleset stops the ad
        // endpoint a page reaches out to, never the site a reader asked for.
        for page in [
            "https://www.youtube.com/watch?v=x",
            "https://www.twitch.tv/friends",
            "https://www.google.com/search?q=lucina",
            "https://en.wikipedia.org/wiki/Rust",
        ] {
            assert_eq!(decide(page, "", T::Document, true), Decision::Allow, "{page} as a typed address");
            assert_eq!(decide(page, "https://pokoin.com/feed", T::Popup, false), Decision::Allow, "{page} as a window");
        }
    }

    #[test]
    fn the_cosmetic_half_arrives() {
        let css = Engine::builtin().cosmetic_css("news.example.org");
        for want in [
            ".adsbygoogle",
            "ins.adsbygoogle",
            "[id^=\"div-gpt-ad\"]",
            "[id^=\"google_ads_iframe\"]",
            ".taboola-widget",
            ".OUTBRAIN",
            ".ad-banner",
            ".ad-slot",
            ".sponsored-content",
        ] {
            assert!(css.contains(&format!("{want} {{ display: none !important; }}")), "{want} missing:\n{css}");
        }
        assert_eq!(css.lines().count(), 9);
    }

    /// Every entry point has to survive a request that is not a URL at all: the browser asks this before it has proved
    /// anything about the string it was handed.
    #[test]
    fn odd_requests_get_an_answer_not_a_panic() {
        for url in ["", "not a url", "://", "https://", "https://\u{0}x.test/", "data:,x", "https://doubleclick.net"] {
            for referrer in ["", "https://a.test/", "garbage", "https://doubleclick.net/"] {
                for kind in [T::Document, T::Image, T::Script, T::Popup] {
                    let _ = decide(url, referrer, kind, kind == T::Document);
                }
            }
        }
    }
}

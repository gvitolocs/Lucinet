//! The registrable domain (eTLD+1) of an address, for the address field to emphasise: of `news.bbc.co.uk`, the part that
//! says which site this is is `bbc.co.uk`.
//!
//! The list is the engine's own - Servo's Public Suffix List (`net_traits::pub_domains`), baked into this binary by the
//! `bundled` feature of the pinned fork - and the UI keeps no copy of it, so the answer travels to the window on
//! [`lucinanet_ui::TabInfo`] and the field draws what it is told. Where the list cannot place a host (`localhost`, a single
//! label, a bare suffix, an IP literal) the answer is `None` and the field emphasises the whole host, which is what it did
//! before there was a list. `docs/specs/wiring-omnibox-history.md`, "Unfocused address display".

use url::{Host, Url};

/// The pure half: what a host's registrable domain is, given a function from a host to its public suffix and its
/// registrable domain as a list sees them. The one rule on top of the list is here rather than in the list: a host whose
/// registrable domain *is* its public suffix is a suffix and not a site (`com`, `github.io`, `localhost`), and there is
/// nothing to emphasise inside it. Servo's pair is what the engine passes (see [`psl`]); a test passes a table.
pub fn registrable_domain(host: &str, suffixes_of: impl Fn(&str) -> (&str, &str)) -> Option<String> {
    let (public, registrable) = suffixes_of(host);
    (registrable != public).then(|| registrable.to_owned())
}

/// A host's (public suffix, registrable domain) by Servo's list, compiled into this binary.
fn psl(host: &str) -> (&str, &str) {
    (net_traits::pub_domains::pub_suffix(host), net_traits::pub_domains::reg_suffix(host))
}

/// The registrable domain of `address`, or `None` when there is nothing to emphasise inside its host: no host at all
/// (`about:blank`, a page that has not committed), an IP literal, a host the list cannot place, or text that is not an
/// address.
///
/// The host comes from the parsed URL and not from the list, because the list answers a numeric host as if it were dotted
/// labels - `reg_suffix("127.0.0.1")` is "0.1", which names no site. A `Host::Domain` is the only host a registrable
/// domain can be taken from; the display crate would ignore such a value too (`display.rs`, `formatted`), and the field is
/// better served by not being handed one.
pub fn registrable_domain_of(address: &str) -> Option<String> {
    let Ok(url) = Url::parse(address) else { return None };
    let Some(Host::Domain(host)) = url.host() else { return None };
    registrable_domain(host, psl)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's real list, host by host. Two rows are worth reading twice: `pages.dev` is not in the pinned revision,
    /// so the answer is the registrable domain under the suffix `dev` rather than the Cloudflare Pages site, and a trailing
    /// dot stays in the answer, because the list keeps `example.com.` and `example.com` distinct hosts. The `invalid` row
    /// is the one the rule alone cannot vouch for: a host whose last label is no suffix at all, which the walk ends on, so
    /// the answer is the last two labels rather than the whole host. The IP literals are `None` because a parsed host that
    /// is not a domain is never asked of the list - given the digits, the list places them (`reg_suffix("127.0.0.1")` is
    /// "0.1", which names no site).
    #[test]
    fn the_engine_list_answers_for_the_hosts_the_field_sees() {
        for (address, want) in [
            ("https://google.com/", Some("google.com")),
            ("https://www.google.com/search?q=lu", Some("google.com")),
            ("https://news.bbc.co.uk/", Some("bbc.co.uk")),
            ("https://me.github.io/path", Some("me.github.io")),
            ("https://example.pages.dev/", Some("pages.dev")),
            ("https://www.google.com./", Some("google.com.")),
            ("https://a.b.c.invalid/", Some("c.invalid")),
            ("https://xn--80ak6aa92e.com/", Some("xn--80ak6aa92e.com")),
            ("https://www.xn--80axh.xn--p1ai/", Some("xn--80axh.xn--p1ai")),
            ("https://localhost:8080/", None),
            ("https://intranet/", None),
            ("http://127.0.0.1:8080/", None),
            ("http://[::1]:8080/", None),
            ("about:blank", None),
            ("", None),
            ("not a url", None),
        ] {
            assert_eq!(registrable_domain_of(address).as_deref(), want, "{address}");
        }
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Turning a URL - or the bare host a Google export often holds - into the thing two logins are
//! compared on, and the rule that decides whether a saved login belongs on the page in front of you.
//!
//! Matching is host-first and never crosses a site boundary. Scheme is ignored, because an export
//! written `http://example.com` and a page loaded over `https://example.com` are the same account; a
//! port is not, because `example.com:3000` is a different program than `example.com`.

use std::net::IpAddr;

use url::{Host, Origin, Url};

/// Public suffixes longer than one label: the ones a browser meets in a login host often enough that
/// treating them as one site would be wrong. `a.co.uk` and `b.co.uk` are different people, and
/// `alice.atlassian.net` and `bob.atlassian.net` are different companies.
///
/// This is an approximation of the Public Suffix List, which this crate does not carry - it is
/// megabytes of data and a new dependency. An entry missing here makes two labels look like one
/// registrable domain, which *widens* the group autofill lists, so the set below is biased toward the
/// suffixes that host many unrelated tenants. Nothing else changes about the rule: a credential is
/// never offered across a registrable-domain boundary, and it is only ever filled into the exact field
/// the page is showing.
const COMMON_SUFFIXES: &[&str] = &[
    // Country second levels, the ones a login host actually arrives with.
    "co.uk", "org.uk", "me.uk", "ac.uk", "gov.uk", "nhs.uk", "police.uk", "mod.uk", "ltd.uk", "plc.uk",
    "com.au", "net.au", "org.au", "edu.au", "gov.au", "asn.au", "id.au", "co.nz", "net.nz", "org.nz",
    "govt.nz", "ac.nz", "co.jp", "or.jp", "ne.jp", "ac.jp", "go.jp", "co.za", "org.za", "web.za",
    "com.br", "net.br", "org.br", "gov.br", "com.mx", "org.mx", "gob.mx", "com.ar", "net.ar", "gob.ar",
    "com.co", "org.co", "gov.co", "com.sg", "edu.sg", "gov.sg", "com.my", "net.my", "org.my", "gov.my",
    "com.hk", "org.hk", "idv.hk", "co.il", "org.il", "net.il", "ac.il", "gov.il", "co.th", "or.th",
    "in.th", "go.th", "ac.th", "com.tr", "org.tr", "gov.tr", "com.ua", "in.ua", "com.pl", "net.pl",
    "org.pl", "biz.pl", "edu.pl", "com.in", "net.in", "org.in", "co.kr", "or.kr", "ne.kr", "go.kr",
    "com.tw", "edu.tw", "com.vn", "com.ph", "com.sa", "com.eg", "org.eg", "co.ke", "co.id", "web.id",
    "or.id", "ac.id", "com.pk", "com.ng", "biz.ng", "com.pe", "gob.pe", "com.cl", "gov.cl", "com.ec",
    "com.uy", "com.bo", "com.py", "com.gt", "com.do", "co.ve", "com.pa", "com.cr", "com.ni", "com.sv",
    "com.hn", "co.tz", "co.ug", "co.zm", "co.zw", "com.mm", "com.kh", "com.bn", "com.cu",
    // Hosts that hand a subdomain to each customer, where two subdomains are never one account.
    "github.io", "gitlab.io", "pages.dev", "workers.dev", "trycloudflare.com", "herokuapp.com",
    "netlify.app", "vercel.app", "ngrok.app", "ngrok.io", "glitch.me", "repl.co", "run.app",
    "appspot.com", "cloudfunctions.net", "web.app", "firebaseapp.com", "fly.dev", "onrender.com",
    "azurewebsites.net", "cloudapp.net", "blob.core.windows.net", "sharepoint.com", "files.wordpress.com",
    "wordpress.com", "wixsite.com", "weeblysite.com", "squarespace.com", "webflow.io", "business.site",
    "atlassian.net", "okta.com", "zendesk.com", "freshservice.com", "helpscout.com", "intercom.app",
    "myshopify.com", "substack.com", "beehiiv.com", "blogspot.com", "tumblr.com", "ghost.io",
    "ghostery.app", "codepen.io", "stacksite.com",
];

/// Whether text already names a scheme, which is what separates `mailto:someone@example.com` - not a page
/// - from the `example.org:8443` an export writes for a site that is off the default port. Only what comes
/// before the path can name one, and only a number behind the colon is a port rather than a scheme.
fn names_a_scheme(text: &str) -> bool {
    let before_path = &text[..text.find(['/', '?', '#']).unwrap_or(text.len())];
    let Some((head, tail)) = before_path.split_once(':') else {
        return false;
    };
    let mut letters = head.chars();
    let scheme_shaped = letters.next().is_some_and(|c| c.is_ascii_alphabetic())
        && letters.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let reads_as_port = !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit());
    scheme_shaped && !reads_as_port
}

/// Parses text that is meant to be a login's web address.
///
/// With a scheme it must be http or https. Without one - which is what Google writes for most rows,
/// `www.example.com` or `example.com/login` or `example.org:8443` - it is read as an https URL, since that
/// is what loading it today would give. Text that is neither, including `about:blank` and a scheme this
/// function will not serve, is `None`.
fn parse_http(text: &str) -> Option<Url> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let candidate = if names_a_scheme(t) {
        Url::parse(t).ok()?
    } else {
        Url::parse(&format!("https://{t}")).ok()?
    };
    matches!(candidate.scheme(), "http" | "https").then_some(candidate)
}

/// The host of a login URL, lower-case and punycoded as `url` serializes it, brackets kept on an IPv6
/// address. `None` when the text is not an http(s) URL at all.
pub fn host_of(url: &str) -> Option<String> {
    let parsed = parse_http(url)?;
    parsed.host_str().filter(|h| !h.is_empty()).map(str::to_owned)
}

/// `https://example.org`, `http://localhost:3000`: scheme, host and the port that is actually used, a
/// default port left out. What the payload records and the UI shows.
pub fn origin_of(url: &str) -> Option<String> {
    let parsed = parse_http(url)?;
    match parsed.origin() {
        Origin::Tuple(..) => Some(parsed.origin().ascii_serialization()),
        Origin::Opaque(_) => None,
    }
}

/// The URL in the form this crate stores it: absolute, host lower-cased, path defaulted to `/`.
pub fn normalized_url(url: &str) -> Option<String> {
    parse_http(url).map(|u| u.as_str().to_owned())
}

/// The host a login is keyed by: [`host_of`] with the two things that do not make a different site,
/// the trailing root dot and a leading `www.`.
pub(crate) fn normalized_host(url: &str) -> Option<String> {
    let host = host_of(url)?;
    Some(strip_www(host.trim_end_matches('.')))
}

fn strip_www(host: &str) -> String {
    match host.strip_prefix("www.") {
        // "www.com" is a registered domain, not a www-prefixed "com".
        Some(rest) if rest.contains('.') => rest.to_owned(),
        _ => host.to_owned(),
    }
}

/// Whether a host is a domain name rather than an address - the only kind that has a registrable domain.
fn is_domain(host: &str) -> bool {
    !host.starts_with('[') && !host.contains(':') && host.parse::<IpAddr>().is_err()
}

/// The domain a site owns: the longest known public suffix under it, plus the one label before that.
///
/// `None` for an IP address, for `localhost` and anything else with one label, and for a host that is
/// only a suffix. Those are matched by exact host alone, which is the safe answer for a machine name
/// and for a host where two names really are two tenants.
pub fn registrable_domain(host: &str) -> Option<String> {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() || !h.contains('.') || !is_domain(&h) {
        return None;
    }
    let labels: Vec<&str> = h.split('.').collect();
    // One label is the whole suffix unless a longer one is known, so `com` is a suffix of its own and
    // `co.uk` and `blob.core.windows.net` are suffixes of two and four. Longest match wins.
    let mut suffix = 1usize;
    for depth in (2..=4).rev() {
        if labels.len() < depth {
            continue;
        }
        let tail = labels[labels.len() - depth..].join(".");
        if COMMON_SUFFIXES.iter().any(|s| tail == *s) {
            suffix = depth;
            break;
        }
    }
    if labels.len() <= suffix {
        return None;
    }
    Some(labels[labels.len() - suffix - 1..].join("."))
}

/// Whether a page may be offered a saved password at all: https, or http on a loopback host, where the
/// development server is the only thing listening. A plain http page on any other host is a network
/// someone else can read, and a password does not go there.
fn is_fillable(url: &Url) -> bool {
    if url.scheme() == "https" {
        return true;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    host == "localhost"
        || host.ends_with(".localhost")
        || host == "[::1]"
        || (host.starts_with("127.") && host.parse::<IpAddr>().is_ok())
}

/// Whether a login saved against `saved_url` is one of the logins for the page at `page_url`.
///
/// Both must be http(s) URLs with a host, the page must be fillable, and then either the hosts are the
/// same host - ignoring case, a trailing dot and a leading `www.` - or they are different names under
/// one [`registrable_domain`], which is how a login saved for `accounts.google.com` is found on
/// `calendar.google.com`. If either URL writes a port, the effective ports must be equal.
///
/// An address is always itself: no family rule reaches an IP literal or `localhost`.
pub fn credential_matches(saved_url: &str, page_url: &str) -> bool {
    let (Some(saved), Some(page)) = (parse_http(saved_url), parse_http(page_url)) else {
        return false;
    };
    if !is_fillable(&page) {
        return false;
    }
    // A login written without a port is a login for whatever port the site answers on; once either side
    // names one, the two have to agree.
    if (saved.port().is_some() || page.port().is_some())
        && saved.port_or_known_default() != page.port_or_known_default()
    {
        return false;
    }
    let (Some(saved_host), Some(page_host)) = (saved.host(), page.host()) else {
        return false;
    };
    // Only a domain name gets the family rule; an address is compared exactly.
    let (Host::Domain(saved_host), Host::Domain(page_host)) = (saved_host, page_host) else {
        return match (normalized_host(saved_url), normalized_host(page_url)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
    };
    let saved_host = strip_www(saved_host.trim_end_matches('.'));
    let page_host = strip_www(page_host.trim_end_matches('.'));
    if saved_host == page_host {
        return true;
    }
    match (registrable_domain(&saved_host), registrable_domain(&page_host)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bare host from an export reads as https, and only http and https are logins at all: `about:`, `data:`,
    /// `ftp:`, `android:` and `mailto:` are not somewhere a password could be offered. The origin drops the
    /// default port of its scheme and keeps a real one, and punycode arrives as punycode.
    #[test]
    fn a_bare_host_reads_as_https_and_only_http_and_https_are_logins() {
        assert_eq!(host_of("example.com"), Some("example.com".into()));
        assert_eq!(host_of("WWW.Example.COM/login"), Some("www.example.com".into()));
        assert_eq!(host_of("  example.org:8443  "), Some("example.org".into()));
        assert_eq!(normalized_url("google.com"), Some("https://google.com/".into()));

        assert_eq!(host_of("about:blank"), None);
        assert_eq!(host_of("data:text/html,x"), None);
        assert_eq!(host_of("ftp://example.com"), None);
        assert_eq!(host_of("android://com.example.app/act"), None);
        assert_eq!(host_of(""), None);
        assert_eq!(host_of("not a host at all"), None);
        assert_eq!(host_of("mailto:someone@example.com"), None);

        assert_eq!(origin_of("https://EXAMPLE.org:443/x"), Some("https://example.org".into()));
        assert_eq!(origin_of("http://example.org:80"), Some("http://example.org".into()));
        assert_eq!(origin_of("https://example.org:8443"), Some("https://example.org:8443".into()));
        assert_eq!(origin_of("http://localhost:3000"), Some("http://localhost:3000".into()));
        assert_eq!(origin_of("https://münchen.de"), Some("https://xn--mnchen-3ya.de".into()));
    }

    /// One site is a registrable domain and the subdomains under it, in either direction. A host that merely
    /// *contains* another name is not that name — the substring bug these answers exist to prevent — and two
    /// storage accounts on one provider, two development apps on one machine name, are not one tenant.
    #[test]
    fn one_site_is_a_registrable_domain_and_the_subdomains_under_it() {
        assert!(credential_matches("https://example.com/login", "https://example.com/account"));
        assert!(credential_matches("example.com", "https://www.example.com/"));
        assert!(credential_matches("https://WWW.example.com.", "https://example.com"));

        assert!(credential_matches("https://accounts.google.com", "https://calendar.google.com"));
        assert!(credential_matches("https://github.com", "https://gist.github.com"));
        // The other direction too: a login saved on a subdomain is offered on the apex.
        assert!(credential_matches("https://login.example.org", "https://example.org"));

        // The substring bug: these are the requests a careless matcher answers "yes" to.
        assert!(!credential_matches("https://example.com", "https://darkexample.com/"));
        assert!(!credential_matches("https://example.com", "https://example.com.evil.net/"));
        assert!(!credential_matches("https://example.com", "https://notexample.com/"));
        assert!(!credential_matches("https://gitlab.com", "https://gitlab.com.evil.net/login"));
        assert!(!credential_matches("https://foo.co.uk", "https://bar.co.uk/"));
        assert!(!credential_matches("https://alice.github.io", "https://bob.github.io/"));
        assert!(!credential_matches("https://a.onrender.com", "https://b.onrender.com/"));

        assert!(!credential_matches(
            "https://alpha.blob.core.windows.net/c",
            "https://beta.blob.core.windows.net/c"
        ));
        assert!(credential_matches(
            "https://alpha.blob.core.windows.net/c",
            "https://alpha.blob.core.windows.net/other"
        ));

        assert!(credential_matches("http://localhost:3000", "http://localhost:3000/login"));
        assert!(credential_matches("http://localhost", "http://localhost"));
        assert!(!credential_matches("http://localhost:3000", "http://localhost:3001"));
        // Two development apps are not the same tenant just because they share a machine name.
        assert!(!credential_matches("http://app.localhost", "http://other.localhost"));
        assert!(credential_matches("http://app.localhost", "http://app.localhost"));
    }

    /// An address is matched exactly, a written port has to agree but an absent one does not matter, and plain
    /// http is only fillable on loopback — so a saved https login is never offered on http, and `127.example.com`
    /// is somebody's website rather than this machine. Garbage never matches.
    #[test]
    fn an_address_a_port_and_a_scheme_all_have_to_agree() {
        assert!(credential_matches("http://127.0.0.1:8080", "http://127.0.0.1:8080/x"));
        assert!(!credential_matches("http://127.0.0.1:8080", "http://127.0.0.1:8081/x"));
        assert!(!credential_matches("http://10.0.0.5", "http://10.0.0.6"));
        assert!(!credential_matches("https://[::1]", "https://localhost"));

        assert!(credential_matches("https://example.com", "https://example.com:443"));
        assert!(credential_matches("http://example.com", "https://example.com"));
        assert!(!credential_matches("https://example.com:8443", "https://example.com"));
        assert!(!credential_matches("https://example.com", "https://example.com:8443"));

        // Saved over https, offered on http: the scheme is not the problem, the network is.
        assert!(!credential_matches("https://example.com", "http://example.com"));
        assert!(!credential_matches("http://example.com", "http://example.com"));
        assert!(credential_matches("http://example.com", "https://example.com"));

        // Plain http is only fillable on loopback, and `127.example.com` is somebody's website.
        assert!(!credential_matches("http://127.example.com", "http://127.example.com/"));
        assert!(!credential_matches("http://notlocalhost", "http://notlocalhost/"));
        assert!(credential_matches("http://127.0.0.53", "http://127.0.0.53/x"));
        assert!(credential_matches("http://dev.localhost", "http://dev.localhost/x"));

        assert!(!credential_matches("", "https://example.com"));
        assert!(!credential_matches("https://example.com", ""));
        assert!(!credential_matches("not a url", "not a url"));
        assert!(!credential_matches("https://example.com", "javascript:alert(1)"));
    }

    /// The suffixes this crate carries are known, and a name it cannot own — a single label, an address, a bare
    /// public suffix — comes back as nothing rather than as a guess.
    #[test]
    fn registrable_domain_knows_the_suffixes_it_carries_and_refuses_what_it_cannot_own() {
        assert_eq!(registrable_domain("example.com"), Some("example.com".into()));
        assert_eq!(registrable_domain("a.b.example.com"), Some("example.com".into()));
        assert_eq!(registrable_domain("a.co.uk"), Some("a.co.uk".into()));
        assert_eq!(registrable_domain("shop.a.co.uk"), Some("a.co.uk".into()));
        assert_eq!(registrable_domain("alice.github.io"), Some("alice.github.io".into()));
        assert_eq!(
            registrable_domain("alpha.blob.core.windows.net"),
            Some("alpha.blob.core.windows.net".into())
        );

        assert_eq!(registrable_domain("localhost"), None);
        assert_eq!(registrable_domain("127.0.0.1"), None);
        assert_eq!(registrable_domain("[::1]"), None);
        assert_eq!(registrable_domain("com"), None);
        assert_eq!(registrable_domain("co.uk"), None);
        assert_eq!(registrable_domain("github.io"), None);
        assert_eq!(registrable_domain(""), None);
    }
}

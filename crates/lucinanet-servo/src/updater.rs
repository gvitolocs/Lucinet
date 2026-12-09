//! The one release question a session asks (LN-C080).
//!
//! Someone who has just loaded a page may want to know that a newer build exists. That is the only reason
//! this module is allowed to reach outside the machine, and the only thing it asks is GitHub's own answer for
//! the newest release of this browser. Everything here is best-effort and quiet: an answer that does not
//! arrive, does not parse, or does not name a release of this repository leaves the browser exactly as it was
//! and says nothing — a browser that complains about its own updater is worse than one that never offers it.
//!
//! The request is hand-rolled on `rustls` and `std::net::TcpStream` because those are already in this crate
//! (the same three steps `probes.rs` measures with `--netprobe`), and an updater that needed an HTTP client
//! crate is an updater that could not be built `--offline`.
//!
//! Nothing here runs at start. `engine.rs` asks for it once, and only after the person has themselves sent the
//! browser to an `http(s)` address, which is the rule `tests/zero-network/run.sh` is there to prove.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// The version this build thinks it is, written as GitHub's tags write it without their leading `v`.
///
/// `tools/release/package-macos.sh` takes `--version v0.2.0` and puts `0.2.0` in `CFBundleShortVersionString`
/// while the crate stays at `0.1.0`, so a build whose crate version has not been bumped for its own release
/// still notices that release. The comparison is against what the tag says, never against what the tag might
/// have been meant to say.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The one host this module ever connects to.
const API_HOST: &str = "api.github.com";

/// The newest release of this repository, as GitHub's API names it.
const API_PATH: &str = "/repos/gvitolocs/Lucinet/releases/latest";

/// The only page the popup may open: this repository's own releases. An `html_url` outside it is not an answer
/// about this browser, whatever else the response went on to say.
const RELEASES_PREFIX: &str = "https://github.com/gvitolocs/Lucinet/releases/";

/// How long each step is given: the name, the connect, the handshake, and the gap between two reads.
const TIMEOUT: Duration = Duration::from_secs(5);

/// A release is a few kilobytes of JSON. What is longer than this is not one, and is dropped rather than read
/// to the end of whatever is sending it.
const READ_CAP: usize = 64 * 1024;

/// `\r\n`: the line end of the response's framing and of each chunk's.
const CRLF: &[u8] = b"\r\n";

/// The blank line between a response's headers and its body.
const HEAD_END: &[u8] = b"\r\n\r\n";

/// Ask, in the background, whether there is a release newer than `current_version`.
///
/// `on_update` is called at most once, on the checking thread, with the version to show and the release page to
/// open. The version is digits and dots, rebuilt from what parsed rather than the tag as it arrived, so no text
/// from outside can reach the window unasked. Nothing is called when there is nothing to say.
pub fn spawn_check(
    current_version: &'static str,
    on_update: impl FnOnce(String, String) + Send + 'static,
) {
    if let Err(why) = std::thread::Builder::new()
        .name("update-check".to_owned())
        .spawn(move || {
            let Some((tag, url)) = latest_release(current_version) else {
                return;
            };
            if !is_newer(&tag, current_version) || !allowed_release_url(&url) {
                return;
            }
            let Some((major, minor, patch)) = parse_semver(&tag) else {
                return;
            };
            on_update(format!("{major}.{minor}.{patch}"), url);
        })
    {
        eprintln!("lucinanet: update check: no thread: {why}");
    }
}

/// The newest release's tag and page, or `None` for any way the asking can fail.
fn latest_release(current_version: &str) -> Option<(String, String)> {
    let body = fetch(current_version)?;
    let release: serde_json::Value = serde_json::from_str(&body).ok()?;
    let tag = release.get("tag_name")?.as_str()?;
    let url = release.get("html_url")?.as_str()?;
    Some((tag.to_owned(), url.to_owned()))
}

/// A tag as three numbers: `v0.2.0`, `0.2.0`, `V0.2.0-rc1` and `v1` all parse, and anything else does not.
///
/// A part that is not a number at all — `v0.rc1.2` — is no version, while a suffix hanging off one is cut and
/// ignored, which is what makes `0.2.0-rc1` the same release as `0.2.0` to someone deciding whether to update.
/// Fewer than three parts reads as if the missing ones were `0`; more is cut to the first three.
pub fn parse_semver(tag: &str) -> Option<(u32, u32, u32)> {
    let trimmed = tag.trim();
    let core = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    let mut parts = core.split('.').take(3);
    let major = number(parts.next()?)?;
    let minor = parts.next().map_or(Some(0), number)?;
    let patch = parts.next().map_or(Some(0), number)?;
    Some((major, minor, patch))
}

/// The digits a version part leads with, as a number: `0` and `0-rc1` are both `0`, and `rc1` is nothing.
fn number(part: &str) -> Option<u32> {
    let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Whether the release the API named is one this build should offer. An answer that does not parse on either
/// side is not newer: a browser that cannot tell has no business putting a button on the screen.
pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(remote), Some(current)) => remote > current,
        _ => false,
    }
}

/// Whether a release page is this repository's own, and a page rather than a stray document.
///
/// The authority is inside the prefix, so nothing after `/releases/` can change whose site it is. Control
/// characters are refused: one would be an address built out of text the browser did not write.
pub fn allowed_release_url(url: &str) -> bool {
    url.starts_with(RELEASES_PREFIX) && !url.bytes().any(|byte| byte.is_ascii_control())
}

/// Name the host, reach it, and ask it the one question: `None` for any failure, including a network that took
/// too long to answer. The caller has no course of action for one of these.
fn fetch(current_version: &str) -> Option<String> {
    let config = std::sync::Arc::new(
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            rustls_graviola::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates({
            let mut store = rustls::RootCertStore::empty();
            store.add_parsable_certificates(
                webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().cloned(),
            );
            store
        })
        .with_no_client_auth(),
    );
    let mut tcp = connect()?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    let name = rustls::pki_types::ServerName::try_from(API_HOST.to_owned()).ok()?;
    let mut tls = rustls::ClientConnection::new(config, name).ok()?;
    let started = Instant::now();
    while tls.is_handshaking() {
        if tls.complete_io(&mut tcp).is_err() || started.elapsed() > TIMEOUT {
            return None;
        }
    }
    let mut stream = rustls::Stream::new(&mut tls, &mut tcp);
    let agent = format!("Lucinet/{current_version}");
    // `Connection: close` so the answer ends the way it looks: the far side hangs up, the read finishes, and
    // there is no keep-alive to sit on waiting for a second response that no one asked for.
    let _ = write!(
        stream,
        "GET {API_PATH} HTTP/1.1\r\nHost: {API_HOST}\r\nUser-Agent: {agent}\r\nAccept: application/vnd.github+json\r\nConnection: close\r\n\r\n"
    );
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        // A read the timeout gave up on comes back as no bytes rather than as an error, which is this same end:
        // what arrived, if it is a whole answer, is what gets read.
        let Ok(got) = stream.read(&mut buf) else {
            break;
        };
        if got == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..got]);
        if raw.len() > READ_CAP {
            return None;
        }
    }
    response(&raw)
}

/// Every address the API's name stands for, the IPv4 ones first, as `probes.rs` found the order worth it.
fn connect() -> Option<TcpStream> {
    let addrs: Vec<_> = (API_HOST, 443).to_socket_addrs().ok()?.collect();
    for addr in addrs
        .iter()
        .filter(|addr| addr.is_ipv4())
        .chain(addrs.iter().filter(|addr| !addr.is_ipv4()))
    {
        if let Ok(tcp) = TcpStream::connect_timeout(addr, TIMEOUT) {
            return Some(tcp);
        }
    }
    None
}

/// A response cut into what it says about itself and its JSON: `None` unless it is a plain `200`.
fn response(raw: &[u8]) -> Option<String> {
    let at = find(raw, HEAD_END)?;
    // Lower-cased so a header is matched whatever way whatever is in front of the API wrote it. The status line
    // and the framing are ASCII wherever they came from, so lossy reading of this part loses nothing.
    let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
    let code = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse::<u16>()
        .ok()?;
    if code != 200 {
        return None;
    }
    let chunked = head
        .lines()
        .any(|line| line.starts_with("transfer-encoding:") && line.contains("chunked"));
    let body = &raw[at + HEAD_END.len()..];
    let json = if chunked {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    String::from_utf8(json).ok()
}

/// A `chunked` body put back together: `<hex length>\r\n<payload>\r\n`, over and over, ending at the zero chunk.
fn dechunk(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let at = find(rest, CRLF)?;
        // A chunk size may carry an extension after its `;`, which is not part of the number.
        let line = std::str::from_utf8(&rest[..at]).ok()?;
        let size = usize::from_str_radix(line.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[at + CRLF.len()..];
        if size == 0 {
            return Some(out);
        }
        // `out` never passes the cap, so `READ_CAP - out.len()` cannot underflow and `size` cannot overflow.
        if size > READ_CAP - out.len() || rest.len() < size + CRLF.len() {
            return None;
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size + CRLF.len()..];
    }
}

/// Where `needle` first starts in `hay`, which `std` does not answer for two slices.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    (hay.len() >= needle.len())
        .then(|| (0..=hay.len() - needle.len()).find(|&at| &hay[at..at + needle.len()] == needle))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_three_numbers() {
        assert_eq!(parse_semver("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_semver("V10.20.30"), Some((10, 20, 30)));
        assert_eq!(parse_semver(" v1.2.3 "), Some((1, 2, 3)));
    }

    #[test]
    fn a_suffix_and_a_short_tag_still_parse() {
        assert_eq!(parse_semver("v0.2.0-rc1"), Some((0, 2, 0)));
        assert_eq!(parse_semver("v0.2.0+build.9"), Some((0, 2, 0)));
        assert_eq!(parse_semver("v1.2"), Some((1, 2, 0)));
        assert_eq!(parse_semver("v1"), Some((1, 0, 0)));
        assert_eq!(parse_semver("v1.2.3.4"), Some((1, 2, 3)));
    }

    #[test]
    fn what_is_not_a_version_is_none() {
        assert_eq!(parse_semver(""), None);
        assert_eq!(parse_semver("v"), None);
        assert_eq!(parse_semver("release"), None);
        assert_eq!(parse_semver("v.x.1"), None);
        // A part has to lead with its number, and a part that is no number is not a missing one.
        assert_eq!(parse_semver("v0.rc1.2"), None);
        assert_eq!(parse_semver("rc0.1.2"), None);
    }

    #[test]
    fn newer_means_higher_and_nothing_else() {
        assert!(is_newer("v0.2.0", "0.1.0"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.1.0"));
        assert!(!is_newer("v0.0.9", "0.1.0"));
        // The suffix is ignored, so an rc of a release is not newer than that release.
        assert!(!is_newer("v0.2.0", "0.2.0-rc1"));
        // An answer that is not a version is not a newer version either, on either side of it.
        assert!(!is_newer("nightly", "0.1.0"));
        assert!(!is_newer("v1.0.0", "not a build"));
    }

    #[test]
    fn only_this_repositorys_release_pages_are_offered() {
        assert!(allowed_release_url(
            "https://github.com/gvitolocs/Lucinet/releases/tag/v0.2.0"
        ));
        assert!(allowed_release_url(
            "https://github.com/gvitolocs/Lucinet/releases/"
        ));
        // Not a release page, not this repository, not this site, not encrypted.
        assert!(!allowed_release_url(
            "https://github.com/gvitolocs/Lucinet/releases"
        ));
        assert!(!allowed_release_url(
            "https://github.com/gvitolocs/Lucinet/issues/1"
        ));
        assert!(!allowed_release_url(
            "https://github.com/someone-else/Lucinet/releases/tag/v9.9.9"
        ));
        assert!(!allowed_release_url(
            "https://evil.example/Lucinet/releases/tag/v9.9.9"
        ));
        assert!(!allowed_release_url(
            "http://github.com/gvitolocs/Lucinet/releases/tag/v0.2.0"
        ));
        // And not an address with a control character in it.
        assert!(!allowed_release_url(
            "https://github.com/gvitolocs/Lucinet/releases/\r\nX"
        ));
    }

    #[test]
    fn a_plain_response_is_read_and_a_stranger_is_not() {
        let json = br#"{"tag_name":"v9.9.9"}"#;
        let mut ok = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n".to_vec();
        ok.extend_from_slice(json);
        assert_eq!(
            response(&ok).as_deref(),
            Some(std::str::from_utf8(json).unwrap())
        );
        assert_eq!(response(b"HTTP/1.1 404 Not Found\r\n\r\nnope"), None);
        assert_eq!(response(b"HTTP/1.1 304 Not Modified\r\n\r\n"), None);
        assert_eq!(response(b"not a response at all"), None);
        assert_eq!(response(b""), None);
    }

    #[test]
    fn a_chunked_body_is_put_back_before_it_is_parsed() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
                    7\r\n{\"tag_n\r\n7\r\name\":\"v\r\n7\r\n9.9.9\"}\r\n0\r\n\r\n";
        assert_eq!(response(raw).as_deref(), Some("{\"tag_name\":\"v9.9.9\"}"));
        // A size with an extension on it is still a size.
        assert_eq!(
            dechunk(b"3;name=x\r\nabc\r\n0\r\n\r\n").as_deref(),
            Some(b"abc".as_slice())
        );
        // A chunk that promises more than the response holds is a read that stopped early.
        assert_eq!(dechunk(b"9\r\nabc\r\n"), None);
        assert_eq!(dechunk(b"3\r\nabcdef"), None);
    }

    #[test]
    fn the_answer_is_capped_at_a_release() {
        let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        raw.extend_from_slice(format!("{:x}\r\n", READ_CAP + 1).as_bytes());
        raw.extend_from_slice(&vec![b'x'; READ_CAP + 1]);
        assert_eq!(response(&raw), None);
    }

    /// The version a build compares itself against has to be one its own parser understands, or every release
    /// would be newer than nothing and the popup would appear on the newest build too.
    #[test]
    fn the_current_version_is_a_version() {
        assert!(
            parse_semver(CURRENT_VERSION).is_some(),
            "{CURRENT_VERSION} is not a version"
        );
    }
}

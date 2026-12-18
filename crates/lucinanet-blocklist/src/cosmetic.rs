/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Cosmetic filtering: the `##` half of a filter list, which says which elements a page must not show.
//!
//! A cosmetic rule is a CSS selector, optionally tied to the sites it applies to and optionally an exception to such a
//! rule. What a browser can do with it without running a script of its own is inject one style sheet, so that is all this
//! module produces: `selector { display: none !important; }` lines for one host, generic rules and site rules together,
//! whatever that host excepts taken back out.
//!
//! What it refuses, and refuses quietly, is everything it cannot express as CSS. uBlock Origin's procedural operators
//! (`:has-text()`, `:upward()`, `+js()`, `:style()`) need script; `##^` and `$$` rewrite the page's HTML; `#?#` is the
//! extended-selector dialect. A rule of those kinds is dropped rather than half-applied, and so is a selector that could
//! end its own declaration and start another one (`{`, `}`, `\`, `;`): this function is not willing to put that in a
//! style sheet, because the one line it hides would be the least of the damage.

use std::collections::HashSet;

use crate::domain;

/// Selectors kept before the engine stops accepting lines. A list beyond this is not something a page needs.
const SELECTORS_MAX: usize = 20_000;
/// One selector longer than this is a document pasted into a filter, not a selector.
const SELECTOR_LEN_MAX: usize = 512;
/// Domain entries one line may name.
const DOMAINS_MAX: usize = 256;
/// The size a single answer is capped at, so a host that matches an unusual number of rules still gets a style sheet the
/// layout engine reads in one pass. The cap falls between whole rules, never inside one.
const CSS_BYTES_MAX: usize = 64 * 1024;
/// A host name longer than this is not a host name.
const HOST_LEN_MAX: usize = 253;
/// The declaration every hidden selector gets.
const DECLARATION: &str = "{ display: none !important; }";

/// What one line gave the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CosmeticLine {
    /// Selectors added to hide, counted.
    Hidden(usize),
    /// Exception selectors recorded, counted.
    Except(usize),
    /// A cosmetic line this engine will not act on: procedural, extended, HTML, or nothing usable in it.
    Skipped,
    /// Not a cosmetic line at all.
    NotCosmetic,
}

/// One selector, with the sites it applies to.
#[derive(Clone, Debug)]
struct Entry {
    /// Hosts this applies to, parent domains included; empty is every host.
    domains: Vec<String>,
    /// Hosts carved out of `domains` by a `~` entry.
    except: Vec<String>,
    selector: String,
    negated: bool,
}

/// The cosmetic rule set. [`crate::Engine::from_lines`] fills one of these from the `##` lines of a list; it can also be
/// built on its own. [`Cosmetic::css_for_host`] is the only answer it gives.
#[derive(Clone, Debug, Default)]
pub struct Cosmetic {
    entries: Vec<Entry>,
    skipped_lines: usize,
}

impl Cosmetic {
    /// An empty set.
    pub fn new() -> Cosmetic {
        Cosmetic::default()
    }

    /// Selectors stored, hiding and exception both; each selector of a multi-selector line counts once.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Cosmetic lines recognised and refused, because they need script or HTML rewriting or hold no selector this engine
    /// will write.
    pub fn skipped(&self) -> usize {
        self.skipped_lines
    }

    /// Parses one list line. A line with no cosmetic separator gives `NotCosmetic`, so a caller may hand the whole list to
    /// this and to the network matcher and let each take its part.
    pub fn parse_line(&mut self, line: &str) -> CosmeticLine {
        let line = line.trim();
        if refused_marker(line) {
            self.skipped_lines += 1;
            return CosmeticLine::Skipped;
        }
        let Some((negated, head, selector_text)) = split(line) else {
            return CosmeticLine::NotCosmetic;
        };
        // `##^script:has-text(x)` filters HTML, `##+js(...)` runs a scriptlet; neither is a selector.
        if selector_text.starts_with('^') || selector_text.starts_with('+') {
            self.skipped_lines += 1;
            return CosmeticLine::Skipped;
        }
        let Some((domains, except)) = parse_domains(head) else {
            self.skipped_lines += 1;
            return CosmeticLine::Skipped;
        };
        let mut added = 0;
        for selector in split_selectors(selector_text) {
            if self.entries.len() >= SELECTORS_MAX || !is_safe_selector(&selector) {
                continue;
            }
            self.entries.push(Entry { domains: domains.clone(), except: except.clone(), selector, negated });
            added += 1;
        }
        if added == 0 {
            self.skipped_lines += 1;
            return CosmeticLine::Skipped;
        }
        if negated {
            CosmeticLine::Except(added)
        } else {
            CosmeticLine::Hidden(added)
        }
    }

    /// Feeds every line of a list; cosmetic lines are taken, anything else is left for the network matcher.
    pub fn extend<'a>(&mut self, lines: impl IntoIterator<Item = &'a str>) {
        for line in lines {
            self.parse_line(line);
        }
    }

    /// The style sheet for one host: every generic rule and every matching site rule that the host does not except, in
    /// list order and free of repeats. Empty when nothing applies, which is the answer for most of the web.
    pub fn css_for_host(&self, host: &str) -> String {
        let host = normalise_host(host);
        if host.is_empty() {
            return String::new();
        }
        let mut excepted: HashSet<&str> = HashSet::new();
        for entry in &self.entries {
            if entry.negated && entry.applies_to(&host) {
                excepted.insert(&entry.selector);
            }
        }
        let mut out = String::new();
        let mut written: HashSet<&str> = HashSet::new();
        for entry in &self.entries {
            if entry.negated || excepted.contains(entry.selector.as_str()) || !written.insert(entry.selector.as_str()) {
                continue;
            }
            if !entry.applies_to(&host) {
                continue;
            }
            if out.len() + entry.selector.len() + DECLARATION.len() + 1 > CSS_BYTES_MAX {
                break;
            }
            out.push_str(&entry.selector);
            out.push(' ');
            out.push_str(DECLARATION);
            out.push('\n');
        }
        out
    }
}

impl Entry {
    /// True when `host` is in scope: named by a domain (or by no domain at all) and not carved out by an exclusion.
    fn applies_to(&self, host: &str) -> bool {
        if self.except.iter().any(|d| domain::covers(d, host)) {
            return false;
        }
        self.domains.is_empty() || self.domains.iter().any(|d| domain::covers(d, host))
    }
}

/// Extended, procedural-style and HTML markers: cosmetic lines of dialects this engine does not speak.
fn refused_marker(line: &str) -> bool {
    ["#?#", "#$#", "#%#", "$$"].iter().any(|m| line.contains(m))
}

/// Where the separator is, and what sits on each side of it. `##` hides, `#@#` un-hides.
fn split(line: &str) -> Option<(bool, &str, &str)> {
    let (marker, negated) = if line.contains("#@#") {
        ("#@#", true)
    } else if line.contains("##") {
        ("##", false)
    } else {
        return None;
    };
    // `###banner` is the id selector `#banner`: cut at the first marker and keep everything after it.
    let at = line.find(marker)?;
    Some((negated, &line[..at], line[at + marker.len()..].trim()))
}

/// The domain list of a cosmetic rule. `None` means the line names no site it could apply to: `##.ad` is generic, and a
/// head that is all junk (`x..y##.ad`) must not quietly become one.
fn parse_domains(head: &str) -> Option<(Vec<String>, Vec<String>)> {
    let head = head.trim();
    if head.is_empty() {
        return Some((Vec::new(), Vec::new()));
    }
    if head.split(',').count() > DOMAINS_MAX {
        return None;
    }
    let mut inc = Vec::new();
    let mut exc = Vec::new();
    for raw in head.split(',') {
        let raw = raw.trim();
        let (neg, host) = match raw.strip_prefix('~') {
            Some(h) => (true, h),
            None => (false, raw),
        };
        let host = host.trim().to_ascii_lowercase();
        if !is_domain(&host) {
            continue;
        }
        if neg {
            exc.push(host);
        } else {
            inc.push(host);
        }
    }
    (!inc.is_empty() || !exc.is_empty()).then_some((inc, exc))
}

/// A host a rule may scope itself to: letters, digits, dots, hyphens and underscores, at least one dot, no empty label and
/// no label that begins or ends with a hyphen.
fn is_domain(host: &str) -> bool {
    if host.len() > HOST_LEN_MAX || !host.contains('.') {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// The selectors of one line, split at the commas that separate them rather than the ones inside `:not(a, b)` or
/// `[title="a,b"]`, so the walk keeps its place in parentheses, brackets and quotes.
fn split_selectors(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut piece = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for ch in text.chars() {
        match quote {
            Some(q) => {
                piece.push(ch);
                if ch == q {
                    quote = None;
                }
                continue;
            }
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '(' || ch == '[' => depth += 1,
            None if ch == ')' || ch == ']' => depth -= 1,
            None if ch == ',' && depth <= 0 => {
                out.push(normalise_spaces(&piece));
                piece.clear();
                continue;
            }
            None => {}
        }
        piece.push(ch);
    }
    out.push(normalise_spaces(&piece));
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

/// Trimmed, with runs of spaces and tabs inside cut to one space each: the same selector written two ways is one rule,
/// and CSS cannot tell them apart.
fn normalise_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for ch in s.trim().chars() {
        if matches!(ch, ' ' | '\t' | '\n' | '\r') {
            pending = true;
            continue;
        }
        if pending && !out.is_empty() {
            out.push(' ');
        }
        pending = false;
        out.push(ch);
    }
    out
}

/// uBlock Origin's procedural operators: they need script, and no CSS engine reads them. `:has()` is on the list because
/// a selector whose pseudo-class a layout engine does not know hides nothing at all, silently; refusing the rule and
/// counting it in [`Cosmetic::skipped`] is the answer that can be reported.
///
/// Entries are prefixes without the opening parenthesis on purpose. The operator names are not a fixed set — uBlock
/// grows it and `:not-has()` / `:remove-class()` / `:if-not()` are already spelled that way — so matching the stem keeps
/// a newly invented one on the refusing side instead of the silently-ignored side. Nothing a plain CSS engine defines
/// starts with any of these.
const PROCEDURAL: &[&str] = &[
    ":has",
    ":if",
    ":upward",
    ":closest",
    ":remove",
    ":resx",
    ":matches",
    ":domain",
    ":path",
    ":min-text",
    ":style",
    ":nth-ancestor",
    "-has",
    "+js",
    "scriptlet",
];

/// Whether a selector can be written into a style sheet exactly as it stands.
fn is_safe_selector(s: &str) -> bool {
    if s.is_empty() || s.len() > SELECTOR_LEN_MAX {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if PROCEDURAL.iter().any(|op| lower.contains(op)) {
        return false;
    }
    if s.bytes().any(|b| b < 0x20 || matches!(b, b'{' | b'}' | b';' | b'<' | b'@' | b'\\')) {
        return false;
    }
    let mut parens = 0i32;
    let mut brackets = 0i32;
    for ch in s.chars() {
        match ch {
            '(' => parens += 1,
            ')' => parens -= 1,
            '[' => brackets += 1,
            ']' => brackets -= 1,
            _ => {}
        }
        if parens < 0 || brackets < 0 {
            return false;
        }
    }
    if parens != 0 || brackets != 0 {
        return false;
    }
    // A selector opens with an element name, a class, an id, an attribute test, a pseudo-class, or the universal match.
    if !s.chars().next().is_some_and(|c| matches!(c, '.' | '#' | '[' | '*' | ':' | '_') || c.is_alphabetic() || !c.is_ascii()) {
        return false;
    }
    // And it names something: punctuation alone (`##`, `*`, `[]`) is not a rule, it is a way to hide the whole page.
    s.chars().any(|c| c.is_alphanumeric() || !c.is_ascii())
}

/// Cuts a caller's host down to the lower-cased name the domain lists are written against. Tolerant on purpose: a URL or a
/// `host:port` handed in by mistake still gets an answer, and anything left that cannot be a host gets none.
fn normalise_host(host: &str) -> String {
    let mut h = host.trim();
    if let Some((_, rest)) = h.split_once("://") {
        h = rest;
    }
    h = h.split(['/', '?', '#']).next().unwrap_or(h);
    if !h.contains(':') {
        h = h.rsplit_once('@').map_or(h, |(_, after)| after);
    }
    if let Some((before, port)) = h.rsplit_once(':')
        && !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
    {
        h = before;
    }
    let h = h.trim_end_matches('.').to_ascii_lowercase();
    let plain = h.len() <= HOST_LEN_MAX
        && !h.is_empty()
        && h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'[' | b']' | b':'));
    if plain { h } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(lines: &[&str]) -> Cosmetic {
        let mut c = Cosmetic::new();
        for line in lines {
            c.parse_line(line);
        }
        c
    }

    /// A rule with no site list is generic and hides its selector on every host; a rule scoped to sites covers those
    /// hosts and their subdomains and nothing else, and a `~` entry carves one back out of the list it belongs to.
    #[test]
    fn scope_is_the_sites_a_rule_names_and_the_subdomains_under_them() {
        let c = load(&["##.ad-banner"]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.css_for_host("example.com"), ".ad-banner { display: none !important; }\n");
        assert_eq!(c.css_for_host("a.b.example.COM"), c.css_for_host("a.b.example.com"));

        let c = load(&["example.com,ads.test##.slot"]);
        for host in ["example.com", "www.example.com", "deep.sub.example.com", "ads.test"] {
            assert!(c.css_for_host(host).contains(".slot"), "{host}");
        }
        for host in ["notexample.com", "example.com.ua", "adstest.net"] {
            assert_eq!(c.css_for_host(host), "", "{host}");
        }

        let c = load(&["a.test,~ok.a.test##.slot"]);
        assert!(c.css_for_host("a.test").contains(".slot"));
        assert!(c.css_for_host("x.a.test").contains(".slot"));
        assert_eq!(c.css_for_host("ok.a.test"), "");
        assert_eq!(c.css_for_host("deep.ok.a.test"), "");
    }

    /// An exception takes a selector back out for the sites it names, a `#@#` line with no sites takes it out everywhere,
    /// and the same two lines in either order give the same answer.
    #[test]
    fn exceptions_take_a_selector_back_out_for_the_sites_they_name() {
        let c = load(&["##.ad", "a.test##.ad", "b.test#@#.ad"]);
        assert_eq!(c.css_for_host("x.test"), ".ad { display: none !important; }\n");
        assert_eq!(c.css_for_host("b.test"), "");
        assert_eq!(c.css_for_host("sub.b.test"), "");
        assert_eq!(c.css_for_host("a.test"), ".ad { display: none !important; }\n");

        let c = load(&["##.ad", "#@#.ad"]);
        assert_eq!(c.css_for_host("example.com"), "");
        assert_eq!(c.len(), 2);

        let after = load(&["##.ad", "b.test#@#.ad"]);
        let before = load(&["b.test#@#.ad", "##.ad"]);
        assert_eq!(after.css_for_host("b.test"), before.css_for_host("b.test"));
    }

    /// Every shape of selector a list writes survives intact: an id, an attribute test, a combinator, a comma inside
    /// quotes, and a list of them split at the top-level commas only. Runs of whitespace are cut to one and a selector the
    /// host matches twice is written once.
    #[test]
    fn selector_shapes_and_the_commas_that_do_not_split_them() {
        let c = load(&["###banner", "##[id^=\"div-gpt-ad\"]", "##div[data-ad] > span", "##a[href^=\"https://ads.\"]"]);
        let css = c.css_for_host("example.com");
        for want in ["#banner", "[id^=\"div-gpt-ad\"]", "div[data-ad] > span", "a[href^=\"https://ads.\"]"] {
            assert!(css.contains(want), "{want} missing from {css}");
        }

        let c = load(&["##.a, .b , :not(.c,.d)"]);
        assert_eq!(c.len(), 3);
        let css = c.css_for_host("e.com");
        assert!(css.starts_with(".a {"), "{css}");
        assert!(css.contains(".b {"), "{css}");
        assert!(css.contains(":not(.c,.d) {"), "{css}");

        let c = load(&[r#"##[title="a,b"]"#]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.entries[0].selector, r#"[title="a,b"]"#);

        let c = load(&["##.a    .b", "##.a\t.b", "##  .a  "]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.entries[0].selector, c.entries[1].selector);
        assert_eq!(c.entries[2].selector, ".a");
        assert_eq!(c.css_for_host("e.test").matches(".a {").count(), 1);
    }

    /// Everything that is not CSS is refused and counted, and nothing that could end its own declaration and start another
    /// one is ever written into the style sheet: a selector carrying `{` or `}` would let a filter list style or hide
    /// anything it liked. A usable selector of a mixed line is still kept.
    #[test]
    fn non_css_is_refused_and_a_selector_cannot_escape_its_declaration() {
        let lines = [
            "##.a:has-text(ad)",
            "##body:has(> .ad)",
            "##.a:not-has(.b)",
            "example.com##+js(set, x, 1)",
            "example.com#@#+js(abort-on-property-read, ads)",
            "##^script:has-text(adsbygoogle)",
            "#?#.a:upward(2)",
            "#$#.a { display: none }",
            "#%#//scriptlet('x')",
            "foo$$script[tag-content=\"ads\"]",
            "##",
            "## ",
            "##{}body{color:red}",
            "##.a;body{background:url(https://evil.test)}",
            r"##.a\7d b",
            ".com##.a",
            "##div:is(.a",
            "##div:is(.a))",
            "####",
        ];
        let c = load(&lines);
        assert_eq!(c.len(), 0, "{:?}", c.entries);
        assert_eq!(c.skipped(), lines.len(), "skipped {}", c.skipped());
        assert_eq!(c.css_for_host("example.com"), "");

        let c = load(&["##body{color:red}", "##@import url(x)", "##.a{}", "##a\x01b", "##.x}body{position:fixed}"]);
        assert_eq!(c.len(), 0);
        for entry in &c.entries {
            assert!(!entry.selector.contains('{') && !entry.selector.contains('}'), "{}", entry.selector);
        }

        let c = load(&["##.good, .bad:has-text(x)"]);
        assert_eq!(c.len(), 1);
        assert_eq!(c.css_for_host("e.com"), ".good { display: none !important; }\n");
    }

    /// A line with no cosmetic separator is left for the network matcher rather than counted as a refusal, and `extend`
    /// walks a whole list taking only the cosmetic half of it.
    #[test]
    fn a_list_is_split_between_the_cosmetic_and_the_network_half() {
        let mut c = Cosmetic::new();
        assert_eq!(c.parse_line("||ads.test^$script"), CosmeticLine::NotCosmetic);
        assert_eq!(c.parse_line("! a comment"), CosmeticLine::NotCosmetic);
        assert_eq!(c.parse_line(""), CosmeticLine::NotCosmetic);
        assert_eq!(c.parse_line("##.ad"), CosmeticLine::Hidden(1));
        assert_eq!(c.parse_line("a.test#@#.ad"), CosmeticLine::Except(1));
        assert_eq!(c.parse_line("#?#.ad:upward(1)"), CosmeticLine::Skipped);

        let mut c = Cosmetic::new();
        c.extend(["! header", "||a.test^", "##.ad", "a.test##.b"]);
        assert_eq!(c.len(), 2);
        assert_eq!(c.skipped(), 0);
        assert!(c.css_for_host("a.test").contains(".b"));
        assert!(!c.css_for_host("other.test").contains(".b"));
    }

    /// Both caps hold: the style sheet for one host stops at `CSS_BYTES_MAX` between whole rules, so nothing is ever cut
    /// mid-declaration, and the store itself stops accepting at `SELECTORS_MAX`.
    #[test]
    fn the_answer_and_the_store_are_both_bounded() {
        let lines: Vec<String> = (0..4_000).map(|i| format!("##.slot-{i}")).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let c = load(&refs);
        let css = c.css_for_host("example.com");
        assert!(css.len() <= CSS_BYTES_MAX, "{} bytes", css.len());
        assert!(css.ends_with("}\n"));
        // The cap cut the list between rules, so every declaration written is complete.
        assert_eq!(css.matches(DECLARATION).count(), css.lines().count());
        assert!(css.lines().count() > 1_000, "only {} rules survived", css.lines().count());
        assert!(css.lines().count() < lines.len(), "the cap never bit");
        assert_eq!(c.len(), lines.len(), "the store gave up rules the answer only had to leave out");

        let lines: Vec<String> = (0..SELECTORS_MAX + 50).map(|i| format!("##.s{i}")).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let c = load(&refs);
        assert_eq!(c.len(), SELECTORS_MAX);
    }

    /// A host handed in as a URL, a `host:port`, a userinfo form or not a host at all still gets an answer, and none of
    /// them panics.
    #[test]
    fn odd_hosts_and_urls_give_an_answer_not_a_panic() {
        let c = load(&["##.ad", "a.test##.x"]);
        for host in [
            "",
            " ",
            "example.com.",
            "EXAMPLE.COM",
            "https://example.com/x?y",
            "example.com:8443",
            "//example.com/",
            "user@a.test",
            "[::1]",
            "..",
            "a..b",
            "ünïcode.test",
            ".leading",
            ":",
            "x".repeat(4_000).as_str(),
        ] {
            let _ = c.css_for_host(host);
        }
        assert!(c.css_for_host("a.test").contains(".x"));
        assert!(c.css_for_host("https://a.test/page").contains(".x"));
        assert!(c.css_for_host("user@a.test").contains(".x"));
        assert!(c.css_for_host("a.test:8443").contains(".x"));
    }
}

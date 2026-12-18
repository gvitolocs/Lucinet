/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The rule set: loading, the token index and the verdict.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::parse::{Action, Filter, Parsed, parse_line, pattern_part};
use crate::pattern::{Anchor, El};
use crate::redirects::{self, RedirectPayload};
use crate::{Cosmetic, Decision, ParseReport, Request, ResourceType, Verdict};
use crate::domain;

/// Salt that keeps host-label keys apart from plain token keys.
const LABEL_SALT: u64 = 0x9e37_79b9_7f4a_7c15;

fn hash(bytes: impl IntoIterator<Item = u8>, salt: u64) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ salt;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn is_token_byte(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'%'
}

/// Index keys a filter can be found by: runs of token characters whose neighbours in the pattern force the same run
/// boundaries in any URL it matches (a separator, a non-token literal, a start or end anchor). A run next to `*` or an
/// unanchored edge could be a piece of a longer run in the URL, so it is not a key. Returns the key hashes.
fn pattern_keys(f: &Filter) -> Vec<u64> {
    let p = &f.pattern;
    let mut keys = Vec::new();
    for (si, seg) in p.segs.iter().enumerate() {
        let tok = |i: usize| matches!(seg[i], El::Lit(b) if is_token_byte(b.to_ascii_lowercase()));
        let mut i = 0;
        while i < seg.len() {
            if !tok(i) {
                i += 1;
                continue;
            }
            let st = i;
            while i < seg.len() && tok(i) {
                i += 1;
            }
            let left_ok = st > 0 || (si == 0 && !p.left_open && p.anchor != Anchor::None);
            let right_ok = i < seg.len() || (si + 1 == p.segs.len() && !p.right_open && p.end_anchor);
            if !(left_ok && right_ok) {
                continue;
            }
            let run = || {
                seg[st..i].iter().filter_map(|e| match e {
                    El::Lit(b) => Some(b.to_ascii_lowercase()),
                    El::Sep => None,
                })
            };
            if i - st >= 3 {
                keys.push(hash(run(), 0));
            }
            if si == 0 && st == 0 && p.anchor == Anchor::Domain {
                keys.push(hash(run(), LABEL_SALT));
            }
        }
    }
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The rules that matched one request, sorted into the classes the answer is decided by. First-listed wins within a
/// class, as it always has here.
#[derive(Debug, Default)]
struct Match {
    /// A block rule with `$important`: beats an exception.
    important: Option<usize>,
    /// A block rule with `$redirect`: answers the request even when an exception matched.
    redirect: Option<usize>,
    /// An `@@` rule.
    exception: Option<usize>,
    /// A plain block rule, or a `$redirect-rule` one, which steps aside for an exception.
    block: Option<usize>,
}

/// A rule set. Build it once with [`Engine::from_text`] or [`Engine::from_lines`]; `check` and `decide` are then read-only
/// apart from a counter, so one engine is used from one thread at a time.
pub struct Engine {
    rules: Vec<String>,
    filters: Vec<Filter>,
    index: HashMap<u64, Vec<usize>>,
    /// Filters with no usable key.
    always: Vec<usize>,
    /// `@@...$document` filters, which also exempt the pages their pattern names.
    page_exemptions: Vec<usize>,
    /// Pattern texts named by `$badfilter`, lower-cased: the block rules that say the same thing are dropped.
    bad_inc: Vec<String>,
    /// The same, for `@@...$badfilter`, which cancels exception rules instead.
    bad_exc: Vec<String>,
    /// The `##` half of the list these lines came from.
    cosmetics: Cosmetic,
    /// Candidates the last look examined. A diagnostic, and an atomic rather than a cell so an engine can be shared.
    candidates: AtomicUsize,
}

impl Engine {
    /// An engine with no rules: everything is allowed.
    pub fn empty() -> Engine {
        Engine {
            rules: Vec::new(),
            filters: Vec::new(),
            index: HashMap::new(),
            always: Vec::new(),
            page_exemptions: Vec::new(),
            bad_inc: Vec::new(),
            bad_exc: Vec::new(),
            cosmetics: Cosmetic::new(),
            candidates: AtomicUsize::new(0),
        }
    }

    /// Parses every line (one filter per item) and indexes the accepted ones. Lines that are not network filters are
    /// counted in the report, never an error: `##` and `#@#` lines go to the cosmetic engine behind
    /// [`Engine::cosmetic_css`], `$badfilter` lines to the cancellation pass, and a rule a badfilter cancels leaves no
    /// entry, so the numbers in a verdict follow the order of the rules that survived.
    pub fn from_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> (Engine, ParseReport) {
        let mut report = ParseReport::default();
        let mut engine = Engine::empty();
        for (n, line) in lines.into_iter().enumerate() {
            let n = n + 1;
            match parse_line(line) {
                Parsed::Blank => {}
                Parsed::Comment => report.comments += 1,
                Parsed::Cosmetic(text) => {
                    report.cosmetic_skipped += 1;
                    engine.cosmetics.parse_line(&text);
                }
                Parsed::Unsupported(reason) => report.unsupported.push((n, reason)),
                Parsed::Invalid(reason) => report.invalid.push((n, reason)),
                Parsed::Filter(f) => {
                    report.accepted += 1;
                    if f.badfilter {
                        let key = pattern_part(&f.text).to_ascii_lowercase();
                        if f.exception {
                            engine.bad_exc.push(key);
                        } else {
                            engine.bad_inc.push(key);
                        }
                    } else {
                        engine.rules.push(f.text.clone());
                        engine.filters.push(*f);
                    }
                }
            }
        }
        engine.cancel_badfiltered();
        engine.build_index();
        (engine, report)
    }

    /// Like [`Engine::from_lines`] over a list file: split on `\n`, a trailing `\r` is trimmed.
    pub fn from_text(text: &str) -> (Engine, ParseReport) {
        Engine::from_lines(text.split('\n').map(|l| l.trim_end_matches('\r')))
    }

    /// Drops every rule a `$badfilter` line names. The pass is order-free, so a badfilter written above the rule it
    /// cancels still cancels it, which is what a list that ships a rule and its fix in one file needs. Only the pattern
    /// part is compared, so the options a rule carries cannot save it, and the kind has to match: `||x^$badfilter`
    /// cancels the block rule `||x^$script` while `@@||x^$badfilter` is needed to cancel `@@||x^`.
    fn cancel_badfiltered(&mut self) {
        if self.bad_inc.is_empty() && self.bad_exc.is_empty() {
            return;
        }
        self.bad_inc.sort_unstable();
        self.bad_inc.dedup();
        self.bad_exc.sort_unstable();
        self.bad_exc.dedup();
        self.filters.retain(|f| {
            let key = pattern_part(&f.text).to_ascii_lowercase();
            if f.exception {
                !self.bad_exc.contains(&key)
            } else {
                !self.bad_inc.contains(&key)
            }
        });
        // The numbers in a verdict index `rules`, so the two are kept in step after the removal.
        self.rules = self.filters.iter().map(|f| f.text.clone()).collect();
    }

    /// Each filter goes under its rarest key, so a key shared by thousands of rules (a TLD, "example") is not the one
    /// requests are looked up by.
    fn build_index(&mut self) {
        let keys: Vec<Vec<u64>> = self.filters.iter().map(pattern_keys).collect();
        let mut freq: HashMap<u64, u32> = HashMap::new();
        for k in keys.iter().flatten() {
            *freq.entry(*k).or_insert(0) += 1;
        }
        for (i, ks) in keys.iter().enumerate() {
            if self.filters[i].is_page_exemption() {
                self.page_exemptions.push(i);
            }
            match ks.iter().min_by_key(|k| freq.get(k).copied().unwrap_or(0)) {
                Some(k) => self.index.entry(*k).or_default().push(i),
                None => self.always.push(i),
            }
        }
    }

    /// The filter text of every accepted rule, in input order (for a "blocked by" report).
    pub fn rules(&self) -> &[String] {
        &self.rules
    }

    /// The cosmetic rules loaded from the same lines.
    pub fn cosmetics(&self) -> &Cosmetic {
        &self.cosmetics
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Number of candidate rules the last `check` examined (for the index test).
    pub fn last_candidates(&self) -> usize {
        self.candidates.load(Ordering::Relaxed)
    }

    /// The style sheet this rule set says a page on `host` should carry: empty when no `##` rule names the host or is
    /// generic. See [`Cosmetic::css_for_host`] for what is and is not a usable selector.
    pub fn cosmetic_css(&self, host: &str) -> String {
        self.cosmetics.css_for_host(host)
    }

    /// Judges one request. Order: a matching `important` block wins; else a matching exception; else a block; else allow.
    /// Among matches of one class the rule listed first is reported. An exception that matches with nothing to override
    /// gives `Allow`.
    ///
    /// A `@@...$document` filter is also a page exemption: when its pattern matches `https://<source_host>/`, every request
    /// made by that page is exempt (type and third-party options of that filter are not applied to those requests; its
    /// `domain=` option still is).
    pub fn check(&self, request: &Request<'_>) -> Verdict {
        let m = self.evaluate(request);
        if let Some(rule) = m.important {
            return Verdict::Block { rule };
        }
        match (m.exception, m.redirect.or(m.block)) {
            (Some(rule), Some(overridden)) => Verdict::Exception { rule, overridden },
            (Some(_), None) => Verdict::Allow,
            (None, Some(rule)) => Verdict::Block { rule },
            (None, None) => Verdict::Allow,
        }
    }

    /// What the network layer does with one request, redirect and cosmetic rules included, where [`Engine::check`] only
    /// says whether it is filtered.
    ///
    /// `referrer` is the URL of the page that asked; `is_main_frame` says the request *is* the page. A main-frame load has
    /// no page behind it, so it is first party whatever `referrer` holds and its `Document` type stays `Document` —
    /// anything else asking for a document is a frame navigating, which the filter syntax calls `subdocument`.
    ///
    /// The order is the one the filter syntax documents: `important` first, then a `$redirect`, which is written to
    /// replace a request an exception would have let through, then the exception, then a plain block or a
    /// `$redirect-rule`, which is the timid version of the same thing. A redirect whose resource this crate does not have
    /// becomes a block rather than a pass: the list asked for no network request, and answering that part is safe.
    pub fn decide(&self, url: &str, referrer: &str, kind: ResourceType, is_main_frame: bool) -> Decision {
        let source = if is_main_frame { None } else { domain::host_of(referrer) };
        let kind = if is_main_frame || kind != ResourceType::Document { kind } else { ResourceType::Subdocument };
        let m = self.evaluate(&Request { url, source_host: source, resource: kind, third_party: None });
        if let Some(rule) = m.important {
            return self.answer(rule, kind);
        }
        if let Some(rule) = m.redirect {
            return self.answer(rule, kind);
        }
        if m.exception.is_some() {
            return Decision::Allow;
        }
        match m.block {
            Some(rule) => self.answer(rule, kind),
            None => Decision::Allow,
        }
    }

    /// The action of one matched block rule.
    fn answer(&self, rule: usize, kind: ResourceType) -> Decision {
        let payload = match &self.filters[rule].action {
            Action::Redirect(name) | Action::RedirectRule(name) => redirects::lookup(name, kind),
            Action::Block => None,
        };
        match payload {
            Some(RedirectPayload { mime, body }) => Decision::Redirect { mime, body, rule_id: rule },
            None => Decision::Block { rule_id: rule },
        }
    }

    /// One pass over the candidate rules, sorted into the classes `check` and `decide` order by.
    fn evaluate(&self, request: &Request<'_>) -> Match {
        let url = request.url.split('#').next().unwrap_or("");
        let lower = url.to_ascii_lowercase();
        let host = domain::host_range(&lower);
        let source = request.source_host.map(str::to_ascii_lowercase);
        let req_host = host.map(|(s, e)| &lower[s..e]);
        let third_party = request.third_party.unwrap_or_else(|| match (req_host, source.as_deref()) {
            (Some(h), Some(src)) => domain::is_third_party(h, src),
            _ => false,
        });
        let same_host = match (req_host, source.as_deref()) {
            (Some(h), Some(src)) => h == src,
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => true,
        };

        let mut cand: Vec<usize> = self.always.clone();
        let mut keys: Vec<u64> = Vec::new();
        let lb = lower.as_bytes();
        let mut i = 0;
        while i < lb.len() {
            if !is_token_byte(lb[i]) {
                i += 1;
                continue;
            }
            let st = i;
            while i < lb.len() && is_token_byte(lb[i]) {
                i += 1;
            }
            if i - st >= 3 {
                keys.push(hash(lb[st..i].iter().copied(), 0));
            }
            if let Some((hs, he)) = host
                && st >= hs
                && st < he
                && (st == hs || lb[st - 1] == b'.')
            {
                keys.push(hash(lb[st..i].iter().copied(), LABEL_SALT));
            }
        }
        keys.sort_unstable();
        keys.dedup();
        for k in keys {
            if let Some(v) = self.index.get(&k) {
                cand.extend_from_slice(v);
            }
        }
        self.candidates.store(cand.len(), Ordering::Relaxed);

        let orig = url.as_bytes();
        let mut m = Match::default();
        let min = |slot: &mut Option<usize>, i: usize| {
            if slot.is_none_or(|c| i < c) {
                *slot = Some(i);
            }
        };
        for &i in &cand {
            let f = &self.filters[i];
            if !f.type_ok(request.resource) || !f.party_ok(third_party, same_host) || !f.domains_ok(source.as_deref()) {
                continue;
            }
            let text = if f.match_case { orig } else { lb };
            if !f.pattern.is_match(text, host) {
                continue;
            }
            match (f.exception, f.important) {
                (true, _) => min(&mut m.exception, i),
                (false, true) => min(&mut m.important, i),
                (false, false) => match f.action {
                    Action::Redirect(_) => min(&mut m.redirect, i),
                    _ => min(&mut m.block, i),
                },
            }
        }
        if let Some(src) = source.as_deref() {
            let page = format!("https://{src}/");
            let page_host = domain::host_range(&page);
            for &i in &self.page_exemptions {
                let f = &self.filters[i];
                if f.domains_ok(Some(src)) && f.pattern.is_match(page.as_bytes(), page_host) {
                    min(&mut m.exception, i);
                }
            }
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResourceType as T;

    fn eng(lines: &[&str]) -> Engine {
        Engine::from_lines(lines.iter().copied()).0
    }

    fn chk(e: &Engine, url: &str, src: Option<&str>, t: T) -> Verdict {
        e.check(&Request { url, source_host: src, resource: t, third_party: None })
    }

    fn url(e: &Engine, url: &str) -> Verdict {
        chk(e, url, None, T::Script)
    }

    const BLOCK0: Verdict = Verdict::Block { rule: 0 };

    /// The anchors: `||` matches the host and its subdomains and nothing inside another host, a path or userinfo;
    /// `^` matches a slash, a query, a port, an `=` or the end, never a letter or a dot; `|` pins an end; and a fragment
    /// is not part of the URL a pattern sees.
    #[test]
    fn the_anchors_and_separators_of_a_pattern() {
        let e = eng(&["||ads.com^"]);
        assert_eq!(url(&e, "https://ads.com/"), BLOCK0);
        assert_eq!(url(&e, "https://x.ads.com/y?z=1"), BLOCK0);
        assert_eq!(url(&e, "http://ADS.com"), BLOCK0);
        assert_eq!(url(&e, "https://a.b.ads.com:8080/x"), BLOCK0);
        assert_eq!(url(&e, "https://badads.com/"), Verdict::Allow);
        assert_eq!(url(&e, "https://ads.community/"), Verdict::Allow);
        assert_eq!(url(&e, "https://example.org/?u=ads.com"), Verdict::Allow);
        assert_eq!(url(&e, "https://example.org/ads.com/x"), Verdict::Allow);
        assert_eq!(url(&e, "https://user:ads.com@example.org/"), Verdict::Allow);

        let e = eng(&["x.test/ads^"]);
        for u in ["https://x.test/ads/", "https://x.test/ads?q=1", "https://x.test/ads", "https://x.test/ads:80", "https://x.test/ads="] {
            assert_eq!(url(&e, u), BLOCK0, "{u}");
        }
        for u in ["https://x.test/adsx", "https://x.test/ads.js", "https://x.test/ads-1", "https://x.test/ads_1", "https://x.test/ads%41", "https://x.test/ads7"] {
            assert_eq!(url(&e, u), Verdict::Allow, "{u}");
        }

        let e = eng(&["|https://a.test/x|", "swf|"]);
        assert_eq!(url(&e, "https://a.test/x"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/x?1"), Verdict::Allow);
        assert_eq!(url(&e, "https://a.test/y/x"), Verdict::Allow);
        assert_eq!(url(&e, "https://b.test/a.swf"), Verdict::Block { rule: 1 });
        assert_eq!(url(&e, "https://b.test/a.swf?x"), Verdict::Allow);
        let s = eng(&["|http://"]);
        assert_eq!(url(&s, "http://a.test/"), BLOCK0);
        assert_eq!(url(&s, "https://a.test/?u=http://b"), Verdict::Allow);

        let e = eng(&["/ads|", "/frag"]);
        assert_eq!(url(&e, "https://a.test/ads#x"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/#/frag"), Verdict::Allow);
    }

    /// A `*` matches anything, including nothing, and the matcher does not blow up on a long input; a pattern with no
    /// anchor is a plain substring that matches anywhere.
    #[test]
    fn wildcards_and_plain_substrings() {
        let e = eng(&["/ban*ner.gif"]);
        assert_eq!(url(&e, "https://a.test/ban/zz/ner.gif"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/banner.gif"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/banner.png"), Verdict::Allow);
        assert_eq!(url(&e, "https://a.test/ner.gif/ban"), Verdict::Allow);

        let e = eng(&["*a*a*a*a*b", "||a.test/*a*a*a*a*a*b|"]);
        let long = format!("https://a.test/{}", "a".repeat(10_000));
        assert_eq!(url(&e, &long), Verdict::Allow);
        let ending_b = format!("{long}b");
        assert_eq!(url(&e, &ending_b), BLOCK0);

        let e = eng(&["/ads/banner"]);
        assert_eq!(url(&e, "https://a.test/x/ads/banner/1"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/?p=/ads/banner"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/ads/banne"), Verdict::Allow);
    }

    #[test]
    fn case_is_folded_unless_the_filter_says_otherwise() {
        let e = eng(&["/AdBanner", "||Ads.Test^"]);
        assert_eq!(url(&e, "https://a.test/adbanner"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/ADBANNER"), BLOCK0);
        assert_eq!(url(&e, "https://ADS.test/"), Verdict::Block { rule: 1 });

        let e = eng(&["/AdBanner$match-case"]);
        assert_eq!(url(&e, "https://a.test/AdBanner"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/adbanner"), Verdict::Allow);
        assert_eq!(url(&e, "https://a.test/ADBANNER"), Verdict::Allow);
    }

    /// The party options. `$third-party`/`$3p` folds both hosts to their registrable domain; the `strict` ones compare
    /// whole hosts; and the page load itself has no source, so it is first party.
    #[test]
    fn the_party_options() {
        let e = eng(&["||a.test^$third-party"]);
        let q = |tp| Request { url: "https://a.test/", source_host: Some("a.test"), resource: T::Script, third_party: Some(tp) };
        assert_eq!(e.check(&q(true)), BLOCK0);
        assert_eq!(e.check(&q(false)), Verdict::Allow);

        let e = eng(&["||example.com^$third-party", "||other.co.uk^$3p"]);
        assert_eq!(chk(&e, "https://example.com/x", Some("cdn.example.com"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://example.com/x", Some("elsewhere.org"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://other.co.uk/x", Some("example.co.uk"), T::Script), Verdict::Block { rule: 1 });
        assert_eq!(chk(&e, "https://www.other.co.uk/x", Some("other.co.uk"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://example.com/", None, T::Script), Verdict::Allow);

        let e = eng(&["||a.test^$~third-party"]);
        assert_eq!(chk(&e, "https://a.test/", Some("www.a.test"), T::Image), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", Some("b.test"), T::Image), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", None, T::Image), BLOCK0);

        let e = eng(&["||a.test^$strict1p", "||b.test^$strict3p"]);
        // Same registrable domain, different host: the folded compare calls it first party, the strict one does not.
        assert_eq!(chk(&e, "https://cdn.a.test/", Some("www.a.test"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", Some("a.test"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://b.test/", Some("b.test"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://x.b.test/", Some("b.test"), T::Script), Verdict::Block { rule: 1 });
    }

    /// The type options: a named type matches only itself, `~` excludes, no option at all excludes `$document`, `$all`
    /// covers every type including `$document`, and `$popup` is its own type.
    #[test]
    fn the_type_options() {
        let e = eng(&["||a.test^$script"]);
        assert_eq!(chk(&e, "https://a.test/", None, T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", None, T::Image), Verdict::Allow);

        let e = eng(&["||a.test^$~script"]);
        assert_eq!(chk(&e, "https://a.test/", None, T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", None, T::Image), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", None, T::Document), Verdict::Allow);

        let e = eng(&["||a.test^", "||b.test^$document"]);
        assert_eq!(chk(&e, "https://a.test/", None, T::Document), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", None, T::Subdocument), BLOCK0);
        assert_eq!(chk(&e, "https://b.test/", None, T::Document), Verdict::Block { rule: 1 });
        assert_eq!(chk(&e, "https://b.test/", None, T::Script), Verdict::Allow);

        let e = eng(&["||a.test^$all"]);
        for t in [T::Document, T::Subdocument, T::Script, T::Popup, T::WebSocket, T::Other] {
            assert_eq!(chk(&e, "https://a.test/", None, t), BLOCK0, "{t:?}");
        }

        let e = eng(&["||a.test^$popup"]);
        assert_eq!(chk(&e, "https://a.test/", None, T::Popup), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", None, T::Document), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", None, T::Script), Verdict::Allow);
    }

    /// `$domain=` applies to the page host and its parents, with `~` excluding, and a request with no page can only
    /// satisfy an exclude-only list.
    #[test]
    fn the_domain_option() {
        let e = eng(&["||a.test^$domain=pub.com|~sub.pub.com"]);
        assert_eq!(chk(&e, "https://a.test/", Some("pub.com"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", Some("www.pub.com"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", Some("WWW.Pub.com"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://a.test/", Some("sub.pub.com"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", Some("x.sub.pub.com"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", Some("other.com"), T::Script), Verdict::Allow);
        assert_eq!(chk(&e, "https://a.test/", Some("xpub.com"), T::Script), Verdict::Allow);

        let inc = eng(&["||a.test^$domain=pub.com"]);
        assert_eq!(chk(&inc, "https://a.test/", None, T::Script), Verdict::Allow);
        let exc = eng(&["||a.test^$domain=~pub.com"]);
        assert_eq!(chk(&exc, "https://a.test/", None, T::Script), BLOCK0);
        assert_eq!(chk(&exc, "https://a.test/", Some("pub.com"), T::Script), Verdict::Allow);
    }

    /// An exception overrides the block filter it covers and is reported as such; `$important` wins over both; the rule
    /// reported is the first one listed, not the first one matched; and an `@@...$document` exemption carries over to
    /// everything the exempted page loads.
    #[test]
    fn exceptions_important_and_which_rule_is_reported() {
        let e = eng(&["||a.test^", "@@||a.test/ok^"]);
        assert_eq!(url(&e, "https://a.test/ok/1"), Verdict::Exception { rule: 1, overridden: 0 });
        assert_eq!(url(&e, "https://a.test/bad"), BLOCK0);
        assert_eq!(url(&eng(&["@@||a.test^"]), "https://a.test/"), Verdict::Allow);

        assert_eq!(url(&eng(&["||a.test^$important", "@@||a.test^"]), "https://a.test/"), BLOCK0);
        let both = eng(&["||a.test^", "||a.test^$important", "@@||a.test^"]);
        assert_eq!(url(&both, "https://a.test/"), Verdict::Block { rule: 1 });

        let e = eng(&["||a.test/x", "||a.test^", "/x"]);
        assert_eq!(url(&e, "https://a.test/x"), BLOCK0);
        let e = eng(&["/x", "||a.test^", "||a.test/x"]);
        assert_eq!(url(&e, "https://a.test/x"), BLOCK0);
        let e = eng(&["||a.test^", "@@/x", "@@||a.test/x", "||a.test/x"]);
        assert_eq!(url(&e, "https://a.test/x"), Verdict::Exception { rule: 1, overridden: 0 });

        let e = eng(&["||ads.test^", "@@||pub.com^$document"]);
        let ex = Verdict::Exception { rule: 1, overridden: 0 };
        assert_eq!(chk(&e, "https://ads.test/a.js", Some("pub.com"), T::Script), ex);
        assert_eq!(chk(&e, "https://ads.test/a.png", Some("www.pub.com"), T::Image), ex);
        assert_eq!(chk(&e, "https://ads.test/a.js", Some("other.com"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://ads.test/a.js", Some("xpub.com"), T::Script), BLOCK0);
        assert_eq!(chk(&e, "https://ads.test/a.js", None, T::Script), BLOCK0);
        // The page load itself: the exception names pub.com, and rule 0 does not apply to documents.
        assert_eq!(chk(&e, "https://pub.com/", None, T::Document), Verdict::Allow);
        // `domain=` of the exemption still applies.
        let d = eng(&["||ads.test^", "@@||pub.com^$document,domain=only.org"]);
        assert_eq!(chk(&d, "https://ads.test/a.js", Some("pub.com"), T::Script), BLOCK0);
    }

    /// The accepted filters are listed in order, trimmed, with the cosmetic and comment lines left out; an empty engine
    /// is empty.
    #[test]
    fn rules_returns_filter_text_in_order() {
        let (e, _) = Engine::from_text("! c\n  ||a.test^$script  \r\n\n@@||b.test^\n##.x\n/c/*");
        assert_eq!(e.rules(), ["||a.test^$script", "@@||b.test^", "/c/*"]);
        assert_eq!(e.len(), 3);
        assert!(!e.is_empty());
        assert!(Engine::empty().is_empty());
    }

    /// Fifty thousand rules must not mean fifty thousand candidates per request: the index narrows it to a handful.
    #[test]
    fn index_examines_few_candidates() {
        let lines: Vec<String> = (0..50_000).map(|i| format!("||{i}.example.com^")).collect();
        let (e, r) = Engine::from_lines(lines.iter().map(String::as_str));
        assert_eq!(r.accepted, 50_000);
        for i in [0usize, 7, 31_337, 49_999] {
            let u = format!("https://sub.{i}.example.com/a/b.js?x=1");
            assert_eq!(url(&e, &u), Verdict::Block { rule: i }, "{u}");
            assert!(e.last_candidates() < 100, "{} candidates for {u}", e.last_candidates());
        }
        assert_eq!(url(&e, "https://50000.example.com/"), Verdict::Allow);
        assert!(e.last_candidates() < 100);
        assert_eq!(url(&e, "https://www.wikipedia.org/wiki/Rust"), Verdict::Allow);
        assert!(e.last_candidates() < 100);

        let words: Vec<String> = (0..50_000).map(|i| format!("/zq{i}track/*.gif")).collect();
        let (w, _) = Engine::from_lines(words.iter().map(String::as_str));
        assert_eq!(url(&w, "https://a.test/zq4242track/p.gif"), Verdict::Block { rule: 4242 });
        assert!(w.last_candidates() < 100, "{}", w.last_candidates());
    }

    #[test]
    fn ip_host_and_port_requests() {
        let e = eng(&["||192.168.0.1^", "||10.0.0.5:8080^"]);
        assert_eq!(url(&e, "http://192.168.0.1:8080/x"), BLOCK0);
        assert_eq!(url(&e, "http://192.168.0.1/"), BLOCK0);
        assert_eq!(url(&e, "http://192.168.0.10/"), Verdict::Allow);
        assert_eq!(url(&e, "http://[::1]:3000/"), Verdict::Allow);
        assert_eq!(url(&e, "http://10.0.0.5:8080/p"), Verdict::Block { rule: 1 });
        let v6 = eng(&["||[::1]^"]);
        assert_eq!(url(&v6, "http://[::1]:3000/"), BLOCK0);
        // Third-party by IP: whole address compared.
        let t = eng(&["||10.0.0.5^$third-party"]);
        assert_eq!(chk(&t, "http://10.0.0.5/", Some("10.0.0.6"), T::Script), BLOCK0);
        assert_eq!(chk(&t, "http://10.0.0.5/", Some("10.0.0.5"), T::Script), Verdict::Allow);
    }

    #[test]
    fn fragment_is_ignored() {
        let e = eng(&["/ads|", "/frag"]);
        assert_eq!(url(&e, "https://a.test/ads#x"), BLOCK0);
        assert_eq!(url(&e, "https://a.test/#/frag"), Verdict::Allow);
    }

    #[test]
    fn no_panics_on_odd_inputs() {
        let odd = [
            "||", "|", "$", "@@", "@@@@", "^^^", "*", "**", "|*|", "||*", "||^", "%", "$$$$", "$domain=", "$domain=~", "$,,,", "~", "~$~",
            "||a.com^$~", "!", "[", "# ", "#", "##", "ünï||cødé^*", "||ünï.test^", "\u{0}", "\t||a.com^\t", "/", "//", "/*/", "@@/$script",
            "||a.com^$domain=a|b|", "$important,match-case,script,~script", "||a.com^$redirect=", "||a.com^$~redirect=x", "||a.com^$redirect=a,redirect=b",
        ];
        let long = "a".repeat(10_000);
        let long_wild = "*a".repeat(5_000);
        let mut lines: Vec<&str> = odd.to_vec();
        lines.push(&long);
        lines.push(&long_wild);
        let mut seed = 0x1234_5678_9abc_def0u64;
        let alphabet: Vec<char> = "|$@^*/.-_%~=,#!aAz09 :éÿ".chars().collect();
        let generated: Vec<String> = (0..2_000)
            .map(|_| {
                (0..12)
                    .map(|_| {
                        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                        alphabet[(seed >> 33) as usize % alphabet.len()]
                    })
                    .collect()
            })
            .collect();
        lines.extend(generated.iter().map(String::as_str));
        let (e, _) = Engine::from_lines(lines);
        let urls = [
            "", "http://", "https://a.com", "https://a.com/%", "https://a.com/%zz?%", "http://[", "http://[::1", "ws://x@", "https://ü.test/ï?ÿ#é",
            "HTTPS://A.COM/A", "about:blank", "https://a.com/a#", "https://@/", "https://:@:/", "https://a.com:/",
        ];
        let long_url = format!("https://a.com/{}", "ab%".repeat(4_000));
        for u in urls.iter().copied().chain(std::iter::once(long_url.as_str())) {
            for src in [None, Some(""), Some("a.com"), Some("[::1]"), Some("ünï.test")] {
                for t in [T::Document, T::Script, T::Other] {
                    let _ = chk(&e, u, src, t);
                    let _ = e.decide(u, src.unwrap_or(""), t, src.is_none());
                }
            }
        }
    }
}

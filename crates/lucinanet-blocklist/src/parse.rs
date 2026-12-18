/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! One filter line to a [`Filter`]. Anything the matcher cannot honour exactly is reported as unsupported and left out:
//! an option that is not understood must never turn into "block everything".

use crate::ResourceType;
use crate::domain;
use crate::pattern::Pattern;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Party {
    Any,
    /// `$third-party`, `$3p`: a different registrable domain than the page.
    Third,
    /// `$first-party`, `$1p`.
    First,
    /// `$strict3p`: a different host, with no domain folding behind it.
    StrictThird,
    /// `$strict1p`.
    StrictFirst,
}

/// What a matching block filter tells the network layer to do. Only the [`Action::Block`] kind has no payload; a redirect
/// names one of the resources in [`crate::redirects`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    /// Cancel the request.
    Block,
    /// `$redirect=<name>`, `$empty`: cancel it and answer with the named resource. A redirect of this kind is what uBlock
    /// Origin calls a filter that "overrides the exception rules": it wins over a matching `@@`.
    Redirect(String),
    /// `$redirect-rule=<name>`: the same answer, but it steps aside for a matching `@@`.
    RedirectRule(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Filter {
    pub text: String,
    pub exception: bool,
    pub important: bool,
    pub match_case: bool,
    /// `$badfilter`: it cancels other filters and never matches a request itself.
    pub badfilter: bool,
    pub action: Action,
    pub pattern: Pattern,
    /// Bit set of `type_bit`; zero means "no type option".
    pub include: u32,
    pub exclude: u32,
    pub party: Party,
    pub dom_inc: Vec<String>,
    pub dom_exc: Vec<String>,
}

pub(crate) enum Parsed {
    Blank,
    Comment,
    /// A `##`, `#@#` or scriptlet line, kept whole so the cosmetic engine can take it apart.
    Cosmetic(String),
    Unsupported(String),
    Invalid(String),
    Filter(Box<Filter>),
}

pub(crate) fn type_bit(t: ResourceType) -> u32 {
    1 << (t as u32)
}

const DOCUMENT_BIT: u32 = 1 << (ResourceType::Document as u32);
/// Every type this matcher knows, which is what `$all` selects.
const ALL_BITS: u32 = (1 << (ResourceType::Popup as u32 + 1)) - 1;

fn type_by_name(name: &str) -> Option<ResourceType> {
    Some(match name {
        "script" => ResourceType::Script,
        "image" => ResourceType::Image,
        "stylesheet" | "css" => ResourceType::Stylesheet,
        "font" => ResourceType::Font,
        "media" => ResourceType::Media,
        "xmlhttprequest" | "xhr" => ResourceType::XmlHttpRequest,
        "subdocument" | "frame" | "sub_frame" => ResourceType::Subdocument,
        "document" | "doc" | "main_frame" => ResourceType::Document,
        "ping" => ResourceType::Ping,
        "websocket" => ResourceType::WebSocket,
        "object" => ResourceType::Object,
        "popup" => ResourceType::Popup,
        "other" => ResourceType::Other,
        _ => return None,
    })
}

impl Filter {
    pub fn type_ok(&self, t: ResourceType) -> bool {
        let b = type_bit(t);
        if self.include != 0 {
            self.include & b != 0 && self.exclude & b == 0
        } else {
            b != DOCUMENT_BIT && self.exclude & b == 0
        }
    }

    /// `third_party` folds both hosts to their registrable domain, as the filter syntax says; `same_host` is the unfolded
    /// compare the `strict` options ask for.
    pub fn party_ok(&self, third_party: bool, same_host: bool) -> bool {
        match self.party {
            Party::Any => true,
            Party::Third => third_party,
            Party::First => !third_party,
            Party::StrictThird => !same_host,
            Party::StrictFirst => same_host,
        }
    }

    /// `source` is the lower-cased page host. A request with no page can only satisfy an exclude-only list.
    pub fn domains_ok(&self, source: Option<&str>) -> bool {
        if self.dom_inc.is_empty() && self.dom_exc.is_empty() {
            return true;
        }
        let Some(h) = source else { return self.dom_inc.is_empty() };
        if self.dom_exc.iter().any(|d| domain::covers(d, h)) {
            return false;
        }
        self.dom_inc.is_empty() || self.dom_inc.iter().any(|d| domain::covers(d, h))
    }

    /// An `@@` filter with `$document`: it exempts the whole page, see `Engine::check`.
    pub fn is_page_exemption(&self) -> bool {
        self.exception && self.include & DOCUMENT_BIT != 0
    }
}

/// The pattern part of a filter line: no `@@`, no options. This is what a `$badfilter` compares against.
pub(crate) fn pattern_part(line: &str) -> &str {
    let rest = line.strip_prefix("@@").unwrap_or(line);
    match rest.rfind('$') {
        Some(i) => &rest[..i],
        None => rest,
    }
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

enum OptErr {
    Unsupported(String),
    Invalid(String),
}

struct Options {
    include: u32,
    exclude: u32,
    party: Party,
    dom_inc: Vec<String>,
    dom_exc: Vec<String>,
    match_case: bool,
    important: bool,
    badfilter: bool,
    action: Action,
}

fn parse_options(text: &str) -> Result<Options, OptErr> {
    let mut o = Options {
        include: 0,
        exclude: 0,
        party: Party::Any,
        dom_inc: Vec::new(),
        dom_exc: Vec::new(),
        match_case: false,
        important: false,
        badfilter: false,
        action: Action::Block,
    };
    fn set_party(o: &mut Options, p: Party) -> Result<(), OptErr> {
        if o.party != Party::Any && o.party != p {
            return Err(OptErr::Invalid("conflicting party options".into()));
        }
        o.party = p;
        Ok(())
    }
    /// The resource a redirect option names. An empty name is a broken filter, not a request to guess at.
    fn redirect_target(neg: bool, value: &str) -> Result<String, OptErr> {
        if neg {
            return Err(OptErr::Invalid("a redirect option cannot be negated".into()));
        }
        let name = value.trim();
        if name.is_empty() {
            return Err(OptErr::Invalid("redirect with no resource name".into()));
        }
        Ok(name.to_string())
    }
    /// `$redirect=x` and `$redirect-rule=y` are two names for one answer, and the second one is the weaker.
    fn set_action(o: &mut Options, a: Action) -> Result<(), OptErr> {
        if o.action != Action::Block && o.action != a {
            return Err(OptErr::Invalid("conflicting redirect options".into()));
        }
        o.action = a;
        Ok(())
    }
    for raw in text.split(',') {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (neg, raw) = match raw.strip_prefix('~') {
            Some(r) => (true, r),
            None => (false, raw),
        };
        let (name, value) = match raw.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (raw, None),
        };
        let name = name.to_ascii_lowercase();
        if value.is_none() {
            if let Some(t) = type_by_name(&name) {
                if neg {
                    o.exclude |= type_bit(t);
                } else {
                    o.include |= type_bit(t);
                }
                continue;
            }
            match name.as_str() {
                "third-party" | "3p" => {
                    set_party(&mut o, if neg { Party::First } else { Party::Third })?;
                    continue;
                }
                "first-party" | "1p" => {
                    set_party(&mut o, if neg { Party::Third } else { Party::First })?;
                    continue;
                }
                "strict3p" | "strict-third-party" => {
                    set_party(&mut o, if neg { Party::StrictFirst } else { Party::StrictThird })?;
                    continue;
                }
                "strict1p" | "strict-first-party" => {
                    set_party(&mut o, if neg { Party::StrictThird } else { Party::StrictFirst })?;
                    continue;
                }
                "match-case" if !neg => {
                    o.match_case = true;
                    continue;
                }
                "important" if !neg => {
                    o.important = true;
                    continue;
                }
                "badfilter" if !neg => {
                    o.badfilter = true;
                    continue;
                }
                "all" if !neg => {
                    o.include |= ALL_BITS;
                    continue;
                }
                "empty" if !neg => {
                    set_action(&mut o, Action::Redirect("empty".to_string()))?;
                    continue;
                }
                _ => {}
            }
        } else if matches!(name.as_str(), "redirect" | "redirect-rule") {
            let target = redirect_target(neg, value.unwrap_or(""))?;
            let action = if name == "redirect" { Action::Redirect(target) } else { Action::RedirectRule(target) };
            set_action(&mut o, action)?;
            continue;
        } else if name == "domain" && !neg {
            for d in value.unwrap_or("").split('|') {
                let d = d.trim().to_ascii_lowercase();
                let (neg, host) = match d.strip_prefix('~') {
                    Some(x) => (true, x),
                    None => (false, d.as_str()),
                };
                if host.is_empty() {
                    return Err(OptErr::Invalid("empty domain in domain=".into()));
                }
                if neg {
                    o.dom_exc.push(host.to_string());
                } else {
                    o.dom_inc.push(host.to_string());
                }
            }
            continue;
        }
        return Err(OptErr::Unsupported(name));
    }
    Ok(o)
}

pub(crate) fn parse_line(line: &str) -> Parsed {
    let line = line.trim();
    if line.is_empty() {
        return Parsed::Blank;
    }
    if line.starts_with('!') || starts_with_ci(line, "[adblock") || line.starts_with("# ") || line == "#" {
        return Parsed::Comment;
    }
    if ["##", "#@#", "#?#", "#$#", "#%#", "$$"].iter().any(|m| line.contains(m)) {
        return Parsed::Cosmetic(line.to_string());
    }
    let (exception, rest) = match line.strip_prefix("@@") {
        Some(r) => (true, r),
        None => (false, line),
    };
    let (pat_text, opts_text) = match rest.rfind('$') {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let is_regex = |s: &str| s.len() >= 2 && s.starts_with('/') && s.ends_with('/');
    if is_regex(pat_text) || is_regex(rest) {
        return Parsed::Unsupported("regex".into());
    }
    let opts_text = opts_text.map(str::trim).filter(|s| !s.is_empty());
    let opts = match opts_text.map(parse_options).transpose() {
        Ok(o) => o,
        Err(OptErr::Unsupported(n)) => return Parsed::Unsupported(n),
        Err(OptErr::Invalid(m)) => return Parsed::Invalid(m),
    };
    let (include, exclude, party, dom_inc, dom_exc, match_case, important, badfilter, action) = match opts {
        Some(o) => (o.include, o.exclude, o.party, o.dom_inc, o.dom_exc, o.match_case, o.important, o.badfilter, o.action),
        None => (0, 0, Party::Any, Vec::new(), Vec::new(), false, false, false, Action::Block),
    };
    let pattern = Pattern::parse(pat_text, match_case);
    if pattern.is_empty() && pat_text.bytes().any(|b| b != b'*') && pat_text.bytes().all(|b| b == b'|') {
        return Parsed::Invalid("empty pattern after anchor".into());
    }
    if pat_text.is_empty() && opts_text.is_none() {
        return Parsed::Invalid("empty filter".into());
    }
    Parsed::Filter(Box::new(Filter {
        text: line.to_string(),
        exception,
        important,
        match_case,
        badfilter,
        action,
        pattern,
        include,
        exclude,
        party,
        dom_inc,
        dom_exc,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    fn filter(line: &str) -> Filter {
        match parse_line(line) {
            Parsed::Filter(f) => *f,
            _ => panic!("not a filter: {line}"),
        }
    }

    fn bit(t: ResourceType) -> u32 {
        type_bit(t)
    }

    /// A list file is mostly not filters: comments, a header, blank lines, cosmetic lines and regexes are counted and
    /// left out, never errors — and a report names the 1-based line it came from.
    #[test]
    fn lines_that_are_not_filters_are_counted_not_errors() {
        let (e, r) = Engine::from_text("[Adblock Plus 2.0]\n! comment\n# note\n\n   \r\n||a.test^\n");
        assert_eq!((r.comments, r.accepted, e.len()), (3, 1, 1));
        assert!(r.unsupported.is_empty() && r.invalid.is_empty());

        let (e, r) = Engine::from_text("a.test##.ad\na.test#@#.ad\n#?#div\n#$#body{}\n#%#//x\nfoo$$script[x]\n");
        assert_eq!(r.cosmetic_skipped, 6);
        assert!(e.is_empty() && r.invalid.is_empty() && r.unsupported.is_empty());

        let (e, r) = Engine::from_text("/ad[0-9]+/\n@@/ok.*/$script\n");
        assert!(e.is_empty());
        assert_eq!(r.unsupported, vec![(1, "regex".to_string()), (2, "regex".to_string())]);

        let (_, r) = Engine::from_lines(["! c", "||a^$foo", "/x/", "", "||b^$"]);
        assert_eq!(r.unsupported, vec![(2, "foo".to_string()), (3, "regex".to_string())]);
        assert_eq!(r.accepted, 1);
        let (_, r) = Engine::from_lines(["", "$"]);
        assert_eq!(r.invalid.len(), 1);
        assert_eq!(r.invalid[0].0, 2);
    }

    /// An option this matcher does not understand must never turn into "block everything": the filter is reported as
    /// unsupported and left out, and the request it would have matched is allowed.
    #[test]
    fn an_option_this_matcher_does_not_implement_is_unsupported_not_blocking_everything() {
        let (e, r) = Engine::from_text("||a.test^$frobnicate\n$denyallow=a.com\n||b.test^$specify-header\n");
        assert!(e.is_empty());
        assert_eq!(r.unsupported.len(), 3);
        assert_eq!(r.unsupported[0].1, "frobnicate");
        let q = crate::Request { url: "https://a.test/", source_host: None, resource: ResourceType::Script, third_party: None };
        assert_eq!(e.check(&q), crate::Verdict::Allow);

        let (e, r) = Engine::from_text("||b.test^$removeparam=x\n||c.test^$csp=default-src 'none'\n");
        assert!(e.is_empty());
        let names: Vec<_> = r.unsupported.iter().map(|u| u.1.as_str()).collect();
        assert_eq!(names, ["removeparam", "csp"]);
    }

    /// The type and party options and the aliases the filter syntax allows, including the negations: `~third-party` is
    /// first party, `~strict1p` is strict third.
    #[test]
    fn type_and_party_options_and_their_aliases() {
        let f = filter("||a.test^$badfilter");
        assert!(f.badfilter);
        assert_eq!(filter("||a^$popup").include, bit(ResourceType::Popup));
        let all = filter("||a^$all").include;
        assert_ne!(all, 0, "$all selects nothing");
        for t in [ResourceType::Document, ResourceType::Popup, ResourceType::Script, ResourceType::Image, ResourceType::Other] {
            assert_ne!(all & bit(t), 0, "$all skips {t:?}");
        }
        assert_eq!(filter("||a^$main_frame,sub_frame").include, bit(ResourceType::Document) | bit(ResourceType::Subdocument));
        assert_eq!(filter("||a^$doc").include, bit(ResourceType::Document));
        assert_eq!(filter("||a^$3p,css,xhr,frame").include, bit(ResourceType::Stylesheet) | bit(ResourceType::XmlHttpRequest) | bit(ResourceType::Subdocument));
        let f = filter("||a^$~script,~image");
        assert_eq!(f.include, 0);
        assert_eq!(f.exclude, bit(ResourceType::Script) | bit(ResourceType::Image));

        assert_eq!(filter("||a^$3p").party, Party::Third);
        assert_eq!(filter("||a^$1p").party, Party::First);
        assert_eq!(filter("||a^$first-party").party, Party::First);
        assert_eq!(filter("||a^$~third-party").party, Party::First);
        assert_eq!(filter("||a^$~1p").party, Party::Third);
        assert_eq!(filter("||a^$strict3p").party, Party::StrictThird);
        assert_eq!(filter("||a^$strict-third-party").party, Party::StrictThird);
        assert_eq!(filter("||a^$strict1p").party, Party::StrictFirst);
        assert_eq!(filter("||a^$~strict1p").party, Party::StrictThird);
        assert!(matches!(parse_line("||a^$3p,strict1p"), Parsed::Invalid(_)));
    }

    /// The rest of what one option can set: the redirect action and its resource name, an include/exclude domain list,
    /// the `@@` and `$important` and `$match-case` flags, an empty pattern that still carries options, and a `$` inside
    /// the pattern itself, which splits at the last one.
    #[test]
    fn the_flags_and_lists_a_filter_carries() {
        assert_eq!(filter("||a.test^$redirect=noop.js").action, Action::Redirect("noop.js".into()));
        assert_eq!(filter("||a.test^$redirect-rule=noopcss").action, Action::RedirectRule("noopcss".into()));
        assert_eq!(filter("||a.test^$empty").action, Action::Redirect("empty".into()));
        assert_eq!(filter("||a.test^$redirect=empty").action, Action::Redirect("empty".into()));

        let f = filter("||a^$domain=x.com|~y.x.com|Z.org");
        assert_eq!(f.dom_inc, ["x.com", "z.org"]);
        assert_eq!(f.dom_exc, ["y.x.com"]);
        assert!(matches!(parse_line("||a^$domain="), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||a^$domain=a.com||b.com"), Parsed::Invalid(_)));

        assert!(filter("@@||a.test^").exception);
        assert!(!filter("||a.test^").exception);
        assert_eq!(filter("@@||a.test^").text, "@@||a.test^");
        assert!(filter("||a.test^$important").important);
        assert!(!filter("||a.test^").important);

        let f = filter("/AdX$match-case");
        assert!(f.match_case);
        assert!(f.pattern.segs[0].contains(&crate::pattern::El::Lit(b'A')));
        let g = filter("/AdX");
        assert!(g.pattern.segs[0].contains(&crate::pattern::El::Lit(b'a')));

        let f = filter("$script,domain=a.com");
        assert!(f.pattern.is_empty());
        assert_eq!(f.dom_inc, ["a.com"]);
        assert!(matches!(parse_line("$"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("@@"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||"), Parsed::Invalid(_)));

        let f = filter("/a$b/*$script");
        assert_eq!(f.include, bit(ResourceType::Script));
        assert!(f.pattern.segs[0].contains(&crate::pattern::El::Lit(b'$')));
        assert_eq!(f.pattern.segs[0].len(), 5); // "/a$b/"
    }

    /// A redirect the matcher cannot honour is dropped, not ignored.
    /// Reading `$redirect=x` as a plain block would answer a request the filter author did not mean to cancel, and
    /// reading a broken one as "no action" would let an advert through, so both are errors rather than guesses.
    #[test]
    fn a_redirect_the_matcher_cannot_honour_is_dropped_not_ignored() {
        assert!(matches!(parse_line("||a^$redirect="), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||a^$~redirect=noop"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||a^$redirect=noop,redirect-rule=noop"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||a^$redirect=noop,empty"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("||a^$empty,redirect=noop"), Parsed::Invalid(_)));
        assert!(matches!(parse_line("@@||a^$empty"), Parsed::Filter(_)));
    }
}

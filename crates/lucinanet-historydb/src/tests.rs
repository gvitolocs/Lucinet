/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The critical contracts only: recording and counting a visit, what the store refuses to keep, the
//! search behaviours and their order, deleting, and the address-redaction table end to end.
//!
//! Expected frecency integers are hand calculated with lambda = ln 2 / 30 = 0.0231049 (Firefox's half-life of 30 days):
//! score = sum(weight * decay) / samples * max(visit_count, samples); result = reference_day + trunc(ln(score) / lambda).
//! ln(20)/lambda = 129.66, ln(50)/lambda = 169.31, ln(100)/lambda = 199.32, ln(200)/lambda = 229.31.

use crate::*;

const DAY: i64 = 86_400_000_000;
const D: i64 = 20_000; // reference day number

fn at(day: i64, extra: i64) -> i64 {
    day * DAY + extra
}

fn vis(id: u64, from: Option<u64>, time_us: i64, tr: Transition, src: Source, interesting: bool) -> Visit {
    Visit { id, from, time_us, transition: tr, source: src, interesting }
}

fn link(id: u64, time_us: i64) -> Visit {
    vis(id, None, time_us, Transition::Link, Source::Organic, false)
}

fn nv(url: &str, time_us: i64, transition: Transition) -> NewVisit<'_> {
    NewVisit { url, title: None, time_us, transition, source: Source::Organic, interesting: false, from: None }
}

fn p() -> FrecencyParams {
    FrecencyParams::default()
}

fn titled(db: &mut HistoryDb, url: &str, title: &str, t: i64, tr: Transition) {
    db.record_visit(NewVisit { title: Some(title), ..nv(url, t, tr) });
}

fn urls(v: Vec<&Page>) -> Vec<&str> {
    v.into_iter().map(|p| p.url.as_str()).collect()
}

fn q(text: &str, behavior: MatchBehavior) -> Query<'_> {
    Query { text, behavior, limit: 50, include_hidden: false, since_us: None }
}

#[test]
fn record_visit_counts_dedups_caps_and_refuses() {
    // One Link visit, not interesting: weight medium 50, samples 1 -> score 50; ln(50) / lambda = 169.31.
    // The whole score model below rests on this number, so it is said once here.
    assert_eq!(frecency(&[link(1, at(D, 7))], 1, None, false, &p()), D + 169);

    let mut db = HistoryDb::new();
    let (pid, vid) = db
        .record_visit(NewVisit { title: Some("Hello"), ..nv("https://a.test/", 100, Transition::Link) })
        .unwrap();
    let (pid2, vid2) = db.record_visit(nv("https://a.test/", 200, Transition::Link)).unwrap();
    assert_eq!(pid, pid2, "the same address is one page");
    assert_ne!(vid, vid2, "and two visits");
    let page = db.page("https://a.test/").unwrap();
    assert_eq!((page.visit_count, page.typed_count, page.last_visit_us), (2, 0, 200));
    assert_eq!(page.title.as_deref(), Some("Hello"));
    assert_eq!(db.len(), 1);
    assert_eq!(db.page_by_id(pid).map(|x| x.url.as_str()), Some("https://a.test/"));
    // An empty title never replaces one, and a later one does.
    db.set_title("https://a.test/", "");
    assert_eq!(db.page("https://a.test/").unwrap().title.as_deref(), Some("Hello"));
    db.set_title("https://a.test/", "Second");
    assert_eq!(db.page("https://a.test/").unwrap().title.as_deref(), Some("Second"));

    // A reload, a download, a framed link and an embed are not visits the count keeps; and a page only
    // ever reached by an embed is hidden. A plain visit brings it back.
    let mut db = HistoryDb::new();
    for (t, tr) in [
        Transition::Link,
        Transition::Reload,
        Transition::Download,
        Transition::FramedLink,
        Transition::Embed,
    ]
    .into_iter()
    .enumerate()
    {
        db.record_visit(nv("https://a.test/", t as i64 + 1, tr));
    }
    assert_eq!(db.page("https://a.test/").unwrap().visit_count, 1);
    assert_eq!(db.visits(1).len(), 5, "the log keeps what happened even where it does not count");
    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/frame", 1, Transition::Embed));
    assert!(db.page("https://a.test/frame").unwrap().hidden);
    db.record_visit(nv("https://a.test/frame", 2, Transition::Link));
    assert!(!db.page("https://a.test/frame").unwrap().hidden);
    // A redirect's source page is history noise once its target is known.
    let mut db = HistoryDb::new();
    let (_, src) = db.record_visit(nv("http://a.test/", 1, Transition::Typed)).unwrap();
    db.record_visit(NewVisit { from: Some(src), ..nv("https://a.test/", 2, Transition::RedirectPermanent) });
    assert!(db.page("http://a.test/").unwrap().hidden);
    assert!(!db.page("https://a.test/").unwrap().hidden);

    // Typed counts, and it is what the page is worth: Link on the reference day is D + 169, and adding
    // a Typed visit the same day lifts it to D + 216.
    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/", at(D, 1), Transition::Link));
    assert_eq!(db.page("https://a.test/").unwrap().frecency, D + 169);
    db.record_visit(nv("https://a.test/", at(D, 2), Transition::Typed));
    let page = db.page("https://a.test/").unwrap();
    assert_eq!((page.visit_count, page.typed_count), (2, 1));
    assert_eq!(page.frecency, D + 216);

    // The visit list is capped, newest first, and the counts it drops are still counted.
    let mut db = HistoryDb::new();
    for t in 1..=105 {
        db.record_visit(nv("https://a.test/", t, Transition::Typed));
    }
    let page = db.page("https://a.test/").unwrap();
    assert_eq!((page.visit_count, page.typed_count), (105, 105));
    let v = db.visits(page.id);
    assert_eq!(v.len(), MAX_VISITS_PER_PAGE);
    assert_eq!(v[0].time_us, 105);
    assert!(v.windows(2).all(|w| w[0].time_us > w[1].time_us));

    // The addresses that are not pages, and the address with credentials in its authority.
    let mut db = HistoryDb::new();
    for url in [
        "",
        "about:blank",
        "data:text/html,hi",
        "javascript:void(0)",
        "view-source:https://a.test/",
        "place:sort=8",
        "chrome://browser/content/",
        "http://user:pw@a.test/",
        "no-scheme",
    ] {
        assert_eq!(db.record_visit(nv(url, 1, Transition::Link)), None, "{url}");
    }
    let long = format!("https://a.test/{}", "x".repeat(2000));
    assert_eq!(db.record_visit(nv(&long, 1, Transition::Link)), None);
    assert!(db.is_empty());
    assert!(db.record_visit(nv("ftp://a.test/f", 1, Transition::Link)).is_some());
}

#[test]
fn search_matches_every_token_and_orders_by_frecency() {
    let mut db = HistoryDb::new();
    titled(&mut db, "https://rust-lang.org/learn", "Learn Rust", 1, Transition::Link);
    titled(&mut db, "https://example.org/", "Rust Example", 2, Transition::Link);
    assert_eq!(
        urls(db.search(&q("rust learn", MatchBehavior::Anywhere))),
        ["https://rust-lang.org/learn"]
    );
    assert_eq!(db.search(&q("RUST", MatchBehavior::Anywhere)).len(), 2, "the match is caseless");
    assert!(db.search(&q("rust nothing", MatchBehavior::Anywhere)).is_empty());
    assert!(db.search(&q("", MatchBehavior::Anywhere)).is_empty());
    assert!(db.search(&q("   ", MatchBehavior::Anywhere)).is_empty());
    assert!(db.search(&Query { limit: 0, ..q("rust", MatchBehavior::Anywhere) }).is_empty());

    // A boundary is a word start, a begin is the host or the title with the scheme and the www ignored.
    let mut db = HistoryDb::new();
    titled(&mut db, "https://a.test/foo-bar", "Thing", 1, Transition::Link);
    titled(&mut db, "https://a.test/foobar", "Other", 2, Transition::Link);
    assert_eq!(urls(db.search(&q("bar", MatchBehavior::Boundary))), ["https://a.test/foo-bar"]);
    assert_eq!(db.search(&q("foo", MatchBehavior::Boundary)).len(), 2);
    assert_eq!(urls(db.search(&q("thing", MatchBehavior::Boundary))), ["https://a.test/foo-bar"]);
    assert_eq!(db.search(&q("oba", MatchBehavior::Anywhere)).len(), 1);
    assert!(db.search(&q("obz", MatchBehavior::Anywhere)).is_empty());
    let mut db = HistoryDb::new();
    titled(&mut db, "https://www.example.org/", "Some Title", 1, Transition::Link);
    assert_eq!(db.search(&q("exa", MatchBehavior::Begin)).len(), 1);
    assert_eq!(db.search(&q("some", MatchBehavior::Begin)).len(), 1);
    for miss in ["www", "https", "title", "ample"] {
        assert!(db.search(&q(miss, MatchBehavior::Begin)).is_empty(), "{miss}");
    }

    // Order: frecency, then recency, then the address; hidden pages only when asked; a since bound cuts.
    let mut db = HistoryDb::new();
    titled(&mut db, "https://x.test/", "t", at(D, 5000), Transition::Link);
    titled(&mut db, "https://z.test/", "t", at(D, 9000), Transition::Link);
    titled(&mut db, "https://y.test/", "t", at(D, 9000), Transition::Link);
    titled(&mut db, "https://b.test/", "t", at(D, 100), Transition::Typed);
    // b: typed (D + 199); x, y, z: link on the same day (D + 169): newer first, equal times by URL.
    assert_eq!(
        urls(db.search(&q("t", MatchBehavior::Anywhere))),
        ["https://b.test/", "https://y.test/", "https://z.test/", "https://x.test/"]
    );
    assert_eq!(db.search(&Query { limit: 2, ..q("t", MatchBehavior::Anywhere) }).len(), 2);
    assert_eq!(
        urls(db.search(&Query { since_us: Some(at(D, 9000)), ..q("t", MatchBehavior::Anywhere) })),
        ["https://y.test/", "https://z.test/"]
    );

    let mut db = HistoryDb::new();
    titled(&mut db, "https://a.test/frame", "t", 1, Transition::Embed);
    titled(&mut db, "https://a.test/page", "t", 2, Transition::Link);
    assert_eq!(urls(db.search(&q("a.test", MatchBehavior::Anywhere))), ["https://a.test/page"]);
    assert_eq!(db.search(&Query { include_hidden: true, ..q("a.test", MatchBehavior::Anywhere) }).len(), 2);
    // The strip of recent pages, newest first, hidden on request.
    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/", 10, Transition::Link));
    db.record_visit(nv("https://b.test/", 30, Transition::Link));
    db.record_visit(nv("https://c.test/", 20, Transition::Link));
    db.record_visit(nv("https://e.test/", 40, Transition::Embed));
    assert_eq!(urls(db.recent(10, false)), ["https://b.test/", "https://c.test/", "https://a.test/"]);
    assert_eq!(urls(db.recent(2, true)), ["https://e.test/", "https://b.test/"]);
}

#[test]
fn removing_urls_and_clearing_erase_the_history() {
    let mut db = HistoryDb::new();
    let (pid, _) = db.record_visit(nv("https://a.test/", 1, Transition::Link)).unwrap();
    db.record_visit(nv("https://b.test/", 2, Transition::Link));
    assert!(db.remove_url("https://a.test/"));
    assert!(!db.remove_url("https://a.test/"), "a second removal found nothing");
    assert!(db.page("https://a.test/").is_none());
    assert!(db.visits(pid).is_empty());
    assert_eq!(db.len(), 1);

    // A range is half open, drops the pages it empties, and takes the counts down to what is left.
    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/", 10, Transition::Link));
    db.record_visit(nv("https://a.test/", 20, Transition::Link));
    db.record_visit(nv("https://b.test/", 30, Transition::Link));
    assert_eq!(db.remove_range(10, 20), 0, "the visit went, the page did not");
    let a = db.page("https://a.test/").unwrap();
    assert_eq!((a.visit_count, a.last_visit_us), (1, 20));
    assert_eq!(db.visits(a.id).len(), 1);
    assert_eq!(db.remove_range(20, 31), 2);
    assert!(db.is_empty());

    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/", 1, Transition::Link));
    db.record_visit(nv("https://a.test/", 2, Transition::Reload));
    db.record_visit(nv("https://a.test/", 3, Transition::Link));
    assert_eq!(db.page("https://a.test/").unwrap().visit_count, 2);
    db.remove_range(1, 3);
    assert_eq!(db.page("https://a.test/").unwrap().visit_count, 1);

    let mut db = HistoryDb::new();
    db.record_visit(nv("https://a.test/", 1, Transition::Link));
    db.clear();
    assert!(db.is_empty());
    assert!(db.recent(10, true).is_empty());
    assert_eq!(db.record_visit(nv("https://a.test/", 1, Transition::Link)), Some((1, 1)), "the ids start again");
}

fn sample_db() -> HistoryDb {
    let mut db = HistoryDb::new();
    titled(&mut db, "https://a.test/", "Alpha \"quoted\"", at(D, 1), Transition::Typed);
    let (_, src) = db.record_visit(nv("http://b.test/", at(D, 2), Transition::Link)).unwrap();
    db.record_visit(NewVisit { from: Some(src), source: Source::Search, interesting: true, ..nv("https://b.test/", at(D, 3), Transition::RedirectPermanent) });
    db.record_visit(nv("https://c.test/", at(D, 4), Transition::Embed));
    db
}

#[test]
fn json_roundtrip_and_a_store_of_the_wrong_version() {
    let db = sample_db();
    let text = db.to_json();
    let back = HistoryDb::from_json(&text).unwrap();
    assert_eq!(back.to_json(), text, "the file is written the way it is read");
    assert_eq!(back.len(), 4);
    for url in ["https://a.test/", "http://b.test/", "https://b.test/", "https://c.test/"] {
        let (x, y) = (db.page(url), back.page(url));
        assert_eq!(x, y, "{url}");
        if let Some(x) = x {
            assert_eq!(db.visits(x.id), back.visits(x.id));
        }
    }
    // Indexes are rebuilt: the redirect source stays a redirect source, new ids continue.
    let mut back = back;
    assert!(back.page("http://b.test/").unwrap().hidden);
    let (pid, vid) = back.record_visit(nv("https://d.test/", at(D, 9), Transition::Link)).unwrap();
    assert_eq!((pid, vid), (5, 5));
    assert_eq!(sample_db().to_json(), text, "and the write is deterministic");

    // A version this build cannot read, junk, and a page field of the wrong type are all refused.
    assert_eq!(
        HistoryDb::from_json("{\"version\":2,\"next_page\":1,\"next_visit\":1,\"pages\":[]}").err(),
        Some(HistoryError::Version(2))
    );
    assert!(matches!(HistoryDb::from_json("not json"), Err(HistoryError::Syntax(_))));
    assert!(matches!(HistoryDb::from_json("{\"pages\":[]}"), Err(HistoryError::Syntax(_))));
    let bad_code = "{\"version\":1,\"next_page\":2,\"next_visit\":2,\"pages\":[{\"id\":1,\"url\":\"https://a.test/\",\"title\":null,\"visit_count\":1,\"typed_count\":0,\"last_visit_us\":1,\"hidden\":false,\"frecency\":0,\"visits\":[{\"id\":1,\"from\":null,\"time_us\":1,\"transition\":42,\"source\":0,\"interesting\":false}]}]}";
    assert!(matches!(HistoryDb::from_json(bad_code), Err(HistoryError::Syntax(_))));
}

/// An address a person really lands on, what history is allowed to keep from it, and what must never
/// reach the file. `keep: None` is an address the store refuses outright.
struct Case {
    url: &'static str,
    keep: Option<&'static str>,
    secrets: &'static [&'static str],
}

/// The addresses of the flows the rule was written for, taken from what the pages actually put in the bar.
const REAL_ADDRESSES: [Case; 18] = [
    // Google sign-in: the path is the flow, so everything after it goes, `continue` and the one-time tokens with it.
    Case {
        url: "https://accounts.google.com/v3/signin/identifier?continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26app%3Ddesktop%26next%3D%252F&ec=65620&hl=en&flowName=GlifWebSignIn&flowEntry=ServiceLogin&ifkv=AQDQWYt8pRk7mV2xLd9cFh3nBq6sZ&dsh=S1729684809:1729684901234567&TL=BARxyZ2&authuser=0",
        keep: Some("https://accounts.google.com/v3/signin/identifier"),
        secrets: &["ifkv", "dsh", "TL", "continue", "Glif", "65620"],
    },
    Case {
        url: "https://accounts.google.com/v3/signin/challenge/pwd?TL=AM3QGb7pLcD&continue=https%3A%2F%2Faccounts.google.com%2F&flowName=GlifWebSignIn&flowEntry=AssignEmail",
        keep: Some("https://accounts.google.com/v3/signin/challenge/pwd"),
        secrets: &["TL", "continue", "flowName"],
    },
    Case {
        url: "https://accounts.google.com/o/oauth2/auth?client_id=1234567890-abc.apps.googleusercontent.com&response_type=code&scope=openid%20email&redirect_uri=https%3A%2F%2Fapp.example%2Fcb&state=af0ifjsldkj&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM",
        keep: Some("https://accounts.google.com/o/oauth2/auth"),
        secrets: &["client_id", "state", "code_challenge", "redirect_uri"],
    },
    // The authorization-code callback: the code names itself.
    Case {
        url: "https://app.example.com/callback?code=SplxlOBeZQQYbYS6WxSbIA&state=af0ifjsldkj",
        keep: Some("https://app.example.com/callback"),
        secrets: &["code=", "state=", "Splxl"],
    },
    // GitHub's token exchange, and the same code arriving in the fragment (implicit flow).
    Case {
        url: "https://github.com/login/oauth/access_token?client_id=Iv23li1C&client_secret=EXAMPLE-fake-client-secret&code=1e637a39f4b2&redirect_uri=https%3A%2F%2Fapp.example%2Fcb",
        keep: Some("https://github.com/login/oauth/access_token"),
        secrets: &["client_secret", "EXAMPLE-fake-client", "code=", "redirect_uri"],
    },
    Case {
        url: "https://app.example.com/cb#access_token=EXAMPLE-fake-access-token-0000&scope=repo%2Cuser&token_type=bearer&state=xyz",
        keep: Some("https://app.example.com/cb"),
        secrets: &["access_token", "EXAMPLE-fake-access", "state="],
    },
    // A fragment token on a page with a harmless query: the query stays, the fragment goes.
    Case {
        url: "https://app.example.com/return?view=home#access_token=EXAMPLE-fake-token-0000&token_type=bearer",
        keep: Some("https://app.example.com/return?view=home"),
        secrets: &["access_token", "EXAMPLE-fake-token", "token_type"],
    },
    // The secret name written with a percent-encoded first letter.
    Case {
        url: "https://httpbin.org/get?%61ccess_token=EXAMPLE-fake-token-0000&limit=20",
        keep: Some("https://httpbin.org/get"),
        secrets: &["%61ccess", "EXAMPLE-fake-token", "token"],
    },
    // An API key, and a session id: both names are on the list.
    Case {
        url: "https://www.googleapis.com/language/translate/v2?key=EXAMPLE-not-a-real-key-0000000000000000&q=hello",
        keep: Some("https://www.googleapis.com/language/translate/v2"),
        secrets: &["key=", "EXAMPLE-not-a-real"],
    },
    Case { url: "https://shop.example.com/checkout?sid=7d4f8a2b1e6c9d0f&coupon=SAVE10", keep: Some("https://shop.example.com/checkout"), secrets: &["sid=", "7d4f8a2b"] },
    // `continue` and `next` holding an address that is itself redacted: that parameter alone goes.
    Case {
        url: "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fa.test%2Fp%3Fnext%3Dhttps%253A%252F%252Fcheckout.example%252Fcb%253Fcode%253Dabc123&hl=en",
        keep: Some("https://accounts.google.com/ServiceLogin?hl=en"),
        secrets: &["continue", "abc123"],
    },
    Case {
        url: "https://app.example.com/start?size=large&redirect_uri=https%3A%2F%2Fapp.example.com%2Fcb%3Fcode%3Dabc123&hl=en",
        keep: Some("https://app.example.com/start?size=large&hl=en"),
        secrets: &["redirect_uri", "abc123"],
    },
    // An identity provider's SSO endpoint: the path is the flow, SAMLRequest and RelayState go with it.
    Case {
        url: "https://idp.corp.example/sso/saml?SAMLRequest=nZLLboMwFIT3%2FhUXLzrGJG3TIlVl%2BhGprZ20kjqIEJQ4asmlcVJL37s8ArzqzOyZs6c&RelayState=https%3A%2F%2Fapp.example%2Fcb%3Fcode%3Dz&SigAlg=http%3A%2F%2Fwww.w3.org%2F2001%2F04%2Fxmldsig%23rsa-sha1",
        keep: Some("https://idp.corp.example/sso/saml"),
        secrets: &["SAMLRequest", "RelayState", "SigAlg"],
    },
    // Credentials in the authority are not a page at all: the store refuses the address and keeps nothing.
    Case {
        url: "https://admin:s3cr3tP4ss@reports.internal.example/q1/dashboard?token=TESTVALUE-not-a-credential-0002",
        keep: None,
        secrets: &["s3cr3tP4ss", "admin@", "token="],
    },
    // Addresses that stay exactly as they are: a search, a video, a search engine, a mail client's own route.
    Case {
        url: "https://www.google.com/search?q=lucinanet+browser&oq=lucinanet&hl=en&source=hp&ei=Z0AdGeJ2S&sourceid=chrome&ie=UTF-8",
        keep: Some("https://www.google.com/search?q=lucinanet+browser&oq=lucinanet&hl=en&source=hp&ei=Z0AdGeJ2S&sourceid=chrome&ie=UTF-8"),
        secrets: &[],
    },
    Case { url: "https://www.youtube.com/watch?v=dQw4w9WgXcQ&pp=ygULcHVsbCB1cA%3D%3D", keep: Some("https://www.youtube.com/watch?v=dQw4w9WgXcQ&pp=ygULcHVsbCB1cA%3D%3D"), secrets: &[] },
    Case { url: "https://duckduckgo.com/?q=oauth+token+redaction&ia=web", keep: Some("https://duckduckgo.com/?q=oauth+token+redaction&ia=web"), secrets: &[] },
    Case { url: "https://mail.google.com/mail/u/0/#inbox", keep: Some("https://mail.google.com/mail/u/0/#inbox"), secrets: &[] },
];

/// Every address in the table, through `redact_url` and through the store: what is kept, what is refused, and that
/// nothing secret reaches the file.
#[test]
fn real_addresses_are_recorded_as_the_table_says() {
    for c in REAL_ADDRESSES {
        let mut db = HistoryDb::new();
        let Some(keep) = c.keep else {
            assert!(db.record_visit(nv(c.url, at(D, 1), Transition::Typed)).is_none(), "{} must not be stored", c.url);
            assert!(db.is_empty(), "{} leaves nothing behind", c.url);
            continue;
        };
        assert_eq!(redact_url(c.url), keep, "redact_url({})", c.url);
        assert_eq!(redact_url(keep), keep, "{} records to itself", keep);
        let (pid, _) = db.record_visit(nv(c.url, at(D, 1), Transition::Typed)).expect("a stored visit");
        assert_eq!(db.page_by_id(pid).unwrap().url, keep, "the address stored for {}", c.url);
        // A later lookup by the raw address finds the same page.
        assert_eq!(db.page(c.url).map(|p| p.url.as_str()), Some(keep), "lookup by the raw address {}", c.url);
        let json = db.to_json();
        assert!(json.contains(keep), "{keep} is missing from {json}");
        for s in c.secrets {
            assert!(!json.contains(s), "{s} reached the file for {}: {json}", c.url);
        }
    }
}

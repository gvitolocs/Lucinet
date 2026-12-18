/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The critical contracts only: what a message may keep, the record round-trip, the file log's
//! append/reads, the byte-cap rollover, and the escaping of `about:errors`.

use std::path::{Path, PathBuf};

use crate::*;

/// One fixed time, so any test that prints a date prints the same one: 2024-11-12 08:26:40 UTC.
const T: u64 = 1_731_400_000_000;

/// A directory for one test's files, emptied first. Tests run in parallel, so each one names itself.
///
/// A test that litters a home directory is not tested, it is installed: writes go to
/// `LUCINANET_ERRLOG_TEST_TMP` when that is set, and otherwise under the workspace's own build
/// directory, which is already somewhere git does not look.
fn sandbox(tag: &str) -> PathBuf {
    let root = std::env::var_os("LUCINANET_ERRLOG_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/lucinanet-errlog-tests"));
    let dir = root.join(tag);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test sandbox");
    dir
}

/// A page that is really an address with a session id in it, and a script that is really a URL with a
/// version and a fragment on it: everything a test hands in is something the log has to shrink to a
/// host and a name.
fn script(message: &str) -> Event {
    Event::script(
        T,
        1,
        2,
        "https://news.example/front/story.html?session=9f33&from=share",
        "https://cdn.example/assets/js/app.min.js?v=17#inline",
        42,
        message,
    )
}

fn lines(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join(FILE_NAME))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn plant(dir: &Path, name: &str, body: &str) {
    std::fs::write(dir.join(name), body).expect("plant");
}

/// A host of three long labels and a real suffix: legal — every label under 64, the whole thing
/// under 253 — and as long as the machine-readable addresses a CDN hands out.
fn long_host(seed: char) -> String {
    [seed.to_string().repeat(60), seed.to_string().repeat(60), seed.to_string().repeat(60), "example".to_string(), "com".to_string()].join(".")
}

/// An event whose line is long: a detail near the full length, two long hosts and a full file name.
/// Lines this long are what makes the byte cap arrive inside one session, which is what a test of the
/// rollover needs.
fn long_event(session: u32, i: u32) -> Event {
    Event::script(
        T + u64::from(session) * 1_000 + u64::from(i),
        session,
        1,
        &format!("https://{}/page", long_host('a')),
        &format!("https://{}/build/{}.js", long_host('b'), "c".repeat(120)),
        7,
        &format!("{i} {}", "x".repeat(190)),
    )
}

/// One session's worth of distinct, long events: enough to pass [`MAX_BYTES`] but short of the line
/// cap, so the rollover is the only thing happening.
fn fill_session(dir: &Path, session: u32) -> u64 {
    let mut log = Log::open(dir, session).expect("open");
    let line_len = long_event(session, 0).to_line().len() as u64;
    for i in 0..(MAX_LINES - 1) {
        log.record(long_event(session, i));
    }
    line_len
}

#[test]
fn redaction_loses_what_a_log_must_not_keep_and_bounds_the_rest() {
    // A URL in a message loses its query and its fragment; credentials and e-mails go; a long run of
    // hex is an identifier and not a name.
    assert_eq!(redact_detail("TypeError: x is not a function (https://a.example/p.js?token=abc#x user@mail.com)"), "TypeError: x is not a function (https://a.example/p.js <email>)");
    assert_eq!(redact_detail("https://x.example/a#b?c"), "https://x.example/a");
    assert_eq!(
        redact_detail("cannot reach https://bob:hunter2@vault.example/invoices/9"),
        "cannot reach https://vault.example/invoices/9"
    );
    assert_eq!(redact_detail("sent to a.person@corp.example, nobody else"), "sent to <email>, nobody else");
    assert_eq!(redact_detail("no session for 00112233445566778899aabbcc"), "no session for <id>");
    // The names in a TypeError are long too, and they are the whole reason to keep the message.
    for name in ["requestAnimationFrameCallbackHandler", "HTMLDivElement", "onBeforeUnloadHandler"] {
        assert_eq!(redact_detail(name), name, "{name} is a name, not an id");
    }
    // Whitespace is normalised, and redaction reaches a fixed point: the page writes a message back
    // through the log, and a second pass must not change what the first settled on.
    assert_eq!(redact_detail("boom\r\n\ta\tis\tbroken\u{1}  badly "), "boom a is broken badly");
    for message in [
        "TypeError: x is not a function (https://a.example/p.js?token=abc#x user@mail.com)",
        "key AAACVuHlqAAAAAABJcUR1aXhjNTdnQUFBQUFBQUFBdA== rejected for a.person@corp.example",
        "cannot reach https://bob:hunter2@vault.example/invoices/9",
    ] {
        let once = redact_detail(message);
        assert_eq!(redact_detail(&once), once, "{message} does not redact to a fixed point");
        assert!(!once.contains('\n') && !once.contains('\t'));
    }
    // And a detail is cut to its bound after it is redacted, so that the cut cannot uncover a secret.
    let event = script(&format!("RangeError: {}", "x ".repeat(400)));
    assert_eq!(event.detail.chars().count(), DETAIL_MAX_CHARS);
    assert!(event.detail.starts_with("RangeError: x"));
}

#[test]
fn a_line_is_the_event_and_back() {
    let event = script("TypeError: x is not a function");
    let line = event.to_line();
    assert_eq!(line.lines().count(), 1);
    assert!(line.starts_with('{'));
    assert_eq!(Event::from_line(&line), Some(event));
    assert!(line.contains("\"kind\":\"ScriptException\""), "{line}");
    assert!(line.contains("\"page_host\":\"news.example\""), "{line}");

    // What is not a whole event with a known kind and a time is not an event at all.
    for junk in [
        "",
        "TypeError: x is not a function",
        "[1,2]",
        "{}",
        "null",
        "{\"t_ms\":1731400000000,\"session\":1,\"kind\":\"ScriptExc", // half a line, as a crash leaves it
        "{\"t_ms\":1,\"kind\":\"Watermelon\"}",                        // a kind this build does not know
        "{\"kind\":\"ScriptException\"}",                             // no time: nothing to put it on
    ] {
        assert_eq!(Event::from_line(junk), None, "{junk:?} should not read as an event");
    }
    // A field that is missing costs that field, not the line.
    let event = Event::from_line("{\"t_ms\":5,\"kind\":\"MissingApi\",\"detail\":\"Intl\"}").expect("read");
    assert_eq!((event.session, event.tab, event.line, event.count), (0, 0, 0, 1));
    assert_eq!(event.page_host, "");
    assert_eq!(event.detail, "Intl");
}

#[test]
fn a_file_log_appends_and_another_session_reads_it_back() {
    let dir = sandbox("append");
    {
        let mut log = Log::open(&dir, 1).expect("open");
        log.record(script("first"));
        log.record(script("second"));
        for _ in 0..6 {
            log.record(script("third"));
        }
        assert!(log.events().is_empty(), "a file log keeps nothing in memory");
    }
    let written = lines(&dir);
    assert_eq!(written.len(), 5, "third was written at 1, 2 and 4: {written:?}");
    assert_eq!(Event::from_line(&written[0]).expect("line").detail, "first");
    assert_eq!(Event::from_line(written.last().expect("line")).expect("line").count, 4);
    assert!(dir.join(FILE_NAME).is_file());
    assert!(!dir.join("errors.1.jsonl").exists());

    // Opening the same profile again appends rather than truncates, and the reader keeps the sessions
    // apart.
    let mut second = Log::open(&dir, 2).expect("the same profile again");
    assert_eq!(second.session(), 2);
    second.record(script("from session 2"));
    drop(second);
    let sessions = read_sessions(&dir, 5);
    let readable: Vec<u32> = sessions.iter().filter(|s| !s.events.is_empty()).map(|s| s.session).collect();
    assert!(readable.contains(&1) && readable.contains(&2), "{readable:?}");
    assert_eq!(sessions.iter().map(|s| s.events.len()).sum::<usize>(), 6);

    // A line the build cannot read costs itself alone and is counted, so that a crash mid-write is a
    // note on the page rather than a lost session.
    let kept = lines(&dir);
    plant(&dir, FILE_NAME, &format!("{}\nnot json at all\n", kept.join("\n")));
    let sessions = read_sessions(&dir, 5);
    assert_eq!(sessions.iter().map(|s| s.events.len()).sum::<usize>(), 6);
    assert_eq!(sessions.iter().map(|s| s.corrupt).sum::<usize>(), 1);
}

#[test]
fn the_file_rolls_at_its_cap_and_one_session_straddles_it() {
    let dir = sandbox("rotation");
    let line_len = fill_session(&dir, 1);
    assert!(line_len * u64::from(MAX_LINES - 1) > MAX_BYTES, "these lines cannot roll in one session: {line_len} bytes");

    let live = std::fs::metadata(dir.join(FILE_NAME)).expect("live").len();
    assert!(live <= MAX_BYTES, "the live file is {live} bytes, over the cap");
    assert!(dir.join("errors.1.jsonl").is_file(), "the rollover never came");
    assert!(!dir.join("errors.2.jsonl").exists(), "one roll is one generation");

    // The session's own lines are split across the two files, and the reader puts them back.
    let sessions = read_sessions(&dir, 5);
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].session, 1);
    assert_eq!(sessions[0].events.len(), (MAX_LINES - 1) as usize);
    assert_eq!(sessions[0].corrupt, 0);
    assert!(!sessions[0].truncated(), "the byte cap came first, as it should");

    // Every file ends on a whole line: a rollover never leaves a fragment behind.
    for name in [FILE_NAME, "errors.1.jsonl"] {
        let text = std::fs::read_to_string(dir.join(name)).expect("file");
        assert!(text.ends_with('\n'), "{name} does not end on a line");
        assert!(text.lines().all(|line| Event::from_line(line).is_some()), "{name} has an unreadable line");
    }
}

#[test]
fn the_page_escapes_what_a_page_wrote() {
    let events = vec![Event::script(
        T,
        4,
        1,
        "https://news.example/story",
        "https://cdn.example/app.js",
        3,
        "<script>alert(1)</script> & \"quotes\" <b>tag</b> in https://a.example/p.js?token=abc",
    )];
    let sessions = vec![SessionErrors { session: 4, events, corrupt: 0 }];
    let html = render_html(&sessions);
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{html}");
    assert!(html.contains("&amp; &quot;quotes&quot;"), "{html}");
    assert!(!html.to_lowercase().contains("<script>"), "a script tag reached about:errors");
    assert!(!html.contains("token=abc"), "the message's query reached the page");
    assert!(html.contains("news.example") && html.contains("app.js:3") && html.contains("cdn.example"));
    assert!(html.contains("Session 4"));
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.ends_with("</html>\n"));
    assert!(!html.contains("<script") && !html.contains("javascript:"), "the page carries a script");
}

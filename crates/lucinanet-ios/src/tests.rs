/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The eight things the C ABI promises, and the two it promises about bad arguments: nothing happens, and
//! nothing crashes. The FFI calls are exercised beside the Rust ones because the buffer ownership and the null
//! handling are the point of the layer, and neither is visible from the methods.

use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::path::Path;
use std::path::PathBuf;
use std::process;

use lucinanet_bookmarks::Bookmarks;
use lucinanet_bookmarks::MENU;

use crate::LucinaIosState;
use crate::bar_action;
use crate::ffi::*;

/// A directory of its own per test, so the ones cargo runs in parallel never read each other's files, and never
/// a leftover from a run that crashed.
fn dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("lucinanet-ios-{name}-{}", process::id()));
    let _ = std::fs::remove_dir_all(&path);
    path
}

fn c(text: &str) -> CString {
    CString::new(text).expect("text without a NUL")
}

/// A returned buffer read as text and released, which is the whole `lucinanet_ios_string_free` contract.
fn take(pointer: *mut c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the pointer came from the call under test and is freed once, below.
    let text = unsafe { CStr::from_ptr(pointer) }.to_str().map(str::to_owned).ok();
    // SAFETY: same pointer, not used again.
    unsafe { lucinanet_ios_string_free(pointer) };
    text
}

/// The `{url, title, label}` rows of an answer, as the Swift side decodes them.
fn rows(json: &str) -> Vec<(String, Option<String>)> {
    serde_json::from_str::<Vec<serde_json::Value>>(json)
        .expect("a JSON array")
        .into_iter()
        .map(|row| {
            let url = row["url"].as_str().expect("a url").to_owned();
            let title = row["title"].as_str().map(str::to_owned);
            (url, title)
        })
        .collect()
}

/// The `label` of each row, which is the words the shell shows under the address.
fn labels(json: &str) -> Vec<String> {
    serde_json::from_str::<Vec<serde_json::Value>>(json)
        .expect("a JSON array")
        .into_iter()
        .map(|row| row["label"].as_str().expect("a label").to_owned())
        .collect()
}

#[test]
fn init_gives_a_state_and_free_releases_it() {
    let home = dir("init");
    // SAFETY: a valid path; the state is freed at the end of the test and used by nothing else.
    let state = unsafe { lucinanet_ios_init(c(&home.display().to_string()).as_ptr()) };
    assert!(!state.is_null(), "a real path opens a profile");
    // SAFETY: `state` is live and single-threaded for the length of this call.
    unsafe {
        assert!(!lucinanet_ios_is_incognito(state));
        lucinanet_ios_set_incognito(state, true);
        assert!(lucinanet_ios_is_incognito(state));
        lucinanet_ios_free(state);
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn init_refuses_a_null_and_a_non_utf8_path() {
    // SAFETY: null is the documented "no path".
    assert!(unsafe { lucinanet_ios_init(std::ptr::null()) }.is_null());
    let junk = CString::new(vec![0xff, 0xfe]).expect("bytes without a NUL");
    // SAFETY: a valid C string, which happens not to be UTF-8.
    assert!(unsafe { lucinanet_ios_init(junk.as_ptr()) }.is_null());
}

#[test]
fn a_null_state_answers_the_inert_thing_everywhere() {
    let url = c("https://example.com/");
    // SAFETY: every argument is null, which each function is written to accept.
    unsafe {
        assert!(!lucinanet_ios_is_incognito(std::ptr::null()));
        assert!(lucinanet_ios_list_history_json(std::ptr::null(), 10).is_null());
        assert!(lucinanet_ios_resolve_input(std::ptr::null(), url.as_ptr()).is_null());
        assert!(lucinanet_ios_vpn_status_json(std::ptr::null()).is_null());
        lucinanet_ios_set_incognito(std::ptr::null_mut(), true);
        lucinanet_ios_record_visit(std::ptr::null_mut(), url.as_ptr(), std::ptr::null());
        lucinanet_ios_clear_history(std::ptr::null_mut());
        lucinanet_ios_free(std::ptr::null_mut());
        lucinanet_ios_string_free(std::ptr::null_mut());
    }
}

#[test]
fn a_visit_is_recorded_listed_and_cleared() {
    let home = dir("visit");
    let mut state = LucinaIosState::open(&home);
    assert!(state.record_visit("https://example.com/a", Some("First")));
    assert_eq!(rows(&state.history_json(10)), vec![("https://example.com/a".to_owned(), Some("First".to_owned()))]);
    // The title arrives twice as the page renames itself: the newest one wins, the page does not duplicate.
    assert!(state.record_visit("https://example.com/a", Some("Renamed")));
    assert_eq!(rows(&state.history_json(10)).len(), 1);
    assert_eq!(rows(&state.history_json(10))[0].1.as_deref(), Some("Renamed"));
    assert!(state.clear_history());
    assert!(rows(&state.history_json(10)).is_empty(), "the record is empty again");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_addresses_the_store_refuses_are_never_recorded() {
    let home = dir("refused");
    let mut state = LucinaIosState::open(&home);
    // `about:`, `data:` and a credential in the authority are refused by `lucinanet-historydb` itself, so the
    // core has no second list of them to fall out of step with.
    assert!(!state.record_visit("about:blank", Some("Blank")));
    assert!(!state.record_visit("data:text/html,hi", None));
    assert!(!state.record_visit("https://user:pw@example.com/", None));
    assert_eq!(state.history_json(10), "[]");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn incognito_suppresses_visits_and_leaves_the_record_alone() {
    let home = dir("incognito");
    let mut state = LucinaIosState::open(&home);
    assert!(state.record_visit("https://normal.test/", Some("Normal")));
    state.set_incognito(true);
    // Nothing is recorded, nothing is listed, and the clear button cannot reach the normal session's file.
    assert!(!state.record_visit("https://private.test/", Some("Private")));
    assert_eq!(state.history_json(10), "[]");
    assert!(!state.clear_history());
    state.set_incognito(false);
    assert_eq!(rows(&state.history_json(10)).len(), 1);
    assert_eq!(rows(&state.history_json(10))[0].0, "https://normal.test/");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn history_json_honours_the_limit() {
    let home = dir("limit");
    let mut state = LucinaIosState::open(&home);
    for url in ["https://a.test/", "https://b.test/", "https://c.test/"] {
        assert!(state.record_visit(url, None));
    }
    assert!(rows(&state.history_json(0)).is_empty(), "a limit of zero lists nothing");
    assert_eq!(rows(&state.history_json(2)).len(), 2);
    assert_eq!(rows(&state.history_json(usize::MAX)).len(), 3);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_record_survives_the_app_launching_again() {
    let home = dir("reopen");
    {
        let mut state = LucinaIosState::open(&home);
        assert!(state.record_visit("https://kept.test/page", Some("Kept")));
    }
    assert!(home.join(crate::HISTORY_FILE).is_file(), "a visit is flushed, not deferred");
    let state = LucinaIosState::open(&home);
    assert_eq!(rows(&state.history_json(10)), vec![("https://kept.test/page".to_owned(), Some("Kept".to_owned()))]);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_file_that_is_not_ours_starts_the_store_empty() {
    let home = dir("junk");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(crate::HISTORY_FILE), b"not json at all\xff".to_vec()).unwrap();
    std::fs::write(home.join(crate::BOOKMARKS_FILE), "{").unwrap();
    let state = LucinaIosState::open(&home);
    assert_eq!(state.history_json(10), "[]");
    // The bar still works: an unreadable bookmark file means no keyword engines, not no engine at all.
    assert_eq!(state.resolve("rust bindings").as_deref(), Some("https://duckduckgo.com/html/?q=rust+bindings"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn typed_text_becomes_an_address_or_a_search() {
    let home = dir("resolve");
    let state = LucinaIosState::open(&home);
    assert_eq!(state.resolve("example.com").as_deref(), Some("https://example.com/"));
    assert_eq!(state.resolve("localhost:8080/x").as_deref(), Some("http://localhost:8080/x"));
    assert_eq!(state.resolve("https://a.test/kept?a=1").as_deref(), Some("https://a.test/kept?a=1"));
    assert_eq!(state.resolve("rust bindings").as_deref(), Some("https://duckduckgo.com/html/?q=rust+bindings"));
    // A leading word that no bookmark carries as its keyword is one of the searched words. `ddg` is the shipped
    // engine's shortcut in the desktop's settings, where that engine is in the keyword table as well as the default
    // one (`address.rs` `Engines::from_settings`); here the table is `keyword_engines` — bookmarks alone — so the
    // word reaches `search` with the rest of the text rather than selecting an engine.
    assert_eq!(state.resolve("ddg lucinanet").as_deref(), Some("https://duckduckgo.com/html/?q=ddg+lucinanet"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn text_the_bar_refuses_to_act_on_gives_no_address() {
    let home = dir("refuse");
    let state = LucinaIosState::open(&home);
    assert_eq!(state.resolve(""), None);
    assert_eq!(state.resolve("   "), None);
    assert_eq!(state.resolve("javascript:alert(1)"), None);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_bookmark_keyword_searches_from_the_bar() {
    let home = dir("keyword");
    std::fs::create_dir_all(&home).unwrap();
    let mut marks = Bookmarks::new();
    let id = marks.add_bookmark(MENU, None, "Wikipedia", "https://en.wikipedia.org/w/index.php?search=%s", 1).expect("a valid url");
    marks.set_keyword(id, Some("w"), 1).expect("the menu holds the bookmark");
    std::fs::write(home.join(crate::BOOKMARKS_FILE), marks.to_json()).unwrap();

    let state = LucinaIosState::open(&home);
    assert_eq!(state.resolve("w lucina").as_deref(), Some("https://en.wikipedia.org/w/index.php?search=lucina"));
    // Without the keyword it is still a plain search, and `w` alone is the word the person wanted.
    assert_eq!(state.resolve("lucina").as_deref(), Some("https://duckduckgo.com/html/?q=lucina"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_vpn_pill_reports_a_tunnel_this_build_cannot_raise() {
    let home = dir("vpn");
    let state = LucinaIosState::open(&home);
    let status: serde_json::Value = serde_json::from_str(&state.vpn_json()).expect("a JSON object");
    assert_eq!(status["state"], "off");
    assert!(status["proxy"].is_null() && status["exit_ip"].is_null() && status["country"].is_null());
    assert!(status["detail"].is_null());
    assert_eq!(status["label"], "VPN off", "the pill's words are the core's, not the shell's");
    let _ = std::fs::remove_dir_all(&home);
}

/// The two places the shell used to make its own sentence out of a value it was handed.
#[test]
fn a_row_is_labelled_with_its_title_and_the_pill_with_the_tunnel_state() {
    let home = dir("labels");
    let mut state = LucinaIosState::open(&home);
    assert!(state.record_visit("https://labelled.test/a", Some("First")));
    assert!(state.record_visit("https://labelled.test/b", Some("")));
    let got = labels(&state.history_json(10));
    assert!(got.contains(&"First".to_owned()), "{got:?}");
    assert!(got.contains(&"https://labelled.test/b".to_owned()), "a page with no title is labelled with its address");
    assert_eq!(serde_json::from_str::<serde_json::Value>(&state.vpn_json()).expect("an object")["label"], "VPN off");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_ffi_answers_are_owned_by_the_caller_and_decode() {
    let home = dir("ffi");
    let path = c(&home.display().to_string());
    // SAFETY: a real path, used from one thread and freed at the end.
    let state = unsafe { lucinanet_ios_init(path.as_ptr()) };
    assert!(!state.is_null());
    let url = c("https://ffi.test/page");
    let title = c("FFI page");
    let typed = c("ffi words");
    // SAFETY: `state` is live; the strings outlive every call that reads them.
    unsafe {
        lucinanet_ios_record_visit(state, url.as_ptr(), title.as_ptr());
        // A null title is the "no title yet" case the shell hits on the first commit.
        let untitled = c("https://ffi.test/untitled");
        lucinanet_ios_record_visit(state, untitled.as_ptr(), std::ptr::null());
        let listed = take(lucinanet_ios_list_history_json(state, 10)).expect("an array");
        let mut got = rows(&listed);
        got.sort();
        assert_eq!(
            got,
            vec![("https://ffi.test/page".to_owned(), Some("FFI page".to_owned())), ("https://ffi.test/untitled".to_owned(), None),]
        );
        assert_eq!(take(lucinanet_ios_resolve_input(state, typed.as_ptr())).as_deref(), Some("https://duckduckgo.com/html/?q=ffi+words"));
        let pill = take(lucinanet_ios_vpn_status_json(state)).expect("an object");
        assert!(pill.contains("\"state\":\"off\""), "{pill}");
        lucinanet_ios_clear_history(state);
        assert_eq!(take(lucinanet_ios_list_history_json(state, 10)).as_deref(), Some("[]"));
        lucinanet_ios_free(state);
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// The bar's rule, which is the whole reason the shell asks: the numbers are here, so a change is a test and
/// not a line of Swift.
#[test]
fn only_a_persons_scrolling_moves_the_bar() {
    // A page that scrolls itself, or a layout that shifts the offset, leaves the bar alone.
    assert_eq!(bar_action(400.0, 300.0, false, false), 0);
    // Down hides it, up brings it back, and a point or two of jitter is neither.
    assert_eq!(bar_action(400.0, 300.0, true, false), 1);
    assert_eq!(bar_action(300.0, 400.0, true, false), -1);
    assert_eq!(bar_action(303.0, 300.0, true, false), 0);
    assert_eq!(bar_action(306.0, 300.0, true, false), 0, "six points is the slop, not a direction");
    assert_eq!(bar_action(307.0, 300.0, true, false), 1);
    // The top of the page and its last screenful bring the bar back whatever the direction.
    assert_eq!(bar_action(12.0, 0.0, true, false), -1);
    assert_eq!(bar_action(20.0, 10.0, true, true), -1);
    assert_eq!(bar_action(24.0, 20.0, true, false), 0, "the edge is 24 points, not 25");
    // A nonsense measurement is not a reason to move the bar.
    assert_eq!(bar_action(f64::NAN, 0.0, true, false), 0);
}

/// What the ABI answers for a code beside the engine's own words.
fn words(code: i32, detail: &str) -> Option<String> {
    take(unsafe { lucinanet_ios_load_error_text(code, c(detail).as_ptr()) })
}

/// The silent codes and the sentence for the rest, through the ABI the shell calls.
#[test]
fn a_replaced_load_is_silent_and_a_broken_one_has_words() {
    // A load replaced by another: the shell shows nothing, and this is the pair the desktop argues about.
    assert_eq!(words(-999, "cancelled"), None);
    assert_eq!(words(102, "interrupted"), None);
    // A code with a sentence of its own, which is what a phone needs instead of the domain text.
    assert_eq!(words(-1009, "(NSURLErrorDomain error -1009.)").as_deref(), Some("The device is offline."));
    assert_eq!(words(-1200, "").as_deref(), Some("The connection to that address is not secure."));
    // Anything else keeps the engine's own words, trimmed.
    assert_eq!(words(-1, "  too slow  ").as_deref(), Some("The page did not load: too slow"));
    // No words to show, and an argument the shell cannot give: nothing said, nothing crashed.
    let junk = CString::new(vec![0xff]).expect("bytes without a NUL");
    assert_eq!(words(-1, "   "), None);
    assert_eq!(take(unsafe { lucinanet_ios_load_error_text(-1, std::ptr::null()) }), None);
    assert_eq!(take(unsafe { lucinanet_ios_load_error_text(-1, junk.as_ptr()) }), None);
}

/// The header's contract, checked against the file Swift actually includes: every name it declares exists.
#[test]
fn the_header_and_the_abi_agree_on_every_name() {
    let header = Path::new(env!("CARGO_MANIFEST_DIR")).join("include/lucinanet_ios.h");
    let text = std::fs::read_to_string(&header).expect("the shipped header is next to the crate");
    for name in [
        "lucinanet_ios_init",
        "lucinanet_ios_free",
        "lucinanet_ios_set_incognito",
        "lucinanet_ios_is_incognito",
        "lucinanet_ios_record_visit",
        "lucinanet_ios_list_history_json",
        "lucinanet_ios_clear_history",
        "lucinanet_ios_resolve_input",
        "lucinanet_ios_string_free",
        "lucinanet_ios_vpn_status_json",
        "lucinanet_ios_bar_action",
        "lucinanet_ios_load_error_text",
    ] {
        assert!(text.contains(&format!("{name}(")), "{name} is missing from {}", header.display());
    }
}

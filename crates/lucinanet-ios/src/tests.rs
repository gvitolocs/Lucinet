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

#[test]
fn the_ffi_answers_are_owned_by_the_caller_and_decode() {
    // The arguments the ABI must survive: no path at all, and a path that is not UTF-8.
    // SAFETY: null is the documented "no path".
    assert!(unsafe { lucinanet_ios_init(std::ptr::null()) }.is_null());
    let junk = CString::new(vec![0xff, 0xfe]).expect("bytes without a NUL");
    // SAFETY: a valid C string, which happens not to be UTF-8.
    assert!(unsafe { lucinanet_ios_init(junk.as_ptr()) }.is_null());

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
        assert!(!lucinanet_ios_is_incognito(state));
        lucinanet_ios_set_incognito(state, true);
        assert!(lucinanet_ios_is_incognito(state));
        lucinanet_ios_set_incognito(state, false);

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
        assert_eq!(take(lucinanet_ios_resolve_input(state, typed.as_ptr())).as_deref(), Some("https://duckduckgo.com/?q=ffi+words&kae=d"));
        let pill = take(lucinanet_ios_vpn_status_json(state)).expect("an object");
        assert!(pill.contains("\"state\":\"off\""), "{pill}");
        lucinanet_ios_clear_history(state);
        assert_eq!(take(lucinanet_ios_list_history_json(state, 10)).as_deref(), Some("[]"));
        lucinanet_ios_free(state);
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// A null state must answer the inert thing everywhere rather than fault: the shell passes one before
/// the profile is open, and after it is closed.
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
fn a_visit_is_recorded_listed_and_survives_a_relaunch() {
    let home = dir("visit");
    {
        let mut state = LucinaIosState::open(&home);
        assert!(state.record_visit("https://example.com/a", Some("First")));
        assert_eq!(rows(&state.history_json(10)), vec![("https://example.com/a".to_owned(), Some("First".to_owned()))]);
        // The title arrives twice as the page renames itself: the newest one wins, the page does not duplicate.
        assert!(state.record_visit("https://example.com/a", Some("Renamed")));
        assert_eq!(rows(&state.history_json(10)).len(), 1);
        assert_eq!(rows(&state.history_json(10))[0].1.as_deref(), Some("Renamed"));
        // A limit of zero lists nothing, and one past the end lists all of it.
        assert!(rows(&state.history_json(0)).is_empty(), "a limit of zero lists nothing");
        assert_eq!(rows(&state.history_json(usize::MAX)).len(), 1);
    }
    assert!(home.join(crate::HISTORY_FILE).is_file(), "a visit is flushed, not deferred");
    let state = LucinaIosState::open(&home);
    assert_eq!(rows(&state.history_json(10)), vec![("https://example.com/a".to_owned(), Some("Renamed".to_owned()))]);
    assert!(state.clear_history());
    assert!(rows(&state.history_json(10)).is_empty(), "the record is empty again");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn incognito_suppresses_visits_and_refused_addresses_are_never_recorded() {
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

    // `about:`, `data:` and a credential in the authority are refused by `lucinanet-historydb` itself, so the
    // core has no second list of them to fall out of step with.
    assert!(!state.record_visit("about:blank", Some("Blank")));
    assert!(!state.record_visit("data:text/html,hi", None));
    assert!(!state.record_visit("https://user:pw@example.com/", None));
    assert_eq!(rows(&state.history_json(10)).len(), 1, "only the normal-session visit is on file");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn typed_text_becomes_an_address_or_a_search() {
    let home = dir("resolve");
    let state = LucinaIosState::open(&home);
    assert_eq!(state.resolve("example.com").as_deref(), Some("https://example.com/"));
    assert_eq!(state.resolve("localhost:8080/x").as_deref(), Some("http://localhost:8080/x"));
    assert_eq!(state.resolve("https://a.test/kept?a=1").as_deref(), Some("https://a.test/kept?a=1"));
    assert_eq!(state.resolve("rust bindings").as_deref(), Some("https://duckduckgo.com/?q=rust+bindings&kae=d"));
    // A leading word that no bookmark carries as its keyword is one of the searched words.
    assert_eq!(state.resolve("ddg lucinanet").as_deref(), Some("https://duckduckgo.com/?q=ddg+lucinanet&kae=d"));
    // What the bar must refuse to act on: nothing typed, and a script URL.
    assert_eq!(state.resolve(""), None);
    assert_eq!(state.resolve("   "), None);
    assert_eq!(state.resolve("javascript:alert(1)"), None);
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
    assert_eq!(bar_action(306.0, 300.0, true, false), 0, "six points is the slop, not a direction");
    assert_eq!(bar_action(307.0, 300.0, true, false), 1);
    // The top of the page and its last screenful bring the bar back whatever the direction.
    assert_eq!(bar_action(12.0, 0.0, true, false), -1);
    assert_eq!(bar_action(24.0, 20.0, true, false), 0, "the edge is 24 points, not 25");
    // A nonsense measurement is not a reason to move the bar.
    assert_eq!(bar_action(f64::NAN, 0.0, true, false), 0);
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

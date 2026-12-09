/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The C ABI the Swift shell calls, and the only module here holding `unsafe`.
//!
//! `include/lucinanet_ios.h` is the contract the other side compiles against; the names, the argument types and
//! the ownership rules below are that file's, so the two change together.
//!
//! Every function is total: a null state, a null or non-UTF-8 string, a `size_t` too big for the record. The
//! answer to a bad argument is the one the caller can act on — null, false, nothing done — never a crash,
//! because a `nil` in Swift is ordinary and an abort on an iPhone is a bug report nobody can read. Where the
//! call runs store code it also runs inside [`guard_or`], so a panic on an out-of-memory `String` comes back as a
//! null pointer instead of unwinding into a Swift frame stack, which `extern "C"` would turn into `SIGABRT`.

use std::ffi::CStr;
use std::ffi::CString;
use std::ffi::c_char;
use std::panic::AssertUnwindSafe;
use std::panic::catch_unwind;
use std::path::Path;
use std::ptr;

use crate::LucinaIosState;

/// Run store code where Swift cannot be unwound into, and answer `inert` if it panicked — the same null
/// pointer or `false` these functions answer for an argument they cannot use, so a failure is one behaviour
/// and not two. A raw pointer is not `Default`, which is why the inert value is written at each call.
fn guard_or<T, F: FnOnce() -> T>(inert: T, f: F) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => value,
        Err(_) => inert,
    }
}

/// The bytes of a C string as Rust text: `None` for null and for bytes that are not UTF-8.
///
/// # Safety
/// `p` is null or points at a NUL-terminated string that stays allocated for the duration of the call.
unsafe fn as_str<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the contract above is what every `lucinanet_ios_*` argument is, by definition of a C string.
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

/// Shared state, as the read-only calls need it.
///
/// # Safety
/// `p` is null or a live `lucinanet_ios_init` result that has not been passed to `lucinanet_ios_free`, and no
/// other borrow of it is held.
unsafe fn as_state<'a>(p: *const LucinaIosState) -> Option<&'a LucinaIosState> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the contract above; `*const` and `*mut` are the same thing to the ABI, and the caller never
    // hands a pointer it does not own.
    unsafe { Some(&*p) }
}

/// The state, for the calls that change it.
///
/// # Safety
/// As [`as_state`], and no other borrow — mutable or shared — is live at the same time.
unsafe fn as_state_mut<'a>(p: *mut LucinaIosState) -> Option<&'a mut LucinaIosState> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the contract above.
    unsafe { Some(&mut *p) }
}

/// Text handed to C as an owned buffer, released by `lucinanet_ios_string_free`. An interior NUL — which none
/// of these answers can have, since every one of them came from a C string or from JSON — gives null.
fn into_raw(text: String) -> *mut c_char {
    CString::new(text).map(CString::into_raw).unwrap_or(ptr::null_mut())
}

/// `NULL` for a null or non-UTF-8 `data_dir_utf8`, and for a state that could not be built.
///
/// # Safety
/// `data_dir_utf8` is null or a NUL-terminated UTF-8 path. The result is owned by the caller and released by
/// `lucinanet_ios_free`; all calls on it are from one thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_init(data_dir_utf8: *const c_char) -> *mut LucinaIosState {
    let Some(dir) = (unsafe { as_str(data_dir_utf8) }) else {
        return ptr::null_mut();
    };
    guard_or(ptr::null_mut(), || Box::into_raw(Box::new(LucinaIosState::open(Path::new(dir)))))
}

/// Release a state, and the history and bookmarks it holds. `NULL` is accepted, so a Swift
/// `deinit` of an object that never initialised is harmless.
///
/// # Safety
/// `state` is null or a `lucinanet_ios_init` result that has not been freed already and is not used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_free(state: *mut LucinaIosState) {
    if state.is_null() {
        return;
    }
    // SAFETY: the contract above; the pointer is not used again after this call by construction.
    guard_or((), || drop(unsafe { Box::from_raw(state) }));
}

/// The switch. Ignored for a null state.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result, unused by anyone else for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_set_incognito(state: *mut LucinaIosState, on: bool) {
    // SAFETY: the contract above.
    guard_or((), || {
        if let Some(state) = unsafe { as_state_mut(state) } {
            state.set_incognito(on);
        }
    });
}

/// `false` for a null state, which is the same answer as a normal window.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_is_incognito(state: *const LucinaIosState) -> bool {
    // SAFETY: the contract above; a bool field read panics under no circumstance, so no `guard_or`.
    unsafe { as_state(state) }.is_some_and(|state| state.is_incognito())
}

/// A visit. Nothing happens for a null state, a null or non-UTF-8 `url`, or while Incognito is on; an empty or
/// null `title` records the page without one.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result, unused by anyone else during the call; `url` and
/// `title` are null or NUL-terminated strings alive for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_record_visit(state: *mut LucinaIosState, url: *const c_char, title: *const c_char) {
    // SAFETY: the contracts above.
    guard_or((), || {
        let (Some(state), Some(url)) = (unsafe { as_state_mut(state) }, unsafe { as_str(url) }) else {
            return;
        };
        state.record_visit(url, unsafe { as_str(title) });
    });
}

/// The record as a JSON array of `{"url", "title"}` objects, at most `limit` of them, newest first; `NULL` for
/// a null state. Owned by the caller: release it with `lucinanet_ios_string_free`.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_list_history_json(state: *const LucinaIosState, limit: usize) -> *mut c_char {
    // SAFETY: the contract above.
    guard_or(ptr::null_mut(), || match unsafe { as_state(state) } {
        Some(state) => into_raw(state.history_json(limit)),
        None => ptr::null_mut(),
    })
}

/// The record emptied, file included. No-op while Incognito is on, and no-op for a null state.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result, unused by anyone else during the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_clear_history(state: *mut LucinaIosState) {
    // SAFETY: the contract above.
    guard_or((), || {
        if let Some(state) = unsafe { as_state_mut(state) } {
            state.clear_history();
        }
    });
}

/// The address `input` turns into, or `NULL` when the bar would not act on it (blank, `javascript:`, a search
/// with no usable engine). Owned by the caller: release it with `lucinanet_ios_string_free`.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result; `input` is null or a NUL-terminated string alive for
/// the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_resolve_input(state: *const LucinaIosState, input: *const c_char) -> *mut c_char {
    // SAFETY: the contracts above.
    guard_or(ptr::null_mut(), || match (unsafe { as_state(state) }, unsafe { as_str(input) }) {
        (Some(state), Some(input)) => state.resolve(input).map(into_raw).unwrap_or(ptr::null_mut()),
        _ => ptr::null_mut(),
    })
}

/// The tunnel's state as a JSON object (`{"state", "proxy", "exit_ip", "country", "detail"}`), for the pill.
/// `NULL` for a null state. Owned by the caller: release it with `lucinanet_ios_string_free`.
///
/// # Safety
/// `state` is null or a live `lucinanet_ios_init` result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_vpn_status_json(state: *const LucinaIosState) -> *mut c_char {
    // SAFETY: the contract above.
    guard_or(ptr::null_mut(), || match unsafe { as_state(state) } {
        Some(state) => into_raw(state.vpn_json()),
        None => ptr::null_mut(),
    })
}

/// What scrolling the page does to the bottom bar: `1` hides it, `-1` brings it back, `0` leaves it alone.
/// It takes no state because the rule reads the scroll alone, and it answers for a NaN the way it answers
/// for a page that has not moved: `0`.
#[unsafe(no_mangle)]
pub extern "C" fn lucinanet_ios_bar_action(y: f64, last: f64, by_hand: bool, at_end: bool) -> i8 {
    crate::bar_action(y, last, by_hand, at_end)
}

/// The words a load that did not arrive is worth showing, or `NULL` when nothing is to be said — a navigation
/// that was replaced rather than broken, and a reason with no words in it. Owned by the caller: release it with
/// `lucinanet_ios_string_free`. `NULL` for a null or non-UTF-8 `detail`.
///
/// # Safety
/// `detail` is null or a NUL-terminated string alive for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_load_error_text(code: i32, detail: *const c_char) -> *mut c_char {
    // SAFETY: the contract above; the answer is a `String` built from it, and nothing outlives the call.
    let Some(detail) = (unsafe { as_str(detail) }) else {
        return ptr::null_mut();
    };
    guard_or(ptr::null_mut(), || crate::load_error_text(code, detail).map(into_raw).unwrap_or(ptr::null_mut()))
}

/// Release a string one of the calls above returned. `NULL` is accepted. Handing it anything else, or handing
/// it the same pointer twice, is the caller's error and the caller's crash.
///
/// # Safety
/// `s` is null or a pointer returned by a `lucinanet_ios_*` call and not yet freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lucinanet_ios_string_free(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    // SAFETY: the contract above.
    guard_or((), || drop(unsafe { CString::from_raw(s) }));
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! What the first probe of a resource writes in the log (open issue 6, LOG-ISSUES #34: "media probe fails").
//!
//! `player::open` reads the byte source twice: once for `lucina_video`'s demuxers, once for symphonia's. A page that plays through a
//! MediaSource never fills that source, and `mse_attach` closes it on purpose — so the probe was asked about a stream that stops under
//! it, and both readers answer that with a format they have no reader for. Symphonia in particular logs `probe reached EOF` and then
//! fails with `core (probe): no suitable format reader found`. That is the triplet the Mac logs carry 19 times, from Twitch and xnxx,
//! while those players were in fact playing.
//!
//! A probe that stops because its source was taken away is not a finding about the format. A probe of a container we truly cannot read
//! is, and must stay in the log: so these tests check both halves.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use lucinanet_media::player::{LucinaPlayer, Options};
use servo_base::generic_channel::GenericCallback;
use servo_media_player::{Player, PlayerEvent, StreamType};

/// The whole process logs into this one capture, and `log::set_boxed_logger` can be done only once, so the tests here take turns: no
/// test may see, or clear, what a player another one started is still writing.
static CAPTURED: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();
static TURNSTILE: OnceLock<Mutex<()>> = OnceLock::new();

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        CAPTURED.get_or_init(Default::default).lock().unwrap().push(format!("{}: {}", record.target(), record.args()));
    }
    fn flush(&self) {}
}

/// Takes this test's turn, installs the capture and hands back an empty log. Keep the guard until the test is over.
fn capture() -> (std::sync::MutexGuard<'static, ()>, Arc<Mutex<Vec<String>>>) {
    let turn = TURNSTILE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let _ = log::set_boxed_logger(Box::new(Capture));
    log::set_max_level(log::LevelFilter::Trace);
    let lines = CAPTURED.get_or_init(Default::default).clone();
    lines.lock().unwrap().clear();
    (turn, lines)
}

fn said(lines: &Mutex<Vec<String>>, what: &str) -> bool {
    lines.lock().unwrap().iter().any(|l| l.contains(what))
}

/// Waits for `what`, so a test that then checks the absence of something else has waited for the player to write at all.
fn until_said(lines: &Mutex<Vec<String>>, what: &str, within: Duration) -> bool {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if said(lines, what) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    said(lines, what)
}

fn player(events: Sender<PlayerEvent>) -> LucinaPlayer {
    let callback = GenericCallback::new(move |e: Result<PlayerEvent, _>| {
        let _ = events.send(e.unwrap());
    })
    .expect("a channel for the player's events");
    LucinaPlayer::new(0, StreamType::Seekable, callback, None, Options { dump_yuv: None })
}

/// An MSE `<video>`: script attaches a MediaSource while the player is still waiting for the first byte of a `blob:` that ever pushes
/// nothing. The attach closes the byte source, which is how `Presenter::run` learns to take the media from the MediaSource instead.
#[test]
#[cfg(feature = "mse")]
fn a_media_source_attached_while_the_probe_waits_writes_no_probe_failure() {
    let (_turn, lines) = capture();
    let (tx, rx) = mpsc::channel();
    let p = player(tx);

    // The probe is running: `open` is parked in its read of the byte source, and `source.start()` is what asked for the first byte.
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(PlayerEvent::NeedData)), "the player never started its probe");

    p.mse_attach().expect("this backend has Media Source Extensions");
    // The waiting read wakes with the closed source, and `open` stops there. Two more probe calls would have been symphonia's and
    // `lucina_video`'s complaints; neither belongs in the log now.
    for phrase in ["no pictures", "no sound", "no suitable format reader", "probe reached EOF"] {
        assert!(!said(&lines, phrase), "an MSE attach was reported as a probe failure ({phrase})");
    }
    let events: Vec<PlayerEvent> = rx.try_iter().filter_map(Result::ok).collect();
    assert!(!events.iter().any(|e| matches!(e, PlayerEvent::Error(_))), "script was given no failure: {events:?}");

    // The player goes away, which is the other thing that closes the source from under a probe, and must stay quiet the same way.
    // Long enough that the parked read wakes (it waits at most 500 ms) and both probes would have written their lines.
    drop(p);
    std::thread::sleep(Duration::from_millis(900));
    let logged: Vec<String> = lines.lock().unwrap().clone();
    for phrase in ["no pictures", "no sound", "no suitable format reader", "probe reached EOF"] {
        assert!(!logged.iter().any(|l| l.contains(phrase)), "late in the log, after the attach: {phrase}; the log said {logged:?}");
    }
}

/// The other half, which must keep happening: a resource we have no reader for is named, so the quiet above cannot hide a real one.
/// This is what a page that points `src` straight at an HLS playlist gives us — text, and neither `lucina_video::demux` nor symphonia
/// reads a playlist, or the MPEG-TS segments it lists either (`canPlayType` already answers `No` for both).
#[test]
fn a_container_with_no_reader_is_still_reported() {
    let (_turn, lines) = capture();
    let (tx, rx) = mpsc::channel();
    let p = player(tx);
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(PlayerEvent::NeedData)), "the player never started its probe");

    let playlist = b"#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.000,\nclip.ts\n#EXT-X-ENDLIST\n";
    p.set_seekable(true).unwrap();
    p.set_input_size(playlist.len() as u64).unwrap();
    p.push_data(playlist.to_vec()).unwrap();
    p.end_of_stream().unwrap();

    let error = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(PlayerEvent::Error(e)) => e,
        other => panic!("the playlist was not refused: {other:?}"),
    };
    assert!(error.contains("not a file this can play"), "{error}");
    assert!(
        until_said(&lines, "no pictures: not a video file this player knows", Duration::from_millis(500)),
        "the demuxer did not name the container it has no reader for",
    );
    let logged = lines.lock().unwrap().clone();
    assert!(
        logged.iter().any(|l| l.contains("no sound: not a format this plays")),
        "symphonia's refusal did not reach the log either; the log said {logged:?}"
    );
    // The phrase this whole issue is about, here where it belongs: a stream that really ends under the probe is a format with no
    // reader, and saying so is correct. Only a stream that was taken away is not.
    assert!(
        logged.iter().any(|l| l.contains("probe reached EOF")) && logged.iter().any(|l| l.contains("no suitable format reader")),
        "the refusal did not say why; the log said {logged:?}"
    );
}

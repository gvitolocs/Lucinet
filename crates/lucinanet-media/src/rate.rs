/* This Source Code Form is subject to the terms of the Mozilla Plan
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The interval a playing video presents its pictures at, for the frame pacer.
//!
//! `lucinanet-servo`'s pacer times a frame from what the last one cost (`rules/pacing.rs`), so a page that carries a
//! 30 fps stream and its own animation asks for sixty frames a second and the window is painted sixty times: every
//! frame past the stream's own shows a picture that was never there. A presenter publishes the interval its pictures
//! come at, and the pacer never starts a frame sooner than that (`REPORT-CPU.md`, CPU #4).
//!
//! A player stops publishing when it stops showing pictures, and an entry that has not been published to in
//! [`FRESH_US`] no longer counts: paused, ended, closed and starved players all release the pacer by themselves,
//! with nothing to remember to un-do.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// How long a published interval counts for: past a 60 fps frame many times over, and short enough that a pause or a
/// stalled stream hands the pacer back to the page a quarter of a second later.
const FRESH_US: u64 = 250_000;

/// The clock of the entries: microseconds since the first one was published.
fn now_us() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_micros() as u64
}

/// What each player last presented, by player id: `(microseconds between pictures, when it last said so)`.
#[derive(Default)]
struct Rates {
    held: BTreeMap<usize, (u64, u64)>,
}

impl Rates {
    /// Player `id` presents a picture every `interval_us`. An interval that is not a video frame rate is forgotten
    /// instead: a player that has lost its timing must release the pacer, not hold it open.
    fn publish(&mut self, id: usize, interval_us: u64, now: u64) {
        if interval_us == 0 {
            self.held.remove(&id);
            return;
        }
        self.held.insert(id, (interval_us, now));
    }

    fn forget(&mut self, id: usize) {
        self.held.remove(&id);
    }

    /// The frame rate the pacer must keep to: the shortest interval among the players that published within
    /// [`FRESH_US`], and 0 when none did. The stale ones go with it, so a session that opened and closed a hundred
    /// streams keeps no trace of them.
    fn shortest(&mut self, now: u64) -> u64 {
        self.held
            .retain(|_, (_, at)| now.saturating_sub(*at) < FRESH_US);
        self.held.values().map(|(us, _)| *us).min().unwrap_or(0)
    }
}

fn rates() -> &'static Mutex<Rates> {
    static R: OnceLock<Mutex<Rates>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Rates::default()))
}

/// Player `id` is presenting a picture every `interval_us` microseconds.
pub fn publish(id: usize, interval_us: u64) {
    rates()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .publish(id, interval_us, now_us());
}

/// Player `id` presents nothing more.
pub fn forget(id: usize) {
    rates().lock().unwrap_or_else(|e| e.into_inner()).forget(id);
}

/// The shortest interval any player published recently, in microseconds; 0 for a page with no video playing.
pub fn fastest_us() -> u64 {
    rates()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shortest(now_us())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(entries: &[(usize, u64, u64)]) -> Rates {
        Rates {
            held: entries
                .iter()
                .map(|(id, us, at)| (*id, (*us, *at)))
                .collect(),
        }
    }

    /// The pacer keeps to the fastest video: the shortest interval any live player published, and a new interval from the
    /// same player replaces its own, so a seek to a faster rendition moves the floor rather than leaving the first guess.
    /// Publishing nothing forgets the player, and forgetting one that never published is not an error.
    #[test]
    fn the_pacer_keeps_to_the_fastest_video_and_a_new_interval_replaces_the_own() {
        let mut r = held(&[(1, 40_000, 1000), (2, 33_333, 1000), (3, 16_666, 1000)]);
        assert_eq!(r.shortest(2000), 16_666);
        // One player alone: its own interval.
        let mut one = held(&[(7, 33_333, 0)]);
        assert_eq!(one.shortest(1000), 33_333);

        let mut r = Rates::default();
        r.publish(4, 41_666, 0);
        assert_eq!(r.shortest(10), 41_666);
        // A seek to a faster rendition of the same stream: the floor follows the pictures, not the first guess.
        r.publish(4, 16_666, 20);
        assert_eq!(r.shortest(30), 16_666);
        assert_eq!(r.held.len(), 1);

        let mut r = Rates::default();
        r.publish(4, 33_333, 0);
        r.publish(4, 0, 10);
        assert_eq!(r.shortest(20), 0);
        r.publish(5, 33_333, 30);
        r.forget(5);
        assert_eq!(r.shortest(40), 0);
        assert!(r.held.is_empty());
        // Forgetting a player that never published is not an error.
        r.forget(9);
    }

    /// A player that stopped publishing releases the pacer: once its last picture is `FRESH_US` old the page is the pacer's
    /// business again, and the entry goes rather than accumulating over a long session. One player going stale leaves the
    /// others alone, and a clock that went backwards cannot underflow an age away and count a stale entry forever.
    #[test]
    fn a_player_that_stopped_publishing_releases_the_pacer() {
        let mut r = held(&[(1, 33_333, 0)]);
        assert_eq!(r.shortest(FRESH_US - 1), 33_333);
        // The last picture was `FRESH_US` ago: paused, ended or gone, and the page is the pacer's business again.
        assert_eq!(r.shortest(FRESH_US), 0);
        assert_eq!(r.shortest(FRESH_US * 4), 0);
        // And it is not merely ignored: the entry goes, so nothing accumulates over a long session.
        assert!(r.held.is_empty());

        let mut r = held(&[(1, 33_333, 0), (2, 20_000, FRESH_US - 1)]);
        assert_eq!(r.shortest(FRESH_US), 20_000);
        assert_eq!(r.held.keys().copied().collect::<Vec<_>>(), vec![2]);

        let mut r = held(&[(1, 33_333, 5000)]);
        assert_eq!(r.shortest(4000), 33_333);
    }
}

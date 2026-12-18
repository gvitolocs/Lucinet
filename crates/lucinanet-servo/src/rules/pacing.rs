/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// Frame pacing in whole microseconds, as the Servo patch's `Pacing` computes it (crates/lucinanet-servo/src/soft.rs).
// Verus checks this very file (scripts/verify-shipped.sh): the `//@` lines hold the proof, and the shipped file
// is this one with the lines removed.
//
// A run is a series of close-together frames (an animation), not a navigation's few frames. The first
// `UNPACED_FRAMES` frames of a run start at once, and after that a frame starts one interval after the last start, the
// interval being `next_frame_us`: `FASTEST_FRAME_US` while input is recent, else at least twice the last paint.
//
// Proved: the run resets to (no wait, run 0) once the frames are farther apart than `RUN_GAP_US`; the first
// `UNPACED_FRAMES` frames of a run never wait; a paced frame never waits longer than the interval and starts exactly
// one interval after the last start; `next_frame_us` is exactly `spec_next_frame_us` — at least `FASTEST_FRAME_US`,
// exactly it while input is recent, at least twice the last paint otherwise, and `u64::MAX` for a paint over 2^63 us;
// `video_frame_us` is exactly `FASTEST_FRAME_US` while input is recent whatever the video, and otherwise exactly the
// larger of `next_frame_us` and the video's floor — so at least the floor, at least twice the last paint, and saturated
// the same way — while `video_floor_us` is the video's interval up to `MAX_VIDEO_FLOOR_US`, that bound for a slower
// stream and 0 only for no video; `input_recent` is false
// when there was no input and cannot overflow for any u64; a new run is `run + 1` saturating, and 0 on reset.

/// Frames this close together count as one run: an animation, not a navigation's few frames.
pub const RUN_GAP_US: u64 = 100000;
/// The first frames of a run start at once; pacing begins after them. A navigation paints two or three
/// frames (the old page's last, the loading state, the new page), and pacing them put the new page's first
/// paint one or two 16 ms slots late on Juno (2026-11-05).
pub const UNPACED_FRAMES: u32 = 3;

/// Animations wait this long after input, so that scrolling paints only what it moved.
pub const INPUT_HOLD_MS: u64 = 300;
/// Frames never come closer together than this, and never slower while input is recent.
pub const FASTEST_FRAME_US: u64 = 16000;
/// The slowest a video's frame interval is allowed to hold the pacer: 25 frames a second. A slower stream — a
/// slideshow, a player that published one long gap between pictures — counts as this bound rather than as no
/// video at all, so no stream can hold the page below 25 fps.
pub const MAX_VIDEO_FLOOR_US: u64 = 40000;

/// The larger of two microsecond counts, as a spec value. Verus reads a `spec fn` in spec mode, where
/// `core::cmp::Ord::max` is an exec call it refuses, and this is the same value — the form the other proved files in
/// this tree use for a maximum (`lucinanet-media`'s `rules/buffered.rs`).
//@ pub open spec fn spec_max_u64(x: u64, y: u64) -> u64 {
//@     if x > y { x } else { y }
//@ }

/// [`next_frame_us`] as a spec value: its body's two arms, with the maximum spelled out for spec mode, so that the
/// equality below is an unfolding rather than a lemma. `video_frame_us` states the interval it returns against this,
/// which is what makes the rule exact rather than a bound: a frame's interval is the larger of the page's own and the
/// video's, and not merely at least the video's.
//@ pub open spec fn spec_next_frame_us(input_recent: bool, last_paint_us: u64) -> u64 {
//@     if input_recent { FASTEST_FRAME_US } else { spec_max_u64(FASTEST_FRAME_US, last_paint_us.saturating_mul(2)) }
//@ }

/// How the next frame comes, in microseconds: `FASTEST_FRAME_US` while input is recent, else at least twice the last
/// paint, so at most half the time goes to painting and the timer starts with the paint.
pub fn next_frame_us(input_recent: bool, last_paint_us: u64) -> u64 //@ret
//@ ensures ret == spec_next_frame_us(input_recent, last_paint_us),
//@     ret >= FASTEST_FRAME_US,
//@     input_recent ==> ret == FASTEST_FRAME_US,
//@     !input_recent && last_paint_us <= u64::MAX / 2 ==> ret >= 2 * last_paint_us,
//@     !input_recent && last_paint_us > u64::MAX / 2 ==> ret == u64::MAX,
{
    if input_recent {
        FASTEST_FRAME_US
    } else {
        FASTEST_FRAME_US.max(last_paint_us.saturating_mul(2))
    }
}

/// What a video's frame interval is worth as a floor: itself when the pacer can keep to it, [`MAX_VIDEO_FLOOR_US`]
/// when the stream is slower than that, and nothing only when there is no video.
//@ pub open spec fn spec_video_floor_us(video_us: u64) -> u64 {
//@     if video_us == 0 { 0 } else if video_us > MAX_VIDEO_FLOOR_US { MAX_VIDEO_FLOOR_US } else { video_us }
//@ }

pub fn video_floor_us(video_us: u64) -> u64 //@ret
//@ ensures ret == spec_video_floor_us(video_us),
//@     video_us == 0 ==> ret == 0,
//@     video_us != 0 && video_us <= MAX_VIDEO_FLOOR_US ==> ret == video_us,
//@     video_us > MAX_VIDEO_FLOOR_US ==> ret == MAX_VIDEO_FLOOR_US,
//@     ret <= MAX_VIDEO_FLOOR_US,
{
    if video_us == 0 {
        0
    } else if video_us > MAX_VIDEO_FLOOR_US {
        MAX_VIDEO_FLOOR_US
    } else {
        video_us
    }
}

/// The interval to the next frame with a playing video's pictures under it: exactly the larger of [`next_frame_us`]
/// and [`video_floor_us`]. `video_us` is the interval the fastest player on the page presents at, 0 for no video.
/// Input keeps the fast path: while it is recent the frames come at `FASTEST_FRAME_US` whatever the stream's rate
/// is, because a scroll or a keystroke is answered by the page, not by the video. The interval is all this sets:
/// nothing here aligns a frame to a picture, so a frame can just as well start before the stream's next one is out
/// as after it.
pub fn video_frame_us(input_recent: bool, last_paint_us: u64, video_us: u64) -> u64 //@ret
//@ ensures input_recent ==> ret == FASTEST_FRAME_US,
//@     !input_recent ==> ret == spec_max_u64(spec_next_frame_us(input_recent, last_paint_us), spec_video_floor_us(video_us)),
//@     !input_recent ==> spec_video_floor_us(video_us) <= ret,
//@     ret >= FASTEST_FRAME_US,
//@     video_us == 0 && !input_recent && last_paint_us <= u64::MAX / 2 ==> ret >= 2 * last_paint_us,
//@     !input_recent && last_paint_us > u64::MAX / 2 ==> ret == u64::MAX,
{
    if input_recent {
        FASTEST_FRAME_US
    } else {
        let base = next_frame_us(false, last_paint_us);
        let floor = video_floor_us(video_us);
        if floor > base {
            floor
        } else {
            base
        }
    }
}

/// Whether input is recent. `last_input_ms` is the milliseconds since `epoch` of the last input, plus one, so zero
/// means no input yet; `now_ms` is the milliseconds since `epoch` now. The test cannot wrap for any u64: input is
/// recent only while `now_ms` is within `INPUT_HOLD_MS` of the stored timestamp.
pub fn input_recent(now_ms: u64, last_input_ms: u64) -> bool //@ret
//@ ensures ret == (last_input_ms != 0 && last_input_ms <= now_ms.saturating_add(1)
//@     && last_input_ms >= now_ms.saturating_sub((INPUT_HOLD_MS - 2) as u64)),
//@     last_input_ms == 0 ==> !ret,
{
    // `now + 1 - last < INPUT_HOLD_MS` with no subtraction that could underflow: `last >= now + 1 - INPUT_HOLD_MS`.
    last_input_ms != 0
        && last_input_ms <= now_ms.saturating_add(1)
        && last_input_ms >= now_ms.saturating_sub(INPUT_HOLD_MS - 2)
}

/// Whether the last frame's start is still within the run gap: a frame this close continues the run.
//@ pub open spec fn spec_in_run(since_last_us: Option<u64>) -> bool {
//@     match since_last_us {
//@         None => false,
//@         Some(elapsed) => elapsed < RUN_GAP_US,
//@     }
//@ }

/// The microseconds since the last frame's start, if there was one within the run gap.
//@ pub open spec fn spec_since_last(since_last_us: Option<u64>) -> u64 {
//@     match since_last_us {
//@         None => 0,
//@         Some(elapsed) => elapsed,
//@     }
//@ }

/// The run after this frame: `run + 1` saturating while the run continues, 0 on reset.
//@ pub open spec fn spec_new_run(since_last_us: Option<u64>, run: u32) -> u32 {
//@     if spec_in_run(since_last_us) { run.saturating_add(1) } else { 0 }
//@ }

/// The wait before this frame starts: nothing before the run is paced, else what is left of the interval,
// counted from the last start.
//@ pub open spec fn spec_wait(since_last_us: Option<u64>, run: u32, next_us: u64) -> u64 {
//@     if spec_in_run(since_last_us) && run.saturating_add(1) >= UNPACED_FRAMES {
//@         next_us.saturating_sub(spec_since_last(since_last_us))
//@     } else {
//@         0
//@     }
//@ }

/// After a frame is asked for: `(wait, new run)`, in microseconds. `since_last_us` is the time since the last
/// frame's start, if there was one; `run`, how many frames in a row came close together before it; `next_us`,
/// [`next_frame_us`]. The wait never overflows: it is at most the interval.
pub fn frame_wait(since_last_us: Option<u64>, run: u32, next_us: u64) -> (u64, u32) //@ret
//@ ensures ret.0 == spec_wait(since_last_us, run, next_us),
//@     ret.1 == spec_new_run(since_last_us, run),
//@     !spec_in_run(since_last_us) ==> ret.0 == 0 && ret.1 == 0,
//@     spec_in_run(since_last_us) ==> ret.1 == run.saturating_add(1),
//@     spec_in_run(since_last_us) && run.saturating_add(1) < UNPACED_FRAMES ==> ret.0 == 0,
//@     spec_in_run(since_last_us) && run.saturating_add(1) >= UNPACED_FRAMES ==> ret.0 <= next_us,
//@     spec_in_run(since_last_us) && run.saturating_add(1) >= UNPACED_FRAMES
//@         && spec_since_last(since_last_us) < next_us ==> spec_since_last(since_last_us) + ret.0 == next_us,
//@     spec_in_run(since_last_us) && run.saturating_add(1) >= UNPACED_FRAMES
//@         && spec_since_last(since_last_us) >= next_us ==> ret.0 == 0,
{
    match since_last_us {
        Some(elapsed) if elapsed < RUN_GAP_US => {
            if run.saturating_add(1) < UNPACED_FRAMES {
                (0, run.saturating_add(1))
            } else {
                (next_us.saturating_sub(elapsed), run.saturating_add(1))
            }
        }
        _ => (0, 0),
    }
}

#[cfg(test)] //@omit
mod tests { //@omit
    use super::*; //@omit

    #[test] //@omit
    fn a_paced_frame_starts_one_interval_after_the_last_start() { //@omit
        assert_eq!(frame_wait(Some(7000), 2, 16000), (9000, 3)); // 7000 + 9000 == 16000 //@omit
        assert_eq!(frame_wait(Some(15999), 5, 16000), (1, 6)); // the last microsecond of the interval //@omit
        assert_eq!(frame_wait(Some(20000), 5, 16000), (0, 6)); // the last frame ran long: no wait //@omit
        assert_eq!(frame_wait(Some(0), 5, 16000), (16000, 6)); // the wait is never longer than the interval //@omit
        // A frame outside the run gap is the start of a new run, and no wait at all. //@omit
        assert_eq!(frame_wait(None, 5, 16000), (0, 0)); //@omit
        assert_eq!(frame_wait(Some(RUN_GAP_US), 5, 16000), (0, 0)); //@omit
        // The interval the wait is counted against: 16 ms while input is recent, else at least twice the last //@omit
        // paint, saturating for a paint over 2^63 us. //@omit
        assert_eq!(next_frame_us(true, 40000), FASTEST_FRAME_US); //@omit
        assert_eq!(next_frame_us(false, 8000), FASTEST_FRAME_US); //@omit
        assert_eq!(next_frame_us(false, 8001), 16002); //@omit
        assert_eq!(next_frame_us(false, u64::MAX), u64::MAX); //@omit
        // A playing video holds the pacer to its own rate up to the bound, never below the page's own limit, and //@omit
        // input keeps the fast path whatever the stream's rate. //@omit
        assert_eq!(video_frame_us(false, 8000, 33333), 33333); //@omit
        assert_eq!(video_frame_us(false, 30000, 33333), 60000); //@omit
        assert_eq!(video_frame_us(false, 8000, 41667), MAX_VIDEO_FLOOR_US); //@omit
        assert_eq!(video_frame_us(false, 8000, 0), next_frame_us(false, 8000), "no video paces as before"); //@omit
        assert_eq!(video_frame_us(true, 8000, 33333), FASTEST_FRAME_US); //@omit
        // Whether input is recent: a timestamp within the hold, none at all, and none that wraps the clock. //@omit
        assert!(!input_recent(1000, 0)); //@omit
        assert!(input_recent(1000, 702)); // 299 ms ago //@omit
        assert!(!input_recent(1000, 701)); // 300 ms ago: the hold is over //@omit
        assert!(!input_recent(u64::MAX, 1)); // the clock rolled past it: no overflow //@omit
    } //@omit
} //@omit

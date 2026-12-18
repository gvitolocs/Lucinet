use vstd::prelude::*;

verus! {

/// Models `GpuContext`'s 2-slot `GL_PIXEL_PACK_BUFFER` readback ring and `engine.rs`'s
/// trailing idle flush (`flush_pending`).
pub struct PboState {
    pub write_idx: u8,
    pub primed: bool,
    pub pending: bool,
    pub slot0_gen: u64,
    pub slot1_gen: u64,
    pub displayed_gen: u64,
    pub latest_gen: u64,
}

pub open spec fn pbo_inv(s: PboState) -> bool {
    (s.write_idx == 0 || s.write_idx == 1)
    && s.displayed_gen <= s.latest_gen
    && (!s.primed ==> (!s.pending && s.displayed_gen == s.latest_gen))
    && (s.primed && !s.pending ==> s.displayed_gen == s.latest_gen)
    && (s.primed && s.pending ==> (
        if s.write_idx == 0 { s.slot1_gen == s.latest_gen } else { s.slot0_gen == s.latest_gen }
    ))
    && (s.primed ==> (
        if s.write_idx == 0 { s.slot1_gen == s.latest_gen } else { s.slot0_gen == s.latest_gen }
    ))
}

pub fn pbo_init() -> (s: PboState)
    ensures
        pbo_inv(s),
        !s.pending,
        s.displayed_gen == s.latest_gen,
{
    PboState {
        write_idx: 0,
        primed: false,
        pending: false,
        slot0_gen: 0,
        slot1_gen: 0,
        displayed_gen: 0,
        latest_gen: 0,
    }
}

pub fn pbo_resize(s: PboState) -> (out: PboState)
    requires pbo_inv(s),
    ensures
        pbo_inv(out),
        !out.primed,
        !out.pending,
        out.displayed_gen == out.latest_gen,
{
    PboState {
        write_idx: 0,
        primed: false,
        pending: false,
        slot0_gen: s.latest_gen,
        slot1_gen: s.latest_gen,
        displayed_gen: s.latest_gen,
        latest_gen: s.latest_gen,
    }
}

/// Captures a new rendered frame `next_gen = s.latest_gen + 1`.
/// - First frame after init/resize (`!primed`): maps `write_idx` synchronously (never blank).
/// - Steady-state (`primed`): maps `1 - write_idx` asynchronously and sets `pending = true`.
pub fn pbo_capture(s: PboState) -> (out: PboState)
    requires
        pbo_inv(s),
        s.latest_gen < u64::MAX,
    ensures
        pbo_inv(out),
        out.latest_gen == s.latest_gen + 1,
        !s.primed ==> (out.displayed_gen == out.latest_gen && !out.pending),
        s.primed ==> out.pending,
{
    let next_gen = s.latest_gen + 1;
    let w = s.write_idx;
    let r: u8 = if w == 0 { 1 } else { 0 };
    let (slot0, slot1) = if w == 0 {
        (next_gen, s.slot1_gen)
    } else {
        (s.slot0_gen, next_gen)
    };
    let displayed = if s.primed {
        if r == 0 { slot0 } else { slot1 }
    } else {
        next_gen
    };
    PboState {
        write_idx: r,
        primed: true,
        pending: s.primed,
        slot0_gen: slot0,
        slot1_gen: slot1,
        displayed_gen: displayed,
        latest_gen: next_gen,
    }
}

/// Trailing idle flush: reads out `1 - write_idx` so the final frame is never left behind.
pub fn pbo_flush_pending(s: PboState) -> (out: PboState)
    requires pbo_inv(s),
    ensures
        pbo_inv(out),
        !out.pending,
        out.displayed_gen == out.latest_gen,
{
    if !s.pending {
        return s;
    }
    let pending_idx: u8 = if s.write_idx == 0 { 1 } else { 0 };
    let latest_px = if pending_idx == 0 { s.slot0_gen } else { s.slot1_gen };
    PboState {
        write_idx: s.write_idx,
        primed: s.primed,
        pending: false,
        slot0_gen: s.slot0_gen,
        slot1_gen: s.slot1_gen,
        displayed_gen: latest_px,
        latest_gen: s.latest_gen,
    }
}

} // verus!

fn main() {}

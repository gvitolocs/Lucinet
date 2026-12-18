use vstd::prelude::*;

verus! {

pub struct PboState {
    pub write_idx: u8,
    pub primed: bool,
    pub pending: bool,
    pub slot0_gen: u64,
    pub slot1_gen: u64,
    pub displayed_gen: u64,
    pub latest_gen: u64,
}

/// COUNTEREXAMPLE (must fail verification):
/// If the engine goes idle after a pipelined capture WITHOUT calling `flush_pending()`,
/// `displayed_gen` remains 1 frame behind `latest_gen` (stuck last keystroke/scroll frame).
pub proof fn counterexample_missing_idle_flush()
    ensures
        ({
            // After frame 1 (primed, sync) and frame 2 (pipelined async), displayed is still 1 while latest is 2.
            let after_frame2 = PboState {
                write_idx: 0,
                primed: true,
                pending: true,
                slot0_gen: 1,
                slot1_gen: 2,
                displayed_gen: 1,
                latest_gen: 2,
            };
            after_frame2.displayed_gen == after_frame2.latest_gen
        }),
{
}

} // verus!

fn main() {}

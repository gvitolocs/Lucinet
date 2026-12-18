use vstd::prelude::*;

verus! {

pub struct ThreadState {
    pub has_held: bool,
    pub held: nat,
    pub waiting: bool,
    pub want: nat,
}

pub open spec fn waits_on(a: ThreadState, b: ThreadState) -> bool {
    a.waiting && b.has_held && a.want == b.held
}

pub open spec fn deadlock_2(t1: ThreadState, t2: ThreadState) -> bool {
    waits_on(t1, t2) && waits_on(t2, t1)
}

/// COUNTEREXAMPLE (must fail verification):
/// Reproduces the unfixed tab-switch AB-BA deadlock:
///   Thread 1 (Engine) holds Engine (0) and waits on PageAx (1).
///   Thread 2 (Agent)  holds PageAx (1) and waits on Engine (0).
/// Attempting to prove `!deadlock_2(t1, t2)` fails with a counterexample.
pub proof fn counterexample_ab_ba_deadlock(t1: ThreadState, t2: ThreadState)
    requires
        t1.has_held && t1.held == 0 && t1.waiting && t1.want == 1,
        t2.has_held && t2.held == 1 && t2.waiting && t2.want == 0,
    ensures
        !deadlock_2(t1, t2),
{
}

} // verus!

fn main() {}

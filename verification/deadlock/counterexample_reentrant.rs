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

/// COUNTEREXAMPLE (must fail verification):
/// Reproduces non-reentrant self-deadlock (same thread holds PageAx lock 1
/// and tries to acquire lock 1 again).
pub proof fn counterexample_self_deadlock(t: ThreadState)
    requires
        t.has_held && t.held == 1 && t.waiting && t.want == 1,
    ensures
        !waits_on(t, t),
{
}

} // verus!

fn main() {}

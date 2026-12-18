use vstd::prelude::*;

verus! {

/// Lock identifiers in Lucinet's runtime:
///   0 = EngineState, 1 = PageAx (accessibility tree), 2 = FramePage (display framebuffer).
/// Strict lock-rank invariant: whenever a thread holds lock `a` and waits on lock `b`,
/// `rank(a) < rank(b)` must hold. Acyclicity of `<` proves deadlock freedom for any
/// 2-thread or 3-thread wait-for configuration.
pub open spec fn lock_rank(id: nat) -> nat {
    id
}

pub struct ThreadState {
    pub has_held: bool,
    pub held: nat,
    pub waiting: bool,
    pub want: nat,
}

pub open spec fn well_ordered(t: ThreadState) -> bool {
    (t.has_held ==> t.held < 3)
    && (t.waiting ==> t.want < 3)
    && ((t.has_held && t.waiting) ==> lock_rank(t.held) < lock_rank(t.want))
}

/// Thread `a` directly waits on thread `b` when `a` wants the lock `b` currently holds.
pub open spec fn waits_on(a: ThreadState, b: ThreadState) -> bool {
    a.waiting && b.has_held && a.want == b.held
}

/// 2-thread AB-BA deadlock cycle.
pub open spec fn deadlock_2(t1: ThreadState, t2: ThreadState) -> bool {
    waits_on(t1, t2) && waits_on(t2, t1)
}

/// 3-thread circular wait deadlock cycle.
pub open spec fn deadlock_3(t1: ThreadState, t2: ThreadState, t3: ThreadState) -> bool {
    waits_on(t1, t2) && waits_on(t2, t3) && waits_on(t3, t1)
}

/// Self-deadlock (re-acquiring a non-reentrant mutex already held by the same thread).
pub open spec fn self_deadlock(t: ThreadState) -> bool {
    waits_on(t, t)
}

pub proof fn lemma_no_self_deadlock(t: ThreadState)
    requires well_ordered(t),
    ensures !self_deadlock(t),
{
}

pub proof fn lemma_no_2_thread_deadlock(t1: ThreadState, t2: ThreadState)
    requires
        well_ordered(t1),
        well_ordered(t2),
    ensures
        !deadlock_2(t1, t2),
{
}

pub proof fn lemma_no_3_thread_deadlock(t1: ThreadState, t2: ThreadState, t3: ThreadState)
    requires
        well_ordered(t1),
        well_ordered(t2),
        well_ordered(t3),
    ensures
        !deadlock_3(t1, t2, t3),
{
}

/// Executable lock-acquisition transition enforcing the strict rank order.
pub fn request_lock(has_held: bool, held: u8, next: u8) -> (ok: bool)
    requires
        has_held ==> held < 3,
        next < 3,
    ensures
        ok ==> well_ordered(ThreadState {
            has_held,
            held: held as nat,
            waiting: true,
            want: next as nat,
        }),
        ok <==> (!has_held || held < next),
{
    if !has_held || held < next {
        true
    } else {
        false
    }
}

/// Tab-switch path (fixed): acquires Engine (0), then PageAx (1), never in reverse.
pub proof fn lemma_tab_switch_and_agent_deadlock_free()
    ensures
        !deadlock_2(
            ThreadState { has_held: true, held: 0, waiting: true, want: 1 },
            ThreadState { has_held: true, held: 1, waiting: true, want: 2 },
        ),
{
    let engine_thread = ThreadState { has_held: true, held: 0, waiting: true, want: 1 };
    let agent_thread  = ThreadState { has_held: true, held: 1, waiting: true, want: 2 };
    lemma_no_2_thread_deadlock(engine_thread, agent_thread);
}

} // verus!

fn main() {}

use vstd::prelude::*;

verus! {

/// Models ScriptThread's dedicated worker registry (`docs` maps each document/iframe
/// to its active worker count). Dropping `js_runtime` requires total live children == 0;
/// otherwise the JS engine panics ("This runtime still has live children.").
pub struct RuntimeRegistry {
    pub shutting_down: bool,
    pub live_workers: Seq<nat>,
}

pub open spec fn total_live(s: Seq<nat>) -> nat
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        s[0] + total_live(s.drop_first())
    }
}

pub proof fn lemma_all_zero_implies_total_zero(s: Seq<nat>)
    requires
        forall|i: int| 0 <= i < s.len() ==> s[i] == 0,
    ensures
        total_live(s) == 0,
    decreases s.len(),
{
    if s.len() > 0 {
        let rest = s.drop_first();
        assert(forall|i: int| 0 <= i < rest.len() ==> rest[i] == 0) by {
            assert forall|i: int| 0 <= i < rest.len() implies rest[i] == 0 by {
                assert(rest[i] == s[i + 1]);
            }
        };
        lemma_all_zero_implies_total_zero(rest);
    }
}

/// Teardown loop: iterates ALL documents (not just `.iter().next()`), shuts down and joins
/// every registered worker, then satisfies `drop_js_runtime`'s `total_live == 0` precondition.
pub fn shutdown_all_workers(workers_per_doc: &mut Vec<u64>)
    ensures
        total_live(final(workers_per_doc)@.map_values(|x: u64| x as nat)) == 0,
{
    let n = workers_per_doc.len();
    let mut i: usize = 0;
    while i < n
        invariant
            0 <= i <= n,
            workers_per_doc.len() == n,
            forall|k: int| 0 <= k < i ==> workers_per_doc[k] == 0,
        decreases n - i,
    {
        workers_per_doc.set(i, 0);
        i = i + 1;
    }
    proof {
        let mapped = workers_per_doc@.map_values(|x: u64| x as nat);
        assert(forall|k: int| 0 <= k < mapped.len() ==> mapped[k] == 0);
        lemma_all_zero_implies_total_zero(mapped);
    }
}

/// Late spawn gate: once `shutting_down` is true, new worker spawns are refused so
/// `total_live == 0` stays preserved until `js_runtime` is dropped.
pub fn try_spawn_worker(shutting_down: bool, current_live: u64) -> (next_live: u64)
    requires
        current_live < u64::MAX,
    ensures
        shutting_down ==> next_live == current_live,
        !shutting_down ==> next_live == current_live + 1,
{
    if shutting_down {
        current_live
    } else {
        current_live + 1
    }
}

} // verus!

fn main() {}

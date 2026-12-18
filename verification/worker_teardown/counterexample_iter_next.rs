use vstd::prelude::*;

verus! {

pub open spec fn total_live(s: Seq<nat>) -> nat
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        s[0] + total_live(s.drop_first())
    }
}

/// COUNTEREXAMPLE (must fail verification):
/// Reproduces the `.iter().next()` teardown bug where only document 0 is shut down,
/// leaving document 1's dedicated worker alive when `js_runtime` drops.
pub fn buggy_shutdown_first_only(workers_per_doc: &mut Vec<u64>)
    requires
        workers_per_doc.len() >= 2,
    ensures
        total_live(final(workers_per_doc)@.map_values(|x: u64| x as nat)) == 0,
{
    workers_per_doc.set(0, 0);
}

} // verus!

fn main() {}

// Inductive companion to Growth.tla. One arbitrary outstanding buffer suffices:
// the step holds for every owner, including multiple handles with one owner.
use vstd::prelude::*;

verus! {
spec fn valid(snapshot: nat, generation: nat, attached: bool) -> bool {
    snapshot <= generation && (attached == (snapshot == generation))
}

// Init and Acquire both capture the current generation.
proof fn acquire(generation: nat)
    ensures valid(generation, generation, true),
{}

// A host grow completes atomically. Its success flag includes capacity and
// allocation checks. Page delta is irrelevant, including when it is zero.
proof fn grow_step(
    owner: nat, target: nat, snapshot: nat, generation: nat,
    attached: bool, success: bool,
)
    requires valid(snapshot, generation, attached),
    ensures
        valid(snapshot,
              if success && owner == target { generation + 1 } else { generation },
              attached && !(success && owner == target)),
{}

// The Rust counter uses saturating addition. This refines the natural-number
// transition only while a successful increment has room. No wrap is assumed.
fn advance(generation: u64, same_owner: bool, success: bool) -> (next: u64)
    requires success && same_owner ==> generation < u64::MAX,
    ensures next as int == if success && same_owner { generation as int + 1 }
                            else { generation as int },
{
    if success && same_owner { generation.saturating_add(1) } else { generation }
}
}
fn main() {}

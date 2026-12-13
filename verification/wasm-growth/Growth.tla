----------------------------- MODULE Growth -----------------------------
EXTENDS Naturals
\* Handles 1 and 3 alias the first memory. Handle 2 is independent.
Owner(h) == IF h = 3 THEN 1 ELSE h
VARIABLES pages, generation, snapshot, attached
Mem == 1..2
Handles == 1..3
Init ==
    /\ pages = [m \in Mem |-> 0]
    /\ generation = [m \in Mem |-> 0]
    /\ snapshot = [h \in Handles |-> 0]
    /\ attached = [h \in Handles |-> TRUE]

\* Each handle may reacquire a current fixed-length buffer at any time.
Acquire(h) ==
    /\ UNCHANGED <<pages, generation>>
    /\ snapshot' = [snapshot EXCEPT ![h] = generation[Owner(h)]]
    /\ attached' = [attached EXCEPT ![h] = TRUE]

\* One atomic host call. Include both capacity and allocation failures.
\* Bound successful calls per memory without modeling counter rollover.
Grow(h, delta, allocated) ==
    LET target == Owner(h)
        ok == allocated /\ pages[target] + delta <= 2
    IN /\ generation[target] < 3
       /\ pages' = [m \in Mem |-> IF ok /\ m = target THEN pages[m] + delta ELSE pages[m]]
       /\ generation' = [m \in Mem |-> IF ok /\ m = target THEN generation[m] + 1 ELSE generation[m]]
       /\ UNCHANGED snapshot
       \* Independent reference semantics for each outstanding buffer.
       /\ attached' = [k \in Handles |-> attached[k] /\ ~(ok /\ Owner(k) = target)]

Next == \E h \in Handles : Acquire(h) \/ (\E d \in 0..2, a \in BOOLEAN : Grow(h, d, a))
BufferAgreement == \A h \in Handles : attached[h] = (snapshot[h] = generation[Owner(h)])
Bounds == \A m \in Mem : pages[m] <= 2 /\ generation[m] <= 3
=============================================================================

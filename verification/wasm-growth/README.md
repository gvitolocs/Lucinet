# Fixed-length WebAssembly buffers

Run `python3 verification/wasm-growth/check.py` with the TLA++ executable on PATH or set TLAPP to its absolute path.
The workflow pins the checker revision. Each run uses a fresh directory.

The model compares a per-memory generation with an independent record of whether a buffer is still attached.
There are two memories, three handles including one alias, and up to three successful host growths per memory.
The page limit is two. A call may request zero, one or two pages. Allocation may fail. Handles can reacquire
buffers independently. A successful zero-page call must invalidate buffers too.

TLC independently reached 2,464 states. The check requires the same exhaustive count and a counterexample
for each faulty rule (global generation, skipped zero, counted failure and split alias).
This checks a bounded model. It assumes atomic host calls and excludes guest instructions, shared/resizable
buffers, counter overflow and the correspondence between Rust code and the model.

# Rust performance techniques: what tsrs and Oxc do, and where it applies to us

A reference to keep using. Each technique below gives where it comes from, the evidence its authors measured, where it
applies in our code, and its status here. Started 2026-11-07, after the owner asked whether we use "Cloudflare forge"
(tsrs) as fully as we could.

Sources, read in full rather than taken from news coverage:

- **tsrs** ([github.com/oxc-project/tsrs](https://github.com/oxc-project/tsrs), Apache-2.0), read at `fc384313` (2026-11-06).
  - Its `docs/RUST.md` records the techniques it uses, rejects or has not tried yet.
  - `docs/PORTING.md` is its memory model. `docs/PORT_AUTOMATION.md` describes the agent-driven upstream sync.
  - `notes/` holds about 190 notes, 2.4 MB of measurements, including rejected ideas. They are the most valuable part.
- **Oxc** ([github.com/oxc-project/oxc](https://github.com/oxc-project/oxc), MIT), read at `76c53ceb` (2026-11-07).
  - Code: `ARCHITECTURE.md`, `crates/oxc_allocator`, `oxc_str`, `oxc_parser/src/lexer`, `oxc_parser/src/js/arrow.rs` and
    `oxc_semantic`.
  - Pages: [oxc.rs/docs/learn/performance](https://oxc.rs/docs/learn/performance) and the parser architecture page.
- Cloudflare's announcement ([blog.cloudflare.com/typescript-rust-port](https://blog.cloudflare.com/typescript-rust-port/))
  and [InfoQ's coverage](https://www.infoq.com/news/2026/10/cloudflare-tsrs-ai-typescript/), for how the port was organised.

Both clones are on the build host in `~/scratch/tsrs-techniques/{tsrs,oxc}`.

Licences:
- Oxc is MIT and tsrs is Apache-2.0, so code from either may be adapted with attribution.
- tsrs is also a derivative of TypeScript (Microsoft, Apache-2.0); its NOTICE file must travel with any copied file.
- Nothing has been copied yet. This page records techniques and numbers only.

## Short answer

**Were we using tsrs at all? No. It had been noted in memory but never run.**

tsrs is a type checker and compiler for TypeScript. It does not translate code to Rust and does not run JavaScript, so it
cannot replace any part of LucinaNet. What it offers us is in three places:

1. **As a tool on our TypeScript.** SecretaryIOS/web is on TypeScript 7.0.2, so tsrs is a drop-in there. Measured on the build host
   (2026-11-07, `92a657ad`, `--noEmit`, CPUQuota 400%, Tctl 96 °C, two runs each):

   | Checker | Wall time | Peak RSS |
   | --- | --- | --- |
   | tsc 7.0.2 | 3.78–4.06 s | 494–503 MB |
   | tsrs 0.23.0, default settings | 1.61 s | 171 MB |
   | tsrs `--fast` | 0.94–1.05 s | 144–146 MB |

   That is about 4x faster with 71% less memory, and the diagnostics are identical (the same two pre-existing TS2307 errors for
   `pmtiles` and `@protomaps/basemaps`). One difference: on errors it exits with 2 where tsc exits with 1.
   - SecretaryCode and opencode-fork are on TypeScript 6. tsrs tracks TypeScript 7, so they move to tsgo first.
2. **As type facts for the JS-to-Rust translator** (section "Where tsrs itself fits").
3. **As a catalogue of measured Rust techniques.** This is the larger value. Most of this page maps them onto Brimstone, the
   rest of LucinaNet and LucinaInference.

## Top five for Brimstone (YouTube on Juno), ranked by expected gain

These five were sent to the Brimstone session (`lucinanet-rust-js-2`) on 2026-11-07.

The baseline is Brimstone's own measurements (`~/scratch/lucinanet/js-engine/plan_mid.md`, fork `a4022507` / `4a891951`):
- kevlar_base (10.5 MB) costs 328 ms to compile lazily and base.js (2.6 MB) costs 111 ms.
- Its parser is 2.5x slower than Oxc's (kevlar: 209 ms against 97 ms).
- Lazy compilation keeps about 250 MB of AST alive for 13 MB of source, roughly 19 bytes per source byte.
- On the YouTube watch page, RSS is 684 MB against SpiderMonkey's 396 MB.
- Its profile: hashing identifier text in the scope binding maps takes 10–17% of every phase, and generator string interning
  takes about 16% of bytecode generation.

1. **Stop hashing identifier text with SipHash, and hash each name once.**
   - The problem: `AstIndexMap` is `IndexMap<K, V, std RandomState>` (`src/js/parser/ast.rs:42`), which is SipHash-1-3. So
     are the std `HashMap`/`HashSet` in `parser.rs`, `analyze.rs`, `bytecode/generator.rs` and `bytecode/instruction.rs`.
   - Step one: switch to Fx (rustc-hash, already a dependency) or foldhash. tsrs bans the std maps with Clippy's
     `disallowed_types` and uses Fx everywhere, as do Oxc, Rolldown, Ruff and rust-analyzer.
   - Step two: give identifiers a precomputed hash. Oxc's `Ident` (`crates/oxc_str/src/ident.rs`) packs length and a 32-bit
     hash into one `u64` next to the pointer. The hash is computed while the lexer still has the bytes in cache
     (`ident_hasher.rs`, a wyhash-style `const fn`). `IdentBuildHasher` then reuses it for every map lookup, so scope analysis
     and the generator's string cache never hash the text again.
   - Do not build a global, locked interner. tsrs built one and rejected it: parse time went up 9% from hashing and locking
     7.8M identifiers (`notes/mem-round2.md` step 9). Oxc removed servo's `string-cache` interner after it held parallel
     parsing at about 50% CPU, and parallel parsing got about 30% faster.
   - A per-script table owned by one thread, or a hash carried in the string, avoids both problems.
   - Small scopes: tsrs searches symbol tables of up to 16 entries linearly. It compares a fingerprint first (length plus
     12 hash bits) and checks a 64-bit Bloom filter in the table header (`notes/perf-symbol-map-lookups.md`,
     `notes/mem-round2.md` step 8). Most JS function scopes are that small.
   - Expected gain: most of the 10–17% per phase plus part of the 16% in generation. Effort: days. Risk: none to behaviour.
     A hostile page could try hash flooding, but a page can already burn CPU with a loop; a seeded foldhash keeps that
     closed if wanted.
2. **Build the engine like they build theirs: opt-level 3, then LTO and PGO, each measured.**
   - Today `[profile.juno]` in LucinaNet's `Cargo.toml` is opt-level 2, thin LTO and 16 codegen units. Only swgl, webrender
     and the glyph rasterizer are overridden to opt-level 3.
   - First step: add `[profile.juno.package.<brimstone crate>]` and the same for `mozjs_sys`, with `opt-level = 3`.
   - Then measure fat LTO with one codegen unit, then PGO.
   - tsrs's numbers (`notes/perf-pgo.md`): PGO cut instructions by 13.5% and CPU time by 7–14% on every project, with
     identical output. Fat LTO alone gave about 2%. BOLT on top gave 1–4% wall and 20% fewer i-cache misses on Linux
     (`notes/perf-build-level.md`). Oxc's release profile is also fat LTO with one codegen unit.
   - PGO training data: the captured site scripts (`~/scratch/lucinanet/site-scripts-2026-11-04`) through `parsebench`, plus
     one YouTube watch-page run.
   - Cost: two Servo builds per release on the build host, so this goes through `servo-build-turn`.
3. **Shrink what the AST costs: keep less of it, and make what is kept smaller.**
   - Stage B (re-parse uncalled functions from source, as V8 does) is the big item. It is already planned.
   - tsrs's equivalents, each measured with identical output:
     - Lazy members (`notes/lazy-members.md`, `mem-lazy.md`): build only what a reader asks for. One step (L1) cut 13% of
       symbols and 4.7% of peak memory.
     - Freeing each finished file's tree in its own region (`notes/mem-free-leaf-files.md`): 13–16% less peak memory.
     - Pinned compact layouts (`mem-round2.md`): 15 representation-only steps took peak memory from 8.13 to 7.02 GiB, -14%.
   - For the AST that remains (during compilation, and for any stubs kept):
     - `Loc` is two `usize`, 16 bytes (`parser/loc.rs`). As `u32` it is 8. Oxc measured up to 5% speed on large files from
       u32 spans.
     - Add `const _: () = assert!(size_of::<T>() == N)` for every AST and heap type. Oxc generates these
       (`oxc_ast/src/generated/assert_layouts.rs`: `Expression` and `Statement` are 16 bytes), and tsrs requires one on
       every type with an instance per node.
     - Build node lists on one parser-owned scratch stack and copy each into the arena once, at its exact size. tsrs measured
       11.4M heap allocations going to 1.2M and 6% fewer parse instructions (`notes/perf-parse.md` change 2). In a bump
       arena, a growing `AstVec` also leaves its old blocks behind as dead bytes: tsrs saw this with its arena string builder
       (`notes/perf-scanner-arena-builder.md`). Measure bytes allocated against bytes live per script before choosing.
   - Current sizes, from a release build on x86-64 (`lucinanet-engine` at `4a891951`; the table is in
     `~/scratch/tsrs-techniques/ast-sizes/SIZES.txt`, 108 types; `token.rs` is private to the crate):
     - `Expression`, `Statement` and `Pattern` are 16 bytes and `AstBox` is 8, the same as Oxc's.
     - `Loc` is 16 bytes and sits in nearly every node:
       - `Identifier` is 40 bytes: `Loc`, a 16-byte `&Wtf8Str` and 8 bytes of scope.
       - `NumberLiteral` is 24, `BinaryExpression` and `MemberExpression` 64, `Function` 64, `Class` and `ForStatement` 96.
     - A `u32` `Loc` takes 8 bytes from every node: `Identifier` becomes 32 and `NumberLiteral` 16.
     - A name stored as pointer plus `u32` length plus `u32` hash stays 16 bytes and carries the hash (item 1) at no cost.
   - 32-bit arena handles in place of 8-byte pointers (`notes/mem-pointer-compression.md`): 14–15% less peak memory for 6.5%
     more instructions, a 0–1.5% wall cost on x86. A later step, after stage B.
4. **Parse and analyse off the script thread, one script per worker.**
   - tsrs parses and binds files in parallel with rayon, each thread with its own arena, before checking starts. Its
     work-stealing checker pool cut wall time by 2–20% (`notes/perf-checker-stealing.md`).
   - Splitting one heavy file across workers turned a 0.40 s tail into 0.12 s (`notes/perf-next-heavy-files.md`).
   - For us, parsing and scope analysis of kevlar (about 315 ms eager) could run on a worker while the bytes arrive, as
     SpiderMonkey's off-thread compile does. Bytecode generation, which needs the GC heap, stays on the script thread.
   - Juno has 8 cores (2 A76 and 6 A55), and the script thread is the bottleneck.
   - What it needs: the parse result and scope analysis must be `Send`. A bumpalo arena per worker allows that.
5. **Lexer and parser hot paths.**
   - Move the rare branch of every per-token or per-node function into a `#[cold]` function. tsrs: parse instructions went
     from 16.66 G to 15.07 G (-9.5%), because an out-of-line body forced register saves on every call
     (`notes/perf-parse.md` changes 6–8 and 10).
   - Use byte-class tables for identifier and whitespace loops.
   - Oxc's 256-entry byte-handler table (`oxc_parser/src/lexer/byte_handlers.rs`). Its own warning: adding more inline cases
     before the table lookup made ARM64 slower, so measure on the A76.
   - Batched 16-byte searches through compile-time tables (`lexer/search.rs`): a few percent each for whitespace and comments.
   - The arrow cover grammar, already on fork branch `arrow-cover`, has Oxc's `parser/src/js/arrow.rs` as its reference.
   - Keyword matching: tsrs gained with a compile-time perfect hash, and Oxc saw nothing over LLVM's own `match`. Measure.

How to measure all five:
- Count instructions retired and peak RSS per script, not wall time. the build host runs at 94–96 °C, so its wall times are noise.
- `perf` is blocked on the build host (`perf_event_paranoid` = 4) and valgrind is not installed. Instruction counts therefore need
  either the owner to lower that setting (a system setting, his decision), or runs on the laptop's A76.
- Each change sits behind a switch, and its output is identical with the switch on and off (see "Gates").

## Technique catalogue

Status is our status:
- **done**: in our code.
- **planned**: on a branch or in a plan.
- **candidate**: worth measuring.
- **no**: does not fit us, with the reason.

### Memory layout and allocation

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| Bump arena for the AST, freed all at once | Oxc `oxc_allocator` (bumpalo-style, chunks double; `reset()` keeps the largest chunk); tsrs `tsrs_core::arena` (one leak arena per thread) | Oxc: about 20% faster when the AST moved into an arena (performance page) | Brimstone's AST is already in a bumpalo arena (`AstAlloc`, `AstBox`) | done |
| Reuse one arena and reset it instead of dropping it | Oxc `Allocator` docs: reset keeps the largest chunk, so capacity settles at one chunk with a predictable capacity check and warm cache | qualitative; stable on the 3rd round for uniform work | Brimstone: one parse arena per script thread, reset between scripts, instead of a new `Bump` per script. LucinaInference: per-request scratch buffers | candidate |
| Boxed enum variants, so `Expression`/`Statement` are 16 bytes | Oxc `assert_layouts.rs` | Oxc: about 10% faster; unboxed they were over 200 bytes | Brimstone already boxes every variant (`Expression::Binary(P<..>)`) | done |
| Size assertions on every type with one instance per node or object | Oxc (generated), tsrs `docs/RUST.md` rule 3, ty, rust-analyzer | stops silent growth; tsrs states old and new sizes in every change | Brimstone AST, `Token`, heap objects (`ObjectValue`, shapes, `BytecodeFunction`); the LucinaNet rasterizer's span and edge structs | candidate (current AST sizes: top five, item 3) |
| 32-bit positions (`u32` spans) | Oxc `Span`, tsrs rule 4 (positions are `u32`) | Oxc: up to 5% on large files | Brimstone `Loc` is 16 bytes (`usize` × 2) | candidate |
| 32-bit arena handles (pointer compression) with a niche, so `Option<P<T>>` is 4 bytes | tsrs `tsrs_core::ptr` (an offset in 8-byte units into one 32 GiB reservation) | -14 to -15% peak, +6.5% instructions, 0–1.5% wall on x86 with huge pages | Brimstone AST and GC heap pointers. The GC heap needs relocation-aware handles; V8 does the same ("pointer compression") | candidate, after stage B |
| Rare fields in a tail / side table | tsrs `mem-round2.md` steps 5, 14, 15 (`InferenceContext` 128→64, `Signature` 104→88, emit entries 160→32) | each step 0.3–2% of peak | Brimstone `Function` AST node and `BytecodeFunction`: rare fields (class fields, source map, handlers) in an optional tail | candidate |
| Struct of arrays in one allocation | Oxc `oxc_semantic/src/scoping.rs` `multi_index_vec!` (one `len`/`cap` and one bounds check for 3–4 columns) | no number given | Brimstone `ScopeTree` and the generator's per-function tables | candidate |
| Dense id-indexed tables instead of hash maps | tsrs `notes/mem-dense-link-tables.md` (after Bun) | -2.7% peak; only one of their stores paid off, so measure density first | Brimstone shape transitions and inline caches keyed by small ids | candidate |
| Pre-size tables from counts the parser already has | Oxc `SemanticBuilder` reserves nodes, scopes, symbols and references from the parser's `Stats` | fewer reallocations; checked against real counts in debug builds | Brimstone analyze and generate: reserve from parse counts | candidate |
| Exact frees of provably dead arena objects; checkpoint and rewind for speculative parses | tsrs `notes/mem-recycle.md` (per-size free lists; `arena_checkpoint`/`arena_rewind`) | part of the 743 MB found unreachable; identical output | Brimstone `try_parse` rollbacks (until the cover grammar removes them) | candidate |
| Per-file regions, freed when the file is done | tsrs `notes/mem-free-leaf-files.md` | -13 to -16% peak; +2.4–3.9% wall at 32 threads (TLB flushes), so off there | Brimstone: one region per script, retired when its last stub is compiled. The "retained parse bytes" budget in `4a891951` is the first step | planned (stage B covers most of it) |
| mimalloc v3 as the global allocator | tsrs, Oxc, Rolldown, Bun | tsrs: 3–14% faster than mimalloc v2, jemalloc and glibc; jemalloc and glibc used 3–7% less memory | Servo's `servo_allocator` (jemalloc when enabled). On Juno, memory matters more than 3–14% speed, so measure both | candidate |
| Transparent huge pages for the arena only | tsrs `notes/linux-x86-round.md` | 2–6% less wall, 21–48x fewer page faults; huge pages on the whole heap cost 25–33% more RSS | x86 dev builds. On Juno only if LucinaOS's kernel offers huge pages (not checked) | candidate for x86, unknown for Juno |

### Strings, names and hashing

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| Fx (or foldhash) instead of SipHash; ban std maps with Clippy | tsrs `docs/RUST.md` (`disallowed_types`), Oxc, Ruff | tsrs: all Fx hashing is 0.7–1.4% of instructions, so the hash itself is cheap once it is Fx | Brimstone compile path (top five, item 1) | candidate, ready |
| Identifier with a precomputed hash (length and hash in one word) | Oxc `oxc_str::Ident`, `IdentBuildHasher` | avoids rehashing on every lookup | Brimstone `AstStr` (`&Wtf8Str`) → a 16-byte `(ptr, len:u32, hash:u32)` | candidate |
| No global interner | tsrs `mem-round2.md`, `perf-checker-cpu3.md`; Oxc performance page | tsrs: +9% parse; Oxc: interner locking held parallel parsing back (+30% without it) | Brimstone: no shared atom table across script threads. The runtime's `InternedStrings` for property keys is a different case and is fine | rule |
| Symbol tables: linear scan up to 16 entries with fingerprints and a Bloom filter, hashed above that | tsrs `notes/perf-symbol-map-lookups.md`, `mem-round2.md` step 8 | step 8: 0.03 GiB less; table lookups were still 4.9% of vscode's check self-time afterwards (`perf-symbol-map-lookups.md`) | Brimstone scope bindings | candidate |
| Map key read from the value instead of stored twice | tsrs `mem-round2.md` step 2 (entries 24→16 bytes) | -2.7% peak | Brimstone bindings keyed by the name the `Binding` already holds | candidate |
| Strings inline up to 24 bytes | Oxc `CompactStr` | "reduced memory allocations by a large amount" (no number) | LucinaNet Rust parts that keep many short owned strings (DOM attribute names, CSS idents are Servo's `Atom`s already) | candidate |
| Hand the source buffer over instead of copying it | tsrs `perf-parse.md` change 4 (no 216 MB copy) | -50 MB peak | Brimstone: does `SourceFile` copy the script text Servo already holds? Check the embed path | candidate |

### Laziness: do less work, same answers

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| Lazy member tables: build a member only when it is read | tsrs `notes/lazy-members.md` (ports of microsoft/TypeScript#64475, #64526), `mem-lazy.md` | L1: -13% symbols, -4.7% peak; L5+L6+L10+L11: -3.3 to -3.8% peak; check time unchanged | Brimstone lazy generation (stage A: done). Lazy intrinsics per realm (SpiderMonkey resolves standard classes lazily; Brimstone's realm creation initializes all intrinsics, `runtime/realm.rs`, and every iframe is a realm) | stage A done; lazy intrinsics a candidate, measure realm cost first |
| Lazy line maps and rarely used fields | tsrs `docs/RUST.md` | part of the lazy round | Brimstone `calculate_line_offsets` only when a stack trace or source map needs it | candidate |
| Per-function structural cache | (ours) | 97.5% of player functions reappear under alpha-renaming | Brimstone branch `fn-cache` | planned |

### Parsing

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| Cover grammar for arrow functions and assignment targets: parse once as an expression, then convert | Oxc `oxc_parser/src/js/arrow.rs` (`parse_cover_arrow_parameters`, `cover_*_as_expression`, `AssignmentTarget::cover`) | removes save/restore and the double parse | Brimstone branch `arrow-cover` (14 test262 regressions being fixed) | planned |
| Parser and semantic pass split | Oxc: the parser builds the AST; `SemanticBuilder` does scopes, symbols and extra early errors | Oxc's parser is 2.5x faster than ours | Brimstone already has a separate `analyze.rs` pass | done |
| `#[cold]` for rare branches in per-token functions | tsrs `perf-parse.md` 6–8, 10; Oxc builds diagnostics in `#[cold]` functions | -9.5% parse instructions | Brimstone lexer and parser error paths; the VM's exception paths in instruction handlers | candidate |
| Lists built on a reusable stack, copied once | tsrs `perf-parse.md` change 2 | heap allocations 11.4M → 1.2M, -6% instructions | Brimstone parser (30 `new_in` list sites in `parser.rs`) | candidate |
| Byte-handler table, byte-class tables, batched byte search | Oxc `lexer/byte_handlers.rs`, `lexer/search.rs`; tsrs `perf-parse.md` change 5 | tsrs: -4% parse instructions for keyword hash, byte table and whitespace loop together; Oxc: a few % per SIMD change | Brimstone lexer | candidate |
| Visitors generic over the closure (no indirect call per child) | tsrs `perf-parse.md` change 9 | -2.7% parse instructions | Brimstone `ast_visitor.rs` users | candidate |
| `memchr`/`memmem` for searches over the whole file | tsrs `perf-parse.md` change 3 | -2.5% | Brimstone: any per-script scan (directive prologues, source map comments) | candidate |

### Parallelism

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| Parse and bind every file in parallel, arena per thread | tsrs `PORTING.md` "Threading" (rayon) | parallel parse time is bounded by file reads in the kernel (`perf-parse.md`) | Brimstone off-thread parse (top five, item 4); Servo already fetches in parallel | candidate |
| Work stealing with one `AtomicU64` per queue packing front and back | tsrs `notes/perf-checker-stealing.md` (from tsrslint's `sched.rs`) | -2 to -20% wall; output identical | LucinaInference row scheduling (it uses rayon, which already steals); LucinaNet raster tiles | done in rayon users |
| Split one heavy unit across workers | tsrs `crates/tsrs_compiler/src/splitcheck.rs` | 0.40 → 0.12 s | Brimstone: generate a huge script's top-level functions on several workers once generation is `Send` (later) | later |
| Shared frozen data, checker-owned mutable data; `OwnedCell`/`FrozenCell` with a checked build that panics on a forbidden write | tsrs `tsrs_core::frozen`, `TSRS_CHECK_SHARED=1` | catches races without paying for borrow flags in release | Brimstone if the AST crosses threads (item 4) | candidate |
| A shared checker across threads | tsrs `notes/perf-shared-checker.md` | rejected: the shareable part was only 3.6% of the repeated work | (lesson: measure the shareable share before building sharing) | rule |

### Build configuration

| Technique | Source | Their evidence | Where it applies here | Status |
| --- | --- | --- | --- | --- |
| opt-level 3, fat LTO, one codegen unit | tsrs and Oxc `[profile.release]` | fat LTO about -2% instructions | LucinaNet `[profile.juno]` is opt-level 2, thin LTO, 16 units; LucinaInference `[profile.release]` is the default (thin-local LTO, 16 units) | candidate |
| PGO with a thin-LTO instrumented build (same Cargo profile, so symbols match) | tsrs `notes/perf-pgo.md`, `.github/scripts/pgo-train.sh` | -13.5% instructions, -7 to -14% CPU; training takes about 15 s | Brimstone (site scripts), rasterizer (`gltrace` replays are a ready training set), LucinaInference (fixed prompts; bit-exact goldens are the gate) | candidate |
| BOLT after PGO | tsrs `.github/scripts/bolt.sh` | -1 to -4% wall, -20% i-cache misses (Linux x86) | Juno binaries: BOLT supports AArch64, but it needs a profile from the laptop (instrumentation mode, since perf sampling there is unproven) | later |
| `panic = "abort"` | Oxc uses it; tsrs rejected it | tsrs: it exposed UB: freeing through a `&T` parameter, which LLVM marks `noalias readonly`, so it deleted the write (`notes/fix-arena-recycle-uaf.md`) | Servo catches panics in threads, so LucinaNet keeps unwind (as `profile.juno` says) | no |
| Target CPU above the baseline | tsrs `notes/linux-x86-round.md` | `x86-64-v3` cost 1–2% more cycles | Juno: test `-C target-cpu=cortex-a76` for A76-pinned threads only; the A55 cores share the binary | candidate, measure |
| Frame pointers in profiling builds | tsrs `docs/DEBUGGING.md` | needed for samply and perf on Linux | Brimstone's sampling profiler; Juno crash logs | candidate |

### Measurement, gates and correctness tooling

| Technique | Source | Where it applies here | Status |
| --- | --- | --- | --- |
| A performance claim needs instructions retired and peak RSS, before and after, on the same machine; wall time on a shared machine is noise | tsrs `docs/RUST.md` rule 1, `AGENTS.md` | the build host runs at 94–96 °C, so all our perf claims; needs `perf_event_paranoid` lowered (the project's decision) or the laptop | candidate |
| Check a complexity claim by doubling the input and reporting the ratio | tsrs rule 7 (from Bun) | Brimstone GC, regexp, `JSON.parse` of Discord's 4–64 MiB payloads | rule |
| Every optimisation behind a switch; the whole test-result tree byte-identical with it on and off; reference mode stays default until proven | tsrs `mem-lazy.md` gates, `--fast` | Brimstone lazy generation already does this (`LUCINANET_JS_LAZY=0`); fn-cache's verify mode is the same idea | done, keep doing it |
| AST oracle: hash every AST and compare against the reference on the whole corpus after every parser change | tsrs `tools/oracle/ast` (17,319 units, 113 libs) | Brimstone parser changes (cover grammar, lexer tables): hash Brimstone's AST before and after on the captured site scripts and test262 | candidate |
| Differential parser fuzzing: mutate conformance files, compare AST hashes of the two implementations | tsrs `tools/fuzz/parser.mjs` | 320,000 mutants, no divergence | Brimstone against Oxc or SpiderMonkey: accept/reject and early-error agreement on mutated site scripts | candidate |
| Mutation testing with injected errors on real projects, comparing diagnostics with the reference | tsrs `tools/mutate/` (25 mutators: `prop_rename`, `remove_await`, `swap_args`, `flip_optchain`...) | translator equivalence: mutate a library's call sites and compare Brimstone-on-JS against translated Rust | candidate |
| Allocation-count snapshot checked into git, CI fails on a diff | Oxc `tasks/track_memory_allocations` (`cargo allocs`) | Brimstone parse/analyze/generate per captured script; the rasterizer per frame | candidate |
| Miri on the arena and handle code; ThreadSanitizer gate | tsrs `.github/workflows/miri.yml`, `tasks/thread_sanitizer` | Brimstone `gc/` and `embed/` (the 2026-11-05 unsafe audit found real issues there) | candidate |
| Every `unsafe` site listed in a checked-in table with a class and verdict; a new site fails until classified | tsrs `tools/lint/unsafe_sites.tsv` (498 sites), `notes/unsafe-audit.md` | Brimstone fork, LucinaNet-js, the rasterizer (our unsafe audits are reports today, not gates) | candidate |
| Clippy groups denied (clones, allocations, pass-by-value, hashing), `#[expect(..., reason)]` instead of `#[allow]` | tsrs `docs/RUST.md` "What the lints check" | our new Rust crates | candidate |
| A "measured and rejected, do not redo" list that every new idea is checked against | tsrs `notes/perf-round2-followups.md`, `AGENTS.md` | this page, section "Rejected by them" | done (this page) |

## Rejected by them: do not redo without new evidence

From `docs/RUST.md` and `notes/perf-round2-followups.md`. Each was measured and rejected on their workload, so try it here
only if something about ours is different:

- A global identifier interner: +9% parse time.
- Identifiers carrying their own hash: rejected in tsrs (hashing was 0.7–1.4% of instructions), adopted in Oxc. The
  difference is where hashing sits in the profile. In Brimstone it is 10–17% of each phase, so it is worth trying here.
- Bump regions per inference scope: 25–50% of scopes kept something reachable.
- Rolling back whole regions of speculative work.
- Explicit huge pages on top of mimalloc's; pre-faulted arena chunks; text on 2 MiB pages; THP off for the whole process.
- `opt-level = "s"` for cold crates: 6% less `.text`, no speed change.
- PGO hot/cold text grouping: +0.5% cycles. Adding more projects to the PGO training run: cycles unchanged.
- Restructuring generic callbacks to cut monomorphization: closures were 3.6% of the checker's LLVM IR.
- A shared checker across threads.
- Releasing memory before exit to shorten teardown.
- Hash-consing type lists: the table cost more than the 80 MB it saved.

## Other parts of our stack

- **LucinaNet rasterizer** (the Rust port of swgl, branch `rust-raster`):
  - PGO is the clear candidate. `gltrace` replays are a deterministic training set and strict-float swgl is the output oracle.
  - Pin span and edge struct sizes with size assertions.
  - Use the allocation-count gate per frame.
  - Already at opt-level 3 in `profile.juno`.
- **LucinaNet media** (the Rust servo-media backend, Opus decoding, MSE):
  - Hot loops benefit from opt-level 3 and PGO.
  - Reuse one buffer per stream in place of a new one per packet (Oxc's reuse-and-reset rule).
- **Servo itself:**
  - Compare mimalloc v3 with jemalloc on Juno for RSS as well as speed.
  - Add a size-assertion pass on DOM node structs (Servo has some already).
- **JS-to-Rust translator:**
  - tsrs's porting method is the model: the original as specification, a function-by-function correspondence,
    oracles on every unit, mutation-based differential checks, and every speed-up behind a switch.
  - On type facts, see the next section.
- **LucinaInference** (`~/Projects/Lucina/LucinaInference`, session `lucina-inference`):
  - Its release profile is the Cargo default (thin-local LTO, 16 units), with line tables kept for profiling.
  - Candidates are fat LTO with one codegen unit, then PGO with fixed prompts. Its bit-exact goldens make an exact gate, as
    tsrs's conformance tree does.
  - Measure instructions per token, not wall time.
  - Weights are `memmap2`-mapped. Anonymous buffers (KV cache, dequantised tensors) could take tsrs's huge-page advice on
    Linux hosts, not on Juno.
  - Its kernels are SIMD-bound, so expect smaller PGO gains than in a branchy interpreter.

## Where tsrs itself fits, and where it does not

Where it fits:
- **Type checking our TypeScript 7 code.**
  - SecretaryIOS/web today: about 4x faster and 71% less memory with identical diagnostics (measured above).
  - It could replace `tsc --noEmit` in that repo's checks once the exit code difference (2 against 1) is handled.
  - The TypeScript 6 repos (SecretaryCode, opencode-fork) first move to TypeScript 7 (tsgo).
- **Type facts for the JS-to-Rust translator.**
  - The shortlisted libraries (react-dom, lodash, pako, immer, protobufjs) ship TypeScript sources or `.d.ts` types on npm.
  - tsrs's Node API (`docs/NODE_API.md`) or `@tsrs/wasm` can type the original, unminified package sources with `checkJs`
    and give the translator a declared type at each function boundary.
  - Those are hints only. The rule from the Perry evaluation stands: a declared type is no proof, so the generated Rust keeps
    a guard and a fallback to the JavaScript.
  - It cannot type the minified bundle a site ships. The match from the bundle back to the npm source goes through the hash
    or structure matcher.
- **As a dependency in Juno apps written in TypeScript:** no. There are none, and the owner's direction is Rust.

Where it does not fit:
- It does not run JavaScript, does not compile TS to Rust, and has no JIT.
- It cannot parse for Brimstone. Its AST is TypeScript-shaped, ties into its own arena model, and is not a replacement for
  Brimstone's parser.
- For JS parsing speed, Oxc's parser is the reference (2.5x Brimstone's speed). Brimstone has already rejected using Oxc's
  AST, because that would mean rewriting its 1,845-line analyzer and 10,767-line generator; adapting Oxc's techniques is the
  chosen path.

## How the tsrs port was organised (for our own agent-driven ports)

From tsrs's own documents, plus Cloudflare's post and InfoQ for the people and numbers:

- **People and scale.**
  - Max Schwenk (Owner.com) directed agents and wrote no code himself (InfoQ). The agents were led by Claude Opus 5.5.
  - The spec was the Go TypeScript 7 source plus TypeScript's 15,197 conformance cases.
  - Result: 572k lines of Rust in 666 source files on 2026-10-21 (`notes/unsafe-audit.md`).
  - The suite passed 13,458 cases in early October (`mem-lazy.md` gates); news coverage at the announcement reported 4 failing of 13,462.
- **The rule that made it work: a mechanical, faithful port** (`docs/PORTING.md`).
  - Same algorithms, same function decomposition, same order of operations and same diagnostics. "Improvements" count as bugs.
  - Every Rust function must be recognisable next to its Go original.
  - Optimisation came only afterwards, behind switches, each with numbers. Our porting guidelines say the same; tsrs shows
    it scales to a compiler.
- **Agent working rules** (`docs/PORTING.md`, "Working rules for agents").
  - One crate per agent, each with its own `CARGO_TARGET_DIR`.
  - Commit only your own paths; never `git add -A`, never rebase, reset or stash.
  - `cargo check` must be clean before finishing, and every `todo!()` left behind is listed in the report.
  - Read the Go function and write the Rust function, not from memory of the old TypeScript checker.
- **Oracles.** Small Go programs inside the reference module (`tools/oracle/*`, 20 of them) dump ASTs, binder output,
  emitted code, LSP answers and so on. They are compared with the Rust side on every corpus file.
- **Upstream sync by agents** (`docs/PORT_AUTOMATION.md`).
  - An hourly workflow picks up each TypeScript nightly.
  - An agent (OpenCode with Kimi K2.7 Code, then K2.6 as a fallback, on Cloudflare Workers AI) ports the diff on a runner
    with no write credentials.
  - A separate fresh runner checks the patch and publishes it: protected paths rejected, Git hooks disabled.
  - Only one sync PR is open at a time, and a failure opens a blocker issue.
  - This is the shape our weekly `lucina-rs upstream check` could take for Servo and Brimstone upstream.
- **Defaults.** The default mode reproduces the reference exactly. The fast techniques are opt-in (`--fast`) until proven on
  outside corpora, because some changed diagnostics in rare checker-order cases (`notes/open-history-dependence.md`).

## Status and how to keep this page

- When a technique lands in our code, change its status and add our own before/after numbers with the commit.
- When we reject one, move it into a "Rejected by us" list with the measurement.
- Re-read tsrs `docs/RUST.md` and the newest `notes/mem-round*.md` and `perf-*` notes when its version changes.
  - Version read: 0.23.0 (TypeScript 7.1.0-beta, `fc384313`).
  - Oxc version read: `76c53ceb`.

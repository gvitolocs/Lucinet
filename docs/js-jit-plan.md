# Faster JavaScript on Brimstone: plan

Written 2026-11-05, after LucinaNet rendered example.com, Hacker News and Wikipedia on the Rust engine (branch js-rust,
`evidence/js-rust/`). **This is a plan; no code for it exists yet.** Statements about run-time behaviour cite a log or a
document; everything else is labelled as an estimate. It builds on [js-engine-plan.md](js-engine-plan.md) § "Native code: a
later step" (Cranelift compile cost, Juno's kernel support for executable pages, security) and does not repeat those tables.

## The architecture: three layers on Brimstone

```text
  a page loads ──────────────┬──────────────────────────────────────────────────┐
                             │ known library? (hash or structural match)        │ the page's own scripts
                             ▼                                                  ▼
 ┌──────────────────────────────────────────────┐  ┌──────────────────────────────────────────────────────┐
 │ 1. NATIVE LIBRARIES, AHEAD OF TIME           │  │ 2. PAGE CODE CONVERTED AT LOAD, IN MILLISECONDS      │
 │                                              │  │                                                      │
 │ React, jQuery, lodash, polyfills ... chosen  │  │ parse → bytecode → interpreter          (today)      │
 │ by the profile, ported or translated to Rust │  │      → baseline JIT: bytecode to machine code         │
 │ at build time, compiled into the browser     │  │      → optimising tier: shapes, inline caches,       │
 │                                              │  │        unboxed numbers, inlining                      │
 │ proved against the original JS: differential │  │                                                      │
 │ tests, Verus; any mismatch or failed guard   │  │ no rustc here: Perry needed 31-325 s per page        │
 │ runs the original JS instead                 │  │ script; a JIT compiles in microseconds per op        │
 └──────────────────────┬───────────────────────┘  └───────────────────────┬──────────────────────────────┘
                        │      compiled page code calls libraries directly  │
                        └──────────────────────┬────────────────────────────┘
                                               ▼
 ┌──────────────────────────────────────────────────────────────────────────────────────────────────────┐
 │ 3. BRIMSTONE'S RUNTIME, SHARED BY BOTH                                                               │
 │ objects and shapes · moving GC with a non-moving host space · realms · promises and jobs · modules   │
 │ the SpiderMonkey C API in Rust (mozjs_sys) that Servo's DOM bindings call                            │
 └──────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

1. **Native libraries, ahead of time.** The JavaScript libraries that take the most time on real pages are ported or
   translated to Rust, compiled into the browser and recognised when a page loads them. Each is checked against the original
   by differential tests and falls back to the original JavaScript on any mismatch.
2. **Page code converted at load, in milliseconds.** A page's own scripts cannot go through Rust source: `rustc` takes seconds to
   minutes. The fast conversion is JavaScript straight to machine code: a baseline JIT in Brimstone, then an optimising tier with
   shapes and inline caches. Today this layer is Brimstone's parser, bytecode generator and interpreter.
3. **Brimstone's runtime underneath:** objects, the GC and the DOM bindings that both layers share, so code from layer 2 calls
   layer 1's natives as ordinary functions, with no conversion of values between them.

**Order, each step with a measured gain before the next:** profile real pages → near-instant load-time conversion (the
next work item, owner 2026-11-05: compiled-code cache, lazy compilation, a faster parser) → the library shortlist (to the
coordinator before anything is built) → the baseline JIT → the first translated library → the optimising tier. The interpreter keeps
priority over all of it until it passes the parity run.

## Where JavaScript time goes

Measured with the in-engine sampling profiler (`LUCINANET_JS_PROFILE=<prefix>`, mozjs_sys `engine/profile.rs`): a timer thread
requests an interrupt every 1 ms; Brimstone answers at the next loop back edge or function entry and the glue records the stack,
weighted by the time since the request. A sample that waited more than three intervals is *delayed*: the engine was outside JS
(parsing and compiling a script, the DOM, layout, or idle between scripts). Delayed time is reported as one total and kept out of
the per-script tables. `perf` is not available to unprivileged users on the build host (`perf_event_paranoid` 4).

Brimstone builds of 2026-11-07 (LucinaNet-js `8da0b5b`, fork `a4022507` with lazy generation), the build host x86-64 at Tctl 94-96 °C,
single runs:

| Page | Render | Sampled inside JS | Delayed (outside JS) | Functions never compiled |
|---|---|---|---|---|
| example.com | 1.0 s | ~0 | 1.0 s | — |
| Hacker News | 2.1 s | ~0 | 2.1 s | 36 of 42 stubs |
| Wikipedia (Rust article) | 1.2 s | ~50 ms | 1.0 s | 697 of 1,403 stubs (50%) |
| discord.com | 1.8 s | ~85 ms | 1.6 s | 2,381 of 3,439 (69%) |
| discord.com/login (the 12.9 MB app) | 3.9 s | ~10 ms | 1.9 s | 17,576 of 18,722 (94%) |
| youtube.com | 2.8 s (5.7 s before lazy generation) | ~150 ms | 1.7 s | 36,137 of 41,458 (87%) |
| bbc.com/news | 2.4-8.1 s (network varies) | | 2.0 s | 5,119 of 7,376 (69%) |
| github.com/servo/servo | does not complete in 120 s | | | 5,528 of 6,983 (79%) |

**On these page loads JavaScript execution is small; compiling and the DOM are what cost.** A baseline JIT would barely change
these renders; load-time conversion (this section) and the DOM come first. The JIT question reopens for interactive use
(scrolling feeds, the YouTube player's SABR client, Discord after login), measured separately.

## Next work item: near-instant load-time conversion

Big sites ship one or two huge scripts. Phase by phase, measured on the captured scripts with `tools/parsebench` (the build host, Ryzen 5
7600 at Tctl ~95 °C, best of 3-5):

| Script | Source | Parse | Scope analysis | Bytecode generation | Total eager | Total lazy (fork `a4022507`) |
|---|---|---|---|---|---|---|
| Discord web bundle | 12.6 MB | 524 ms | 254 ms | 792 ms | 1,570 ms (1,022 ms in a later run) | 488 ms |
| YouTube kevlar_base (watch page) | 10.5 MB | 209 ms | 106 ms | 271 ms | 587-686 ms | 328 ms |
| YouTube player base.js (a5c2aafe) | 2.6 MB | 60 ms | 38 ms | 94 ms | 192-204 ms | 111 ms |

Correction (2026-11-07): an earlier version of this table gave per-site totals from `tools/compilebench` (Discord 2,370 ms,
YouTube 1,761 ms). That tool handed a parsed script to `compile_parsed_script`, which re-parses when the parse options differ from
the context's, so its "generation" column included a second parse. The figures above time each phase directly.

The laptop's Cortex-A76 cores: a cross-built `parsebench-lazy` (aarch64 musl) is ready; the run waits for the laptop lock.

### Step 1: where the time goes

A sampling profile (pprof-rs, SIGPROF) of the three phases on the Discord bundle:

- **Scope binding maps** (`IndexMap<&Wtf8Str, Binding>`, hashing identifier text) take 10-17% of every phase, plus 7% of parsing in
  `ScopeTree::push_new_ast_scope_node`. Interning identifiers to integer atoms in the lexer (oxc, V8) removes the text hashing.
- **Speculative arrow-function parsing.** Every assignment expression is first parsed as a non-arrow expression under a saved parser
  state and re-parsed as an arrow function on failure. A cover grammar removes the save/restore and the double parse.
- **String interning during generation** (`InternedStrings::get_generator_cache_wtf8_str`) is about 16% of generation.

### Step 2: parser speed

oxc 0.157 (MIT) parses 2.5x faster than Brimstone (Discord bundle 213 against 524 ms; kevlar 97 against 209 ms) but its scope
analysis (oxc_semantic) is slower than Brimstone's own. Feeding Brimstone's generator from oxc's AST means rewriting the analyzer
(1,845 lines) and the generator (10,767 lines): **rejected**. Adopting oxc's techniques in Brimstone's parser is **adapt**.

First technique, the arrow-function cover grammar (fork branch `arrow-cover`, written by Mistral Vibe): it removes every
`try_parse` from the parser and compiles, but test262 has 14 new failures (arrow parameters with defaults, rest and destructuring:
parameter scopes and early errors), 44,932 pass against 44,946. Being fixed; no merge with new failures.

### Step 3: lazy compilation

**Stage A, merged** (fork `a4022507` on `lucinanet-engine`; written by Mistral Vibe after the Claude lane ran out of quota, checked
here): a nested function's bytecode is generated on its first call; the script's AST stays alive for its stubs.

- test262: 44,946 pass and the same 1,090 failing tests with lazy generation on, off, and on the base branch; integration 233/233.
- Whole-script compile halves: kevlar 686 → 328 ms, base.js 204 → 111 ms, Discord bundle 1,022 → 488 ms (`parsebench-lazy`).
- In the browser 50-94% of functions are never compiled (table above); the YouTube homepage renders in 2.8 s instead of 5.7 s.
- **Cost: memory.** Each stub keeps its script's whole parse tree alive. Compiling kevlar + base.js and keeping them: eager RSS
  102 MB (176 MB after the first GC grows the semispace), lazy 348-361 MB: about 250 MB of retained AST for 13 MB of source,
  roughly 19 bytes per source byte. On the YouTube watch page with media this shows as 684 MB RSS against SpiderMonkey's 396 MB
  (lucinanet, 2026-11-07). `LUCINANET_JS_LAZY=0` turns lazy generation off for an A/B (LucinaNet-js `c01779c`).

**Stage B (next): keep no AST for uncalled functions.** After scope analysis, a stub needs only its source range and the results
of the analysis for its own scope (which outer bindings it captures and where they live); on its first call the function is
re-parsed from the source text and generated against that saved scope description, as V8 re-parses lazy functions. Brimstone's
direct-eval path already analyses code against runtime scopes (`analyze_for_eval`), which is most of the machinery.

**Until stage B: a budget, trimmed at idle (done 2026-11-07).** Fork `4a891951` tracks the parse arenas pending stubs keep alive
(`embed::retained_parse_bytes`) and `embed::trim_lazy_programs(budget, deadline)` generates the stubs of the largest program until
they fit, in time slices. The glue (`mozjs_sys::engine::lazy_trim::idle_trim`, LucinaNet-js `fe5e3a8`) runs one slice against
`LUCINANET_JS_PARSE_BUDGET_MB` (default 64); LucinaNet calls it in the script thread's idle time after the load event, so the
load does not pay, and `JS_MaybeGC` (a suspended window) runs one too. Measured on kevlar + base.js kept compiled: lazy 361 MB
RSS, after a full trim 132 MB (214 MB after the next GC; eager 176 MB); the trim generated 60,657 stubs in 808 ms of slices on
the build host, about twice eager generation's cost, which is the price of not paying it during the load.

### Step 4: a per-function cache that survives new releases

A whole-script cache keyed by content hash helps until the site ships a new bundle: Discord's main bundle was unchanged between
2026-11-04 and 11-05, but it shipped four bundles between 10-24 and 11-04, and YouTube ships a new player (`base.js`) every few
days. Keyed per function, consecutive releases reuse (tool: `tools/parsebench` `fndiff`):

| Key | Discord 10-24→10-27 | 10-27→11-03 | 11-03→11-04 | YouTube player ef321720→a5c2aafe |
|---|---|---|---|---|
| (a) exact function text | 92.7% fn / 75.6% bytes | 81.1% / 54.0% | 81.0% / 48.4% | 35.3% / 11.2% |
| (b) nested bodies replaced by a placeholder | 93.2% / 76.7% | 82.2% / 55.8% | 82.7% / 50.6% | 36.1% / 11.5% |
| (c) (b) alpha-renamed (identifiers numbered by first use, strings normalised) | 99.1% / 85.8% | 94.8% / 76.5% | 98.1% / 80.0% | **97.5% / 78.0%** |

Closure Compiler re-minifies every name on each YouTube player release, so exact-text keys reuse almost nothing; the structure is
unchanged for 97.5% of functions. The cache therefore keys a function's bytecode by its alpha-renamed structure and, on a hit,
remaps the bytecode's constant table (identifier names, string constants) to the new names. Alpha-renaming (rather than replacing
every name by the same placeholder) keeps `a+b` and `a+a` apart, so a hit has the same binding structure. A function can only be
looked up after the script is pre-parsed far enough to find its boundaries and names, so the cache builds on stage B.

### Step 5: known bundler patterns

To be measured now that laziness has landed: how much of what remains is webpack's runtime and module wrappers, Babel/TypeScript
helpers, regenerator and core-js, and whether a precompiled native fast path (layer 1's mechanism) for each beats compiling it.

### Correctness found on the way (YouTube, 2026-11-07)

- Every Window realm lacked the Annex B builtins (`String.prototype.substr`, `escape`, `Date.prototype.getYear`, `RegExp.prototype.compile`):
  `embed::new_global` skipped `install_optional_globals`. YouTube's player and kevlar failed on `substr`. Fixed in fork `ce235b3a`.
- Structured clone (LucinaNet-js `4f9150e`, Mistral Vibe) rejected Servo's API version on read (104 errors per watch page). Fixed in
  `5488ab1`.
- With both, the watch page builds fully and plays on Brimstone like on SpiderMonkey (lucinanet's media build, 2026-11-07).
- WebAssembly is absent. YouTube plays identically on SpiderMonkey with wasm off (lucinanet), so it is not on YouTube's path;
  Rive animated icons and Discord's libdiscore need it. Candidates: wasmi (interpreter, MIT/Apache) behind the JS API first.

## Layer 1: native libraries, ahead of time

The owner's idea: pages ship the same libraries again and again (React, jQuery, Vue, polyfills, compression, JSON and crypto
helpers). Where one of them dominates a profile, run a Rust implementation with identical observable behaviour instead.

Order: measure first; then cheap wins; then substitution and translation for what the profiles show; the shortlist goes to the
coordinator before anything is built.

### How a native library is installed: Brimstone's builtin machinery

Brimstone's own builtins (`Array.prototype.map`, `JSON.parse`, `Math`...) are Rust functions of one signature
(`fn(cx, this_value, arguments) -> EvalResult<Handle<Value>>`, `RuntimeFunctionPtr`, written with the `runtime_fn!` macro),
registered under a 16-bit runtime-function id and turned into function
objects by `BuiltinFunction::create` / `create_custom` (`runtime/builtin_function.rs`, `intrinsics/rust_runtime.rs`,
`intrinsics/intrinsics.rs`). The embedding API already registers host natives the same way (`embed::new_native_function`,
used by every Servo DOM method today). A native library function is therefore just another builtin: when the matcher
recognises a library at load, the loader lets the original script run, then replaces the hot functions on the objects it
created (`_.debounce`, `pako.inflate`, a polyfill's `Array.prototype.flat`) with builtins whose Rust bodies implement the same
behaviour, keeping the original function object reachable for the fallback. Nothing new is needed in the engine for this:
installation, calling convention, exceptions, GC rooting and realms are the existing builtin paths. The work per library is the
Rust body and its differential tests.

What that makes routine, and what not, by kind of library (estimates, to be checked against the profiles):

| Kind | Examples | Fit | Why |
|---|---|---|---|
| Pure data utilities | lodash/underscore collection and string functions, base64, URL/query parsing, UUID, hashing (MD5, SHA), deep-equal/clone | **easy** | plain values in and out; behaviour fully specified by the library's tests; Perry measured 1.7-2.8x on this kind even without shapes |
| Codecs and parsers | pako/fflate (zlib inflate: Discord's gateway), protobuf decoders, msgpack, markdown parsers (marked, markdown-it), JSON with revivers | **easy to medium** | byte-oriented hot loops, a Rust crate often exists (`miniz_oxide`, `prost`, `pulldown-cmark`); care with exact output for malformed input |
| Polyfills | core-js, regenerator-runtime, Promise/fetch/Intl shims | **easy, often nothing to port** | most test for a feature and do nothing when Brimstone has it; the cost is parse and compile, which the bytecode cache removes |
| Date and number formatting | moment, date-fns, intl-messageformat | **medium** | pure functions, but locale data and time zones must match the library's own tables, not ICU's |
| Immutable-state helpers | immer, Redux reducers' helpers | **medium to hard** | operate on page objects through proxies and freezing; behaviour visible to page code at every step |
| UI frameworks | React, Vue, Preact, lit | **hard, and probably not worth it** | the time is in page callbacks (components, hooks, effects) and DOM calls, not in the library's own loops; a native reconciler would call back into JS on almost every step. These gain from layer 2 (JIT) instead |

### Cheap wins

- **Polyfills.** A polyfill for something Brimstone or Servo already implements costs parse and run time for nothing. Most guard
  themselves with a feature test and do nothing; the cost is parsing. Measure how many bytes of polyfill a page loads.
- **Lazy function compilation and a bytecode cache** (js-engine-plan.md items 3 and 4) help every library at once and come
  first.

### Substitution by hash or structure

Recognise a library when a script loads (content hash for exact builds; a structural fingerprint of the top-level function
shapes for minified variants) and bind its hot entry points to Rust natives. Rules:

- identical observable behaviour: same return values, same exceptions, same order of calls into page callbacks, same property
  definitions visible to the page;
- the original JavaScript stays loaded and is used on any guard failure (unknown version, monkey-patched prototype, an argument
  type the Rust side does not handle);
- differential tests against the original on Brimstone for every substituted entry point, and Verus on the Rust side's
  invariants (bounds, no panics on page-controlled input).

### A JavaScript-to-Rust translator (owner's yes, 2026-11-05)

For the libraries on the measured shortlist, translate the JavaScript to Rust at build time instead of rewriting it by hand.

Prior art (researched by the project lead): no usable open-source JavaScript-to-Rust translator exists, only paid AI converters.
The nearest ahead-of-time compilers for JavaScript are Porffor (JavaScript to Wasm or C) and Static Hermes (typed JavaScript to
native code, with an interpreter fallback for `eval`); both measure themselves on test262. depyler (Python to Rust) checks
equivalence with property-based tests. The best recorded method comes from C to Rust: C2Rust translates mechanically, then an AI
rewrites slice by slice, with differential and symbolic equivalence checks (RustAssure, ASE 2025).

Design:

- **The translator** is written in Rust on Brimstone's own parser and scope analysis. It emits Rust that runs against
  Brimstone's object model (objects, closures, prototypes, exceptions; generators and async functions lowered as the bytecode
  generator lowers them), because page code passes its own objects and callbacks into libraries. The gain is no bytecode
  dispatch: it is an ahead-of-time compiler that writes Rust instead of C.
- **Scope:** only libraries on the shortlist, translated at build time and compiled into the browser, recognised at load with
  the same matcher as substitution. A site's own scripts stay on the interpreter and later the baseline JIT: `rustc` on the
  device is far too slow.
- **Clean-up:** an AI pass (Mistral Vibe and local Qwen) rewrites hot functions that take plain data into typed, idiomatic Rust,
  one slice at a time, each slice checked before the next.
- **Equivalence:** test262 for the translator itself; per library, differential tests against the original JavaScript on
  Brimstone, plus property-based and, where possible, symbolic checks; Verus on the Rust pieces' invariants; fall back to the
  original JavaScript on any mismatch.
- The first candidate library and its measured speed-up get named here once a prototype exists.

#### Optimising the translated code (2026-11-05)

Translating JavaScript naively into calls on Brimstone's generic object operations saves only the interpreter's dispatch: every
property access still walks a shape, every `+` still checks tags, every call still builds a frame. How well the output is
optimised decides whether the translator pays. The design follows the prior art below; every technique is measured on one
shortlisted library before the next is added, and the gain of each is reported separately.

Prior art (gathered by the project lead; the figures are the authors' own and not yet re-measured here):

| Project | What it is | Lesson for us | Verdict |
|---|---|---|---|
| Perry (PerryTS/perry, MIT) | TypeScript to native, written in Rust on SWC and LLVM | measured on the build host (LucinaNet main 656656c9d1, `docs/research/perry-vs-brimstone.md`): Richards/DeltaBlue 260-329 against Brimstone's 948, because 759 property sites stay on generic helpers; 2.9x slower than Brimstone on a lodash workload, with a wrong result; 1.7-2.8x faster only on plain number and string kernels (base64, MD5, JSON); minutes to hours to compile page-sized scripts. Worth taking: whole-program value-flow facts with guarded fast paths and complete generic fallbacks, a ledger naming every site left generic and why, and the rule that a declared type is never a representation proof | **reference**, not a base: the lesson is that a translator without shapes and inline caches in its output loses to the interpreter on object-heavy code |
| Hopc (Manuel Serrano) | JavaScript to C ahead of time | type inference plus inline caches compiled into the C, including caches for property names unknown at compile time (CC 2020, Serrano and Findler); sealed classes, up to 56% faster (ECOOP 2022); "The False Lead of Optimizing Inline Caches" (arXiv 2502.20547): IC tuning alone is not where the time is | **reference**: the design closest to ours |
| Static Hermes / Hermes V1 | typed JavaScript to native code, interpreter fallback for `eval` | fallback to an interpreter keeps full semantics; types make the fast code | reference |
| Porffor | JavaScript to Wasm or C | measures itself on test262 | reference for the test method |
| Shed Skin / Codon / Nuitka | Python ahead-of-time compilers | Shed Skin infers types for implicitly typed code, median 12x over CPython; Codon is reported at 10-100x (unverified); Nuitka compiles without inference and gains little. The gain comes from type inference, not from compiling | the lesson behind technique 1 |

Brimstone already has what techniques 2 and 3 build on: shapes with transitions (`runtime/shape.rs`, `transitions.rs`), inline
caches for named property gets and sets, global properties and constructors (`runtime/bytecode/cache.rs`), and NaN-boxed values
in which int32 and doubles are never heap-allocated.

Techniques, in the order they will be tried, each measured on the same library and pages:

1. **Type inference with offline feedback.** Infer types over the whole library, then add the types and shapes seen while
   profiling real pages (the interpreter's inline caches record them), as a JIT would use feedback, but offline. Generate a
   specialised fast path per function for the observed types, behind cheap guards (a shape compare, a tag test) that fall back
   to the generic translated path, or to the interpreter for anything the translator does not handle.
2. **Shapes and inline caches in the generated code.** Property loads and stores on a known shape compile to a guard and a fixed
   slot offset using Brimstone's shapes; caches keyed on the property name for computed accesses (Hopc's CC 2020 design). Hopc's
   2025 paper is the warning: measure how much time property access really takes before tuning caches.
3. **Unboxed numbers and no temporaries.** Keep int32 and f64 in Rust locals (`i32`/`f64`) where inference proves the type,
   with overflow checks that fall back to the double path; escape analysis so that objects that never leave a function (option
   bags, iterator results, small arrays) are never allocated.
4. **Direct calls and inlining.** Calls to functions known at translation time (module-local functions, methods on a sealed
   prototype) become direct Rust calls that rustc can inline, guarded by an identity check on the callee; closure conversion so
   captured variables live in a Rust struct, not a heap environment, when nothing else can see it.
5. **Leave the rest to rustc and LLVM, and read what they emit**: check the assembly of the hot functions (`cargo asm`) for
   remaining tag checks, bounds checks and calls into the generic runtime, and feed what is found back into steps 1-4.

Each step's result goes in a table here: library, function, interpreter time, naive translation, and after each technique,
with the binary size added. The fallback rule holds at every step: any guard failure or mismatch runs the original JavaScript.

### Worth it?

To be filled from the profiles: per library, the share of page JavaScript time it takes on the pages measured, how many of
those pages ship it, the expected gain (translator alone, translator plus typed clean-up, hand substitution), the size of the
Rust it adds to the binary, and a verdict. Libraries below about 5% of JavaScript time on the pages that ship them are not worth
a substitution.

## Layer 2: page code to machine code at load

### Survey

| Project | What it is | Backend | Licence | Verdict |
|---|---|---|---|---|
| Brimstone | our engine; no JIT and none planned upstream | — | MIT | base |
| Boa upstream | no JIT; maintainers want an IR first (discussion #4487) | — | MIT | reference |
| rubys/boa `cranelift-jit` (2026-03) | prototype: 109 of 196 opcodes, compiles a function after 10 calls | Cranelift | MIT | **reference**: self-reported V8 suite NavierStokes 2.16x, Crypto 1.61x, Richards 1.45x, but RayTrace 0.86x and EarleyBoyer 0.91x; with no inline caches or type feedback, object-heavy code got slower |
| stator | claims a Maglev-style tier | hand-written, x86-64 only | MIT | reference only (unaudited, no arm64) |
| just-engine | numeric-only JIT | Cranelift | — | reject |
| Cranelift | production code generator (Wasmtime) | — | Apache-2.0 WITH LLVM-exception | **adopt** for an optimising tier, or for the baseline if its compile time is acceptable on the A55 |
| Winch | Wasmtime's single-pass Wasm baseline, no IR | hand-written | Apache-2.0 | reference design; about 7x faster compile than Cranelift (derived from the TPDE paper, arXiv 2505.22610) |
| dynasm-rs | run-time assembler, x86-64 and arm64 | — | MPL-2.0 | **adapt** candidate for a Sparkplug-style template baseline |

Published gains, all self-reported by the vendors: V8 Sparkplug gave Speedometer 5-10% and 5-15% of main-thread time on real
sites ([v8.dev/blog/sparkplug](https://v8.dev/blog/sparkplug)); SpiderMonkey's Speedometer went 901 ms → 676 ms with the
baseline interpreter and → 633 ms with the baseline JIT, page load 2-8% faster, and the JIT threshold was raised from 10 to 100
calls because compiling hurt large pages (hacks.mozilla.org, 2019-08); JSC's baseline runs about 1.71 ns per bytecode against
3.97 ns for its interpreter.

### Design

The owner asked for a Cranelift baseline. The evidence above says the first tier's cost is compile time, so the plan decides by
measurement, not by preference:

1. **Measure Cranelift on Brimstone's own functions** on the laptop's A55 and A76 cores: compile time per bytecode op for the
   functions the profiles mark hot, with `single_pass` and `backtracking` register allocation. js-engine-plan.md measured
   23-111 µs per simulated op on the build host; a function that runs fewer than a few thousand times does not repay that.
2. **If Cranelift repays on hot functions** (expected for loops and the hottest few hundred functions per page): a Cranelift
   baseline that keeps the interpreter's frame layout, as Sparkplug does. GC roots, exceptions and stack traces stay as they are;
   no stack maps, no deoptimisation. Most opcodes call the existing Rust helpers; about 20-30 get inline fast paths (int32
   arithmetic, comparisons, jumps, local and argument access, property loads through the existing inline caches in
   `bytecode/cache.rs`). Compile on a background thread from a copy of the bytecode, because the GC moves objects.
3. **If Cranelift's compile time is the limit**, a template baseline with dynasm-rs for the cold-but-warm middle, with
   Cranelift kept for the hottest functions (a later optimising tier).
4. Later: type feedback in the inline caches, then on-stack replacement at loop headers for long-running loops.

Threshold, tiering and code memory: compile after N calls or loop iterations (start at SpiderMonkey's 100), a code cache per
realm, W^X by double mapping through `memfd_create` (Juno has it; see js-engine-plan.md § Juno's kernel), and no rewriting of live
code, so no `membarrier`.

Security: Cranelift had an arm64 miscompile (CVE-2026-34971, fixed in Wasmtime 36.0.7/42.0.2/43.0.1): pin it and track its
advisories. Mask index loads (Spectre). Constant blinding is expensive (NDSS 2015/2017) and stays off unless a threat model asks
for it. Rust does not make generated code safe.

Size (estimate, unmeasured): 4-8 weeks of agent time for step 2, arm64 first, x86-64 for development on the build host.

### What Verus can cover

Generated machine code is out of Verus's reach. The pieces around it are not:

- the tiering counters and thresholds (no overflow, a function is compiled at most once per bytecode version);
- the code-memory allocator: regions never overlap, a page is never writable and executable through the same mapping, freed
  code is unreachable from every realm's table first;
- the frame layout contract between the interpreter and compiled code: register-file slots in bounds for every opcode's
  operands, the same check that `bounds.rs` already proves for native frames;
- inline-cache shape checks: a guard always precedes the slot load it protects.

Plant a bug in each and show the proof fails, as `scripts/boundary-mutants.sh` does today.


## Layer 3: Brimstone's runtime, shared

Both layers run on the same runtime, so nothing is converted at their boundary:

- **Values and objects.** NaN-boxed values (int32 and doubles never allocate), shapes with transitions, inline caches for named
  properties, globals and constructors (`runtime/shape.rs`, `transitions.rs`, `bytecode/cache.rs`). Layer 2's compiled code and
  layer 1's translated libraries read and write the same objects through the same shapes.
- **GC.** A copying collector with a non-moving, mark-swept host space for what Servo holds untraced or by address: DOM
  reflectors, globals, proxies, promises, module records (fork rounds 1-5). Compiled code keeps the interpreter's frame layout,
  so the GC finds its roots without stack maps.
- **The DOM.** Servo calls the engine through mozjs_sys, SpiderMonkey's C API reimplemented in Rust (790 of 1,235 functions on
  2026-11-05). DOM methods are natives with JIT info (fork round 4), so a later tier can call them without the generic path.
- **Work here that helps both layers first** (js-engine-plan.md): lazy function compilation, a bytecode cache keyed by script
  hash on `/data`, and GC tuning. These come before the JIT if the profiles say parse and GC time dominate.
- **A compiled-code cache (2026-11-05): the first cheap win.** Scripts arrive as source on every load, usually with their
  libraries bundled into the same file, and Brimstone parses and generates bytecode for every function each time (a search of its parser,
  bytecode generator and VM finds no lazy compilation; "lazy" appears only for function names). A cache of the generated bytecode keyed by the script's content hash, on `/data`, as Chrome's code cache does,
  skips both on a repeat visit. `brimstone_serialized_heap` (the fork's heap serializer, used for its own startup snapshot) is the
  starting point for writing bytecode objects out and mapping them back.

  Measured parse and bytecode-generation time per load, unique scripts of each site as captured on 2026-11-04 (tool:
  `~/scratch/lucinanet/js-engine/tools/compilebench`, best of 3, the build host x86-64 at Tctl 96 °C with other builds running; the
  laptop's cores are slower):

  | Site | Unique scripts | Source | Parse + analysis | Bytecode generation | Total per load | Largest |
  |---|---|---|---|---|---|---|
  | Hacker News | 1 | 5 KB | 0.2 ms | 0.1 ms | 0.3 ms | — |
  | Wikipedia (startup) | 5 | 0.1 MB | 2.1 ms | 1.3 ms | 3.4 ms | 71 KB ResourceLoader startup, 3.2 ms |
  | GitHub | 127 ES modules | 5.3 MB | (modules timed together) | | 606 ms | code-view 909 KB, 112 ms; primer-react 72 ms; react-core 57 ms |
  | discord.com | 351 | 18.1 MB | 1,100 ms | 1,270 ms | **2,370 ms** | web bundle 12.9 MB, 1,843 ms |

  So on a repeat visit a cache can save up to about 2.4 s on Discord and 0.6 s on GitHub per load on the build host, less the time to
  read and validate the cached bytecode (not yet measured; it is a memory map plus pointer fix-ups). Discord's render takes
  2.0 s on SpiderMonkey, which compiles lazily: lazy function compilation (generate bytecode for a function on its first call)
  attacks the same cost on first visits and should be measured next to the cache. Both come before the JIT.
- **Soundness.** An unsafe-Rust audit (2026-11-05) found aliasing and GC-reentrancy bugs in the glue and the fork's embedding;
  their fixes land before any compiled code depends on these invariants.

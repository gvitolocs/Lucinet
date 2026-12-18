# Perry vs Brimstone as LucinaNet's JavaScript engine

Measured 2026-11-04/05 on the build host. Asked by the owner (2026-11-05): "try that instead of Brimstone now, I have the feeling we
might not need it at all". This page answers with measurements. Nothing in LucinaNet's engine or build changed.

## Verdict

**Perry cannot replace Brimstone in LucinaNet, and it isn't a usable accelerator next to it either. Keep Brimstone. Use Perry
as a reference for the JS-to-Rust translator track, not as its base.**

The three reasons, each measured below:

1. **Compiling page scripts ahead of time is far too slow.** Perry needs 5-13 s for a 2 KB script, 31-72 s for Wikipedia's 71 KB
   startup script (12.5 s at LLVM -O0), 325 s for a 219 KB Discord chunk, and more than 15 minutes for Discord's 1.28 MB chunk,
   its 12.9 MB main bundle (still lowering, 3.6 GB RSS) and a 128 KB slice of the V8 benchmark suite. The whole 457 KB suite was
   still compiling after 8 h 19 min. Brimstone parses and starts every captured site script in 0.04-0.58 s (3.7 s for the 12.9 MB
   bundle). This is on a desktop Ryzen 5 7600, not the laptop, and Juno has no linker or C toolchain to run Perry at all.
2. **The fallback for code that only exists at run time is a small, slow interpreter.** Every page script is that kind of
   code. Perry's linked interpreter (`perry-runtime/src/dyn_eval`, 6.2k lines) rejects `class`, generators, `async`, `with`,
   `new.target` and dynamic `import()`, gets per-iteration `let` closures wrong, and runs 22-27× slower than Brimstone.
3. **Its native code is not faster than Brimstone on object-heavy code.** On Richards and DeltaBlue (ES5 constructor/prototype
   style, like most of the web) Perry's compiled binary scores 260-329 against Brimstone's 948, because 759 property sites in
   Richards stay on generic runtime helpers. On a lodash workload it is 2.9× slower than Brimstone **and returns a wrong
   result** (`_.uniqBy` keeps all 50,000 records instead of 4,850). React `renderToString` runs at Brimstone's speed. Perry does
   win, 1.7-2.8×, on plain number/string kernels (base64, MD5, JSON, regexp-dna). Node's JIT beats both everywhere.

On top of that, Servo's script crate needs things Perry has no form of: a SpiderMonkey-style C API, host classes with trace
hooks, non-moving DOM reflectors (Perry's nursery is copying), realms and cross-script globals (Perry compiles one closed
program per executable).

What Perry does well, and is worth learning from: whole-program value-flow facts with guarded fast paths and complete generic
fallbacks, a fallback-diagnostics ledger that names every site left generic and why, NaN-boxing with 5-byte inline strings, and
its rule that a declared type is never a representation proof. See [What to take from Perry](#what-to-take-from-perry).

## Setup

| | Version | Notes |
|---|---|---|
| Perry | release v0.5.1664 (2026-11-01), `perry-linux-x86_64` | source read at `f203d29d` (2026-11-05), the build host `~/Projects/AI/perry` |
| Brimstone | upstream main `64d6698`, `cargo build --release --locked --bin bs` | the commit the LucinaNet fork is based on; built in a scratch target dir |
| Node | v22.23.4 | `node` (V8 with JIT) and `node --jitless` (V8's Ignition interpreter only) |
| Host | the build host, AMD Ryzen 5 7600 (6 cores / 12 threads), 60 GB | Tctl 93-96 °C, other sessions building; runs CPU-capped with `systemd-run --scope -p CPUQuota=` |

Perry was not built from source: its build needs LLVM 22 development files (`llvm-config` 22), the build host has LLVM 18 and 21, and
installing `llvm-22-dev` needs sudo. The official release binaries were used instead (hashes checked against the release's
`.sha256` files). Wall times are noisy because the build host was hot and shared; CPU (user) time is given beside them.

Raw results are in [`perry-vs-brimstone-data/`](perry-vs-brimstone-data/) (see [Raw data](#raw-data)).

## What Perry is

A TypeScript/JavaScript-to-native compiler in Rust (2026, MIT, 2.5M lines of Rust across ~80 crates). SWC parses, Perry lowers to
its own HIR, runs a whole-program value-flow analysis (`perry-wpfacts`), and emits LLVM IR through an in-process LLVM 22. The
output links against `perry-runtime` (84 MB archive on aarch64) and, if Node APIs are used, `perry-stdlib` (159 MB). A hello
world is a 6.4 MB executable on Linux.

- **Values:** 64-bit NaN-boxing; tags for undefined/null/bools, int32, heap pointers, BigInt, strings, and short strings of up to
  5 bytes stored inline (`docs/src/internals/memory-model.md`).
- **Objects:** shapes with stable ids, shape-token inline caches; property descriptors still in address-keyed side tables
  (`docs/shape-tree-plan.md`).
- **GC:** per-thread generational tracing collector, copying nursery (2 MiB regions on Linux), old generation mark-sweep,
  precise roots through LLVM statepoints (`docs/src/internals/garbage-collector.md`).
- **Dynamic code:** `eval`/`new Function` with a source that is a compile-time constant is compiled ahead of time. Anything
  else goes to a linked tree-walking interpreter (`crates/perry-runtime/src/dyn_eval`, 6,192 lines), written for the code that
  ajv, fast-json-stringify, find-my-way and zod generate (its header says so). The limitations page says the interpreter
  "does not imply full engine parity".
- **Embedding/FFI:** `--output-type staticlib|dylib` exports `perry_module_init` for a Rust/C host; native Rust libraries are
  called through a manifest of `extern "C"` symbols with TypeScript signatures; a Node-API v10 host loads `.node` addons. All
  of these have Perry as the host or Perry calling out; none lets another program (Servo) define classes, hold traced
  references into Perry's heap, or feed it scripts.
- **test262:** a ratcheted subset, 48,814 / 53,293 = 91.6 % (`test-compat/test262/baseline.json`, test262 `42496613`, judged
  against Node 26). The subset leaves out the `eval` subtree, module-flag tests, `intl402`, Atomics/SharedArrayBuffer and tests
  needing `$262` host hooks. Brimstone claims >97 % of the language tests on the full suite (its README), with LucinaNet's own
  test262 runs in `LucinaNet-js` branch `t262-runner`.

## Language: what it accepts

21 small probes (`perry-vs-brimstone-data/probes/*.js`), each compiled with Perry and compared with Node. **All 21 gave Node's output
when compiled ahead of time:** direct and indirect `eval`, `new Function`, `with`, prototypes replaced at run time and
`Object.setPrototypeOf`, getters/setters and `defineProperty`, `Proxy`, generators, async/await with the right microtask and
timer order, `arguments` aliasing, labels, TDZ errors, strict/sloppy `this`, private fields, named-group and lookbehind
regexps, UMD wrappers, typed arrays and DataView, WeakMap/WeakRef/FinalizationRegistry.

That only holds when the source is visible at compile time. The same constructs **passed in as run-time data** (as every page
script is, from the browser's point of view) go to the interpreter (`interpfeat.js`, 22 cases):

| Result on Perry's interpreter | Cases |
|---|---|
| same as Node (15) | arrows, spread, template literals, `?.`/`??`, regexp replace with callback, try/catch/finally, labelled switch/break, destructuring with defaults, accessors, Proxy, nested eval, UMD IIFE, for-in, symbols, JSON |
| `TypeError: unsupported construct` (6) | `class`, generator functions, `async` functions, `with`, `new.target`, dynamic `import()` |
| wrong answer (1) | `for (let i...)` closures return `3,3,3` instead of `0,1,2` |

Brimstone gave Node's answer on all 22.

## Real site scripts

Captured with [`sitejs`](../../tools/sitejs/) (a Rust tool Mistral Vibe wrote for this), desktop Chrome UA, 2026-11-04.
Unique scripts: example.com 1 (2 KB, a Cloudflare script), Hacker News 1 (5 KB), Wikipedia 5 (84 KB, ResourceLoader startup
included), GitHub 127 ES modules (5.3 MB), discord.com/login 351 (18 MB, `web.*.js` alone 12.9 MB).

For each script: Perry compile (900 s cap), `node --check` (parse only), and Brimstone running it until the first missing
browser global (`document`, `performance`), which covers parse, bytecode generation and the top-level run.

| Site | Script | Size | `node --check` | Brimstone parse + run | Perry compile, wall / CPU | Perry result |
|---|---|---:|---:|---:|---:|---|
| example.com | `s.js` | 2 KB | 0.28 s | 0.09 s | 12.7 s / 2.3 s | ok |
| Hacker News | `hn.js` | 5 KB | 0.21 s | 0.24 s | 25.9 s / 5.4 s | codegen ok, `ld` env failure (see below); relinked: 10.2 s, 14 MB binary, runs to `document is not defined` like Brimstone |
| Wikipedia | inline config | 6 KB | 0.36 s | 0.19 s | 20.1 s / 2.6 s | ok |
| Wikipedia | ResourceLoader startup | 71 KB | 0.26 s | 0.15 s | 71.8 s / 23.9 s | ok, 19.4 MB binary |
| GitHub | `code-menu` (module) | 0.3 KB | 1.06 s | n/a | n/a | capture artefact: imports a sibling file that the capture renamed |
| GitHub | `vu` chunk (module) | 6 KB | 0.09 s | 0.05 s | 21.4 s / 5.7 s | ok |
| GitHub | `bz` chunk | 11 KB | 0.62 s | 0.20 s | 12.8 s / 6.2 s | codegen ok, `ld` env failure |
| GitHub | `p80` chunk | 21 KB | 0.13 s | 0.04 s | 26.7 s / 9.4 s | ok |
| GitHub | `k3` chunk | 44 KB | 0.21 s | 0.08 s | 134.9 s / 47.3 s | codegen ok, `ld` env failure |
| GitHub | `6n` chunk | 76 KB | 0.19 s | 0.23 s | 128.7 s / 55.7 s | codegen ok, `ld` env failure |
| GitHub | `h3` chunk | 323 KB | 0.10 s | 0.18 s | 154.1 s / 40.9 s | ok |
| Discord | inline bootstrap | 2 KB | 0.16 s | 0.08 s | 13.1 s / 2.2 s | ok |
| Discord | webpack chunk `738015` | 3 KB | 0.23 s | 0.15 s | 12.6 s / 2.3 s | ok |
| Discord | webpack chunk `497662` | 219 KB | 0.16 s | 0.14 s | 324.7 s / 94.2 s | codegen ok, `ld` env failure |
| Discord | webpack chunk `476523` | 1.28 MB | 0.23 s | 0.58 s | > 900 s | killed at the cap |
| Discord | main bundle `web.*.js` | 12.9 MB | 1.58 s | 3.73 s | > 900 s | killed at the cap, still in the lowering stage (before codegen), 3.6 GB RSS |

`node --check` and Brimstone times include process start (about 0.05 s for `bs`, 0.1 s for Node). Brimstone parses the whole
script before running it, so its time covers parse, bytecode generation and the top-level run up to the first missing browser
global (`document`, `window`, `performance`); the Discord chunks only register webpack modules and finish without error.

- **Every script Perry finished was accepted unchanged.** Unknown browser globals become warnings ("assuming global; resolved by
  name on globalThis at runtime"). The `ld` failures are the build host's environment: scripts that touch `XMLHttpRequest` or `fetch` pull
  in `perry-stdlib`, which links `-lssl -lcrypto`, and the build host has the OpenSSL runtime but no `libssl-dev` symlink. Codegen had
  finished in each of those. `code-menu` names a sibling file the capture tool had renamed, so that one is a capture artefact.
- Wikipedia's startup script calls `new Function` and indirect `eval` itself (Perry reports both sites), so ResourceLoader's
  module code would run on the interpreter anyway.
- Compiled binaries are 12-20 MB each, because each script becomes its own program with its own copy of the runtime.

## Compile time

Growing prefixes of the V8 benchmark suite (`v8-compile-prefixes.out`, script `bisect.sh`, CPU-capped, the build host shared):

| Prefix | Bytes | Perry compile, wall / CPU |
|---|---:|---:|
| base.js | 10 KB | 5.7 s / 2.8 s |
| + Richards | 26 KB | 6.6 s / 4.1 s |
| + DeltaBlue, part of Crypto | 70 KB | 19.7 s / 12.6 s |
| + rest of Crypto, RayTrace | 128 KB | > 900 s (cap) |
| whole suite | 457 KB | > 8 h 19 min wall, 9 h 46 min CPU, 1 GB RSS, killed |

LLVM optimisation level (`PERRY_LL_OPT_LEVEL`, quieter run):

| Script | -O0 wall / CPU | -O3 wall / CPU |
|---|---:|---:|
| Wikipedia startup, 71 KB | 12.5 s / 8.4 s | 31.3 s / 21.9 s |
| V8 prefix, 70 KB | 10.2 s / 5.5 s | 17.3 s / 12.5 s |

Even at -O0 and on a desktop CPU, compile time is two orders of magnitude above Brimstone's parse-and-run time, and it is
superlinear in program size in ways that depend on the code (the 323 KB GitHub `h3` module took 154 s; a 128 KB V8 slice did not
finish in 900 s). A browser would need this on every first visit to a page, with every script, and a cache keyed by script hash
for later visits. Discord's login page references 18 MB of distinct script.

**On the laptop:** not measured. Perry's aarch64 compiler builds (`perry-linux-aarch64` in the release: a 99 MB glibc
executable plus 243 MB of runtime archives) but Juno's userspace is static musl with no `cc` or `ld`, which Perry needs to link.
The laptop was also held exclusively (`juno-lock`: juno-charging, with juno-crash-leak waiting). The A55/A76 cores are slower
than the Ryzen, so the laptop can only make the numbers above worse.

## Run time

### V8 benchmark suite (higher is better)

| Engine | Richards | DeltaBlue | Crypto | RayTrace | EarleyBoyer | RegExp | Splay | NavierStokes | Score |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Node 22 (JIT) | 29,297 | 43,644 | 32,095 | 43,955 | 31,097 | 5,151 | 11,343 | 42,273 | 24,700 |
| Node --jitless | 1,299 | 1,342 | 1,193 | 3,307 | 5,099 | 2,781 | 2,449 | 1,339 | 2,056 |
| Brimstone (release) | 1,108 | 1,267 | 1,241 | 1,479 | 2,564 | 1,562 | 4,180 | 1,858 | 1,730 |
| Perry (AOT) | 232 | 465 | - | - | - | - | - | - | does not compile |

Same moment, same file (Richards + DeltaBlue prefix): Perry 329 (default) and 260-282 (forced -O3), Brimstone 948, Node --jitless
976, Node 31,965. Perry's fallback ledger (`PERRY_FALLBACK_DIAG=1`) lists **759 generic sites** in the Richards build
(`perry_probe_get` 161, `js_object_get_field_value` 130, `js_put_value_set` 125, `perry_probe_set` 121, method lookups and
slow calls), refused with "receiver has no prefix-stable binding proof". Objects built by `this.x = ...` in constructor functions
with methods on `F.prototype` don't get layout proofs, so each access is a runtime call.

### Kernels and libraries (ms, median of 3, lower is better)

Workloads written for this test (Mistral Vibe; sources and build script in `perry-vs-brimstone-data/benches/`); lodash 4.17.21 and React
18.3.1 `renderToString` bundled with esbuild. All engines printed the same checksum.

| Workload | Node (JIT) | Node --jitless | Brimstone | Perry run | Perry compile, wall / CPU | Perry vs Brimstone |
|---|---:|---:|---:|---:|---:|---|
| base64 encode/decode, 200 KB × 50 | 1,507 | 3,619 | 8,748 | 4,632 | 5.1 s / 2.5 s | 1.9× faster |
| JSON parse + stringify, 2 MB × 20 | 1,538 | 1,619 | 4,119 | 1,606 | 6.2 s / 2.4 s | 2.6× faster |
| MD5, 100 KB × 100 | 506 | 3,475 | 5,078 | 1,825 | 6.1 s / 2.5 s | 2.8× faster |
| regexp-dna, 500 KB | 1,259 | 1,207 | 3,169 | 1,908 | 5.2 s / 2.2 s | 1.7× faster |
| lodash 4.17.21: groupBy, sortBy, uniqBy, chunk, cloneDeep on 50k records × 20 | 1,872 | 8,254 | 11,984 | 34,906, **wrong result** | 105.8 s / 44.2 s | 2.9× slower, and wrong |
| React 18.3.1 `renderToString`, 300-row table × 400 | 1,037 | 4,724 | 13,963 | 14,224 | 278.9 s / 167.3 s | same |

Brimstone has no `TextEncoder` (a host API Servo provides), so its React run had a 1-line UTF-8 polyfill prepended.

**The lodash miscompile.** Perry printed checksum 4,069,960 where Node and Brimstone print 3,166,960. Run once per operation
(`perry-vs-brimstone-data/probes/lodash-parts.js`), only `_.uniqBy(records, fn)` differs: 50,000 results instead of 4,850 (45,150 × 20 iterations
is exactly the gap). `groupBy`, `sortBy`, `chunk` and `cloneDeep` agree. The primitives lodash's large-array path relies on
(native detection through `Function.prototype.toString`, `Set` with `-0`, `Set`/`Map` membership, null-prototype hashes,
`indexOf`) all behave correctly on Perry (`perry-vs-brimstone-data/probes/uniq.js`), so the fault is in how lodash's `baseUniq`/`SetCache` code is
compiled. Not reduced further. It is the kind of silent wrong answer a browser engine can't have.

### Code that arrives at run time

`interp.js`: the same loop and object workload, once as a normal function and once as a string given to `new Function` at
run time (ms).

| | Perry, compiled | Perry, interpreter | Brimstone | Node --jitless | Node |
|---|---:|---:|---:|---:|---:|
| 3M-iteration arithmetic loop | 30 | 3,306 | 124 | 81 | 25 |
| 200k objects built and filtered | 23 | 1,372 | 63 | 91 | 77 |

## The browser question

Running a page's scripts inside Servo needs, at least:

| Need | Brimstone (LucinaNet-js) | Perry |
|---|---|---|
| Run scripts that arrive at page load | yes: bytecode interpreter, 0.04-0.58 s to parse and start each captured script (3.7 s for 12.9 MB) | AOT compile 5 s to hours per script, on a machine with LLVM and a linker; otherwise its interpreter, 22-27× slower and missing `class`/generators/async |
| `eval`, `new Function`, `with` on page data | full | interpreter subset (above) |
| One realm shared by many scripts, added over time | yes | no: one closed program per executable; facts are whole-program and are invalidated by code Perry hasn't seen |
| Servo's DOM bindings (SpiderMonkey-style C API, `JSClass` trace hooks, proxies, `WindowProxy`) | being implemented behind `mozjs_sys` (`docs/brimstone-backend.md` there) | nothing comparable; FFI is Perry-calls-out (`extern "C"` manifest, Node-API host) |
| GC tracing of DOM reflectors, objects that don't move | fork adds a non-moving mark-sweep host space | copying nursery, precise statepoint roots; no host-defined trace hooks |
| Caching compiled code | bytecode cache possible | object cache exists for builds; a per-site cache would be 12-20 MB executables per script |
| Footprint on Juno | in the browser binary (29 MB smaller than SpiderMonkey) | 99 MB compiler + 243 MB archives + a linker per device |

**Answer: not feasible.** Not as the engine (no per-page path that is both fast and complete), and not as an accelerator next to
Brimstone either. An accelerator would have to run hot page code natively while sharing objects with the interpreter, and Perry's
objects, values, GC and runtime are its own, so every object crossing between the two would need a bridge. Building that bridge
is the same work as the JIT in `docs/js-jit-plan.md`, without its advantage of using Brimstone's own objects.

## What to take from Perry

For the JS-to-Rust translator track (top libraries translated at build time, emitting Rust against Brimstone's object model).
Decisions per our porting guidelines rule 3. Licence: MIT (`LICENSE`, "Copyright (c) 2026 Perry
Contributors"); its dependency allow-list adds Apache-2.0, Apache-2.0 WITH LLVM-exception, BSD, ISC, Zlib, MPL-2.0 and others
(`deny.toml`). Copying code would mean keeping the MIT notice; nothing is copied now, so `docs/upstreams.toml` gets no entry.

| Piece | Where | Decision | Why |
|---|---|---|---|
| Whole compiler as the translator's base | `crates/perry*` | **reject** | It emits code against Perry's runtime and object model; the translator must emit Rust against Brimstone's, because page code passes Brimstone objects and callbacks into the library. |
| Whole-program value-flow facts with guarded fast paths and complete generic fallback | `crates/perry-wpfacts`, `docs/src/internals/program-facts.md` | **adapt (design)** | The right shape for translated libraries: prove receiver sets and field layouts inside the library, guard at the boundary where page code enters, keep a full generic path. Reimplement on Brimstone's scope analysis. |
| Fallback-diagnostics ledger | `docs/src/internals/fallback-diagnostics.md` | **adapt (idea)** | A report of every site that stayed generic, with the refused proof, is how to see what a translation actually won. Richards shows why: 759 generic sites, slower than the interpreter. |
| "A declared type is never a representation proof" | `docs/src/internals/local-binding-type-evidence.md` | **adopt (rule)** | A rule for the translator's type inference, not code: only facts no later write can invalidate may license unboxed code. |
| NaN-boxing with inline 5-byte strings | `perry-runtime/src/value/tags.rs` | **reference** | LucinaNet already maps `JS::Value` onto Brimstone's bits; inline short strings are worth measuring in Brimstone, not worth a second value format. |
| Shapes with stable ids and shape-token ICs | `docs/shape-tree-plan.md` | **reference** | Compare with Brimstone's shapes when the baseline JIT adds inline caches. |
| Generational copying GC with LLVM statepoints | `perry-runtime/src/gc`, `docs/statepoint-gc-experiment.md` | **reject** | Servo needs DOM reflectors that don't move; LucinaNet already turns SpiderMonkey's compaction off for that reason. |
| Linked interpreter for dynamic code | `perry-runtime/src/dyn_eval` | **reject** | 22-27× slower than Brimstone and a subset of the language. |
| LLVM backend | `crates/perry-codegen` | **reject** for the device; not needed at build time | The translator emits Rust, so rustc does the LLVM part. |
| test262 subset harness (Perry vs Node, bucketed, ratcheted) | `test-compat/test262/README.md` | **reference** | LucinaNet-js already runs test262 on Brimstone; the nightly ratchet on a pass count is a good gate to copy as practice. |

## Raw data

The result files and probe scripts are committed in [`perry-vs-brimstone-data/`](perry-vs-brimstone-data/) (Perry outputs that went
only to the terminal are in `perry-runs-transcribed.out`).
The working tree (`~/scratch/perry-eval/`, compiled binaries and logs) was deleted after the test. The captured site scripts
are kept on the build host in `~/scratch/lucinanet/site-scripts-2026-11-04/` (one folder per site, with `manifest.json`), and the
capture tool is [`tools/sitejs`](../../tools/sitejs/).

Who did what: Mistral Vibe (`lane --lane mistral-large`) wrote the capture tool and the benchmark workloads; both were reviewed
and their outputs checked against Node. A Qwen task for a Rust benchmark runner (`jsbench`) waited 48 minutes for the single GPU
slot behind another session's job and was cancelled unused once the runs were done by hand; its workspace is empty. The
measurements, the probes and this page are Claude's (session started from the LucinaNet coordinator).

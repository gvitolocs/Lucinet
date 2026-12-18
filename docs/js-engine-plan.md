# A Rust JavaScript engine for LucinaNet: plan

Written 2026-11-02. **Status: paused by the owner before the swap started.** SpiderMonkey stays. No JavaScript has run on a
Rust engine inside Servo yet; everything below about behaviour at run time is a plan or an estimate, and it says so.

## Recommendation

When this resumes, replace `mozjs_sys`, not Servo, and build on **Brimstone**, keeping SpiderMonkey selectable until the new engine
scores close to it. Start with a short spike: finish test262 on Brimstone, then run `mozjs`'s own examples and tests on the new
crate. A baseline JIT comes much later and only after cheaper work (see [Native code](#native-code-a-later-step)).

## The way in: one crate under Servo

Servo reaches the engine through `mozjs` (6k lines of Rust) over `mozjs_sys` (bindgen of C++ headers plus C++ glue). The C++ is below
the second crate, so that crate can be replaced and Servo left alone:

- `tools/gen-jsapi` rewrites `mozjs_sys`'s bindgen output: the C++ structs stay as Rust, and each of the 1,235 C++ functions becomes
  either a re-export of a Rust implementation, checked against the C++ signature at compile time, or a stub that names itself
  and aborts.
- The engine is chosen with `[patch.crates-io]` in LucinaNet's `Cargo.toml`, the mechanism already used for webrender and swgl.
  Removing the entries gives SpiderMonkey back.
- `mozjs` needs a small patch of its own: `get_object_class` and `get_object_realm` read SpiderMonkey's object layout directly,
  and `throw_js_error` calls a C-variadic function, which stable Rust can't define.

**Measured:** `cargo check -p servo-script` took the 282k-line script crate and its generated bindings against the stubs with no
source change in Servo. It stopped on 3 errors, all the `static_mut_refs` lint on `ProxyClassOps`, `ProxyClassExtension` and
`ProxyObjectOps`, which the generator now emits as plain statics. That fix has not been through a Servo check yet, nothing has been
linked, and the check says nothing about behaviour.

This replaces the verdict in LucinaOS's earlier research ("person-years, permanently diverging"), which assumed rewriting the
2,489 `js::` mentions in `components/` and the WebIDL codegen. With nothing changed there, merging upstream Servo should stay as
cheap as today: a new upstream API call shows up as a stub to fill in.

Upstream has no plan for a second engine: searches of servo/servo found none. The nearest work is
[#48851](https://github.com/servo/servo/issues/48851), safe wrappers in `script_bindings/js.rs`, whose purpose is fewer `unsafe`
blocks. They call through `mozjs`, so they sit above this seam.

Size: Servo names 320 of the 1,235 functions and `mozjs` wraps more; I expect 350-450 real implementations, most of them a few
lines. The hard parts, in order: GC integration, exotic proxies (WindowProxy, named and indexed properties), resolve hooks on
globals, the module loader, structured clone, finalizers.

## Which engine

V8 suite on the build host, in one window with load around 60-130. Higher is better.

| Engine | Licence | V8 score | test262 | Verdict |
|---|---|---|---|---|
| Brimstone | MIT | 1799, 1854 | ">97% of the language", README only; my run was stopped with no result | **adapt** (fork) |
| Boa | MIT | 185 (128 at a higher load) | 96.03% of 53,578, boa-dev/data for `329e897` | **reference**; adapt its Intl |
| Nova | MPL-2.0 | crashed: RangeError, maximum call stack | 79.9%, trynova.dev, May 2026; 40,692 of 53,616 in its repo's `metrics.json` | **reject** |

For scale, Boa's CI (another machine, so not comparable with the table) publishes sm-jitless 785, QuickJS 1217, v8-jitless 2566, boa 223.
Not measured: SpiderMonkey with its JIT, which is what LucinaNet ships (`js_jit`). Others seen and not evaluated: yavashark (small,
MIT); Kiesel is Zig, not Rust. Southstar's Boa fork claims full test262 but is GPL or its own licence, so reference at most.

Why Brimstone, beyond being about 10x faster than Boa on this suite: it is built like SpiderMonkey. Objects are raw heap pointers,
property keys are integers or interned strings like `jsid`, strings are Latin-1 or two-byte, and it moves objects, which Servo's
rooting already allows for. On Boa, every string or BigInt crossing the boundary needs a new GC cell, and its collector had to be
patched to accept raw edges at all.

What Brimstone costs:

- One author (1,319 commits, nobody else), and its README says "Not ready for use in production". We would carry the fork.
- No embedding API beyond `Context`. Host objects go in as a new `VirtualObject` and a new heap item kind.
- A semispace collector never visits dead objects, so DOM finalizers need a new list walked after each GC. It copies the whole live
  heap each cycle and has no nursery.
- Missing against SpiderMonkey: Intl (adapt Boa's ICU4X implementation), SharedArrayBuffer and Atomics, WebAssembly (none of these
  engines has it; `wasmi` is the Rust option). Sites using them regress until added.
- Its author calls the GC "very unsafe" Rust. It has a GC stress mode and a Fuzzilli harness; run both on the fork.
- Not yet built for aarch64 musl. A search found no architecture-specific code, and jemalloc can be turned off (`no_jemalloc`).

## Estimate

My estimates, in agent working time at this machine's load, not person-time. Nothing here has been tried yet.

| Milestone | Time |
|---|---|
| Spike: test262 result, `mozjs` examples and tests on Brimstone | 1-3 days |
| example.com with scripts running | 3-6 days, including the spike; largest risk is GC corruption with a moving collector |
| Wikipedia, Hacker News, GitHub | 1-2 more weeks |
| Parity close to SpiderMonkey's 84.4 (`parity/`) | 2-4 more weeks, mostly Intl and what real sites expose |

Speed: hot compute probably 10-20x behind the JIT build we ship, and less on real pages, where parsing, DOM and layout count too. Measure
on the laptop at the last milestone. New default only when real sites work and the owner has judged the numbers.

## Native code: a later step

The owner proposed compiling JavaScript as it arrives. Not through `rustc`, but the same idea as a baseline JIT is sound: a modest
gain, and not first. Compiling everything on arrival doesn't pay even with Cranelift.

### Cost, measured

the build host x86 under load, per simulated `Add` (load two registers, tag check, add, overflow check, box, store, slow-path call):

| Cranelift setting | Compile, us/op | Code, bytes/op |
|---|---|---|
| `single_pass` | 23-43 | 213 |
| `backtracking` | 34-111 | 85 |

`cranelift-codegen` adds 1.6 MB to an aarch64 binary (2.02 MB against 0.41 MB, opt-level s, thin LTO). Expect the laptop to compile
slower. My rough sum: at 100 us per op on the A55 and 25 ns saved per execution, an op must run about 4,000 times to repay its
compile. So it suits loops and very hot functions, and most code on a page load never gets there. V8's Sparkplug avoids this cost
with one linear pass and no IR; a hand-written arm64 emitter is the likely second version if compile time is what limits us.

### Gain and effort

- Published: Sparkplug gave Speedometer 5-10% and V8 main-thread time on real sites about 5-15%
  ([v8.dev](https://v8.dev/blog/sparkplug)). V8 has an optimiser above it, so this is the best real data, not the same situation.
- My estimates, unmeasured: 1.5-3x on hot loops over Brimstone's interpreter, 5-20% on page load. It won't catch SpiderMonkey's
  optimiser, so hot compute stays several times behind.
- 3-6 weeks of agent time, arm64 only, after the interpreter is solid. Keep the interpreter's frame layout, as Sparkplug does: GC roots,
  exceptions and stack traces stay as they are, with no stack maps and no deoptimisation. Most of about 150 opcodes (rough count) call
  the existing Rust helpers; perhaps 20-30 get inline fast paths. Compile on a background thread from a copy of the bytecode, because
  the GC moves objects.

### What comes before it, in order

1. The interpreter working through the parity run.
2. Profiles of real pages on the laptop, to confirm the rest of this order.
3. Lazy function compilation. A search of Brimstone's parser and generator found none, so every function in a script appears to get
   bytecode up front. If that is confirmed, it is probably the largest cheap win on page load.
4. A bytecode cache on `/data` keyed by script hash: the owner's idea with no executable pages, helping every repeat visit.
   `heap_serializer.rs` is a start.
5. GC work (see the costs above). Inline caches already exist (`bytecode/cache.rs`).
6. The baseline JIT.
7. A native-code cache, only if measurement shows recompiling costs more than reading and verifying.

### Juno's kernel

Read from the patched tree on 2026-11-02, not yet tested on the laptop.

| Need | State | Where |
|---|---|---|
| `mmap`, `mprotect` with exec | Present; sets UXN from the page flags | `syscall/mprotect.rs`, `ostd/src/arch/arm/mm/mod.rs:320-324` |
| Double mapping | `memfd_create` present | `syscall/arch/generic.rs:406` |
| Cache maintenance from EL0 | On main (patch 0740: UCT, UCI, DZE in SCTLR_EL1) | `kernel/patches/0740-*` |
| W^X enforcement | None seen in the kernel, so it would be ours to keep | |
| `membarrier`, `seccomp` | Absent from the syscall table | `syscall/arch/generic.rs` |
| I-cache sync when mapping an exec page | Absent on arm64; armv7 has it, as Linux does | `ostd/src/arch/arm`, `ostd/src/arch/armv7/mm/mod.rs` |
| ASLR | No sign of it (keyword search only) | `kernel/core/src/vm`, ELF loader |

- `membarrier` isn't needed if code is never rewritten: new code goes to new addresses and the running thread does its own ISB. But
  use `cranelift-codegen` directly, because `cranelift-jit`'s flush goes through a membarrier module on Linux arm64.
- Linux traps EL0 reads of CTR_EL0 when cores disagree and returns a safe value. Juno sets UCT unconditionally, so if the A55 and
  A76 line sizes differ, code using the wrong one misses lines after a migration.
- **Possible kernel bug, unverified:** the missing arm64 sync may also affect ordinary ELF pages, depending on CTR_EL0.IDC and DIC.
  It also means a cached code file can't simply be mapped RX.
- Servo with `js_jit` has loaded pages on the laptop (`evidence/juno/servo-wiki.log`), but no log shows its JIT compiling anything.

`LucinaNet-js/tools/jit-probe` tests all of this on the machine: CTR_EL0 per core, W^X and no-execute faults, RWX, membarrier, code
rewritten at one address with and without maintenance, locally and across cores, mprotect and flush costs, and Cranelift per core.
It ran correctly on x86, which proves the logic and nothing about arm caches. **It has not run on the laptop.** A static aarch64 build
takes about a minute to run.

### Security

LucinaNet runs Servo in one process and Juno has no seccomp, so any engine bug already reaches the whole browser process. A JIT adds
miscompiles that become attacker-shaped code, and executable memory as a target. A55 and A76 are Armv8.2, with no PAC or BTI
(from Arm's documentation, not read from the device).

Rules for when it is built:

- Write to fresh RW pages, mprotect RX, sync, never writable again. No double mapping, because the RW alias stays reachable. No patching.
- No script-chosen immediates in code: constants load from the table.
- Inline array paths mask their bounds checks against Spectre v1, or stay in Rust.
- A per-site and global off switch, and back to the interpreter after a crash in generated code.
- Differential fuzzing against the interpreter with Fuzzilli before it is the default.

A native-code cache is the new kind of risk: code written to disk by the browser and run later turns one compromise into a permanent
one. Key it by script SHA-256, engine build id and CPU features, partitioned by site so hits don't reveal visited pages, and have a
small separate process hold the key and do the writing. Juno has neither that process nor a sandbox to make the separation hold. A
bytecode cache has the same trust problem, because the VM trusts its bytecode, so step 4 needs the same answer.

## Where the work is

All local on the build host, none of it pushed anywhere.

| What | Where | State |
|---|---|---|
| Generator, `mozjs` copy, sys crate, jit-probe | `~/Projects/Lucina/LucinaNet-js`, branches `main`, `boa-backend` | `gen-jsapi` works. The engine layer in `mozjs-sys/src/engine` is about 2,900 lines written for Boa and **has never compiled**; it is a sketch of the mapping for a Brimstone rewrite |
| Boa fork with host-object patches | `~/Projects/Lucina/LucinaNet-boa`, branch `lucinanet` | Parked, last check failed on a type error in my `create_resolving_functions_for` |
| Probe binary, V8 suite, Brimstone and Nova checkouts, logs | `~/scratch/lucinanet/js-engine/` | Throwaway |

The `mozjs` copy is 0.26.13 and the bindings are from `mozjs_sys` 153.6.0-1 on aarch64 musl (MPL-2.0). When this resumes, follow
our porting guidelines: SpiderMonkey's behaviour and test262 are the reference, `jsglue.cpp` and `jsapi.cpp` in
`mozjs_sys` are the original for the glue, and the pin goes in `docs/upstreams.toml`.

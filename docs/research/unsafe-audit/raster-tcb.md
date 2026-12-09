# TCB Audit Log: lucinanet-raster (raster/core), AREA = raster

## Identity

- **Log ID:** raster-tcb-2026-11-04-1
- **Audit/report:** `audit-out/raster.md`
- **Skill:** unsafe-rust-review-experimental (as installed at `~/.claude/skills/unsafe-rust-review-experimental`)
- **Source snapshot:** `e76f77ea4ff85a5608ffe7dacde3e8a951123615` (`lucinanet-raster@ac81a94adc`), clean
- **Generated artifacts:** `OUT_DIR/shaders/shaders.rs` (not generated, not inspected)
- **Rust/toolchain:** 1.99.1 exact (`rust-toolchain.toml`); `rust-src` is not installed, so std doc text was not opened locally
- **Supported configuration predicate:** DOMAIN-CFG in the report (x86_64-unknown-linux-gnu, aarch64-unknown-linux-musl;
  panic=unwind; all profiles)
- **Theorems supported:** CLAIM-SOUND-SAFE (refuted: UNSOUND), CLAIM-SOUND-UNSAFE / CLAIM-THREADS (UNPROVED)
- **Owner/reviewer:** auditor Claude (Opus 5.5); human disposition pending
- **Reviewed at:** 2026-11-04

## Trust Policy

Only Rust Reference / std documentation propositions (AX-*) are used by the UNSOUND certificates. Project Verus results
(`raster/rules`) are admitted only for the exact `ensures` they state. Target-baseline facts are admitted only as T-TARGETS,
pending `rustc --print cfg`. Nothing here supports a PROVED verdict until a human accepts it.

## Entry Index

| ID | Category | Exact trusted proposition | Identity/version | Scope | Contract channel | Consumers | Disposition | Re-audit trigger |
|---|---|---|---|---|---|---|---|---|
| AX-UB-UAF | AXIOM | Accessing (loading from or storing to) a place that is dangling is UB | Rust Reference, "Behavior considered undefined" (version for 1.99.1; wording to be re-verified) | all | Reference | F1, F2, F4 | pending (citation not opened in-session) | Reference edit |
| AX-UB-DANGLING | AXIOM | Producing a reference that is dangling or unaligned is UB (invalid value) | Rust Reference, "Behavior considered undefined" / invalid values | all | Reference | F3, F5, F9 | pending | Reference edit |
| AX-UB-INVALID | AXIOM | A `bool` other than 0/1 is an invalid value, and producing one is UB | Rust Reference, same section | all | Reference | F5 | pending | Reference edit |
| AX-DATA-RACE | AXIOM | Data races are UB | Rust Reference, same section | all | Reference | F7 | pending | — |
| AX-SLICE-FROM-RAW | AXIOM | `slice::from_raw_parts` requires `data` valid for reads of `len*size_of::<T>()` bytes within one allocated object | std `core::slice::from_raw_parts` Safety, 1.99.1 | all | std docs | F2 | pending | std doc edit |
| AX-CATCH-UNWIND | AXIOM | `catch_unwind` returns the payload as `Box<dyn Any + Send>`; dropping a `Box` runs the payload's `Drop`, which may panic, and that panic unwinds normally outside an in-progress unwind | std `panic::catch_unwind`, `Box` drop, `panic_any`; Reference "panic" | panic=unwind | std docs + Reference | F1 | pending (std explicitly warns about payload-drop panics in recent docs; quote not verified locally) | std doc edit |
| AX-BOX-DROP | AXIOM | `Option::or(self, optb)` drops `optb` when `self` is `Some` | std `Option::or` (by-value semantics) | all | std docs | F1 | pending | — |
| AX-LOADU | AXIOM | `_mm_loadu_si128`/`_mm_storeu_si128`/`_mm_loadl_epi64` and `vld1q_s16`/`vst1q_s16`/`vld1_s16` need no alignment beyond what their docs state | `core::arch` docs 1.99.1 | x86_64 / aarch64 | std docs | F11 | pending | stdarch change |
| AX-ALLOC | AXIOM | `alloc_zeroed` with a non-zero-size layout returns null or a block fitting the layout; `Vec::from_raw_parts(p, n, n)` is valid for `p` from the global allocator with `Layout::array::<u8>(n)` | std `alloc::alloc_zeroed`, `Vec::from_raw_parts` | all | std docs | F12 | pending | — |
| AX-VEC-FROM-RAW | AXIOM | (as part of AX-ALLOC) | | | | F12 | pending | |
| AX-REPR-C | AXIOM | `repr(C)` struct of one `[f32;12]` field has size 48 and no padding; any bytes are a valid `f32` | Reference "Type layout" | all | Reference | F13 | pending | — |
| RULES-VERUS | TOOL | `stripe_owner` ensures `0 <= ret < threads ∧ ret == (y/32) % threads` under `0<=y<=MAX_SIDE, 1<=threads<=64`; `row_span` ensures `0<=r.0<r.1<=stride*h` under its `requires` | `raster/rules/src/lib.rs:63-73,163-...` at snapshot; Verus version not recorded | as stated | Verus proof (not re-run) | F7, F14 | pending (not re-checked) | rules change / Verus run |
| T-TARGETS | ENVIRONMENT | `target_feature="sse2"` is enabled by default on x86_64-unknown-linux-gnu, and `target_feature="neon"` on aarch64-unknown-linux-musl, for rustc 1.99.1, and no build overrides them (`-C target-feature=-neon`) | rustc 1.99.1 target specs (to check: `rustc --print cfg --target <t>`) | the two triples | rustc | F10, F11 | pending | toolchain bump / new target |
| T-LIBC | EXTERNAL-SPEC | `atexit(fn)` registers `fn` to run at normal exit; `flush_at_exit` must not unwind | libc (glibc / musl) | both | POSIX | F18 | pending | — |

## Dependency Contract Summary

| Dependency | Surface | Behaviour relied upon | Relationship | Audit/TCB |
|---|---|---|---|---|
| `lucinanet-raster-rules` (path) | safe fns `stripe_owner`, `stripe_rows`, `row_span`, `aligned_stride`, `MAX_THREADS` | their Verus `ensures` | in-tree | RULES-VERUS |
| `lucinanet-raster-oracle` (dev) | tests only | — | in-tree | out of scope |

## Rejected or Unresolved Premises

| Proposed ID | Proposition | Reason | Blocked | Resolution |
|---|---|---|---|---|
| P-PADDING | A typed copy of `T` leaves `T`'s padding bytes uninitialised in the destination | No Reference text verified this session | F6 | Find normative text, or add a `Pod` bound so it does not matter |
| P-SB | Stacked/Tree Borrows define the aliasing rules | Not a Reference axiom | F8 | Restructure the code so it is not needed (see F8 fix) |
| P-UNUSED-DANGLING | An unused, in-scope reference outliving its referent is UB | Not established by the Reference | F9 | Apply the F9 hunk |

## Review Attestation

Incomplete: citations were identified but not opened (no rust-src, no network fetch in this session), so every AX entry is
*pending*. The UNSOUND findings depend only on AX-UB-* (core, long-standing Reference clauses), AX-SLICE-FROM-RAW and
AX-CATCH-UNWIND.

**Reviewer:** pending. **Review result:** incomplete. **Date:** 2026-11-04

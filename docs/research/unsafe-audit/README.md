# Unsafe-Rust audit of the Rust rasterizer (raster/core), 2026-11-05

The audit used Google's experimental unsafe-Rust review skill (google/rust-skills `unsafe_rust_review_experimental` at
4b4f8b25, Apache-2.0), with only its runtime package installed. The snapshot was rust-raster ac81a94adc. The reviewer was
the Claude CLI lane. The coordinator session checked F1 in the source. The report is [raster.md](raster.md), with its TCB log.

| id | item | verdict | fix (branch unsafe-audit-raster, from rust-raster 4d2df19) |
|---|---|---|---|
| F1 | `Pool::run` forges `'static` for `f`, and dropping a second panic payload inside the receive loop can unwind out while workers still run `f` | **UNSOUND** | 0dee450: payloads are collected, every receive finishes, then the first is resumed and the rest are forgotten (drafted by Mistral Vibe) |
| F9 | a worker keeps the forged `&'static f` while it answers `done` | UNPROVED | 0dee450: `f` is dropped before `done` is sent |
| F2 | `Texture` buffer, size and stride fields are pub | **UNSOUND** (safe API) | 4406d7b |
| F3 | `bound_texture` dereferences a pub raw pointer as `&mut` in a safe fn | **UNSOUND** (safe API) | eaf76f2 |
| F4 | `samplerCommon::{buf, len}` are pub and read by the safe `texelFetch*` | **UNSOUND** (safe API) | ae46ab1 |
| F5, F6 | `load_interp`/`store_interp` take any `T: Copy` | **UNSOUND** / UNPROVED | 6294811: `unsafe trait Pod`, with no padding checked at compile time. F6 was real: two text-run shaders had 8 uninitialised tail bytes, which now get a zeroed pad field |
| F7, F8 | a draw that samples its own target is split across threads (a data race; `&mut` aliasing) | UNPROVED (likely race) | 86b734b: such a draw runs on the calling thread, as swgl draws it. The 8-thread feedback test equals gl.cc, and fails with the old split (10080 pixels differ) |

Checks after the fixes, per the lane's report:
- compare.sh with the strict gltrace binary: all 7 pages identical at 1 and 8 threads (168/168 frames).
- `cargo clippy --all-targets -D warnings` is clean, and the aarch64-unknown-linux-musl library builds.
- diffgate passes.
- `oracle_gl` has 2 failures, and `rasterize_flat` failed at the base too: it crashed with SIGSEGV there and is flaky here.
  Both look like the delayed-clear race another session is fixing.

Still UNPROVED or not reviewed: F10 (intrinsics gated on `target_arch`, not `target_feature`; sound on both shipped
triples), F15 (the raw-pointer GL API), F16 (ext.rs, gradient, yuv, blend, composite), F17 (Send/Sync impls), F18 (atexit).

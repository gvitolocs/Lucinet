# Unsafe Rust Audit: `lucinanet-raster` (raster/core), AREA = raster

Snapshot `e76f77ea4ff85a5608ffe7dacde3e8a951123615` (label `lucinanet-raster@ac81a94adc`), working tree clean.
Toolchain pinned by `rust-toolchain.toml`: `1.99.1` (rustc 1.99.1 58cf8f9c3 2026-10-13). Auditor: Claude (Opus 5.5),
2026-11-04. This was a read-only review, with nothing built or run (see "Tool-Derived Evidence"). TCB log: `audit-out/raster-tcb.md`.

## Verdict table

| id | item (file:line) | verdict | scope | TCB | one-line reason |
|---|---|---|---|---|---|
| F1 | `Pool::run` lifetime transmute, `raster/core/src/pool.rs:73-102` | **UNSOUND** | safe pub API `pool::Pool::{new,run}`, all targets | AX-UB-UAF, AX-CATCH-UNWIND, AX-BOX-DROP | Dropping a second panic payload (`panic.or(Some(p))`) can panic, so `run` unwinds out while workers still call the `'static`-forged `f`, which is use-after-free of the caller's borrowed state |
| F2 | `Texture` invariant fields are `pub`, `raster/core/src/texture.rs:263-271` (consumed at `:516`, `:526`, `:578`, `rasterize.rs:160-174`, `:877`) | **UNSOUND** | safe pub API `texture::Texture` (also through `gl::Context::textures`, a `pub` field) | AX-SLICE-FROM-RAW, AX-UB-DANGLING | Safe code can assign `buf`, `width`, `height` or `buf_stride`, so `bytes()` builds a slice of `owned.len()` bytes over a different allocation, and draws write rows out of bounds |
| F3 | `lookup_sampler`/`lookup_isampler` → `bound_texture`, `raster/core/src/texture.rs:952-997` | **UNSOUND** | safe pub fns + `pub` `RasterState::texture_units` (`state.rs:43`) | AX-UB-DANGLING | A safe caller sets `rs.texture_units[0].texture_2d` to any pointer, and `bound_texture` dereferences it as `&mut *p` |
| F4 | `samplerCommon.at` → `load_texels`, `raster/core/src/texture.rs:1031-1037` and `glsl/sampler.rs:13,31-35` | **UNSOUND** | safe pub `texelFetch*` + `pub` `samplerCommon::{buf,len}` | AX-UB-DANGLING (raw read) | A safe caller sets `buf`/`len` to arbitrary values, so `texelFetchRGBA8` reads `len` bytes the sampler does not own |
| F5 | `program::load_interp<T: Copy>`, `raster/core/src/program.rs:470-474` | **UNSOUND** | safe pub fn, all targets | AX-UB-INVALID | `load_interp::<bool>(&[2])` (or `::<&u8>`) produces an invalid value; the `T` restriction is only stated in prose |
| F6 | `program::store_interp<T: Copy>`, `raster/core/src/program.rs:460-464` | UNPROVED | safe pub fn | (would need a padding-is-uninit premise) | With a padded `T`, its padding bytes can become uninitialised `u8`s in a `&mut [u8]`; the Reference text that would close this either way was not established |
| F7 | split draw: rows/words disjoint across threads, `raster/core/src/gl.rs:2449-2483`, `rasterize.rs:64-69`, `texture.rs:519-527,546-560` | UNPROVED (no counterexample found) | `Context::draw_elements_instanced` threaded path | RULES-VERUS (stripe lemmas), AX-DATA-RACE | Writes to the target are disjoint by stripe (proved below with the Verus lemma), but a sampled texture that is also the color target (a feedback loop) lets one thread read rows another writes, and nothing prevents it. This is a likely data race, and no full certificate was built |
| F8 | `colortex`/`depthtex` `&mut` vs sampler raw pointers, `raster/core/src/gl.rs:2333-2357`, `texture.rs:962` | UNPROVED | `draw_elements_instanced` | aliasing model not authoritative | `bound_texture` creates `&mut Texture` for a unit texture while `colortex: &mut Texture` (the same object in a feedback loop) is live. This is UB under Stacked/Tree Borrows, which are not Reference axioms |
| F9 | Worker keeps `f: &'static` after `done.send`, `pool.rs:53-58` | UNPROVED | `Pool` worker loop | AX-UB-DANGLING (validity of an unused reference) | After `send`, the referent may be freed while the local `f`/`job.f` is still in scope (unused). The comment "a worker drops its job before answering" is false as written |
| F10 | SSE2/NEON intrinsics under `cfg(target_arch)` only, `glsl/vector.rs:343-421,1047-1113`, `glsl/mod.rs`, `blend.rs:97-105`, `texture.rs:1740` | UNPROVED (closes with TCB T-TARGETS) | x86_64-unknown-linux-gnu, aarch64-unknown-linux-musl | T-TARGETS | The gate is `target_arch`, not `target_feature = "sse2"/"neon"`. Sound on both named triples if their baseline features are admitted; any aarch64 triple without NEON would be UB |
| F11 | `neon16::zip` / `sse16::zip` bounds and alignment, `glsl/vector.rs:357-421` | PROVED (conditional on F10/T-TARGETS, AX-LOADU) | both targets | AX-LOADU, T-TARGETS | `fits` gives `bytes == 8` or a multiple of 16, so loads and stores stay inside the three arrays; `vld1q`/`_mm_loadu` need no alignment |
| F12 | `realloc_untouched`, `texture.rs:202-218` | PROVED | safe pub fn | AX-ALLOC, AX-VEC-FROM-RAW | `new_len > v.len() >= 0`, so `alloc_zeroed` gets a non-zero layout, and `Vec::from_raw_parts(p, n, n)` matches `Layout::array::<u8>(n)` |
| F13 | `Interpolants::bytes`/`interps_bytes_mut`, `rasterize.rs:93-106` | PROVED | crate-internal | AX-REPR-C | `repr(C, align(16))` around `[f32; 12]` (48 bytes, no padding), and any bytes are valid `f32` |
| F14 | `DepthRow::{get,set}`, `rasterize.rs:160-175` | UNPROVED (assuming F2 fixed: closes) | draws | RULES-VERUS(row_span) | `row_span` assumes `bpp*w <= stride` and a buffer of `stride*h` bytes, but it is never compared with `Texture::len()`. Today `width`/`height`/`buf_stride` are `pub` (F2) |
| F15 | `gl.rs` raw-pointer unsafe API (`tex_sub_image_2d`, `buffer_data`, `buffer_sub_data`, `lock_resource`, `unlock_resource`, `get_resource_buffer`, `composite`, `composite_yuv`, `apply_mask`, `create/reference/destroy_context`, `ClearData::read`) | UNPROVED / partially reviewed | unsafe pub API | — | Contracts read; `convert_copy` clipping and `unlock_resource` zombie logic look consistent, but no complete derivation. `buffer_data`/`buffer_sub_data` size/offset overflow was NOT REVIEWED |
| F16 | `ext.rs` (55 unsafe sites), `ext/gradient.rs`, `ext/yuv.rs`, `blend.rs` (47), `composite.rs` (`Buf`, `commit_*` spans) | NOT REVIEWED | — | — | Ran out of time budget |
| F17 | `unsafe impl Send/Sync` for `Texture` (`texture.rs:292-294`), `TexelPtr` (`sampler.rs:22-25`), `RasterState` (`state.rs:73`), `OutPtr` (`program.rs:217`) | UNPROVED | auto-trait surface | — | Each justification relies on an invariant that F2/F3/F4 show is not enforced (pub fields). With the fields private, Send for owner-moved data looks fine; Sync of `Texture` then rests on `&Texture` being read-only, which looks true from `bytes()`/`sample_ptr` |
| F18 | `prof::on` → `atexit`, `prof.rs:60` | UNPROVED (trivial, likely sound) | — | T-LIBC | Needs the libc `atexit` contract and `flush_at_exit` to be `extern "C" fn()` that does not unwind |

**Combined result: UNSOUND** (F1 to F5). The claim "every use of the crate's safe API … is free of UB" is false on both
supported targets.

Not offloaded to Qwen/Vibe: this is a frozen-snapshot, read-only audit whose only outputs are the two files in
`audit-out/`. Everything here was done by this session.

---

## Claims and Verdicts

| Claim ID | Exact theorem | Required-domain ID | Verdict | Certificate | TCB |
|---|---|---|---|---|---|
| CLAIM-SOUND-SAFE | Every well-typed safe use of `lucinanet-raster`'s public API (snapshot above, toolchain 1.99.1) is free of UB on x86_64-unknown-linux-gnu and aarch64-unknown-linux-musl | DOMAIN-CFG | **UNSOUND** | F1, F2, F3, F4, F5 | see log |
| CLAIM-SOUND-UNSAFE | Every call of the crate's `unsafe fn` API that meets its `# Safety` text is free of UB | DOMAIN-CFG | UNPROVED | F15, F16 not closed | — |
| CLAIM-THREADS | Split draws (`Context` with `raster_threads > 1`) are data-race free | DOMAIN-CFG | UNPROVED | F7, F8, F9; also inherits F1 (unwinding) | RULES-VERUS |

## Audited Snapshot

- Repository: `/home/user/scratch/unsafe-audit/snap/lucinanet-raster@ac81a94adc`, HEAD `e76f77e` ("snapshot"), clean.
- Generated artifacts: `shaders.rs` from `raster/glsl-to-rust` in `build.rs` (`OUT_DIR`). It was not generated or inspected,
  except for the generator text for `bind_textures` (`glsl-to-rust/src/lib.rs:3425-3443`), which shows `lookup_sampler` is
  only called from `init_batch`, on the calling thread (`gl.rs:2371`).
- Rust: 1.99.1 (exact pin). Dependencies: `lucinanet-raster-rules` (path; Verus-annotated, treated per `raster/rules`).
- `.cargo/config.toml` sets `RUSTC_BOOTSTRAP` for unrelated Servo crates; this crate uses no nightly features (none found by grep).

## Theorem-Domain and Configuration Closure

- DOMAIN-CFG: target ∈ {x86_64-unknown-linux-gnu (the build host, `scripts/build-desktop.sh`), aarch64-unknown-linux-musl (Juno,
  `scripts/build-juno-blitz.sh:12`)} × profile ∈ {dev, release, juno, probe} × `debug_assertions` ∈ {on, off} × panic=unwind
  (no `panic = "abort"` in `raster/core/Cargo.toml`). The crate has no Cargo features. The only cfg axes are `target_arch` and
  `test`.
- F1 to F5 are parametric in every axis (they use no cfg-specific code), so `UNSOUND` holds on the whole domain. F1 needs
  panic=unwind, which is the default and is not overridden.
- The `cfg(not(any(x86_64, aarch64)))` fallbacks exist but lie outside DOMAIN-CFG.

## Boundary and API Coverage (summary)

| Surface | Safe? | Status |
|---|---|---|
| `pool::Pool::{new, run, threads}`, `default_threads` | safe | F1 UNSOUND |
| `texture::Texture` pub fields + `Default` + `allocate/bytes/bytes_mut/row_bytes_mut/sample_ptr/...` | safe | F2 UNSOUND |
| `gl::Context` pub fields (`textures`, `raster`, …), `draw_elements_instanced`, clears | safe | via F2/F3; F7/F8 UNPROVED |
| `state::RasterState` pub raw-pointer fields, `texture::lookup_sampler/lookup_isampler` | safe | F3 UNSOUND |
| `glsl::sampler::{TexelPtr, samplerCommon}` pub fields, `texture::texelFetch*` | safe | F4 UNSOUND |
| `program::{load_interp, store_interp}` | safe | F5 UNSOUND, F6 UNPROVED |
| `program::OutPtr` pub field, `FragmentShaderImpl::draw_span_*` (safe trait methods taking `*mut`) | safe | NOT REVIEWED in depth (`draw_span_rgba8(&mut self, ctx, buf: *mut u32, len)` is a *safe* trait method taking a raw pointer, probably another F2-class surface) |
| `gl.rs` `unsafe fn` API | unsafe | F15 partial |
| `ext.rs`, `blend.rs`, `composite.rs`, `ext/*` | mixed | F16 NOT REVIEWED |

---

## Findings

### F1: `Pool::run` returns, by unwinding, while workers still run the forged-`'static` closure

- **Status:** UNSOUND. The `SAFETY` comment at `pool.rs:75-76` claims "Every job holding `f` is answered on `done` … before this
  function returns". That is false on the unwinding exit.
- **Code (`pool.rs:86-93`):**
  ```rust
  let here = std::panic::catch_unwind(AssertUnwindSafe(|| f(0)));
  let mut panic = here.err();
  for _ in 0..sent {
      match results.recv() {
          Ok(Ok(())) => {}
          Ok(Err(p)) => panic = panic.or(Some(p)),   // drops `Some(p)` when `panic` is already `Some`
  ```
- **Valid use (safe code only, public API):** `Pool` and `Pool::run` are `pub` in `pub mod pool`, and the closure is
  caller-supplied safe code:
  ```rust
  struct Bomb; impl Drop for Bomb { fn drop(&mut self) { panic!("payload drop") } }
  let pool = Pool::new(3);                       // workers t=1, t=2
  let data = vec![0u8; 1 << 20];
  let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
      let data = &data;
      pool.run(&|t| match t {
          0 => panic!("t0"),                               // `panic` = Some(..)
          1 => std::panic::panic_any(Bomb),                // answered first
          _ => { std::thread::sleep(Duration::from_millis(200)); let _ = data[12345]; } // still running
      });
  }));
  drop(data);   // or just: `data` lived in a frame that the unwind left
  ```
- **Execution:** `f(0)` panics, so `panic = Some(p0)`. Worker 1's `Err(Bomb)` arrives, and `panic.or(Some(Bomb))` drops the
  argument. `Bomb::drop` panics, and this is not a double panic, because no unwind is in progress (the earlier ones were
  caught). The panic unwinds out of `Pool::run` before the third `recv`, while worker 2 is still executing `f`, i.e.
  dereferencing `fs: &'static dyn Fn`, whose referent (the closure, which lives in the caller's frame) and its captures are
  now gone. Inside the crate, the same path is reachable from `gl.rs:2463`, where `f` borrows the locals `jobs` and `shaded`.
- **False proposition:** "every job holding `f` is answered … before this function returns". The function exits by
  unwinding with `sent - k > 0` jobs outstanding.
- **UB:** The closure's environment (the stack slots of `run`'s caller, and in `gl.rs` the `Vec`s `jobs`/`shaded`, which
  their drop frees during the unwind) is used after its lifetime has ended. Accessing a dangling place is UB (Reference,
  "Behavior considered undefined": "Accessing (loading from or storing to) a place that is dangling or based on a misaligned
  pointer"). The fact that dropping a payload can itself panic is documented in `std::panic::catch_unwind`'s docs ("… the
  payload … may panic when dropped" note in std 1.8x+; see the TCB entry AX-CATCH-UNWIND, quotation to be verified).
- **Other exits checked:** `results.recv()` cannot return `Err` while a job is outstanding, because each job holds a
  `done` clone. `assert!(sent == …)` runs only after the loop. `resume_unwind` runs only after the loop. The only early exit
  is the payload drop.
- **Reproducer:** add `raster/core/tests/pool_unwind.rs` with the code above. Under Miri
  (`cargo +nightly miri test --test pool_unwind`, target dir `/home/user/scratch/unsafe-audit/target-raster`) it should report
  a use-after-free / dangling access in worker 2. Natively, use ASan (`RUSTFLAGS=-Zsanitizer=address`) with `data` as a
  `Box<[u8]>` that is dropped right after the unwind.
- **Fix (not applied):**
  ```diff
  --- a/raster/core/src/pool.rs
  +++ b/raster/core/src/pool.rs
  @@ pub fn run(&self, f: &(dyn Fn(usize) + Sync)) {
  -        let here = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(0)));
  -        let mut panic = here.err();
  -        for _ in 0..sent {
  -            match results.recv() {
  -                Ok(Ok(())) => {}
  -                Ok(Err(p)) => panic = panic.or(Some(p)),
  -                Err(_) => panic = panic.or(Some(Box::new("raster worker gone"))),
  -            }
  -        }
  +        let here = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(0)));
  +        // Keep every payload until all jobs are answered: dropping one may panic, and nothing may unwind out of
  +        // this function while a worker can still call `fs`.
  +        let mut payloads: Vec<Box<dyn std::any::Any + Send>> = here.err().into_iter().collect();
  +        for _ in 0..sent {
  +            match results.recv() {
  +                Ok(Ok(())) => {}
  +                Ok(Err(p)) => payloads.push(p),
  +                Err(_) => payloads.push(Box::new("raster worker gone")),
  +            }
  +        }
  +        // All jobs are answered (no worker holds `fs` any more); dropping extra payloads may now unwind safely.
  +        let mut payloads = payloads.into_iter();
  +        let panic = payloads.next();
  +        drop(payloads);
  ```
  As a further option, wrap the receive loop in a guard whose `Drop` drains the remaining `sent` answers, so that any future
  unwind source in this loop is covered too. Then reword the `SAFETY` comment to "on every exit, including unwinding".

### F2: `Texture`'s buffer invariant lives in `pub` fields

- **Status:** UNSOUND.
- **Invariant needed (stated at `texture.rs:289-291,514-515`):** INV-TEX: `buf` is null, or it points at `owned`'s
  allocation (when `should_free()`) or at `external_len` readable/writable bytes, and `len()` bytes are valid at `buf`.
  `width`, `height`, `buf_stride`, `buf_bpp` describe rows inside `len()`.
- **Producers that break it from safe code:** `pub buf`, `pub width`, `pub height`, `pub buf_stride`, `pub buf_bpp`,
  `pub flags` (and `set_should_free`), with `Texture: Default`. The same holds through `gl::Context.textures` (a `pub` field),
  `ObjectStore::get_mut` (`pub`).
- **Valid use:**
  ```rust
  use lucinanet_raster::{texture::Texture, gl::defs::GL_RGBA8};
  let mut t = Texture::default();
  t.internal_format = GL_RGBA8; t.width = 4; t.height = 4;
  assert!(t.allocate(false, 0, 0));          // owned.len() == 64
  let one = Box::new(0u8);
  t.buf = &*one as *const u8 as *mut u8;     // safe field write
  let s = t.bytes();                          // from_raw_parts(buf, 64) over a 1-byte allocation
  let _ = s[63];
  ```
- **False proposition:** `texture.rs:514-515` "`buf` is `owned`'s allocation of `len()` bytes …".
- **UB:** `slice::from_raw_parts` requires "`data` must be valid for reads for `len * size_of::<T>()` many bytes, and it must
  be properly aligned … The entire memory range of this slice must be contained within a single allocated object" (std docs,
  `core::slice::from_raw_parts`, Safety). Violating a documented precondition of an `unsafe fn` from std is UB by that
  contract, and the read of `s[63]` accesses a dangling place. The draw paths (`rasterize.rs:877 row_ptr`,
  `DepthRow::new` → `row_span(... t.stride(), t.width, t.height)` without `len()`) reach the same UB through `Context`
  (e.g. setting `ctx.textures.get_mut(fb).height = 1<<14` after allocation, then drawing).
- **Reproducer:** the unit test above under Miri.
- **Fix (not applied):** make the representation private and keep the invariant in the module.
  ```diff
  --- a/raster/core/src/texture.rs
  +++ b/raster/core/src/texture.rs
  @@ pub struct Texture {
       pub internal_format: u32,
  -    pub width: i32,
  -    pub height: i32,
  -    pub buf: *mut u8,
  -    pub buf_size: usize,
  -    pub buf_stride: u32,
  -    pub buf_bpp: u8,
  +    pub(crate) width: i32,
  +    pub(crate) height: i32,
  +    buf: *mut u8,
  +    buf_size: usize,
  +    buf_stride: u32,
  +    buf_bpp: u8,
  ```
  Add `pub fn width()/height()/buf()` getters and route the `gl.rs` writers through methods. Note that `internal_format` also
  feeds `compute_bpp` in `allocate`, but only before the stride is computed, so it can stay `pub` if `allocate` recomputes
  `buf_bpp`. `pub(crate)` still counts the rest of the crate as trusted; per the skill, moving it to a leaf module is better.
  In addition, `DepthRow::new` and `row_ptr` should check `end <= t.len()`.

### F3: `lookup_sampler` dereferences a `pub` raw pointer

- **Status:** UNSOUND. `texture.rs:960-962`:
  "`RasterState::texture_units` holds texture objects the GL side keeps alive". That is false for a safe caller, because
  `RasterState` is `Default`/`Clone` and `texture_units`/`TextureUnitView::texture_2d` are `pub`.
- **Valid use:**
  ```rust
  let mut rs = RasterState::default();
  rs.texture_units[0].texture_2d = 0x10 as *mut Texture;
  let mut s = sampler2D_impl::default();      // or whichever `S: Sampler` the shaders use
  let _ = lookup_sampler(&mut rs, &mut s, 0); // &mut *0x10
  ```
  It is also reachable through `ctx.raster` (a `pub` field of `Context`) after `delete_texture`, because `draw_*` refreshes
  the views only at the start of the next draw (`gl.rs:2333-2339`), so a stale pointer is a use-after-free.
- **UB:** creating a reference to a dangling/unaligned place ("Producing an invalid value … A reference … that is dangling,
  unaligned, or points to an invalid value", Reference, "Behavior considered undefined").
- **Fix:** make `lookup_sampler`/`lookup_isampler` `unsafe fn` with the contract "every non-null `texture_units` pointer
  for `S` is a live `Texture` not otherwise borrowed", or make `texture_units` private to the GL module and set it only in
  `draw_elements_instanced`:
  ```diff
  -    pub texture_units: [TextureUnitView; MAX_TEXTURE_UNITS],
  +    pub(crate) texture_units: [TextureUnitView; MAX_TEXTURE_UNITS],
  ```
  The generated `bind_textures` then needs to stay in the crate (it is `include!`d, so it is in the crate). The
  `pub swgl_SpanBuf` / `swgl_ClipMaskBuf` / `swgl_OpaqueStart` fields need the same review (their consumers in `blend.rs` /
  `ext.rs` were NOT REVIEWED).

### F4: sampler `buf`/`len` are `pub`

- **Status:** UNSOUND. `samplerCommon::at` (`texture.rs:1031-1036`) calls the `unsafe fn load_texels(buf, len, off)`, whose
  contract is "`base` must be valid for reading `len` bytes". `samplerCommon { pub buf: TexelPtr(pub *mut u32), pub len }`
  lets safe code pick both.
- **Valid use:** `let mut s = sampler2D_impl::default(); s.common.buf = TexelPtr(0x1000 as *mut u32); s.common.len = 4096;
  s.common.width = 4; s.common.height = 4; s.common.stride = 4; let _ = texelFetchRGBA8(&s, ivec2(0,0));` (exact `S`/`ivec2`
  constructors to be filled in from `glsl/mod.rs`).
- **UB:** an unaligned raw load from a dangling place ("Accessing … a place that is dangling").
- **Fix:** make `samplerCommon` fields `pub(crate)` (the generated shaders are in-crate), or seal the constructors.

### F5: `load_interp<T: Copy>` reads any `T` from bytes

- **Status:** UNSOUND. The comment at `program.rs:469-472` restricts `T` to "the generated all-float structs", but the bound is
  only `Copy`, and the fn is `pub` in `pub mod program`.
- **Valid use:** `let b: bool = lucinanet_raster::program::load_interp(&[2u8]);` or
  `let r: &'static u8 = load_interp(&[1u8; 8]);`.
- **UB:** "Producing an invalid value … a `bool` that isn't 0 or 1", and a dangling reference (Reference, "Behavior
  considered undefined" / "Invalid values").
- **Fix:**
  ```diff
  -pub fn load_interp<T: Copy>(src: &[u8]) -> T {
  +pub fn load_interp<T: crate::glsl::Pod>(src: &[u8]) -> T {
  ```
  This assumes `Pod` (used by `load_texels`) is an `unsafe trait` meaning "every bit pattern valid, no padding", which must
  be checked. Otherwise use `pub(crate) unsafe fn` with that contract, and make the generator emit an `unsafe` block with a
  per-struct proof.

### F6: `store_interp<T: Copy>` and padding (UNPROVED)

- **Missing proposition:** whether `ptr::write_unaligned::<T>` of a `T` with padding leaves the destination padding bytes
  uninitialised, so that a later read of those `u8`s through `&[u8]` is UB. Rust's Reference does not state, in text I was able
  to verify in this session, that a typed copy de-initialises padding. Miri does treat it that way.
- **Proposed SAFETY text, if `T: Pod` (no padding) is added:** "`T: Pod` has no padding bytes, so all `size_of::<T>()`
  bytes written are initialised and `dest` stays a valid `[u8]`."

### F7: Split draws and stripe ownership (UNPROVED)

- **Proved part (target writes):** thread `t` writes color/depth row `y` only if `owns_row(dc, y)`, i.e.
  `stripe_owner(clamp(y,0,MAX_SIDE), n) == t` (`rasterize.rs:64-69`). By the Verus `ensures` of `rules::stripe_owner`
  (`ret == (y/32) % threads`, requires `1 <= threads <= MAX_THREADS = 64`; `pool.threads() <= default_threads() <= 64` via
  `.min(MAX_THREADS)` and `set_raster_threads` clamp), every row has exactly one owner. Delayed-clear words cover 32 rows
  = one stripe, `merge_stripe_views` takes word `w` from view `w % n`, and that matches `stripe_owner`. `row_bytes_mut`
  makes only one row's `&mut [u8]`. This holds only for the exact Verus propositions (TCB RULES-VERUS), and the
  `y.clamp(0, MAX_SIDE)` folding is harmless because rows `>= height` are never written (`DepthRow::new` / `row_bytes_mut`
  bounds). "More threads than rows" (e.g. 8 threads, 1-row target) is fine: the extra threads own no rows and
  `stripes_meet` skips them.
- **Gap:** samplers read texture memory through `TexelPtr` raw pointers during the draw. If a sampled unit's texture is the
  draw's color attachment (bind texture `X` to unit 0 and to the FBO, then draw with a sampling shader), thread `t` reads
  rows it does not own (e.g. bilinear filtering at stripe edge row 31→32) while their owner writes them. That is a data race,
  which is UB ("Data races", Reference). Nothing in `draw_elements_instanced` rejects or serialises a feedback loop. A full
  certificate needs a concrete WebRender shader in `shaders.rs` that samples a unit at a coordinate in another stripe, which
  was not built.
- **Reproducer sketch:** in `tests/oracle_gl.rs` style, make a 64×64 RGBA8 FBO texture `X`, bind `X` to unit 0, use a
  `brush_image`/`composite` program that samples `sColor0` with GL_LINEAR, set `set_raster_threads(2)` and
  `set_raster_split_pixels(0)`, and draw a full-target quad. Run it under TSan (`-Zsanitizer=thread`) or Miri.
- **Fix:** in `draw_elements_instanced`, take the one-thread path if any `texture_units` view equals `colortex`/`depthtex`
  (`ptr::eq`), as GL's "feedback loop is undefined" becomes "serial" here:
  ```diff
  -        if threads <= 1 || target_pixels <= split_pixels {
  +        let feedback = raster.texture_units.iter().any(|u| {
  +            [u.texture_2d, u.texture_rectangle].iter().any(|&p| p == colortex as *mut _ || p == depthtex as *mut _)
  +        });
  +        if threads <= 1 || target_pixels <= split_pixels || feedback {
  ```
  F8 also has to be closed for the serial path.

### F8: `&mut` aliasing in the serial feedback case (UNPROVED)

`gl.rs:2355` holds `colortex: &mut Texture` across `init_batch`, and `bound_texture` (`texture.rs:962`) creates another
`&mut Texture` to the same object when it is also bound to a unit, then mutates it (`prepare_texture`). Rust's Reference
calls breaking "the pointer aliasing rules" UB without defining them operationally, so no certificate closes from
admissible text. Under Stacked/Tree Borrows (non-authoritative) this is UB. Proposed fix: call `init_batch` before taking the
`&mut` for the targets, and have `bound_texture` take `*const Texture` / `&Texture` (the delayed clear needs `&mut`, so do
`prepare_texture` for all bound units in `gl.rs` before rasterizing, as gl.cc's `prepare_texture` in `draw_elements` does).

### F9: The worker holds a dangling `&'static` after answering (UNPROVED)

`pool.rs:53-58`: `job` (holding `f: &'static …`) and the local `f` stay in scope after `job.done.send(r)`. Once `run`
returns, the referent is gone while these unused references still exist. The Reference does not say that a reference merely
existing, unused, past its referent's lifetime is UB, so this is not UNSOUND, but the comment "a worker drops its job
before answering" is false. Proposed change (it also makes the comment true):
```diff
-                        for job in rx {
-                            let f = job.f;
-                            let t = job.t;
-                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(t)));
-                            let _ = job.done.send(r);
-                        }
+                        for Job { f, t, done } in rx {
+                            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(t)));
+                            drop(f);
+                            let _ = done.send(r);
+                        }
```
(`r`'s payload is owned and `'static`, so it does not borrow `f`.)

### F10/F11: SIMD

- Intrinsics are gated by `cfg(target_arch)`. Every `core::arch` SSE2/NEON intrinsic is
  `#[target_feature(enable = "sse2"/"neon")]`, and calling one on a CPU without the feature is UB. It is sound on the two
  targets iff `sse2 ∈ baseline(x86_64-unknown-linux-gnu)` and `neon ∈ baseline(aarch64-unknown-linux-musl)` (TCB
  T-TARGETS, from `rustc --print cfg --target …`, which was not run here). Suggested hardening:
  `#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]` and the scalar fallback otherwise.
- `zip` bounds: with `bytes == size_of::<T>() * N` and `fits` ⇒ `bytes == 8 ∨ 16 | bytes`, the loops touch
  `[o, o+16)` for `o ∈ {0,16,…,bytes-16}` (and `[0,8)` for 8-byte vectors) inside each of the three arrays. `vld1q_s16`
  takes `*const i16`; for non-16-bit `T` (bit ops) the cast pointer is 16-aligned (`repr(align(16))`), so 2-alignment
  holds. The result written back into `[T; N]` must be a valid `T` for every bit pattern: the `$bound` lane traits were not
  inspected (gap noted, which is why F11 is conditional).
- Row-end/texture-edge lane loads go through `load_texels`, which falls back to byte-wise `load_texels_partial` when the
  chunk crosses `len`: no out-of-bounds reads, given correct `len` (F2/F4 aside). The NEON/SSE paths in
  `ext/gradient.rs`, `ext/yuv.rs` and `blend.rs` were NOT REVIEWED.

---

## Invariant Inventory (abridged)

| Invariant | Proposition | Boundary | Status |
|---|---|---|---|
| INV-TEX | `len()` bytes valid at `buf`, and rows described by width/height/stride lie inside them | `Texture` (pub fields) | not enforced (F2) |
| INV-SAMPLER | `samplerCommon.buf` valid for `len` bytes | `samplerCommon` (pub fields) | not enforced (F4) |
| INV-UNITS | `RasterState.texture_units` non-null ⇒ live, unaliased `Texture` | `RasterState` (pub) | not enforced (F3) |
| INV-POOL | no worker uses `fs` after `run` exits (every exit) | `Pool::run` | false on unwind (F1) |
| INV-STRIPE | row `y` is written only by thread `(y/32) % n` | `DrawCtx.stripes` (private) | proved for target writes (F7), with sampler reads open |

## TCB Summary

See `audit-out/raster-tcb.md`. The UNSOUND certificates consume only AX-* Rust Reference/std axioms (quotations as cited;
re-verify the exact wording against the 1.99.1 docs) and no project premises.

## Tool-Derived Evidence

None. Nothing was compiled, tested or run under Miri in this session, and the reproducers are sketches that have not been
executed. The Verus `ensures` of `rules::stripe_owner/stripe_rows/row_span` are used only for their exact propositions
(RULES-VERUS) and were not re-checked here.

## Residual and Excluded Scope

NOT REVIEWED: `ext.rs` (55 unsafe sites), `ext/gradient.rs`, `ext/yuv.rs`, `blend.rs` (47), `composite.rs` beyond `Buf`
and the `commit_*` signatures, the `rasterize.rs` span writers (`draw_span`, `discard_output`, `aa_span` and `swgl_OpaqueStart`
arithmetic), `gl.rs` `ClearData::read`, `buffer_data`/`buffer_sub_data` (offset+size overflow), `map_buffer_range`
(returns a raw pointer from a safe fn, and its later use by callers), generated `shaders.rs`, and `FragmentShaderImpl`'s safe
trait methods that take `*mut` buffers (likely the same class as F2).

## Re-audit Triggers

Any change to `pool.rs`, to field visibility in `texture.rs`/`state.rs`/`glsl/sampler.rs`/`program.rs`, to the generator's
`bind_textures`/`init_batch`, to `rules::stripe_*`, or to the toolchain pin or target list.

## Final Attestation

Partial audit. Every in-scope item has a status (some `NOT REVIEWED`). No PROVED result above rests on testing. The UNSOUND
items each give a safe-code witness, the false proposition and the UB clause.

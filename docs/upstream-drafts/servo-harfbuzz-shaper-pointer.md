# DRAFT upstream issue: servo/servo, `fonts`: the HarfBuzz `Shaper` keeps a raw pointer to its movable `Font`

Status: **draft, not filed.** It needs the owner's OK before it goes to servo/servo (porting guidelines:
contributions upstream are draft-only). Found by the unsafe audit of our patch series (finding F1, 2026-11-05);
our fork fixed the same pattern in its HarfRust shaper (LucinaNet patch 0040).
Checked against upstream `main` at 2b94d76a6971 (2026-11-01).

---

**Title:** fonts: `Shaper` stores `*const Font` of a `Font` that can move, so the pointer can dangle

**Description**

`components/fonts/shapers/harfbuzz.rs` builds the shaper lazily from inside its owner:

```rust
// font.rs
pub struct Font { /* … */ shaper: OnceLock<Shaper>, /* … */ }
pub fn baseline(&self) -> Option<FontBaseline> {
    self.shaper.get_or_init(|| Shaper::new(self)).baseline()
}
```

and `Shaper::new(font: &Font)` keeps the address of that `Font` in three places:

- `Shaper { font: *const Font, .. }`, dereferenced in `Shaper::baseline` (`(*self.font).table_for_tag(BASE)`);
- the `hb_face_t` made by `hb_face_create_for_tables(font_table_func, font as *const Font as *mut c_void, None)`,
  dereferenced in `font_table_func` whenever HarfBuzz asks for a table;
- the `hb_font_t` font funcs data (`hb_font_set_funcs(hb_font, HB_FONT_FUNCS.0, font as *const Font as *mut c_void, None)`),
  dereferenced in `glyph_func` and `glyph_h_advance_func` while shaping.

Nothing keeps the `Font` in place. `Font::new` is `pub` and returns `Font` by value, `Font` is `Unpin`, and no
`Pin` is involved. When a `Font` is moved after its shaper exists (after any `shape_text` that misses the fast
path, or any `baseline()`), the `OnceLock<Shaper>` moves with it, but all three pointers still hold the old address.
The next `baseline()` or shaping call reads through a dangling pointer, which is undefined behaviour reachable from
safe code (`Font::new`, `Font::baseline` and `Font::shape_text` are public). The `unsafe impl Send/Sync for Shaper`
make it worse: they let a `Font` with a shaper be moved to another thread.

In-tree this does not happen today, as far as a grep shows: every `Font` is put straight into an `Arc`
(`FontRef(Arc::new(Font::new(..)?))` in `font_context.rs` and `platform/macos/font.rs`), and nothing moves it out
again (`Arc::try_unwrap`, `into_inner`, `get_mut`). That is a convention, not something the types enforce, and the
`fonts` integration tests already build bare `Font`s.

**Minimal reproducer (sketch)**, in the style of `components/fonts/tests/font.rs` (whose `make_font` is reused):

```rust
fn font_with_shaper() -> Font {
    let font = make_font(dejavu_sans_path());
    let _ = font.baseline(); // the shaper now points at this frame's local `font`
    font                     // moved out; the local's storage is gone after the return
}

#[test]
fn shaper_survives_a_move() {
    let font = Box::new(font_with_shaper());
    let _ = font.baseline(); // `(*self.font).table_for_tag(..)` through a dangling pointer
}
```

`cargo +nightly miri test -p servo-fonts --test font shaper_survives_a_move` should report a dangling-pointer
use (FreeType and HarfBuzz are C, so Miri may stop at the FFI first; then build the test with
`RUSTFLAGS=-Zsanitizer=address` instead, which reports a stack-use-after-return on most runs, or
fill the old frame first by calling a function with a large stack array).

**Fix shape.** The shaper should keep no pointer to its owner:

1. `Shaper::baseline(&self, font: &Font)` and `Shaper::shape_text(&self, font: &Font, ..)`: `Font` passes `self`
   on every call, so the pointer is only ever valid for the call's borrow.
2. The font funcs: set the funcs data for the duration of one shaping call (`hb_font_set_funcs_data(hb_font,
   font as *const Font as *mut c_void, None)` right before `hb_shape`), or keep the advances in a per-call
   `hb_font_t` sub-font made with `hb_font_create_sub_font`, so the pointer HarfBuzz holds never outlives the
   `&Font` it came from. (With a shared `hb_font_t` and concurrent shaping, the per-call sub-font is the
   thread-safe choice.)
3. The face: create it from the font's bytes (`hb_blob_create` over the `FontData`, kept alive by an `Arc`
   held in the blob's user data and released by its destroy callback, then `hb_face_create`) instead of
   `hb_face_create_for_tables` with a `Font` pointer.
4. Delete `unsafe impl Send/Sync for Shaper` if the remaining fields allow it, or justify them for the
   HarfBuzz handles only.

An alternative, if the call-site change is unwanted: make a moved `Font` impossible, e.g. `Font::new` returns
`FontRef` (the `Arc`) and `Font` has no public by-value constructor. That keeps the pointers but turns the
convention into a type-level guarantee; the `fonts` tests would have to go through `FontRef`.

In our fork the HarfRust shaper had the same `*const Font` (copied from this file) and took fix 1 (HarfRust
calls back through a `FontFuncs` value that is built per call as `Advances<'a>(&'a Font)`), which also
removed its `unsafe impl Send/Sync` and its `#![expect(unsafe_code)]`.

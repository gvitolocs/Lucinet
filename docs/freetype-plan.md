# Replace FreeType with Rust in LucinaNet's Servo: skrifa for fonts, a Rust rasterizer for glyphs

Goal: `freetype-sys` is gone from the `lucinanet-servo` binary. Everything else keeps working, and text looks and lays out as well as now. There are TWO users of FreeType and both must go.

Repositories (all on this machine, nothing is pushed anywhere, no rebase or amend):
- /home/user/Projects/Lucina/LucinaNet-servo, branch `lucinanet`: Servo fork. `components/fonts/platform/freetype/{font.rs,freetype_face.rs,library_handle.rs,mod.rs}`. `font_list.rs` there is ours and has no FreeType in it.
- /home/user/Projects/Lucina/LucinaNet: the embedder and workspace. Its root Cargo.toml has `[patch.crates-io]` for local copies of `webrender` and `swgl`.
- Make a local copy of `wr_glyph_rasterizer` 0.70.1 from ~/.cargo/registry/src/*/ at /home/user/Projects/Lucina/LucinaNet-wr-glyph-rasterizer (own git repo, first commit is the unchanged crate), and add it to `[patch.crates-io]` the same way. Its `src/platform/unix/font.rs` (1182 lines) is WebRender's glyph rasterizer on FreeType.
Commit each repo in small commits ending with the line `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. Use `git -c user.name=LucinaNet -c user.email=lucinanet@localhost commit`.

## 1. Servo's PlatformFont (components/fonts/platform/freetype)
Reimplement `PlatformFont` and `PlatformFontMethods` on `skrifa` 0.49 and `read-fonts` 0.46 (already in the workspace). Read the current behaviour first; the original is the source of truth for behaviour. Keep exactly:
- `glyph_index`: via the cmap, `None` for glyph 0.
- `glyph_h_advance`: unhinted advance at the requested size and variation location, plus em/48 when `synthetic_bold` (what `mozilla_glyphslot_embolden_less` adds). The current code loads with FT_LOAD_TARGET_LIGHT on Linux; note in your report whether this moves widths compared with the old binary.
- `metrics`: same formulas. FreeType's `ascender`/`descender`/`height`/`max_advance_width`/`underline_*` come from hhea, OS/2 typo when hhea is zero, and post; read how FreeType fills them and use the same tables and fallbacks.
- `glyph_h_kerning` from the `kern` table, `typographic_bounds` from skrifa's glyph metrics, `table_for_tag`, `descriptor`, `copy_with_variations` (clamped to axis ranges, unknown axes dropped), `should_apply_synthetic_bold`.
- Font data stays memory mapped for local files. Faces in collections (.ttc) must work: Noto Sans CJK is one.
- `webrender_font_instance_flags` and platform options stay as they are.
The renderer has no embedded-bitmap or colour-bitmap path you must keep unless it is cheap: say in the report what stops working (CBDT/sbix), do not stub it silently. COLR is handled inside Servo already; check.

## 2. WebRender's glyph rasterizer (wr_glyph_rasterizer src/platform/unix/font.rs)
Keep its public `FontContext` API: `new`, `add_raw_font`, `add_native_font`, `delete_font`, `delete_font_instance`, `get_glyph_index`, `get_glyph_dimensions`, `prepare_font`, `begin_rasterize`, `end_rasterize`, `rasterize_glyph`, `has_bitmap_strikes`, `distribute_across_threads`. Implement with:
- `skrifa` for outlines, at the instance's size and variations, with its hinting matching what is set now: Servo passes `FontHinting::Light` on Linux, which is vertical-only autohinting (skrifa's `HintingInstance` with the light target is a port of FreeType's). Honour `FontHinting::None`.
- `zeno` (crates.io) or another pure-Rust analytic rasterizer with non-zero winding, because variable fonts have overlapping contours. Check the choice by looking at output.
- Keep: subpixel offsets (`get_subpx_offset`), `SYNTHETIC_BOLD` (outline embolden as today, with a pure-Rust offset or the same strength), synthetic italics/skew and `FontTransform` handling, `FontRenderMode::Mono/Alpha/Subpixel`, the LCD case (3x horizontal coverage with FreeType's default FIR filter [0x08,0x4D,0x56,0x4D,0x08]/256 and BGR order flag), texture padding, the gamma/preblend code that is already there, and the BGRA8 premultiplied output format WebRender expects. Keep glyph bounds the same as the old `get_glyph_dimensions` (pad_bounding_box etc.).
Remove the `freetype` dependency from that crate for this platform, and `freetype-sys` from `components/fonts/Cargo.toml`.

## 3. Check
- Build only with `/home/user/scratch/lucinanet/build-x86.sh` (nice'd, one build at a time; if `~/scratch/lucinanet/logs` shows another build running, wait). Binary: /home/user/scratch/lucinanet/target/probe/lucinanet-servo. Log in your own file under /home/user/scratch/lucinanet/ft/; no outputs in the home folder.
- Old binary to compare against: /home/user/scratch/lucinanet/servo-hr.
- `cd /home/user/scratch/lucinanet/ft && LUCINANET_FONT_DIRS=/home/user/scratch/lucinanet/fonts <binary> --render '<url or file:///...>' out.png 1920x1080 out.json`. out.json has text and element boxes.
- Compare old and new on /home/user/scratch/lucinanet/hrcmp/s.html (Latin, Arabic, Hebrew, CJK, feature settings), on https://en.wikipedia.org/wiki/Rust_(programming_language) and https://ja.wikipedia.org/wiki/Rust_(%E3%83%97%E3%83%AD%E3%82%B0%E3%83%A9%E3%83%9F%E3%83%B3%E3%82%B0%E8%A8%80%E8%AA%9E), plus a page with a web font (GitHub or MDN). LOOK at the PNGs, zoomed, for weight, blur, baseline and clipped glyphs. Compare load time and RSS from the `render:` line, on `taskset -c 5`, several runs.
- `cargo tree --target aarch64-unknown-linux-musl -e normal -p lucinanet-servo -i freetype-sys` from /home/user/Projects/Lucina/LucinaNet must find nothing.
- `lucina` cross build check last: `PROFILE=juno /home/user/scratch/lucinanet/build-juno.sh`.

No TODO/FIXME, stubs or `unimplemented!`. Do not touch the laptop, do not touch other repositories, and leave `fontsan`, `mozjs`, `swgl`, `sqlite` and `zstd` alone.

## Report
What changed per repo with commit ids, old against new numbers and what you saw in the PNGs, any width or layout change, and anything that stopped working.

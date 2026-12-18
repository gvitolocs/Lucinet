# FreeType and OTS out of LucinaNet: what was done and what it measured (2026-11-04)

Plan: [`freetype-plan.md`](freetype-plan.md). Both users of FreeType and the OTS sanitizer (fontsan) are gone from
`lucinanet-servo`. `cargo tree -e normal -p lucinanet-servo -i freetype-sys` (and `-i fontsan`) finds nothing for the
host and for `aarch64-unknown-linux-musl`. The x86 binary has no `FT_*` or OTS symbols left and is 2.0 MB smaller.
The juno binary is 0.1 MB smaller.

## Where the code is
| Repo (the build host `/home/user/Projects/Lucina/…`) | What |
|---|---|
| `LucinaNet-fonts-rs` (new, `main`) | `lucina-ftcompat`: FreeType 2.13.2's fixed point, size scale, face metrics, MVAR, light-hinted advance, embolden (`FT_Outline_EmboldenXY`), `ft_glyphslot_preset_bitmap`, strike choice. `lucina-fontface`: the `FT_Face` numbers Servo read, from read-fonts/skrifa. `lucina-fontsan`: WOFF/WOFF2 decoding (wuff) and OTS's accept/reject rules, table whitelist and limits. `verification/`: Verus. |
| `LucinaNet-wr-glyph-rasterizer` (new, `main`) | wr_glyph_rasterizer 0.70.1 with `src/platform/unix/font.rs` on skrifa outlines and zeno coverage; export in `patches/wr-glyph-rasterizer`. |
| `LucinaNet-servo` branch `rust-fonts` (merge of `lucinanet`) / `rust-fonts-series` (linear) | `components/fonts` on read-fonts/skrifa/lucina-fontface and lucina-fontsan; export `patches/servo/0031`, `0032`. |
| this repo | `[patch.crates-io] wr_glyph_rasterizer`, this report. |

Porting record (our porting guidelines): FreeType 2.13.2 (as bundled in freetype-sys 0.23.0, which
the old binary linked) and OTS (fontsan 0.7.0) are the source of truth. Decisions:
- skrifa, read-fonts, zeno, wuff, png: adopted.
- The FreeType number rules and the OTS rules: adapted (rewritten in Rust from the C sources, behaviour copied).
- Nothing was copied verbatim.

## Behaviour kept, and where the plan was wrong about the original
- **Advances are whole pixels**, as `FT_LOAD_TARGET_LIGHT` made them. The autohinter (`af_loader_load_glyph`) and the CFF
  hinter path (`ft_glyphslot_grid_fit_metrics`) both apply `FT_PIX_ROUND`. The plan said "unhinted". Keeping the original's
  rounding means layout does not move: all 25 element boxes of the test page are identical, old against new.
- **LCD text is FreeType's "Harmony" renderer**: three coverage renders shifted by ±21/64 px and no FIR filter. The shipped
  FreeType was built without `FT_CONFIG_OPTION_SUBPIXEL_RENDERING`, so `FT_Library_SetLcdFilter` failed and no filter ever
  ran. The plan asked for the [0x08,0x4D,0x56,0x4D,0x08] filter, which the old binary never used. Servo uses this mode,
  because `gfx_subpixel_text_antialiasing_enabled` is true.
- Light hinting is the autohinter for glyf fonts and the native CFF hinter for CFF, as `FT_Load_Glyph` decides. skrifa
  has ports of both.
- Also kept: FreeType's 4× oversampling for overlapping contours, synthetic bold (`FT_Outline_EmboldenXY` port), and the
  transform after hinting.
- Bitmap strikes (CBDT/EBDT/sbix) are kept, with PNG decoding and premultiplied BGRA.
- **Fixed on the way: variable fonts now render at their weight.** The FreeType backend looked up
  `FT_Set_Var_Design_Coordinates` with `dlsym(RTLD_DEFAULT)`, which finds nothing in a static binary. So the old browser drew
  every variable font at its default instance, while layout used the varied advances. MDN's inline code is now bold, as in
  Chrome (checked with headless Chrome).

What stopped working or is approximated:
- **Mono render mode:** thresholds smooth coverage instead of FreeType's 1-bit scan converter. Servo does not use Mono.
- **OT-SVG glyphs:** fail, as they did before.
- **Hinting::None** (Android/OHOS only) has rare 1/64 px unhinted-advance differences (below).
- **WOFF2 decoded size:** wuff rejects WOFF2 fonts that decode to more than 128 MiB, where OTS allows 300 MiB. A declared
  size above 64× input + 64 MiB is also refused, so that hostile headers cannot make us allocate.

## Measured
**Rasterizer oracle** (`/home/user/scratch/lucinanet/ft/raster/REPORT-table.md`): the crates.io FreeType crate against the
new one, through the same `FontContext`. Coverage: DejaVu, Noto Sans CJK (TTC), Inter variable and Noto Color Emoji;
10–48 px; Alpha and Subpixel; Light and None hinting; bold; subpixel offsets.
- Glyph dimensions and raster boxes are identical in every combination.
- Mean pixel difference is about 0.01/255.
- New is 1.5–3× faster per glyph.
- Variable weights match once the oracle exports FreeType's variation symbols, which the shipped binary lacked.

**Metrics oracle** (`/home/user/scratch/lucinanet/ft/oracle-face/REPORT-after-fixes.txt`): FreeType against
`lucina-fontface` over 996,061 glyph loads, 11 sizes and 13 variation instances.

| quantity | differences |
|---|---|
| y/x scale | 0 of 407 |
| face fields (incl. MVAR) | 0 |
| glyph indices | 0 of 72,678 |
| `kern` pairs | 0 of 38,918 |
| light advances | 1 of 996,061 |
| unhinted advances | 166 |
| glyph boxes | 3,390 |

The remainder comes from two sources:
- skrifa keeps variation coordinates in F2Dot14 where FreeType uses 16.16 (HarfBuzz also uses F2Dot14).
- FreeType rounds twice at variation instances.

Static (local) fonts match completely.

**Pages** (the build host, `taskset -c 5`, interleaved, medians; CPU ≥ 90 °C waits enforced):

| page | load old → new | RSS old → new |
|---|---|---|
| hrcmp/s.html (Latin, Arabic, Hebrew, CJK, features) | 1022 → 1003 ms | 128 → 110 MB |
| en.wikipedia Rust | 1312 → 1329 ms | 246 → 232 MB |
| ja.wikipedia Rust | 1325 → 1169 ms | 387 → 284 MB |
| MDN font-variation-settings (Inter variable woff2), 7 runs | 1614 → 1537 ms | 205 → 201 MB |
| GitHub servo/servo (Mona Sans variable woff2) | 4712 → 3114 ms | 318 → 327 MB |

- GitHub's +3% RSS comes from variable weights that now really vary.
- The test page differs in 453 pixels of 1920×1080.
- In the PNGs, zoomed: same weight, sharpness, baselines and LCD fringes; no clipped glyphs.

**Laptop (Juno)**: binary run from `/data/lucina/ft` against the installed `/usr/bin/lucinanet` (6d24d9e2), no install.
- s.html: 964–981 ms against 980–1122 ms; RSS 113 against 131 MB.
- en.wikipedia: about equal (1.46–1.57 s, ~228 MB).
- The rendered test page is the same as on the build host.

**Sanitizer**:
- Agrees with C++ OTS on all 41 samples (no disagreement on accept/reject, tables, glyph count, cmap, advances, outlines).
- 2.2M mutation-fuzzed inputs: no panic, outputs idempotent and readable by skrifa + harfrust, allocation ≤ 64× input + 64 MiB.
- As fast as OTS or faster (Inter woff2 10.4 against 11.6 ms; Noto Color Emoji 43 against 55 ms).

## Verus (the rule: proofs of the shipped files, not models)
The `verification/` harnesses name the shipped files with `#[path]`.
- **lucina-ftcompat, 55 verified:**
  - `mul_fix`, `div_fix` and `mul_div` against integer arithmetic;
  - the pixel rounding functions;
  - `scale_for_char_size`, `glyph_advance`, `embolden_strength`;
  - `choose_strike` (selection rule as a loop invariant);
  - face metrics and MVAR;
  - `preset_bitmap`: no overflow, FreeType's range check, and buffer ≤ 2^36 bytes.
- **lucina-fontsan `bounds.rs`, 27 verified:** offsets and lengths within the file, alignment, the 1 GiB / 300 MiB limits,
  and the proportionate declared-size bound. This found an overflow in `64 * input` for inputs ≥ 2^58, unreachable
  behind the 1 GiB check, and fixed it.
- **wr_glyph_rasterizer `glyph_key_bits.rs`, 15 verified:** `GlyphKey` packing round trip and injectivity.
- **Mutation tests:** 32 + 8 planted bugs, all refused.
- **Trusted:** `char_size` and `ppem_f32_for_scale` (float arithmetic).
- **Not proved:** `embolden.rs` (left out of the harness).

## Who did what
- **Claude CLI lane** (Opus): the rasterizer, its oracle and the embolden port; the second Verus wave (after Mistral
  stopped twice on its price limit); the metrics oracle (after the Mistral code lane left a placeholder and called it done).
- **Mistral Vibe** (mistral-large): lucina-fontsan with its OTS oracle, hostile corpus and fuzzer; the first Verus wave.
- **Qwen:** could not run. The GPU was busy with other sessions (`busy:whisper`), and the queued task timed out.
- **This session:** lucina-ftcompat and lucina-fontface; the Servo changes; integration; builds; comparisons; review of
  every lane's diff.

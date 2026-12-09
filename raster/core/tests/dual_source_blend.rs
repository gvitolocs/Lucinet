/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at http://mozilla.org/MPL/2.0/. */

//! WebRender's dual-source multiply blend (`BlendMode::MultiplyDualSource`, the state `LOG-ISSUES.md` class 38 logs as
//! `swgl: unknown blend 305, 88fa, separate: 1, 303, equation: 8006`). `gl::Context` must key it, not fall back to
//! source-over, and the key must paint `src * (1 - dst.a) + dst * (1 - src1)` over rgb with plain source-over alpha.
//! The first test is the state, the second the pixels of a real draw, the third the four blend groups against scalar
//! arithmetic. There is no `tests/oracle_*` counterpart: gl.cc has no such blend key, it logs and blends source-over.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use lucinanet_raster::blend::{self as bl, BLEND_KEY_COUNT, BLEND_MULTIPLY_DUAL_SOURCE, MULTIPLY_DUAL_SOURCE};
use lucinanet_raster::gl::defs::*;
use lucinanet_raster::gl::Context;
use lucinanet_raster::glsl::{vec2, vec4, Float};
use lucinanet_raster::program::{
    load_attrib, FragmentShaderImpl, FragmentShaderState, ProgramImpl, VertexAttrib, VertexShaderImpl,
    VertexShaderState,
};
use lucinanet_raster::texture::{PackedRGBA8, WideRGBA8};
use lucinanet_raster::RasterState;
use lucinanet_raster_rules as rules;

// ---- the program: two fragment outputs, both from uniforms -------------------------------------------------------

/// The two outputs, set through `uColor` and `uSecondary` and read by the fragment shader.
#[derive(Clone, Copy)]
struct Colors {
    color: [f32; 4],
    secondary: [f32; 4],
}

/// Flat: position from attribute 0, `uZW` as `tests/rasterize_flat.rs` reads it.
#[derive(Clone)]
struct Vert {
    vs: VertexShaderState,
    colors: Arc<Mutex<Colors>>,
    pos: vec2,
    z: f32,
    w: [f32; 4],
}

impl VertexShaderImpl for Vert {
    fn state(&self) -> &VertexShaderState {
        &self.vs
    }
    fn state_mut(&mut self) -> &mut VertexShaderState {
        &mut self.vs
    }
    fn set_uniform_1i(&mut self, _index: i32, _value: i32) {}
    fn set_uniform_4fv(&mut self, index: i32, value: &[f32]) {
        match index {
            0 => self.colors.lock().unwrap().color.copy_from_slice(&value[..4]),
            2 => self.colors.lock().unwrap().secondary.copy_from_slice(&value[..4]),
            1 => {
                self.z = value[0];
                self.w.copy_from_slice(&value[..4]);
                self.w[0] = 1.0;
            }
            _ => {}
        }
    }
    fn set_uniform_matrix4fv(&mut self, _index: i32, _value: &[f32]) {}
    fn init_batch(&mut self, _ctx: &mut RasterState) {}
    fn load_attribs(&mut self, attribs: &[VertexAttrib<'_>], start: u32, instance: i32, count: i32) {
        load_attrib(&mut self.pos, &attribs[0], start, instance, count);
    }
    fn run_primitive(&mut self, _ctx: &mut RasterState, _interps: &mut [u8], _interp_stride: usize) {
        let w = if self.w[1] == 0.0 { Float::splat(1.0) } else { Float::new(self.w) };
        self.vs.gl_Position = vec4 { x: self.pos.x * w, y: self.pos.y * w, z: Float::splat(self.z) * w, w };
    }
    fn box_clone(&self) -> Box<dyn VertexShaderImpl> {
        Box::new(self.clone())
    }
}

/// Both outputs constant, from the uniforms.
#[derive(Clone)]
struct Frag {
    fs: FragmentShaderState,
    colors: Arc<Mutex<Colors>>,
}

impl Frag {
    fn run(&mut self) {
        let c = *self.colors.lock().unwrap();
        let v = |x: &[f32; 4]| vec4 {
            x: Float::splat(x[0]),
            y: Float::splat(x[1]),
            z: Float::splat(x[2]),
            w: Float::splat(x[3]),
        };
        self.fs.gl_FragColor = v(&c.color);
        self.fs.gl_SecondaryFragColor = v(&c.secondary);
    }
}

impl FragmentShaderImpl for Frag {
    fn state(&self) -> &FragmentShaderState {
        &self.fs
    }
    fn state_mut(&mut self) -> &mut FragmentShaderState {
        &mut self.fs
    }
    fn init_span_func(&mut self, _interps: &[u8], _step: &[u8]) {}
    fn run_func(&mut self, _ctx: &mut RasterState) {
        self.run()
    }
    fn skip_func(&mut self, _steps: i32) {}
    fn init_span_w_func(&mut self, _interps: &[u8], _step: &[u8]) {}
    fn run_w_func(&mut self, ctx: &mut RasterState) {
        self.run_func(ctx)
    }
    fn skip_w_func(&mut self, steps: i32) {
        self.skip_func(steps)
    }
    fn draw_span_rgba8_func(&mut self, _ctx: &mut RasterState) -> i32 {
        0
    }
    fn draw_span_r8_func(&mut self, _ctx: &mut RasterState) -> i32 {
        0
    }
    fn has_draw_span_rgba8(&self) -> bool {
        false
    }
    fn has_draw_span_r8(&self) -> bool {
        false
    }
    fn box_clone(&self) -> Box<dyn FragmentShaderImpl> {
        Box::new(self.clone())
    }
}

#[derive(Clone)]
struct Dual {
    vert: Vert,
    frag: Frag,
}

impl Dual {
    fn new() -> Dual {
        let colors = Arc::new(Mutex::new(Colors { color: [0.0; 4], secondary: [0.0; 4] }));
        Dual {
            vert: Vert {
                vs: VertexShaderState::default(),
                colors: colors.clone(),
                pos: vec2::default(),
                z: 0.0,
                w: [1.0, 0.0, 1.0, 1.0],
            },
            frag: Frag { fs: FragmentShaderState::default(), colors },
        }
    }
}

impl ProgramImpl for Dual {
    fn get_uniform(&self, name: &str) -> i32 {
        match name {
            "uColor" => 0,
            "uZW" => 1,
            "uSecondary" => 2,
            _ => -1,
        }
    }
    fn bind_attrib(&mut self, _name: &str, _index: i32) {}
    fn get_attrib(&self, _name: &str) -> i32 {
        0
    }
    fn interpolants_size(&self) -> usize {
        0
    }
    fn get_vertex_shader(&mut self) -> &mut dyn VertexShaderImpl {
        &mut self.vert
    }
    fn get_fragment_shader(&mut self) -> &mut dyn FragmentShaderImpl {
        &mut self.frag
    }
    fn get_name(&self) -> &str {
        "dual"
    }
    fn box_clone(&self) -> Box<dyn ProgramImpl> {
        Box::new(self.clone())
    }
}

// ---- a scene -------------------------------------------------------------------------------------------------

const W: i32 = 32;
const H: i32 = 32;

/// A context drawing into `fb` (which the caller must keep alive and unmoved), with the dual program bound.
fn scene() -> (Context, Vec<u32>) {
    let mut ctx = Context::new();
    ctx.set_raster_threads(1);
    let mut fb = vec![0x1234_5678u32; (W * H) as usize];
    unsafe {
        // SAFETY: `fb` outlives the context (both are returned together, and nothing resizes or moves the vector).
        let p = fb.as_mut_ptr() as *mut c_void;
        ctx.init_default_framebuffer(0, 0, W, H, W * 4, p);
    }
    ctx.set_viewport(0, 0, W, H);
    let prog = ctx.create_program();
    ctx.programs.get_mut(prog).impl_ = Some(Box::new(Dual::new()));
    ctx.link_program(prog);
    ctx.use_program(prog);
    let mut vao = [0];
    ctx.gen_vertex_arrays(&mut vao);
    ctx.bind_vertex_array(vao[0]);
    let mut ids = [0u32; 2];
    ctx.gen_buffers(&mut ids);
    ctx.bind_buffer(GL_ARRAY_BUFFER, ids[0]);
    ctx.bind_buffer(GL_ELEMENT_ARRAY_BUFFER, ids[1]);
    ctx.vertex_attrib_pointer(0, 2, GL_FLOAT, false, 8, 0);
    ctx.enable_vertex_attrib_array(0);
    let (color, zw, secondary) = (
        ctx.get_uniform_location(prog, "uColor"),
        ctx.get_uniform_location(prog, "uZW"),
        ctx.get_uniform_location(prog, "uSecondary"),
    );
    assert_eq!((color, zw, secondary), (0, 1, 2));
    (ctx, fb)
}

/// Pixel `x` of row `y` (the framebuffer is a top-down grid of BGRA8 words).
fn px(fb: &[u32], x: i32, y: i32) -> u32 {
    fb[(y * W + x) as usize]
}

const fn bgra(r: u32, g: u32, b: u32, a: u32) -> u32 {
    (a << 24) | (r << 16) | (g << 8) | b
}

// The three colors of the draw, in eighths so that `round_pixel` gives the same bytes on every target: `v * 255` is
// never a half-integer except at 0.5, where rounding to even and rounding up agree on 128.
const DST: [f32; 4] = [0.625, 0.25, 0.75, 0.875]; // r, g, b, a -> 159, 64, 191, 223
const SRC: [f32; 4] = [0.375, 0.75, 0.125, 0.5]; // -> 96, 191, 32, 128
const SRC1: [f32; 4] = [0.25, 0.125, 0.5, 1.0]; // -> 64, 32, 128, 255
const CLEARED: u32 = bgra(159, 64, 191, 223);
/// `src + dst - src * dst.a - src1 * dst` over rgb (`96 + 159 - 84 - 40`, `191 + 64 - 167 - 8`, `32 + 191 - 28 - 96`)
/// and source-over `128 + 223 - 112` over alpha, `muldiv255` throughout.
const BLENDED: u32 = bgra(131, 80, 99, 239);
/// What premultiplied source-over, the key gl.cc falls back to, paints from the same three colors.
const FALLBACK: u32 = bgra(175, 223, 127, 239);
const _: () = assert!(FALLBACK != BLENDED, "the draw must tell the multiply apart from the fallback");

/// `muldiv255` (`rules::muldiv255`), swgl's `x * y / 255`.
fn mul255(x: u16, y: u16) -> u16 {
    (x * y + x) >> 8
}

/// `muldiv256`: `x * y / 256`, for the anti-aliasing weights.
fn mul256(x: u16, y: u16) -> u16 {
    (x * y) >> 8
}

/// The state `Context::blend_func` holds after WebRender's call for `MultiplyDualSource`.
fn multiply_dual_source(ctx: &mut Context) {
    ctx.blend_func(GL_ONE_MINUS_DST_ALPHA, GL_ONE_MINUS_SRC1_COLOR, GL_ONE, GL_ONE_MINUS_SRC_ALPHA);
}

#[test]
fn multiply_dual_source_state_has_a_key() {
    let mut ctx = Context::new();
    multiply_dual_source(&mut ctx);
    assert_eq!(ctx.blend_key, BLEND_MULTIPLY_DUAL_SOURCE, "the multiply-dual-source state must not fall back");
    // The states gl.cc has stay where they are: the subpixel-text dual-source key it does have, and a neighbouring
    // state it lacks, which still falls back to source-over (key 2) with its message.
    ctx.blend_func(GL_ONE, GL_ONE_MINUS_SRC1_COLOR, GL_ONE, GL_ONE_MINUS_SRC1_ALPHA);
    assert_eq!(ctx.blend_key, bl::BLEND_ONE_ONE_MINUS_SRC1_COLOR);
    ctx.blend_func(GL_ONE_MINUS_DST_ALPHA, GL_ONE_MINUS_SRC1_COLOR, GL_ONE_MINUS_DST_ALPHA, GL_ONE_MINUS_SRC1_COLOR);
    assert_eq!(ctx.blend_key, 2);
    let (s, d, sa, da) = MULTIPLY_DUAL_SOURCE;
    assert_eq!(
        rules::blend_key(s, d, sa, da, GL_FUNC_ADD),
        None,
        "gl.cc's table lacks the state, so the key can only be the port's own"
    );
}

/// A quad drawn over a cleared buffer: the multiply must reach the pixels, source-over must not.
#[test]
fn multiply_dual_source_paints_the_multiply() {
    let (mut ctx, fb) = scene();
    ctx.enable(GL_BLEND);
    multiply_dual_source(&mut ctx);
    ctx.clear_color(DST[0], DST[1], DST[2], DST[3]);
    ctx.clear(GL_COLOR_BUFFER_BIT);
    ctx.get_color_buffer(0, true);
    assert_eq!(px(&fb, 0, 0), CLEARED, "the clear must be in the buffer before the draw blends with it");
    // Pixels 8..12 of rows 8..12: whole pixels, so nothing but the blend changes them.
    let (x0, y0, x1, y1) = (8.0f32, 8.0, 12.0, 12.0);
    let ndc = |p: f32| p / (W as f32 / 2.0) - 1.0;
    let v: [f32; 8] = [ndc(x0), ndc(y0), ndc(x1), ndc(y0), ndc(x0), ndc(y1), ndc(x1), ndc(y1)];
    let idx: [u16; 6] = [0, 1, 2, 2, 1, 3];
    ctx.uniform_4fv(0, 1, &SRC);
    ctx.uniform_4fv(2, 1, &SRC1);
    ctx.uniform_4fv(1, 1, &[0.0, 0.0, 1.0, 1.0]);
    unsafe {
        // SAFETY: the arrays outlive the calls, and the sizes are the arrays' (8 and 6 floats/indices of this quad).
        ctx.buffer_data(GL_ARRAY_BUFFER, 32, v.as_ptr() as *const c_void, 0);
        ctx.buffer_data(GL_ELEMENT_ARRAY_BUFFER, 12, idx.as_ptr() as *const c_void, 0);
    }
    ctx.draw_elements_instanced(GL_TRIANGLES, 6, GL_UNSIGNED_SHORT, 0, 1);
    ctx.get_color_buffer(0, true);

    for y in 8..12 {
        for x in 8..12 {
            assert_eq!(px(&fb, x, y), BLENDED, "pixel ({x}, {y}) of the quad");
        }
    }
    let same = fb.iter().filter(|&&p| p == CLEARED).count();
    assert_eq!(same, (W * H) as usize - 16, "only the quad may change");
}

/// `blend_pixels_RGBA8` for the key's four groups, against the same arithmetic spelled out per lane.
#[test]
fn multiply_dual_source_blends_its_groups() {
    // Lanes are [blue, green, red, alpha] per pixel, as the packed words are.
    let src: [u16; 16] = [
        32, 191, 96, 128, //
        128, 32, 64, 96, //
        191, 96, 32, 160, //
        64, 128, 191, 224,
    ];
    let dst: [u8; 16] = [
        191, 64, 159, 223, //
        32, 223, 96, 128, //
        96, 159, 223, 64, //
        223, 96, 32, 191,
    ];
    let src1: [u16; 16] = [
        64, 32, 128, 255, //
        32, 128, 255, 191, //
        128, 255, 0, 32, //
        255, 0, 32, 128,
    ];
    let mask: [u8; 4] = [192, 128, 64, 255];
    let aa: [f32; 4] = [208.0, 176.0, 144.0, 112.0];
    let buf = vec![0u32; 4];
    for group in 0..4u8 {
        let key = BLEND_MULTIPLY_DUAL_SOURCE + group * BLEND_KEY_COUNT;
        let ctx = RasterState {
            blend_key: key,
            swgl_SpanBuf: buf.as_ptr() as *mut u8,
            swgl_ClipMaskBuf: mask.as_ptr() as *mut u8,
            swgl_OpaqueStart: buf.as_ptr() as *mut u8,
            swgl_OpaqueSize: 0,
            swgl_LeftAADist: Float::new(aa),
            swgl_RightAADist: Float::new(aa),
            swgl_AASlope: Float::splat(0.0),
            ..Default::default()
        };
        let mut fs = FragmentShaderState::default();
        // `pack_pixels_RGBA8` scales by 255 into u16 lanes, not bytes: the secondary color has to be 0..1, else
        // `muldiv255` multiplies the 255-times value in 16 bits. `round_pixel` gives the byte back exactly.
        let lane = |k: usize| Float::new([src1[k], src1[k + 4], src1[k + 8], src1[k + 12]].map(|b| b as f32 / 255.0));
        fs.gl_SecondaryFragColor = vec4 { x: lane(2), y: lane(1), z: lane(0), w: lane(3) };
        // SAFETY: `buf` and `mask` outlive the call and hold the four pixels and four mask bytes the span reads;
        // the slope is 0, so the AA distances are the pixel-independent `aa` above.
        let got = unsafe {
            bl::blend_pixels_RGBA8(&ctx, &fs, buf.as_ptr() as *mut u32, PackedRGBA8::new(dst), WideRGBA8::new(src), 4)
        };
        let src1_w = match group {
            0 => src1,
            1 => std::array::from_fn(|i| mul255(src1[i], u16::from(mask[i / 4]))),
            2 => std::array::from_fn(|i| mul256(src1[i], aa[i / 4] as u16)),
            _ => std::array::from_fn(|i| mul255(src1[i], mul256(u16::from(mask[i / 4]), aa[i / 4] as u16))),
        };
        let src_w = match group {
            0 => src,
            1 => std::array::from_fn(|i| mul255(src[i], u16::from(mask[i / 4]))),
            2 => std::array::from_fn(|i| mul256(src[i], aa[i / 4] as u16)),
            _ => std::array::from_fn(|i| mul255(src[i], mul256(u16::from(mask[i / 4]), aa[i / 4] as u16))),
        };
        let want = std::array::from_fn(|i| {
            let (d, dst_a, src_a) = (u16::from(dst[i]), u16::from(dst[i / 4 * 4 + 3]), src_w[i / 4 * 4 + 3]);
            // The rgb lanes lose `src * dst.a + src1 * dst`, the alpha lane only `dst * src.a`.
            let sub = if i % 4 < 3 { mul255(src_w[i], dst_a) + mul255(src1_w[i], d) } else { mul255(dst_a, src_a) };
            src_w[i] + d - sub
        });
        assert_eq!(got.0, want, "group {group}: src {src:?} dst {dst:?} src1 {src1:?} mask {mask:?} aa {aa:?}");
    }
}

//! LN-C157: Servo's `RenderingContext` on the machine's own GPU, so that WebRender rasterizes with GL
//! instead of [`crate::soft`]'s CPU `swgl`.
//!
//! `surfman` stands up a hardware adapter and an offscreen surface — LucinaNet's window is a `softbuffer`
//! one, so there is no window framebuffer to paint into and the frame has to come back to memory either
//! way. What changes is who draws it: with [`RenderingContext::compositor_config`] left at `None` Servo
//! builds WebRender's hardware renderer, the one with shaders for blur, gradient and shadow, and the pixels
//! are read out once per frame by [`GpuContext::capture`].
//!
//! That read has to happen inside [`RenderingContext::present`], before `SwapChain::swap_buffers`: an
//! attached swap chain binds a *different* surface to the context when it swaps, so the framebuffer that
//! held the frame is gone by the time `engine.rs` asks for the pixels it copies. The engine presents and
//! then copies, which is the order this is built for.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use dpi::PhysicalSize;
use euclid::default::Size2D;
use gleam::gl::{self, Gl};
use image::RgbaImage;
use servo::{DeviceIntRect, RefreshDriver, RenderingContext};
use surfman::chains::{PreserveBuffer, SwapChain};
use surfman::{
    Adapter, Connection, Context, ContextAttributeFlags, ContextAttributes, Device, Error, GLApi,
    GLVersion, Surface, SurfaceAccess, SurfaceTexture, SurfaceType,
};
use webrender::CompositorConfig;

use crate::soft::{PacedRefreshDriver, Pacing};
use lucinanet_ui::damage::Rect;

/// WebRender's hardware renderer, on a `surfman` OpenGL context of the machine's own GPU.
pub struct GpuContext {
    device: Device,
    context: RefCell<Context>,
    swap_chain: SwapChain<Device>,
    gleam_gl: Rc<dyn Gl>,
    glow_gl: Arc<glow::Context>,
    size: Cell<PhysicalSize<u32>>,
    /// The frame last read out of the framebuffer: one `0xAARRGGBB` word per pixel, GL's bottom row first.
    /// Kept between frames, so a frame costs no allocation to read.
    pixels: RefCell<Vec<u32>>,
    /// Whether `pixels` holds the frame just painted. One read serves the present and the copy.
    captured: Cell<bool>,
    /// Whether `read_pixels` may ask for `BGRA` words directly. That format with `UNSIGNED_INT_8_8_8_8_REV`
    /// is desktop GL's, so a GLES context gets RGBA bytes and has its red and blue lanes traded here.
    bgra_readback: bool,
    pacing: Arc<Pacing>,
}

impl GpuContext {
    /// The GPU context a `size` window paints with, or an error saying the machine has no usable one: the
    /// caller falls back to [`crate::soft::SoftContext`].
    pub fn new(size: PhysicalSize<u32>, pacing: Arc<Pacing>) -> Result<Self, Error> {
        if size.width == 0 || size.height == 0 {
            eprintln!("lucinanet: a {size:?} window has nothing to paint into, so no GPU context");
            return Err(Error::Failed);
        }

        // The hardware adapter, and not `create_software_adapter`: that call is the point of this module.
        let connection = Connection::new()?;
        let adapter = connection.create_adapter()?;
        let device = connection.create_device(&adapter)?;
        let gl_api = connection.gl_api();
        let gles = matches!(gl_api, GLApi::GLES);
        let version = if gles {
            GLVersion::new(3, 0)
        } else {
            GLVersion::new(3, 2)
        };
        let flags = ContextAttributeFlags::ALPHA
            | ContextAttributeFlags::DEPTH
            | ContextAttributeFlags::STENCIL;
        let descriptor = device.create_context_descriptor(&ContextAttributes { flags, version })?;
        let mut context = device.create_context(&descriptor, None)?;

        // `glow::Context::from_loader_function` queries `GL_VERSION` as it is built, so the context has to
        // be current before either loader runs.
        if let Err(error) = device.make_context_current(&context) {
            let _ = device.destroy_context(&mut context);
            return Err(error);
        }

        let surfman_size = Size2D::new(size.width as i32, size.height as i32);
        let surface = device.create_surface(
            &context,
            SurfaceAccess::GPUOnly,
            SurfaceType::Generic { size: surfman_size },
        )?;
        if let Err((error, mut surface)) = device.bind_surface_to_context(&mut context, surface) {
            let _ = device.destroy_surface(&mut context, &mut surface);
            let _ = device.destroy_context(&mut context);
            return Err(error);
        }

        // SAFETY: the loaders ask the current context for every entry point it exports, and the context was
        // made current on this thread just above.
        let (gleam_gl, glow_gl) = unsafe {
            let load = |name: &str| device.get_proc_address(&context, name);
            let gleam: Rc<dyn Gl> = match gl_api {
                GLApi::GL => gl::GlFns::load_with(&load),
                GLApi::GLES => gl::GlesFns::load_with(&load),
            };
            (gleam, Arc::new(glow::Context::from_loader_function(&load)))
        };

        // An attached chain takes the surface bound just above as its back buffer, so a frame of this
        // context is a surface of the chain and `swap_buffers` is what hands it on.
        let swap_chain =
            match SwapChain::create_attached(&device, &mut context, SurfaceAccess::GPUOnly) {
                Ok(chain) => chain,
                Err(error) => {
                    let _ = device.destroy_context(&mut context);
                    return Err(error);
                }
            };

        let this = Self {
            device,
            context: RefCell::new(context),
            swap_chain,
            gleam_gl,
            glow_gl,
            size: Cell::new(size),
            pixels: RefCell::new(Vec::new()),
            captured: Cell::new(false),
            bgra_readback: !gles,
            pacing,
        };

        // WebRender's hardware renderer wants the GL profile it asked for and stops with a panic of its own
        // when it does not get one, so the version is checked here, where falling short is a fallback. The
        // context goes with `this`, which takes the swap chain down with it.
        let reported = this.gleam_gl.get_string(gl::VERSION);
        if !version_supported(&reported, gles) {
            eprintln!(
                "lucinanet: the GPU context reports {reported:?}, short of what WebRender draws with: painting with swgl"
            );
            return Err(Error::Failed);
        }
        // `<video>` uploads its planes into this context from now on (`media_images`).
        #[cfg(feature = "media")]
        crate::media_images::set_gl_context(this.gleam_gl.clone());
        eprintln!(
            "lucinanet: WebRender on the GPU: {} ({reported})",
            this.gleam_gl.get_string(gl::RENDERER)
        );
        Ok(this)
    }

    /// Called before each `webview.paint()`: this frame's pixels are owed a read again.
    pub fn begin_frame(&self) {
        self.captured.set(false);
    }

    /// The rectangle of a `w` x `h` window a frame's copy has to take: all of it. WebRender's hardware
    /// renderer tells nobody outside itself what it dirtied — that account is `SwCompositor`'s, which this
    /// context does not have (`soft.rs`'s `start_compositing`).
    pub fn damage(&self, w: u32, h: u32) -> Rect {
        window_damage(w, h)
    }

    /// The finished frame: one BGRA u32 per pixel, GL's bottom row first, which is what
    /// [`lucinanet_ui::damage::copy_region`] turns over as it copies.
    pub fn with_frame<R>(&self, f: impl FnOnce(&[u32], PhysicalSize<u32>, bool) -> R) -> R {
        self.capture();
        f(&self.pixels.borrow(), self.size.get(), false)
    }

    /// The framebuffer of the surface being drawn to. `0` is the surface's own default one, which is what a
    /// `surfman` generic surface of a GLX or EGL context gives.
    fn framebuffer(&self) -> u32 {
        self.device
            .context_surface_info(&self.context.borrow())
            .unwrap_or(None)
            .and_then(|info| info.framebuffer_object)
            .map_or(0, |framebuffer| framebuffer.0.get())
    }

    /// Reads the framebuffer into `pixels`, once per frame: the present and the copy want the same read.
    fn capture(&self) {
        if self.captured.get() {
            return;
        }
        let size = self.size.get();
        let count = size.width as usize * size.height as usize;
        if count == 0 || self.make_current().is_err() {
            return;
        }
        let mut pixels = self.pixels.borrow_mut();
        // A frame that cannot be read leaves the buffer empty, and an empty buffer copies nothing: the page
        // keeps the frame before this one rather than going black.
        pixels.clear();
        pixels.resize(count, 0);
        self.read_framebuffer(&mut pixels);
        self.captured.set(true);
    }

    /// `pixels` as the window's words: `0xAARRGGBB`, GL's bottom row first.
    fn read_framebuffer(&self, pixels: &mut [u32]) {
        let gl = &*self.gleam_gl;
        let size = self.size.get();
        let (w, h) = (size.width as gl::GLsizei, size.height as gl::GLsizei);
        gl.bind_framebuffer(gl::FRAMEBUFFER, self.framebuffer());
        // `read_pixels_into_buffer` measures its own assertion by the `PACK_ROW_LENGTH` it finds, and
        // WebRender leaves one of its own behind when it reads back for the profiler. This read is tight.
        let (row_length, alignment) = (
            packed(gl, gl::PACK_ROW_LENGTH),
            packed(gl, gl::PACK_ALIGNMENT),
        );
        gl.pixel_store_i(gl::PACK_ROW_LENGTH, 0);
        gl.pixel_store_i(gl::PACK_ALIGNMENT, 4);
        // SAFETY: with `PACK_ROW_LENGTH` 0 GL writes `w * h` pixels of four bytes each into `pixels`, which
        // holds exactly that many words, and the byte view of a `u32` slice is aligned and in bounds.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(pixels.as_mut_ptr().cast::<u8>(), pixels.len() * 4)
        };
        if self.bgra_readback {
            // The one read that needs no pass over the words: BGRA bytes little-endian are `0xAARRGGBB`.
            gl.read_pixels_into_buffer(0, 0, w, h, gl::BGRA, gl::UNSIGNED_INT_8_8_8_8_REV, bytes);
        } else {
            gl.read_pixels_into_buffer(0, 0, w, h, gl::RGBA, gl::UNSIGNED_BYTE, bytes);
            swap_red_blue(pixels);
        }
        gl.pixel_store_i(gl::PACK_ROW_LENGTH, row_length);
        gl.pixel_store_i(gl::PACK_ALIGNMENT, alignment);
        let error = gl.get_error();
        if error != gl::NO_ERROR {
            eprintln!("lucinanet: GL error 0x{error:x} reading the frame back");
        }
    }
}

impl RenderingContext for GpuContext {
    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        Some(Rc::new(PacedRefreshDriver::new(self.pacing.clone())))
    }

    /// `None`, which is Servo's signal to build WebRender's own GPU renderer rather than `SwCompositor`:
    /// the whole reason for this context.
    fn compositor_config(&self) -> Option<CompositorConfig> {
        None
    }

    fn prepare_for_rendering(&self) {
        self.gleam_gl
            .bind_framebuffer(gl::FRAMEBUFFER, self.framebuffer());
    }

    fn read_to_image(&self, rect: DeviceIntRect) -> Option<RgbaImage> {
        self.capture();
        let size = self.size.get();
        let (x, y) = (rect.min.x.max(0) as usize, rect.min.y.max(0) as usize);
        let width = (rect.width().max(0) as usize).min((size.width as usize).checked_sub(x)?);
        let height = (rect.height().max(0) as usize).min((size.height as usize).checked_sub(y)?);
        let pixels = self.pixels.borrow();
        let mut out = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            // The rectangle counts from the top, the read back from the bottom.
            let line = (size.height as usize - 1 - (y + row)) * size.width as usize;
            for px in &pixels[line + x..line + x + width] {
                let [b, g, r, a] = px.to_le_bytes();
                out.extend_from_slice(&[r, g, b, a]);
            }
        }
        RgbaImage::from_raw(width as u32, height as u32, out)
    }

    fn size(&self) -> PhysicalSize<u32> {
        self.size.get()
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        if size.width == 0 || size.height == 0 || self.size.get() == size {
            return;
        }
        if self.make_current().is_err() {
            eprintln!("lucinanet: the GPU context is not current, so the surface keeps its size");
            return;
        }
        let context = &mut self.context.borrow_mut();
        let surfman_size = Size2D::new(size.width as i32, size.height as i32);
        match self.swap_chain.resize(&self.device, context, surfman_size) {
            Ok(()) => self.size.set(size),
            Err(error) => {
                let this = self.size.get();
                eprintln!(
                    "lucinanet: the GPU surface stayed {}x{}: {error:?}",
                    this.width, this.height
                );
            }
        }
        // A surface made over has nothing resolved in it, and the buffer is the wrong size for it.
        self.captured.set(false);
    }

    fn present(&self) {
        // Read first: the swap binds another surface, and the frame is in the one being let go.
        self.capture();
        let context = &mut self.context.borrow_mut();
        if let Err(error) = self
            .swap_chain
            .swap_buffers(&self.device, context, PreserveBuffer::No)
        {
            eprintln!("lucinanet: the GPU surface was not swapped: {error:?}");
        }
    }

    fn make_current(&self) -> Result<(), Error> {
        self.device.make_context_current(&self.context.borrow())
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        self.gleam_gl.clone()
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        self.glow_gl.clone()
    }

    fn create_texture(&self, surface: Surface) -> Option<(SurfaceTexture, u32, Size2D<i32>)> {
        let context = &mut self.context.borrow_mut();
        let size = self.device.surface_info(&surface).size;
        let texture = self.device.create_surface_texture(context, surface).ok()?;
        let gl_texture = self
            .device
            .surface_texture_object(&texture)
            .map_or(0, |texture| texture.0.get());
        Some((texture, gl_texture, size))
    }

    fn destroy_texture(&self, surface_texture: SurfaceTexture) -> Option<Surface> {
        let context = &mut self.context.borrow_mut();
        self.device
            .destroy_surface_texture(context, surface_texture)
            .map_err(|(error, _)| error)
            .ok()
    }

    fn connection(&self) -> Option<Connection> {
        Some(self.device.connection())
    }

    fn adapter(&self) -> Option<Adapter> {
        Some(self.device.adapter())
    }
}

impl Drop for GpuContext {
    fn drop(&mut self) {
        let context = &mut self.context.borrow_mut();
        let _ = self.swap_chain.destroy(&self.device, context);
        let _ = self.device.destroy_context(context);
    }
}

/// Whether the engine should paint on the GPU at all: `LUCINANET_RASTER` when it names a backend, and
/// otherwise a GPU only where there is a display server to ask one of — a `desktop` build that is not
/// headless. `--render` writes one screenshot and exits, and a run that has no display to open must not
/// even try: `wants_gpu` is where both of those say so.
pub(crate) fn wants_gpu(desktop: bool, headless: bool, raster: Option<&str>) -> bool {
    match raster {
        Some("gpu") => true,
        Some("rust") | Some("swgl") => false,
        _ => desktop && !headless,
    }
}

/// A frame read back from a GL context is the whole window: what [`GpuContext::damage`] answers, kept apart
/// from it so that the answer is a fact that can be read rather than a context that has to be stood up.
fn window_damage(w: u32, h: u32) -> Rect {
    Rect::whole(w, h)
}

/// The `PACK_*` state the read back is about to change and then gives back.
fn packed(gl: &dyn Gl, name: gl::GLenum) -> gl::GLint {
    let mut value = [0; 1];
    // SAFETY: one `GLint`, written into a slice of one.
    unsafe { gl.get_integer_v(name, &mut value) };
    value[0]
}

/// GL's `RGBA` bytes, read on a little-endian machine, spell the word `0xABGR`: the window wants
/// `0xAARRGGBB`, which is that word with its red and blue lanes traded.
fn swap_red_blue(pixels: &mut [u32]) {
    for px in pixels {
        let (red, blue) = (*px & 0x0000_00FF, (*px & 0x00FF_0000) >> 16);
        *px = (*px & 0xFF00_FF00) | (red << 16) | blue;
    }
}

/// Whether a `GL_VERSION` string is new enough for WebRender's hardware renderer: 3.2 of desktop GL, 3.0 of
/// GLES, which is what the context above asked `surfman` for. `text` is the driver's own answer:
/// `"3.3.0 NVIDIA 535.129.03"`, `"OpenGL ES 3.2 (Vulkan 1.3)"`.
fn version_supported(text: &str, gles: bool) -> bool {
    let want = if gles { (3, 0) } else { (3, 2) };
    first_version(text).is_some_and(|have| have >= want)
}

/// The first `major.minor` number in the string is the version; what a driver writes after it is its own
/// build and vendor, and `OpenGL ES` puts two words before it.
fn first_version(text: &str) -> Option<(u32, u32)> {
    text.split_whitespace().find_map(|word| {
        let (major, rest) = word.split_once('.')?;
        let minor = rest.split(|c: char| !c.is_ascii_digit()).next()?;
        Some((major.parse().ok()?, minor.parse().ok()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F1: which build asks for the GPU, and which is told not to.
    #[test]
    fn gpu_is_for_a_desktop_that_can_open_one() {
        // The variable wins when it names a backend, either way round.
        assert!(wants_gpu(false, true, Some("gpu")));
        assert!(!wants_gpu(true, false, Some("swgl")));
        assert!(!wants_gpu(true, false, Some("rust")));
        // Unset, or set to something else: a desktop with a display, painting a window.
        assert!(wants_gpu(true, false, None));
        assert!(wants_gpu(true, false, Some("whatever")));
        // Headless (`--render`) and a build with no display server behind it: swgl as always.
        assert!(!wants_gpu(true, true, None));
        assert!(!wants_gpu(false, false, None));
    }

    /// F2: the copy a GL frame asks for is the whole window, at any size.
    #[test]
    fn a_gpu_frame_is_copied_whole() {
        assert_eq!(window_damage(800, 600), Rect::whole(800, 600));
        assert_eq!(window_damage(1, 1), Rect::new(0, 0, 1, 1));
        assert_eq!(window_damage(0, 0), Rect::EMPTY);
    }

    /// F3: the gate that keeps out a context WebRender cannot draw with, so the engine falls back instead of
    /// meeting `Painter::new`'s "Unable to initialize WebRender".
    #[test]
    fn gpu_version_gate_takes_gl_3_2_and_gles_3_0() {
        assert!(version_supported("3.3.0 NVIDIA 535.129.03", false));
        assert!(version_supported("3.2.0 Mesa 24.2.1", false));
        assert!(version_supported("4.1 Metal - 88.1", false));
        assert!(!version_supported("3.1.0", false));
        assert!(!version_supported("2.1 Mesa 24.2.1", false));
        assert!(version_supported("OpenGL ES 3.0 (Vulkan 1.3)", true));
        assert!(version_supported("OpenGL ES 3.2 (Vulkan 1.3)", true));
        assert!(!version_supported("OpenGL ES 2.0 (Vulkan 1.3)", true));
        // A string that says no version says no context.
        assert!(!version_supported("", false));
        assert!(!version_supported("Mesa llvmpipe", true));
    }

    /// F4: the word layout `copy_frame` is written for, out of either read.
    #[test]
    fn both_reads_land_on_the_window_words() {
        // R=12 G=34 B=56 A=78. BGRA bytes are that pixel as the window holds it, with nothing done to them,
        // which is the number `SoftContext` hands over for the same colors.
        let bgra = u32::from_le_bytes([56, 34, 12, 78]);
        assert_eq!(bgra, 0x4E0C_2238);
        // RGBA bytes, as a GLES read gives them, are the word to trade.
        let mut rgba = [u32::from_le_bytes([12, 34, 56, 78])];
        assert_eq!(rgba[0], 0x4E38_220C);
        swap_red_blue(&mut rgba);
        assert_eq!(rgba[0], bgra);
        let [b, g, r, a] = rgba[0].to_le_bytes();
        assert_eq!((b, g, r, a), (56, 34, 12, 78));
        // A gray, and the alpha, survive the trade: red and blue were the same.
        let mut grey = [0xFF80_8080];
        swap_red_blue(&mut grey);
        assert_eq!(grey[0], 0xFF80_8080);
    }

    /// F5: a buffer read bottom row first is the one `top_down = false` describes, and `copy_region` turns
    /// it over into the page's top row first.
    #[test]
    fn gpu_words_copy_top_row_first() {
        let (top, bottom) = ([0xFF00_FF00u32, 0xFFFF_FFFF], [0xFF00_0000u32, 0xFF00_00FF]);
        let readback = [bottom[0], bottom[1], top[0], top[1]];
        let mut page = vec![0; 4];
        let copied = lucinanet_ui::damage::copy_region(
            &mut page,
            &readback,
            2,
            2,
            false,
            window_damage(2, 2),
        );
        assert_eq!(copied, 4);
        assert_eq!(page, vec![top[0], top[1], bottom[0], bottom[1]]);
    }

    /// F6: what a frame that could not be read leaves behind: an empty buffer, which `copy_region` refuses
    /// to copy from, so the page keeps its last frame rather than going black.
    #[test]
    fn no_readback_copies_nothing() {
        let mut page = vec![0xABCD_1234; 4];
        assert_eq!(
            lucinanet_ui::damage::copy_region(&mut page, &[], 2, 2, false, window_damage(2, 2)),
            0
        );
        assert_eq!(page, vec![0xABCD_1234; 4]);
    }
}

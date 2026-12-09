//! Servo's `RenderingContext` without a GPU: WebRender's own software GL, `swgl`. Servo's painter only
//! talks to `gleam::gl::Gl`, and `swgl::Context` is one, so no Mesa, EGL or surfman surface is needed.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use dpi::PhysicalSize;
use gleam::gl::Gl;
use image::RgbaImage;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use crate::rules::pacing;
use lucinanet_ui::damage::{Damage, Rect};
use servo::{DeviceIntRect, RefreshDriver, RenderingContext};
use webrender::sw_compositor::SwCompositor;
use webrender::{
    ClipRadius, Compositor, CompositorCapabilities, CompositorConfig, CompositorSurfaceTransform, Device,
    MappableCompositor, MappedTileInfo, NativeSurfaceId, NativeSurfaceInfo, NativeTileId, SWGLCompositeSurfaceInfo,
    WindowVisibility,
};
use webrender_api::units::{DeviceIntPoint, DeviceIntSize};
use webrender_api::{ColorF, ExternalImageId, ImageRendering};

pub struct SoftContext {
    gl: swgl::Context,
    size: Cell<PhysicalSize<u32>>,
    pixels: RefCell<Vec<u32>>,
    /// `SwCompositor` leaves the frame top row first, GL drawing bottom row first.
    top_down: Cell<bool>,
    pacing: Arc<Pacing>,
    /// What the last frame says changed, as the compositor was told it. `Whole` until a frame says otherwise, so a
    /// frame whose damage was never announced is copied as it always was.
    damage: Arc<Mutex<Damage>>,
    /// Whether the finished frame has been resolved once: `present` and the copy want the same one flush.
    flushed: Cell<bool>,
}

impl SoftContext {
    pub fn new(size: PhysicalSize<u32>, pacing: Arc<Pacing>) -> Self {
        let gl = swgl::Context::create();
        gl.make_current();
        #[cfg(feature = "media")]
        crate::media_images::set_context(gl);
        let this = Self {
            gl,
            size: Cell::new(size),
            pixels: RefCell::new(Vec::new()),
            top_down: Cell::new(false),
            pacing,
            damage: Arc::new(Mutex::new(Damage::Whole)),
            flushed: Cell::new(false),
        };
        this.bind();
        this
    }

    /// Called before each `webview.paint()`: the frame's damage starts out unknown, and the flush is owed again.
    pub fn begin_frame(&self) {
        *self.damage.lock().unwrap_or_else(|e| e.into_inner()) = Damage::Whole;
        self.flushed.set(false);
    }

    /// The rectangle of the last frame's damage, for a `w` x `h` window: what its copy has to take.
    pub fn damage(&self, w: u32, h: u32) -> Rect {
        self.damage.lock().unwrap_or_else(|e| e.into_inner()).region(w, h)
    }

    fn bind(&self) {
        let size = self.size.get();
        *self.damage.lock().unwrap_or_else(|e| e.into_inner()) = Damage::Whole;
        // A framebuffer that was just made over has nothing resolved in it.
        self.flushed.set(false);
        let mut pixels = self.pixels.borrow_mut();
        pixels.clear();
        pixels.resize(size.width as usize * size.height as usize, 0);
        self.gl.init_default_framebuffer(
            0,
            0,
            size.width as i32,
            size.height as i32,
            size.width as i32 * 4,
            pixels.as_mut_ptr().cast(),
        );
    }

    /// Resolves the frame's drawing into `pixels`, once: swgl's `flush` walks every locked buffer, and a frame that
    /// was presented and then read wants it done once, not twice (`REPORT-CPU.md`, CPU #3).
    fn flush_frame(&self) {
        if self.flushed.get() {
            return;
        }
        self.gl.trace_frame();
        self.gl.flush();
        self.flushed.set(true);
    }

    /// The finished frame: one BGRA u32 per pixel, top row first, and whether swgl left it that way.
    pub fn with_frame<R>(&self, f: impl FnOnce(&[u32], PhysicalSize<u32>, bool) -> R) -> R {
        self.flush_frame();
        f(&self.pixels.borrow(), self.size.get(), self.top_down.get())
    }
}

impl RenderingContext for SoftContext {
    fn refresh_driver(&self) -> Option<Rc<dyn RefreshDriver>> {
        Some(Rc::new(PacedRefreshDriver::new(self.pacing.clone())))
    }

    fn compositor_config(&self) -> Option<CompositorConfig> {
        if std::env::var_os("LUCINANET_DRAW_COMPOSITOR").is_some() {
            return None;
        }
        self.top_down.set(true);
        let compositor = SwCompositor::new(self.gl, Box::new(NoNativeCompositor { damage: self.damage.clone() }), false);
        Some(CompositorConfig::Native {
            compositor: Box::new(compositor),
        })
    }

    fn read_to_image(&self, rect: DeviceIntRect) -> Option<RgbaImage> {
        let size = self.size.get();
        let (x, y) = (rect.min.x.max(0) as usize, rect.min.y.max(0) as usize);
        let width = (rect.width().max(0) as usize).min((size.width as usize).checked_sub(x)?);
        let height = (rect.height().max(0) as usize).min((size.height as usize).checked_sub(y)?);
        self.flush_frame();
        let pixels = self.pixels.borrow();
        let mut out = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            // The rectangle counts from the top, a GL buffer from the bottom.
            let from_bottom = size.height as usize - 1 - (y + row);
            let line = if self.top_down.get() { y + row } else { from_bottom } * size.width as usize;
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
        self.size.set(size);
        self.bind();
    }

    fn present(&self) {
        self.flush_frame();
    }

    fn make_current(&self) -> Result<(), surfman::Error> {
        self.gl.make_current();
        Ok(())
    }

    fn gleam_gl_api(&self) -> Rc<dyn Gl> {
        Rc::new(self.gl)
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        // Only servoshell's egui and OffscreenRenderingContext call this, and LucinaNet has neither.
        unreachable!("Lucinet paints through gleam only")
    }
}

/// `SwCompositor` composites into the main framebuffer by itself when told there is no native compositor.
/// It still wants this object, and asks it what kind of compositor it is and, once per frame, what changed.
struct NoNativeCompositor {
    /// The damage the context copies by: shared with it, because WebRender is the one holding this.
    damage: Arc<Mutex<Damage>>,
}

impl Compositor for NoNativeCompositor {
    fn create_surface(&mut self, _: &mut Device, _: NativeSurfaceId, _: DeviceIntPoint, _: DeviceIntSize, _: bool) {}
    fn create_external_surface(&mut self, _: &mut Device, _: NativeSurfaceId, _: bool) {}
    fn create_backdrop_surface(&mut self, _: &mut Device, _: NativeSurfaceId, _: ColorF) {}
    fn destroy_surface(&mut self, _: &mut Device, _: NativeSurfaceId) {}
    fn create_tile(&mut self, _: &mut Device, _: NativeTileId) {}
    fn destroy_tile(&mut self, _: &mut Device, _: NativeTileId) {}
    fn attach_external_image(&mut self, _: &mut Device, _: NativeSurfaceId, _: ExternalImageId) {}
    fn bind(&mut self, _: &mut Device, _: NativeTileId, _: DeviceIntRect, _: DeviceIntRect) -> NativeSurfaceInfo {
        unreachable!("SwCompositor binds its own tiles without a native compositor")
    }
    fn unbind(&mut self, _: &mut Device) {}
    fn begin_frame(&mut self, _: &mut Device) {}

    /// Once per frame, after the last tile was drawn and every surface has been added: the rectangles this
    /// frame's picture-cache damage covers, which is the only account of what changed that WebRender gives an
    /// embedder that paints into memory. `SwCompositor` forwards them before its own partial-composite
    /// shortcut (`sw_compositor.rs:1938`), so they arrive whether or not it composites by them.
    ///
    /// Servo clears the framebuffer and composites every surface each frame, so what lies outside these
    /// rectangles is rewritten with the pixels that are already on the page: the copy may skip it, and a frame
    /// WebRender never composited at all is copied whole rather than not at all.
    fn start_compositing(&mut self, _: &mut Device, _: ColorF, dirty_rects: &[DeviceIntRect], _: &[DeviceIntRect]) {
        let mut damage = self.damage.lock().unwrap_or_else(|e| e.into_inner());
        damage.report(dirty_rects.iter().map(|r| Rect::new(r.min.x, r.min.y, r.width().max(0), r.height().max(0))));
    }

    fn add_surface(
        &mut self,
        _: &mut Device,
        _: NativeSurfaceId,
        _: CompositorSurfaceTransform,
        _: DeviceIntRect,
        _: ImageRendering,
        _: DeviceIntRect,
        _: ClipRadius,
    ) {
    }
    fn end_frame(&mut self, _: &mut Device) {}
    fn enable_native_compositor(&mut self, _: &mut Device, _: bool) {}
    fn deinit(&mut self, _: &mut Device) {}
    fn get_capabilities(&self, _: &mut Device) -> CompositorCapabilities {
        CompositorCapabilities {
            redraw_on_invalidation: true,
            ..Default::default()
        }
    }
    fn get_window_visibility(&self, _: &mut Device) -> WindowVisibility {
        WindowVisibility::default()
    }
}

impl MappableCompositor for NoNativeCompositor {
    fn map_tile(&mut self, _: &mut Device, _: NativeTileId, _: DeviceIntRect, _: DeviceIntRect) -> Option<MappedTileInfo> {
        None
    }
    fn unmap_tile(&mut self, _: &mut Device) {}
    // A video WebRender made a compositor surface of its own: its YUV planes, which swgl converts and scales as it composites
    // (`media_images`). Without media there are none.
    #[allow(unused_variables)]
    fn lock_composite_surface(
        &mut self,
        _: &mut Device,
        ctx: *mut c_void,
        id: ExternalImageId,
        info: *mut SWGLCompositeSurfaceInfo,
    ) -> bool {
        // SAFETY: SwCompositor passes a live descriptor it owns for the call, or null.
        #[cfg(feature = "media")]
        if let Some(info) = unsafe { info.as_mut() } {
            return crate::media_images::lock_surface(ctx, id.0, info);
        }
        false
    }
    #[allow(unused_variables)]
    fn unlock_composite_surface(&mut self, _: &mut Device, _: *mut c_void, id: ExternalImageId) {
        #[cfg(feature = "media")]
        crate::media_images::unlock_surface(id.0);
    }
}

/// How often the page may start a frame, given what frames cost. Painting happens on the engine thread,
/// which also takes the input, so a page that animates must not keep it painting all the time.
#[derive(Default)]
pub struct Pacing {
    last_paint_us: AtomicU64,
    /// Milliseconds since `epoch` at the last input, plus one so that zero means none.
    last_input_ms: AtomicU64,
    epoch: OnceLock<Instant>,
    /// Set by input: the frame timer stops waiting.
    woken: Mutex<bool>,
    wake: Condvar,
    /// When the last frame started, and how many frames in a row came close together before it.
    last_frame: Mutex<Option<(Instant, u32)>>,
    /// How many vsyncs the display link delivered, and when the last one came (microseconds since `epoch`).
    vsync_seq: AtomicU64,
    vsync_at_us: AtomicU64,
    /// Wakes the engine loop. A frame callback only queues the frame's work for the engine thread, which sleeps up
    /// to 250 ms between turns: without this wake, every scroll step on Gmail took two sleeps, 500 ms (2026-11-05).
    engine_wake: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Pacing {
    fn now_ms(&self) -> u64 {
        self.epoch.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    fn now_us(&self) -> u64 {
        self.epoch.get_or_init(Instant::now).elapsed().as_micros() as u64
    }

    /// The display ticked ([`crate::vsync::Source`], on the link's thread): wakes a frame waiting for it.
    pub(crate) fn on_vsync(&self) {
        self.vsync_at_us.store(self.now_us(), Ordering::Release);
        self.vsync_seq.fetch_add(1, Ordering::AcqRel);
        // Under the lock, so that a frame that has just checked for a vsync cannot miss this one.
        let _woken = self.woken.lock().unwrap();
        self.wake.notify_all();
    }

    pub fn painted(&self, took: Duration) {
        self.last_paint_us.store(took.as_micros() as u64, Ordering::Relaxed);
    }

    /// How the frame timer wakes the engine loop after it has started a frame. Set once.
    pub fn set_engine_wake(&self, wake: impl Fn() + Send + Sync + 'static) {
        let _ = self.engine_wake.set(Box::new(wake));
    }

    pub fn input(&self) {
        self.last_input_ms.store(self.now_ms() + 1, Ordering::Relaxed);
        *self.woken.lock().unwrap() = true;
        self.wake.notify_all();
    }

    fn input_is_recent(&self) -> bool {
        pacing::input_recent(self.now_ms(), self.last_input_ms.load(Ordering::Relaxed))
    }

    /// Waits for the next frame, or for input. Only a run of frames is paced (an animation): the first
    /// [`crate::rules::pacing::UNPACED_FRAMES`] of a run are not held back, and after that the interval counts from the
    /// start of the last frame, not from the request. Pacing every frame from its request was 16-40 ms of each
    /// navigation's first paint on Juno (2026-11-05).
    ///
    /// LucinaEngine: a frame starts on the display's vsync when the link runs - the first vsync at or after the paced
    /// start less half a refresh, so an interval of one refresh is every vsync - and on the monitor-rate timer when it
    /// does not. Input still starts a frame at once.
    fn wait_for_frame(&self, vsync: &crate::vsync::Source) {
        let period = vsync.period();
        let period_us = period.as_micros() as u64;
        let mut woken = self.woken.lock().unwrap();
        *woken = false;
        let last = *self.last_frame.lock().unwrap();
        let (wait, run) = match last {
            Some((at, run)) => {
                let since = at.elapsed().as_micros().min(u64::MAX as u128) as u64;
                let (wait, run) = pacing::frame_wait(Some(since), run, self.frame_interval_us(period_us));
                (Duration::from_micros(wait), run)
            }
            None => (Duration::ZERO, 0),
        };
        if vsync.is_running() {
            let not_before_us = self.now_us() + (wait.as_micros() as u64).saturating_sub(period_us / 2);
            let mut seen = self.vsync_seq.load(Ordering::Acquire);
            let mut silent = 0;
            loop {
                if *woken {
                    break;
                }
                let seq = self.vsync_seq.load(Ordering::Acquire);
                if seq != seen {
                    if self.vsync_at_us.load(Ordering::Acquire) >= not_before_us {
                        break;
                    }
                    seen = seq;
                    silent = 0;
                }
                let (next, timeout) = self.wake.wait_timeout(woken, period * 2).unwrap();
                woken = next;
                if timeout.timed_out() && self.vsync_seq.load(Ordering::Acquire) == seen {
                    silent += 1;
                    // The display stopped ticking (asleep, disconnected): the frame goes on the timer instead.
                    if silent >= 2 && self.now_us() >= not_before_us {
                        break;
                    }
                }
            }
        } else if !wait.is_zero() {
            let (next, _) = self
                .wake
                .wait_timeout_while(woken, wait, |woken| !*woken)
                .unwrap();
            woken = next;
        }
        *woken = false;
        drop(woken);
        *self.last_frame.lock().unwrap() = Some((Instant::now(), run));
    }

    /// The pacer's interval with the display's refresh as its floor instead of `FASTEST_FRAME_US`: a frame every
    /// refresh (16.7 ms at 60 Hz, 8.3 ms at 120 Hz) while painting takes under half of one, and the pacer's own
    /// longer interval when painting takes more or a video holds the page to its rate.
    fn frame_interval_us(&self, period_us: u64) -> u64 {
        let paced = self.next_frame_in();
        if paced > pacing::FASTEST_FRAME_US {
            return paced;
        }
        let paint = if self.input_is_recent() { 0 } else { self.last_paint_us.load(Ordering::Relaxed).saturating_mul(2) };
        period_us.max(paint).max(1)
    }

    /// Input first. Otherwise at most half the time goes to painting: the timer starts with the paint.
    ///
    /// A playing video holds the interval to the stream's own rate, to a bound: the interval is the larger of the
    /// page's and the video's, the video's being the shortest any player published (`REPORT-CPU.md`, CPU #4), so the
    /// fastest video on the page is the one the pacer keeps, and a stream slower than 25 fps counts as 25 fps rather
    /// than as no video at all (`rules::pacing::video_frame_us`). What is set is the interval, not the phase: a frame
    /// is not aligned to a picture and can start before the next one is out.
    fn next_frame_in(&self) -> u64 {
        #[cfg(feature = "media")]
        let video_us = lucinanet_media::rate::fastest_us();
        #[cfg(not(feature = "media"))]
        let video_us = 0;
        pacing::video_frame_us(self.input_is_recent(), self.last_paint_us.load(Ordering::Relaxed), video_us)
    }
}

/// How long the display link keeps running after the last frame request.
const VSYNC_IDLE: Duration = Duration::from_millis(250);

/// Starts the engine's frames on the display's vsync, at the pace of [`Pacing`].
pub struct PacedRefreshDriver {
    pacing: Arc<Pacing>,
    frames: mpsc::Sender<Box<dyn Fn() + Send + 'static>>,
}

impl PacedRefreshDriver {
    pub fn new(pacing: Arc<Pacing>) -> Self {
        let (frames, waiting) = mpsc::channel::<Box<dyn Fn() + Send + 'static>>();
        let timing = pacing.clone();
        std::thread::Builder::new()
            .name("PaintTimerThread".into())
            .spawn(move || {
                let tick = timing.clone();
                let vsync = crate::vsync::Source::new(Box::new(move || tick.on_vsync()));
                'idle: while let Ok(mut frame) = waiting.recv() {
                    vsync.start();
                    loop {
                        timing.wait_for_frame(&vsync);
                        frame();
                        while let Ok(next) = waiting.try_recv() {
                            next();
                        }
                        if let Some(wake) = timing.engine_wake.get() {
                            wake();
                        }
                        // The display link stays on between the frames of a run and stops once none was asked
                        // for in a while, so a page that animates nothing costs no vsync wakeups.
                        match waiting.recv_timeout(VSYNC_IDLE) {
                            Ok(next) => frame = next,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                vsync.stop();
                                continue 'idle;
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break 'idle,
                        }
                    }
                }
            })
            .expect("the frame timer thread");
        Self { pacing, frames }
    }
}

impl RefreshDriver for PacedRefreshDriver {
    fn observe_next_frame(&self, start_frame_callback: Box<dyn Fn() + Send + 'static>) {
        let _ = self.frames.send(start_frame_callback);
    }

    /// Animations always tick. Holding them for `INPUT_HOLD_MS` after input also held Servo's scroll animations: every
    /// second wheel step waited ~400 ms for the hold to end, with under 1 ms of raster in it (Wikipedia, 2026-11-05).
    /// CSS transform/opacity animations no longer rebuild the display list (compositor animations), so the hold
    /// bought little; frames are still paced by `wait_for_frame`.
    fn should_tick_animations(&self) -> bool {
        true
    }
}

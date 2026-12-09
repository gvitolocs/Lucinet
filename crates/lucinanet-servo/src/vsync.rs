//! The display's vsync, which starts the engine's frames (`soft.rs`'s frame timer): a `CVDisplayLink` on macOS, as
//! Chromium's `ExternalBeginFrameSourceMac` (`components/viz/service/frame_sinks/external_begin_frame_source_mac.cc`,
//! over `ui/display/mac/display_link_mac.cc`) and Firefox's `OSXVsyncSource` (`gfx/thebes/gfxPlatformMac.cpp`) take
//! it. Elsewhere there is no display link here yet and the frame timer runs at the monitor's refresh rate as winit
//! reports it ([`lucinanet_ui::display`]), Chromium's `DelayBasedBeginFrameSource` fallback.
//!
//! The link runs only while frames are wanted: the frame timer starts it with the first request and stops it once
//! none came for a while, as Chromium stops its `DisplayLinkMac` when the last `BeginFrameObserver` goes.

use std::cell::Cell;
use std::time::Duration;

/// Called on every vsync, on the display link's own thread.
pub type Tick = Box<dyn Fn() + Send + Sync + 'static>;

/// A 60 Hz refresh: the period when neither the display link nor winit gave one.
const DEFAULT_PERIOD: Duration = Duration::from_micros(16_667);

pub struct Source {
    #[cfg(target_os = "macos")]
    link: Option<mac::DisplayLink>,
    running: Cell<bool>,
}

impl Source {
    /// `LUCINANET_NO_DISPLAY_LINK=1` leaves the frame timer on the monitor-rate timer.
    pub fn new(tick: Tick) -> Self {
        #[cfg(target_os = "macos")]
        {
            let link = if std::env::var_os("LUCINANET_NO_DISPLAY_LINK").is_some() {
                None
            } else {
                mac::DisplayLink::new(tick)
            };
            Self { link, running: Cell::new(false) }
        }
        #[cfg(not(target_os = "macos"))]
        {
            drop(tick);
            Self { running: Cell::new(false) }
        }
    }

    pub fn start(&self) {
        if self.running.get() {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(link) = &self.link {
            self.running.set(link.start());
        }
    }

    pub fn stop(&self) {
        if !self.running.replace(false) {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(link) = &self.link {
            link.stop();
        }
    }

    /// Whether frames start on the display's own vsync now, rather than on the monitor-rate timer.
    pub fn is_running(&self) -> bool {
        self.running.get()
    }

    /// One refresh of the display: the link's measured period, else the monitor's rate, else 60 Hz.
    pub fn period(&self) -> Duration {
        #[cfg(target_os = "macos")]
        if let Some(period) = self.link.as_ref().and_then(|link| link.period()) {
            return period;
        }
        lucinanet_ui::display::refresh_period().unwrap_or(DEFAULT_PERIOD)
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::time::Duration;

    use super::Tick;

    type CVDisplayLinkRef = *mut c_void;
    type CVReturn = i32;
    type OutputCallback =
        unsafe extern "C" fn(CVDisplayLinkRef, *const c_void, *const c_void, u64, *mut u64, *mut c_void) -> CVReturn;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CVTime {
        time_value: i64,
        time_scale: i32,
        flags: i32,
    }
    const CV_TIME_IS_INDEFINITE: i32 = 1;

    #[link(name = "CoreVideo", kind = "framework")]
    unsafe extern "C" {
        fn CVDisplayLinkCreateWithActiveCGDisplays(link_out: *mut CVDisplayLinkRef) -> CVReturn;
        fn CVDisplayLinkSetOutputCallback(
            link: CVDisplayLinkRef,
            callback: Option<OutputCallback>,
            user_info: *mut c_void,
        ) -> CVReturn;
        fn CVDisplayLinkStart(link: CVDisplayLinkRef) -> CVReturn;
        fn CVDisplayLinkStop(link: CVDisplayLinkRef) -> CVReturn;
        fn CVDisplayLinkGetNominalOutputVideoRefreshPeriod(link: CVDisplayLinkRef) -> CVTime;
        fn CVDisplayLinkGetActualOutputVideoRefreshPeriod(link: CVDisplayLinkRef) -> f64;
        fn CVDisplayLinkRelease(link: CVDisplayLinkRef);
    }

    pub(super) struct DisplayLink {
        link: CVDisplayLinkRef,
        tick: *mut Tick,
    }

    unsafe extern "C" fn on_output(
        _: CVDisplayLinkRef,
        _: *const c_void,
        _: *const c_void,
        _: u64,
        _: *mut u64,
        user_info: *mut c_void,
    ) -> CVReturn {
        // SAFETY: `user_info` is the `Tick` that `DisplayLink::new` boxed; `Drop` stops and releases the link
        // before freeing it, so it outlives every callback.
        let tick = unsafe { &*(user_info as *const Tick) };
        tick();
        0
    }

    impl DisplayLink {
        pub(super) fn new(tick: Tick) -> Option<Self> {
            let mut link: CVDisplayLinkRef = std::ptr::null_mut();
            // SAFETY: CoreVideo calls on a link this function creates and owns.
            unsafe {
                if CVDisplayLinkCreateWithActiveCGDisplays(&mut link) != 0 || link.is_null() {
                    return None;
                }
                let tick = Box::into_raw(Box::new(tick));
                if CVDisplayLinkSetOutputCallback(link, Some(on_output), tick as *mut c_void) != 0 {
                    drop(Box::from_raw(tick));
                    CVDisplayLinkRelease(link);
                    return None;
                }
                Some(Self { link, tick })
            }
        }

        pub(super) fn start(&self) -> bool {
            // SAFETY: `self.link` is a live link.
            unsafe { CVDisplayLinkStart(self.link) == 0 }
        }

        pub(super) fn stop(&self) {
            // SAFETY: `self.link` is a live link.
            unsafe {
                CVDisplayLinkStop(self.link);
            }
        }

        /// The measured refresh period once the link runs, else the display's nominal one.
        pub(super) fn period(&self) -> Option<Duration> {
            // SAFETY: `self.link` is a live link.
            unsafe {
                let actual = CVDisplayLinkGetActualOutputVideoRefreshPeriod(self.link);
                if actual > 0.001 && actual < 0.1 {
                    return Some(Duration::from_secs_f64(actual));
                }
                let nominal = CVDisplayLinkGetNominalOutputVideoRefreshPeriod(self.link);
                if nominal.flags & CV_TIME_IS_INDEFINITE == 0 && nominal.time_scale > 0 && nominal.time_value > 0 {
                    return Some(Duration::from_secs_f64(nominal.time_value as f64 / nominal.time_scale as f64));
                }
                None
            }
        }
    }

    impl Drop for DisplayLink {
        fn drop(&mut self) {
            // SAFETY: the link is stopped before it is released, and the tick freed after both.
            unsafe {
                CVDisplayLinkStop(self.link);
                CVDisplayLinkRelease(self.link);
                drop(Box::from_raw(self.tick));
            }
        }
    }
}

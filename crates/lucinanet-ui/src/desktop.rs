//! LucinaNet on a Linux desktop: the same window as on Juno, its frame shown through softbuffer, and the
//! desktop's keys and pointer turned into the toolkit's input. `lucinanet --desktop [address]`; the window
//! opens at `LUCINANET_SIZE` (`WxH`, physical pixels) or 1600x1000 and is the desk's to resize after that -
//! by edge, by zoom or by Fullscreen - down to 480x320.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucina_app::app::Core;
use lucina_app::keys::{Mods, Press};
use lucina_app::ui::Input;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
#[cfg(not(target_os = "macos"))]
use winit::platform::scancode::PhysicalKeyExtScancode;
use winit::window::{Fullscreen, Icon, Window, WindowId};

use crate::browser::{Browser, Msg};
use crate::{News, Start, Url};

/// Linux key codes of the modifiers: the toolkit gets them as state, not as presses.
const MODIFIER_CODES: [u32; 9] = [29, 42, 54, 56, 58, 97, 100, 125, 126];

/// The Linux (evdev) key code of a physical key, which is what the toolkit reads on Juno. On Linux winit's scan code
/// is that code already.
#[cfg(not(target_os = "macos"))]
fn key_code(key: winit::keyboard::PhysicalKey) -> Option<u32> {
    key.to_scancode()
}

/// On macOS winit's scan codes are Apple's virtual key codes, so the key is mapped by its position (`KeyCode`) to the
/// evdev code of the same key on a US keyboard.
#[cfg(target_os = "macos")]
fn key_code(key: winit::keyboard::PhysicalKey) -> Option<u32> {
    use winit::keyboard::{KeyCode as K, PhysicalKey};
    let PhysicalKey::Code(key) = key else { return None };
    Some(match key {
        K::Escape => 1,
        K::Digit1 => 2,
        K::Digit2 => 3,
        K::Digit3 => 4,
        K::Digit4 => 5,
        K::Digit5 => 6,
        K::Digit6 => 7,
        K::Digit7 => 8,
        K::Digit8 => 9,
        K::Digit9 => 10,
        K::Digit0 => 11,
        K::Minus => 12,
        K::Equal => 13,
        K::Backspace => 14,
        K::Tab => 15,
        K::KeyQ => 16,
        K::KeyW => 17,
        K::KeyE => 18,
        K::KeyR => 19,
        K::KeyT => 20,
        K::KeyY => 21,
        K::KeyU => 22,
        K::KeyI => 23,
        K::KeyO => 24,
        K::KeyP => 25,
        K::BracketLeft => 26,
        K::BracketRight => 27,
        K::Enter => 28,
        K::ControlLeft => 29,
        K::KeyA => 30,
        K::KeyS => 31,
        K::KeyD => 32,
        K::KeyF => 33,
        K::KeyG => 34,
        K::KeyH => 35,
        K::KeyJ => 36,
        K::KeyK => 37,
        K::KeyL => 38,
        K::Semicolon => 39,
        K::Quote => 40,
        K::Backquote => 41,
        K::ShiftLeft => 42,
        K::Backslash => 43,
        K::KeyZ => 44,
        K::KeyX => 45,
        K::KeyC => 46,
        K::KeyV => 47,
        K::KeyB => 48,
        K::KeyN => 49,
        K::KeyM => 50,
        K::Comma => 51,
        K::Period => 52,
        K::Slash => 53,
        K::ShiftRight => 54,
        K::NumpadMultiply => 55,
        K::AltLeft => 56,
        K::Space => 57,
        K::CapsLock => 58,
        K::F1 => 59,
        K::F2 => 60,
        K::F3 => 61,
        K::F4 => 62,
        K::F5 => 63,
        K::F6 => 64,
        K::F7 => 65,
        K::F8 => 66,
        K::F9 => 67,
        K::F10 => 68,
        K::NumLock => 69,
        K::Numpad7 => 71,
        K::Numpad8 => 72,
        K::Numpad9 => 73,
        K::NumpadSubtract => 74,
        K::Numpad4 => 75,
        K::Numpad5 => 76,
        K::Numpad6 => 77,
        K::NumpadAdd => 78,
        K::Numpad1 => 79,
        K::Numpad2 => 80,
        K::Numpad3 => 81,
        K::Numpad0 => 82,
        K::NumpadDecimal => 83,
        K::IntlBackslash => 86,
        K::F11 => 87,
        K::F12 => 88,
        K::NumpadEnter => 96,
        K::ControlRight => 97,
        K::NumpadDivide => 98,
        K::AltRight => 100,
        K::Home => 102,
        K::ArrowUp => 103,
        K::PageUp => 104,
        K::ArrowLeft => 105,
        K::ArrowRight => 106,
        K::End => 107,
        K::ArrowDown => 108,
        K::PageDown => 109,
        K::Insert => 110,
        K::Delete | K::Fn => 111,
        K::SuperLeft => 125,
        K::SuperRight => 126,
        _ => return None,
    })
}

/// The toolkit's modifier flags for a window's press, from winit's state. A Mac's Cmd takes the role its
/// Ctrl has, so it arrives as `ctrl` and nothing else: that one bit is what makes Cmd+V, Cmd+C and Cmd+X
/// the field's paste, copy and cut chords (`browser::page_edit_chord` reads them, and the toolkit's own
/// field reads the same press). Every other host keeps Cmd as `meta`, so a page holding Ctrl stays Ctrl's.
///
/// `macos` is `cfg!(target_os = "macos")`, injected so both arms are tested on one host. It is the whole
/// of the window's clipboard-chord handling: a pure mapping, reaching no file and no process. The
/// pasteboard is the toolkit's own business, carried by `lucina-app`'s `clipboard_load`/`clipboard_save`.
pub fn mods_for(macos: bool, state: ModifiersState) -> Mods {
    Mods {
        shift: state.shift_key(),
        ctrl: state.control_key() || (macos && state.super_key()),
        alt: state.alt_key(),
        meta: state.super_key() && !macos,
        ..Mods::default()
    }
}

/// Whether this press is the window's own Fullscreen chord: a Mac's `Cmd+Ctrl+F`, the green button's command
/// written down. It is read from winit's flags and not from the folded [`mods_for`] above, because the fold
/// makes Cmd and Ctrl one key and `Mods` therefore cannot tell this chord from the `Ctrl+F` that means Find -
/// here both are held, with nothing else. `repeat` rules out the auto-repeat of a held chord, which would
/// otherwise toggle Fullscreen once a frame. `macos` is `cfg!(target_os = "macos")`, injected so both hosts'
/// answer is tested on one host, as [`mods_for`]'s is: the F of every other host stays the page's, whose desk
/// has its own ways into Fullscreen.
fn fullscreen_chord(macos: bool, code: u32, repeat: bool, state: ModifiersState) -> bool {
    macos
        && code == lucina_app::keys::KEY_F as u32
        && !repeat
        && state.control_key()
        && state.super_key()
        && !state.shift_key()
        && !state.alt_key()
}

/// The room the bar keeps free at its left end for a Mac window's three buttons (DESIGN.md, Geometry:
/// "Reserve 78 wide for them; the first control starts at x = 78"), in dp.
pub const MACOS_LEFT_INSET: f32 = 78.0;

/// The left inset for a build: 78 dp where the system draws window buttons over the bar, 0 where it
/// does not. `macos` is `cfg!(target_os = "macos")`, injected so both arms are tested on one host.
pub fn left_inset_for(macos: bool) -> f32 {
    if macos { MACOS_LEFT_INSET } else { 0.0 }
}

/// This build's left inset, in dp: 78 on macOS, 0 elsewhere (see [`left_inset_for`]).
pub fn macos_left_inset() -> f32 {
    left_inset_for(cfg!(target_os = "macos"))
}

/// The left inset a window gives the bar: `LUCINANET_CHROME_LEFT_INSET` through `chrome::parse_inset`
/// when the environment holds it (so an override parses exactly as it does for `chrome::Settings`,
/// junk and negatives both 0), and otherwise [`macos_left_inset`] (the same shape as
/// `chrome::parse_mode`, which falls back to the platform default). Pure: the environment value and
/// the platform come in.
pub fn window_left_inset(env_value: Option<&str>, macos: bool) -> f32 {
    match env_value {
        Some(value) => crate::chrome::parse_inset(Some(value)),
        None => left_inset_for(macos),
    }
}

/// A `MouseScrollDelta::LineDelta` line, in reference pixels.
///
/// Servo's `servoshell` multiplies a line by its `LINE_WIDTH`/`LINE_HEIGHT` — both 76.0, taken as device
/// pixels and never scaled, with servo's own note that the number "should vary by zoom level and maybe
/// actual text size" (`ports/servoshell/window.rs`, MPL-2.0). Ours is the 38 of a text line kept logical
/// and multiplied by [`Window::scale_factor`], which is those same 76 on a 2x Mac and 38 on a 1x desktop:
/// a wheel notch then scrolls the page the same distance on either, which a flat 76 does not.
///
/// [`Window::scale_factor`]: winit::window::Window::scale_factor
pub const LINE_PX: f64 = 38.0;

/// What a window's wheel event is worth, in device pixels, as Servo's own `servoshell` reads it
/// (`ports/servoshell/desktop/headed_window.rs:668-692`, MPL-2.0): a `PixelDelta` arrives already in
/// physical pixels, so both its axes go to the page verbatim — a trackpad's 1.5 px stays 1.5 px rather
/// than rounding to the nothing a notch would be — and a `LineDelta` is a count of lines, so it becomes
/// [`LINE_PX`] reference pixels of them, at this window's scale.
///
/// Positive is towards the page's top and its left edge, which is winit's reading of a delta and the one
/// Servo's wheel event takes, so nothing here flips a sign. Pure: the event's delta and the scale come in,
/// so one host tests both platforms' numbers.
pub fn wheel_delta_px(delta: MouseScrollDelta, scale: f64) -> (f64, f64) {
    match delta {
        MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
        MouseScrollDelta::LineDelta(x, y) => (x as f64 * LINE_PX * scale, y as f64 * LINE_PX * scale),
    }
}

/// The same delta in the toolkit's `Input::Wheel` notches, fraction and all, for the wheel that keeps
/// moving by rows instead of pixels: a `<select>`'s list scrolls a row at a time and a dialog takes the
/// wheel whole, both of which [`Browser::wheel_pixels`] answers false for. A line is that many notches
/// already, so a mouse wheel moves a row the moment it turns; a pixel delta is a notch of
/// [`crate::browser::NOTCH`] reference pixels, the unit the page's own notch is cut from, and the part of
/// it that has not made a row waits in `Host::wheel_bank`.
fn wheel_notches(delta: MouseScrollDelta, scale: f64) -> f64 {
    match delta {
        MouseScrollDelta::LineDelta(_, y) => y as f64,
        MouseScrollDelta::PixelDelta(p) => p.y / (crate::browser::NOTCH * scale),
    }
}

/// The window's own mark, compiled in so a desktop build carries it without a file on disk: the
/// approved 128x128 PNG under assets/logo, whose README is the note on that art. It is decoded once,
/// at window creation, and never on a paint.
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../assets/logo/lucinanet-128.png");

/// The frame `png` hands back — any color type, any sample width — as the RGBA8 rows winit's
/// [`Icon`] wants. Gray is repeated into the three color channels and a missing alpha becomes opaque,
/// so a mark saved without an alpha channel is still the mark. `None` for a shape that cannot be
/// read, which [`icon_rgba`] turns into a reason rather than a panic.
fn rgba8(frame: &[u8], out: &png::OutputInfo) -> Option<Vec<u8>> {
    let bytes_per_sample = match out.bit_depth {
        png::BitDepth::Eight => 1,
        png::BitDepth::Sixteen => 2,
        _ => return None,
    };
    let stride = out.color_type.samples().checked_mul(bytes_per_sample)?;
    let count = usize::try_from(out.width).ok()?.checked_mul(out.height as usize)?;
    // A 16-bit sample is read as its high byte, the same truncation `STRIP_16` applies.
    let pixels = frame.get(..count.checked_mul(stride)?)?;
    let mut rgba = Vec::with_capacity(count * 4);
    for px in pixels.chunks_exact(stride) {
        let sample = |i: usize| px[i * bytes_per_sample];
        let (r, g, b, a) = match out.color_type.samples() {
            1 => (sample(0), sample(0), sample(0), 255),
            2 => (sample(0), sample(0), sample(0), sample(1)),
            3 => (sample(0), sample(1), sample(2), 255),
            4 => (sample(0), sample(1), sample(2), sample(3)),
            _ => return None,
        };
        rgba.extend_from_slice(&[r, g, b, a]);
    }
    Some(rgba)
}

/// A PNG's width and height and its pixels as RGBA8, or the reason they could not be read. Pure: the
/// bytes come in, so a test can hand it the asset, a fixture of its own, or junk. `png` is told to
/// bring every sample down to 8 bits and to add an alpha channel (`normalize_to_color8 | ALPHA`, where
/// `ALPHA` implies `EXPAND`), which is what leaves only gray+alpha and RGBA for [`rgba8`] to map; it
/// maps whatever it is given all the same.
fn icon_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().map_err(|error| format!("not a readable PNG: {error}"))?;
    let Some(size) = reader.output_buffer_size() else {
        return Err("its frame does not fit in memory".to_string());
    };
    let mut frame = vec![0u8; size];
    let out = reader.next_frame(&mut frame).map_err(|error| format!("its pixels would not decode: {error}"))?;
    let (Some(width), Some(height)) = (usize::try_from(out.width).ok(), usize::try_from(out.height).ok()) else {
        return Err("its dimensions do not fit this machine".to_string());
    };
    if width == 0 || height == 0 {
        return Err(format!("the picture is {}x{}", out.width, out.height));
    }
    match rgba8(&frame, &out) {
        Some(rgba) => Ok((out.width, out.height, rgba)),
        None => Err(format!("its {}x{} {}-bit frame is not pixels RGBA can be built from", out.width, out.height, out.bit_depth as u8)),
    }
}

/// This build's window icon, or `None` with the reason printed. An asset that somehow cannot be read
/// costs the window its icon and nothing else: `resumed` hands this straight to `with_window_icon`,
/// which is what a build with no icon at all passes, so the window opens and paints as it did
/// without one. macOS ignores a window icon and takes the app bundle's, packaged elsewhere.
fn window_icon() -> Option<Icon> {
    match embedded_icon() {
        Ok(icon) => Some(icon),
        Err(reason) => {
            eprintln!("lucinanet: no window icon: {reason}");
            None
        },
    }
}

/// The compiled-in mark, decoded and normalized into an [`Icon`], or why it is not one.
fn embedded_icon() -> Result<Icon, String> {
    let (width, height, rgba) = icon_rgba(WINDOW_ICON_PNG)?;
    Icon::from_rgba(rgba, width, height).map_err(|reason| format!("winit refused the {width}x{height} RGBA buffer: {reason}"))
}

struct Host {
    proxy: Arc<Mutex<EventLoopProxy<News>>>,
    first: Url,
    start: Start,
    size: (u32, u32),
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    core: Option<Core<Browser>>,
    mods: ModifiersState,
    pointer: (i32, i32),
    /// The part of a wheel gesture that has not made an `Input::Wheel` notch yet: what the window owes while
    /// the pointer is over a list, a dialog or the bar rather than over the page, which are the scrolls that
    /// still move by rows. See [`wheel_notches`].
    wheel_bank: f64,
    /// A left press on the row's empty stretch, held until it travels: see
    /// [`crate::browser::exceeds_drag_threshold`] and the `WindowEvent::MouseInput` arm below. The window
    /// is the Mac's to move, so a press anywhere else is the toolkit's and never starts one.
    #[cfg(target_os = "macos")]
    drag_press: Option<(i32, i32)>,
}

pub fn run(first: Url, start: Start) -> ! {
    let size = std::env::var("LUCINANET_SIZE")
        .ok()
        .and_then(|s| {
            let (w, h) = s.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1600, 1000));
    let event_loop = EventLoop::<News>::with_user_event().build().expect("a desktop to open a window on");
    let mut host = Host {
        proxy: Arc::new(Mutex::new(event_loop.create_proxy())),
        first,
        start,
        size,
        window: None,
        surface: None,
        core: None,
        mods: ModifiersState::empty(),
        pointer: (0, 0),
        wheel_bank: 0.0,
        #[cfg(target_os = "macos")]
        drag_press: None,
    };
    if let Err(error) = event_loop.run_app(&mut host) {
        eprintln!("lucinanet: {error}");
    }
    crate::exit_now()
}

impl Host {
    fn input(&mut self, event_loop: &ActiveEventLoop, input: Input) {
        let Some(core) = self.core.as_mut() else { return };
        core.input(input);
        self.after(event_loop);
    }

    fn after(&mut self, event_loop: &ActiveEventLoop) {
        let Some(core) = self.core.as_ref() else { return };
        if core.quit_requested() {
            event_loop.exit();
        } else if core.needs_paint()
            && let Some(window) = &self.window
        {
            window.request_redraw();
        }
    }

    /// The window became `width` x `height` device pixels, from a dragged edge, a zoom or Fullscreen. What is
    /// drawn into it, and what the engine is laid out for, all take the same size: the surface first, so the
    /// buffer the frame is copied into is the window's, then the frame and the page under the row
    /// ([`crate::browser::resize`]), which leaves the window marked for the paint [`after`] asks for.
    ///
    /// [`after`]: Self::after
    fn resized(&mut self, event_loop: &ActiveEventLoop, size: PhysicalSize<u32>) {
        let PhysicalSize { width, height } = size;
        // A minimized window, and one being destroyed, come as 0x0. Neither is a size to draw into, and the
        // surface would be left with no pixels at all.
        let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else { return };
        let (Some(window), Some(surface), Some(core)) = (&self.window, self.surface.as_mut(), self.core.as_mut()) else {
            return;
        };
        // A surface that refuses the new size costs a line and nothing else: `damage` reads a buffer that is
        // not the frame's size as one whose contents are unknown (see `crate::damage::copy_whole_buffer`) and
        // copies the whole frame into it, so what shows is the new frame as far as the old buffer reaches
        // until the surface is the window's again. The window's own size is what the frame and the page are
        // laid out for either way.
        if let Err(error) = surface.resize(w, h) {
            eprintln!("lucinanet: the surface would not become {width}x{height}: {error}");
        }
        // What the frame timeline measures, said again: a window that changed size, or went to a monitor of
        // another scale, is not the one that opened.
        crate::frametimeline::set_geometry(
            width,
            height,
            window.scale_factor() as f32,
            crate::display::note_refresh(window.current_monitor().and_then(|monitor| monitor.refresh_rate_millihertz())),
        );
        crate::browser::resize(core, width, height);
        self.after(event_loop);
    }

    /// Fullscreen, on and off, as the green button asks for it and as [`fullscreen_chord`] writes down: the
    /// window's own pixels over the whole monitor, its frame and buttons gone. `Borderless` rather than
    /// `Fullscreen` because the window keeps its own size and the desk gives it the screen; the monitor it goes
    /// onto is the one the window stands on, and `None` there means whichever one the desk picks. Coming out
    /// returns the window to the size and Space it had, and the `Resized` that follows is what moves the page
    /// back.
    fn toggle_fullscreen(&self) {
        let Some(window) = &self.window else { return };
        let on = window.fullscreen().is_none();
        window.set_fullscreen(on.then_some(Fullscreen::Borderless(window.current_monitor())));
    }

    fn paint(&mut self) {
        let (Some(core), Some(surface)) = (self.core.as_mut(), self.surface.as_mut()) else {
            return;
        };
        let mut steps = crate::frametimeline::WinSteps::begin();
        // The tiles of the frame that differ from the one last presented: joined into rectangles, and empty
        // when nothing was redrawn. `Tiles` says the whole window on its first call and whenever the frame is
        // resized, so what the surface is missing is always among them.
        let dirty = core.paint();
        steps.drawn();
        // Nothing was redrawn, so the surface already shows this frame. Asking the surface for a buffer
        // anyway is what cost the Mac its chrome: its backend returns a fresh black one (see
        // [`crate::damage::copy_whole_buffer`]), and the rectangles of a frame that did not change copy
        // nothing into it, so the whole window was presented black.
        if dirty.is_empty() {
            steps.swapped();
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else { return };
        let (w, h) = (core.frame.w as usize, core.frame.h as usize);
        let px = &core.frame.px;
        // The buffer does not hold the frame last presented (the Mac's, every frame; a multi-buffered
        // backend's from before last), or is not the frame's size — a window mid-resize, where which of
        // the surface's pixels are stale is not known. As much as fits goes over, whole.
        if crate::damage::copy_whole_buffer(buffer.age(), w, h, buffer.len(), px.len()) {
            let n = buffer.len().min(px.len());
            buffer[..n].copy_from_slice(&px[..n]);
            steps.uploaded();
            let _ = buffer.present();
            steps.swapped();
            return;
        }
        let rects: Vec<crate::damage::Rect> =
            dirty.iter().map(|r| crate::damage::Rect::new(r.x, r.y, r.w, r.h)).collect();
        // Both are 0x00RRGGBB, top row first. The buffer holds the frame last presented and is this
        // frame's size, so outside these rectangles it is already right.
        let copied = crate::damage::copy_rects(&mut buffer, px, w, h, &rects);
        steps.uploaded();
        // Nothing was copied because nothing changed: the surface already shows this frame, and a present
        // with no damage would say the whole window again, which is what `present()` always did.
        if copied == 0 {
            steps.swapped();
            return;
        }
        let damage: Vec<softbuffer::Rect> = rects
            .iter()
            .filter_map(|r| {
                let c = r.clipped(w as u32, h as u32);
                Some(softbuffer::Rect {
                    x: c.x as u32,
                    y: c.y as u32,
                    width: NonZeroU32::new(c.w as u32)?,
                    height: NonZeroU32::new(c.h as u32)?,
                })
            })
            .collect();
        // X11 with XShm, Wayland, Windows and Web send only these rectangles to the compositor. The Mac's
        // CoreGraphics backend never comes here: its buffer is a new one every frame, so it went out whole
        // above.
        let _ = buffer.present_with_damage(&damage);
        steps.swapped();
    }
}

impl ApplicationHandler<News> for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // Resizable, and not only so the window can be dragged to another size: AppKit greys the green
        // button out for a window it may not resize, so `with_resizable(false)` was the Mac's Fullscreen
        // gone as well as its edges.
        let mut attributes = Window::default_attributes()
            .with_title(crate::WINDOW_TITLE)
            .with_resizable(true)
            // The smallest window worth opening: below this the row has no room for its own controls next
            // to a Mac's three buttons.
            .with_min_inner_size(LogicalSize::new(480.0, 320.0));
        // The mark, decoded once here rather than on every paint. A `None` — an asset that could not be
        // read — is what winit is handed when there is no icon at all, so the window still opens.
        attributes = attributes.with_window_icon(window_icon());
        // On a Retina Mac an unset size is 1280x800 points, so the frame (always the window's physical size) is sharp
        // and the toolkit's scale follows from its pixels; `LUCINANET_SIZE` stays physical pixels everywhere.
        attributes = if cfg!(target_os = "macos") && std::env::var_os("LUCINANET_SIZE").is_none() {
            attributes.with_inner_size(LogicalSize::new(1280.0, 800.0))
        } else {
            attributes.with_inner_size(PhysicalSize::new(self.size.0, self.size.1))
        };
        // macOS: no native title row. The tab strip starts at the very top and the three window buttons float over its left
        // end, as in Safari and Chrome; decorations stay on, so the shadow, corners and buttons remain.
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowAttributesExtMacOS;
            attributes = attributes
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true)
                // The buttons stay: they are the bar's left end, not something to hide under it.
                .with_titlebar_buttons_hidden(false)
                // With a fullsize content view the titlebar's own dragging area lies under the bar the
                // toolkit paints, so AppKit would move the window for any held click there — over a tab,
                // over a button, over the address bar's text. The window moves only where the row says it
                // may, which is `drag_window` in `window_event` below.
                .with_movable_by_window_background(false);
            // Test runs: open without taking the keyboard focus or activating the app.
            if std::env::var_os("LUCINANET_NO_ACTIVATE").is_some() {
                attributes = attributes.with_active(false);
            }
        }
        let window = Rc::new(event_loop.create_window(attributes).expect("a window"));
        // The titlebar's own drag band goes off for the whole life of the window: `with_movable_by_window_background`
        // says nothing about it, and while `isMovable` holds, AppKit moves the window for a click held in the
        // top 28pt — over the address bar's text and over the tabs. The row drags the window itself, from
        // [`begin_window_drag`].
        #[cfg(target_os = "macos")]
        set_window_movable(&window, false);
        let PhysicalSize { width, height } = window.inner_size();
        let context = softbuffer::Context::new(window.clone()).expect("a software surface");
        let mut surface = softbuffer::Surface::new(&context, window.clone()).expect("a software surface");
        let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) else {
            event_loop.exit();
            return;
        };
        surface.resize(w, h).expect("a surface the window's size");
        let proxy = self.proxy.clone();
        let tell = Arc::new(move |news: News| {
            let _ = proxy.lock().unwrap().send_event(news);
        });
        // The one binding, `mut` for the macOS arm below: the inset goes on the value `Core::new` gets,
        // not a copy of it into the block. The allow keeps every other host, which never mutates it.
        #[allow(unused_mut)]
        let mut browser = Browser::with_news(tell, self.first.clone(), self.start);
        // The row's left end is under those buttons: one reserve, in dp, and `onebar.rs` scales it with the rest,
        // so neither chrome puts a control left of x = 78.
        #[cfg(target_os = "macos")]
        {
            let env = std::env::var("LUCINANET_CHROME_LEFT_INSET").ok();
            browser.set_left_inset(window_left_inset(env.as_deref(), cfg!(target_os = "macos")));
            // Cmd comes to the toolkit as `ctrl` (`window_event` below), so the page's V, C and X chords
            // are the window's own editing commands: as a key they are the page's business, and a Mac's
            // page leaves them there.
            browser.set_page_edit_chords(true);
        }
        self.core = Some(Core::new(browser, width, height));
        crate::frametimeline::window_opened(width, height, window.scale_factor() as f32, crate::display::note_refresh(window.current_monitor().and_then(|m| m.refresh_rate_millihertz())));
        self.surface = Some(surface);
        window.request_redraw();
        self.window = Some(window);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, news: News) {
        if let Some(core) = self.core.as_mut() {
            core.message(Msg::News(news));
        }
        self.after(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => self.resized(event_loop, size),
            // Covered whole, minimized, or on another Space: the page is throttled as a background tab is
            // (`Msg::Occluded`), and runs again when the window is seen.
            WindowEvent::Occluded(occluded) => {
                if let Some(core) = self.core.as_mut() {
                    core.message(Msg::Occluded(occluded));
                }
                self.after(event_loop);
            },
            WindowEvent::RedrawRequested => self.paint(),
            WindowEvent::ModifiersChanged(mods) => self.mods = mods.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let Some(code) = key_code(event.physical_key) else { return };
                if MODIFIER_CODES.contains(&code) {
                    return;
                }
                // The green button's own command, taken before the press reaches the toolkit, so neither the
                // row nor the page sees the F that moved the window.
                if fullscreen_chord(cfg!(target_os = "macos"), code, event.repeat, self.mods) {
                    self.toggle_fullscreen();
                    return;
                }
                let mods = mods_for(cfg!(target_os = "macos"), self.mods);
                // paste-trace: the first step of a clipboard chord, as the window received it: the physical
                // code, winit's own modifier flags, whether this press is an auto-repeat, how much text came
                // with it, and the `Mods` handed on. Key names and flags only - never what was typed.
                if code == lucina_app::keys::KEY_V as u32 && (self.mods.control_key() || self.mods.super_key()) {
                    log::info!(
                        target: crate::PASTE_TRACE,
                        "paste-trace: desktop v-press code={code} winit[ctrl={} shift={} alt={} super={}] repeat={} text_len={} -> mods[ctrl={} shift={} alt={} meta={}]",
                        self.mods.control_key(),
                        self.mods.shift_key(),
                        self.mods.alt_key(),
                        self.mods.super_key(),
                        event.repeat,
                        event.text.as_ref().map_or(0, |t| t.chars().count()),
                        mods.ctrl,
                        mods.shift,
                        mods.alt,
                        mods.meta,
                    );
                }
                self.input(event_loop, Input::Key(Press { code: code as u16, mods }));
            },
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as i32, position.y as i32);
                // A press held on the row's empty stretch becomes the window's to move only now, once it
                // has travelled. See the `MouseInput` arm below for why it was held.
                #[cfg(target_os = "macos")]
                if let Some((px, py)) = self.drag_press {
                    if crate::browser::exceeds_drag_threshold(x, y, px, py) {
                        self.drag_press = None;
                        if let Some(window) = &self.window {
                            begin_window_drag(window);
                        }
                    }
                }
                self.pointer = (x, y);
                self.input(event_loop, Input::Move(self.pointer.0, self.pointer.1));
            },
            WindowEvent::MouseInput { state, button, .. } => {
                let (x, y) = self.pointer;
                #[cfg(target_os = "macos")]
                if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        // A press on the row's empty stretch is held rather than handed to the platform at
                        // once: `drag_window` there moves the window for the smallest tremor, and the drag
                        // it starts swallows the pointer from the toolkit, which is what selecting with a
                        // held click needs. `CursorMoved` above gives it to the window once it has
                        // travelled; until then it is still a click, and the toolkit never sees it.
                        self.drag_press = self.core.as_ref().filter(|core| core.app.drags_window(x, y)).map(|_| (x, y));
                        if self.drag_press.is_some() {
                            return;
                        }
                    } else {
                        // The stretch's click is over, and it never travelled: it stays a click on nothing.
                        self.drag_press = None;
                    }
                }
                let input = match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => Input::Down(x, y),
                    (MouseButton::Left, ElementState::Released) => Input::Up(x, y),
                    (MouseButton::Right, ElementState::Pressed) => Input::Secondary(x, y),
                    _ => return,
                };
                self.input(event_loop, input);
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let scale = self.window.as_ref().map_or(1.0, |window| window.scale_factor());
                let (dx, dy) = wheel_delta_px(delta, scale);
                if dx == 0.0 && dy == 0.0 {
                    return;
                }
                // The pointer as the window last had it, in the device pixels `CursorMoved` gives (the same
                // ones the page's rectangles and the engine's points are in).
                let (x, y) = self.pointer;
                // The page takes the pixels themselves, so a trackpad's two pixels are two pixels. The engine
                // answers with the frame, which asks for the redraw; nothing here paints.
                let page = self.core.as_mut().is_some_and(|core| core.app.wheel_pixels(dx, dy, (x as f32, y as f32)));
                if page {
                    self.wheel_bank = 0.0;
                    return;
                }
                // A list, a dialog or the bar is under the pointer, and those move by rows: bank the pixels
                // until they make a notch, so a trackpad scrolls a list smoothly and a mouse wheel one row.
                self.wheel_bank += wheel_notches(delta, scale);
                let notches = self.wheel_bank.trunc() as i32;
                if notches != 0 {
                    self.wheel_bank -= notches as f64;
                    self.input(event_loop, Input::Wheel(notches));
                }
            },
            _ => {},
        }
    }
}

/// How long after a press on the drag region a second one still counts as a double-click.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
/// How far apart, in logical points, those two presses may be and still count.
const DOUBLE_CLICK_SLOP: f32 = 4.0;

/// Two presses on the bar's drag region are a double-click, which zooms the window instead of moving
/// it, when the second comes within 500 ms of the first and within 4 points of it (both edges
/// included; later or further is a first press of its own). Pure: the clock and the positions come in,
/// so one host tests both platforms' rule.
///
/// Nothing calls this yet. It is the rule a zoom on a double-click would use, in the `MouseInput` arm
/// that holds a press on the stretch: `Host` would keep the last such press as `Option<(Instant,
/// (f32, f32))>`, `Instant` this call and the position in logical points from `WindowEvent::CursorMoved`,
/// and where this says true the window zooms rather than waits to drag:
/// `window.set_maximized(!window.is_maximized())` — winit 0.30 has no `toggle_maximize`.
pub fn is_double_click(prev: Option<(Instant, (f32, f32))>, now: Instant, pos: (f32, f32)) -> bool {
    let Some((then, then_pos)) = prev else { return false };
    if now.saturating_duration_since(then) > DOUBLE_CLICK_TIME {
        return false;
    }
    (pos.0 - then_pos.0).abs() <= DOUBLE_CLICK_SLOP && (pos.1 - then_pos.1).abs() <= DOUBLE_CLICK_SLOP
}

/// Say AppKit whether the user may move this window by dragging it, through the Objective-C runtime
/// (`-[NSWindow setMovable:]`).
///
/// A transparent titlebar over a fullsize content view keeps a native drag strip of its own:
/// `NSThemeFrame` treats the top 28pt of the window as the titlebar and moves the window for any held
/// click there while `-[NSWindow isMovable]` is `YES` — and that band lies exactly over the row the
/// toolkit paints, so the address bar's own text could not be selected with a held click.
/// `with_movable_by_window_background(false)` (in [`Host::resumed`]) only refuses the *background*;
/// the titlebar band is not the background, and nothing in `WindowAttributes` turns it off.
///
/// Call it on the window's own thread: `resumed` and `window_event` are winit's main-thread callbacks,
/// which is also what AppKit requires of any `NSWindow`.
#[cfg(target_os = "macos")]
fn set_window_movable(window: &Window, movable: bool) {
    use std::ffi::{c_char, c_void};
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // The runtime's own two entry points, both of which AppKit links into every binary winit builds.
    unsafe extern "C" {
        /// The registered selector of a name — a process-wide constant once named.
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        /// The message dispatch. C declares it variadic and its real shape is the message's own, so it
        /// is given the shape of each send below rather than called as declared.
        fn objc_msgSend();
    }

    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
    // The window's view, which winit keeps alive as long as the `Window` does; `ns_window` is reached
    // through it because rwh 0.6 hands back the view alone.
    let ns_view = appkit.ns_view.as_ptr();
    let window_sel = unsafe { sel_registerName(c"window".as_ptr()) };

    // SAFETY: `objc_msgSend` is the ObjC dispatch, and calling it is sound when the receiver is a live
    // object of a class that answers the selector with that shape. `ns_view` is a live `NSView` (from
    // `WindowHandle`, which winit only fills for a window that exists), `NSView` answers `window` with
    // no argument and an object return, and an object return is a pointer.
    // The cast, because `objc_msgSend` alone is the zero-sized fn item, which `transmute` refuses.
    let send_window: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the receiver and the selector are those of the sentence above.
    let ns_window = unsafe { send_window(ns_view, window_sel) };
    // A view that is not installed in a window answers nil, and there is then no frame to tell.
    if ns_window.is_null() {
        return;
    }
    let movable_sel = unsafe { sel_registerName(c"setMovable:".as_ptr()) };

    // SAFETY: `ns_window` is the live `NSWindow` that view returned, and `setMovable:` takes a single
    // `BOOL` (a C `bool` since the 10.16 headers, which Rust's one-byte `bool` holding 0 or 1 is
    // identical to) and returns nothing. The transmute gives the variadic dispatch the shape of this
    // one message; a function pointer and a data pointer are the same width on every target winit builds.
    let send_set_movable: unsafe extern "C" fn(*mut c_void, *mut c_void, bool) =
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the receiver is a live `NSWindow`, the selector its own `setMovable:`, the argument a
    // `BOOL`. No thread other than this one holds the window, per the note on this function.
    unsafe { send_set_movable(ns_window, movable_sel, movable) };
}

/// Hand the window to the platform, to move it with a press held on the bar's drag region. The release
/// never comes after `drag_window` starts, so the caller must not pass the press to the toolkit too.
///
/// `Host::window_event` (this module) calls it from the `WindowEvent::CursorMoved` arm, once
/// `Browser::exceeds_drag_threshold` (browser.rs) says the press it held there has travelled — a press
/// handed over at the click itself moved the window for the smallest tremor of the hand. Which press that
/// may be is [`crate::browser::Browser::drags_window`], over the layout `onebar.rs` writes.
#[cfg(target_os = "macos")]
pub fn begin_window_drag(window: &Window) {
    // Movable again, and only for this drag: `performWindowDragWithEvent:` — what `drag_window` runs —
    // moves a window AppKit considers movable.
    set_window_movable(window, true);
    // Synchronous: it does not return until the button is up, so the press and the release the row held
    // are spent on the move and never reach the toolkit.
    let _ = window.drag_window();
    // The band over the row goes back to being the toolkit's, or the next held click there is the
    // window's to move again — which is the thing [`set_window_movable`] exists to stop.
    set_window_movable(window, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_mark_is_the_asset_and_winit_takes_its_pixels() {
        let (width, height, rgba) = icon_rgba(WINDOW_ICON_PNG).expect("the embedded asset decodes");
        assert_eq!((width, height), (128, 128), "assets/logo/lucinanet-128.png is the 128x128 mark");
        assert_eq!(rgba.len(), 128 * 128 * 4, "one RGBA8 pixel per picture pixel");
        // The buffer this build hands the window manager: those pixels, and the asset reached whole.
        Icon::from_rgba(rgba, width, height).expect("winit takes the decoded buffer as an icon");
        assert!(window_icon().is_some(), "the embedded mark reaches the window");
    }

    #[test]
    fn the_embedded_mark_actually_carries_the_approved_art() {
        let (_, _, rgba) = icon_rgba(WINDOW_ICON_PNG).expect("the embedded asset decodes");
        let pixels: Vec<[u8; 4]> = rgba.chunks_exact(4).map(|px| [px[0], px[1], px[2], px[3]]).collect();
        let seeable: Vec<&[u8; 4]> = pixels.iter().filter(|px| px[3] != 0).collect();
        assert!(seeable.len() > 1_000, "only {} of the {} pixels hold any ink", seeable.len(), pixels.len());
        // The violet mark, as the owner approved it: blue leads the mean of the seeable pixels by a
        // margin, which a flat gray or black placeholder would not. (The file measures 161/173/231.)
        let mean = |channel: usize| seeable.iter().map(|px| usize::from(px[channel])).sum::<usize>() / seeable.len();
        let (red, green, blue) = (mean(0), mean(1), mean(2));
        assert!(blue > red + 20 && blue > green + 20, "blue {blue} does not lead red {red} and green {green}, so this is not the violet mark");
        assert!(pixels.iter().collect::<std::collections::HashSet<_>>().len() > 8, "an antialiased mark is not a flat block of one color");
        assert_eq!(pixels[0][3], 0, "the corner of the mark is transparent, so the window's rounded frame shows through");
    }

    #[test]
    fn a_mark_saved_in_gray_is_still_read_as_rgba() {
        // The normalizer's own job: `png` brings this out as gray+alpha, and the icon wants RGBA with
        // the gray in all three channels and the pixel opaque.
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 3, 2);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("a PNG header");
        writer.write_image_data(&[0, 64, 128, 192, 255, 32]).expect("a writable PNG");
        writer.finish().expect("a finished PNG");
        let (width, height, rgba) = icon_rgba(&file).expect("the gray PNG decodes");
        assert_eq!((width, height), (3, 2));
        assert_eq!(rgba, [0, 0, 0, 255, 64, 64, 64, 255, 128, 128, 128, 255, 192, 192, 192, 255, 255, 255, 255, 255, 32, 32, 32, 255]);
    }

    #[test]
    fn bytes_that_are_not_the_asset_are_reported_and_cost_only_the_icon() {
        for junk in ["".as_bytes(), b"not a PNG at all".as_slice(), &[0x89, b'P', b'N', b'G'][..]] {
            let reason = icon_rgba(junk).expect_err("bytes that hold no frame cannot make an icon");
            assert!(reason.contains("PNG"), "{reason} does not say the asset was the problem");
        }
    }

    #[test]
    fn the_left_inset_is_the_button_reserve_on_a_mac_and_nothing_elsewhere() {
        assert_eq!(MACOS_LEFT_INSET, 78.0, "DESIGN.md Geometry: the first control starts at x = 78");
        for macos in [false, true] {
            assert_eq!(left_inset_for(macos), if macos { MACOS_LEFT_INSET } else { 0.0 });
        }
        assert_eq!(macos_left_inset(), left_inset_for(cfg!(target_os = "macos")), "this build's own");
    }

    #[test]
    fn an_explicit_inset_wins_and_only_an_unset_one_is_the_platform_default() {
        for macos in [false, true] {
            assert_eq!(window_left_inset(None, macos), left_inset_for(macos));
            assert_eq!(window_left_inset(Some("40"), macos), 40.0, "an override wins on both platforms");
            // `chrome::parse_inset`'s own rules: a value that is not a usable number is 0, not the default.
            for junk in ["", "wide", "-5", "NaN", "inf"] {
                assert_eq!(window_left_inset(Some(junk), macos), 0.0, "{junk} is the env var's own not-a-number");
            }
            assert_eq!(window_left_inset(Some("1e9"), macos), crate::chrome::MAX_LEFT_INSET);
        }
    }

    /// The dead zone this replaces: `(p.y / 40.0).round() as i32` answered 0 for every trackpad move under
    /// 20 px, so two pixels of a flick scrolled nothing at all, and a fast one came in coarse 40 px steps
    /// with its sideways axis thrown away. A pixel delta is already physical, so both axes go through verbatim.
    #[test]
    fn a_trackpads_own_pixels_reach_the_page_unrounded() {
        use winit::dpi::PhysicalPosition;
        let small = MouseScrollDelta::PixelDelta(PhysicalPosition { x: 1.5, y: -3.25 });
        assert_eq!(wheel_delta_px(small, 2.0), (1.5, -3.25), "1.5 px is not a notch, and so is not nothing");
        assert_eq!(wheel_delta_px(small, 1.0), (1.5, -3.25), "a pixel delta is physical at any scale");
        assert_eq!(
            wheel_delta_px(MouseScrollDelta::PixelDelta(PhysicalPosition { x: -140.75, y: 96.5 }), 2.0),
            (-140.75, 96.5),
            "a fast flick keeps its remainder instead of landing on a 40 px step"
        );
        // The old rounding, on the small end of what a hand sends: every one of these was worth nothing.
        for y in [-3.25f64, -19.9, 12.0, 0.5] {
            assert_eq!((y / 40.0).round() as i32, 0, "{y} px used to be dropped");
            assert_eq!(wheel_delta_px(MouseScrollDelta::PixelDelta(PhysicalPosition { x: 0.0, y }), 2.0), (0.0, y));
        }
        // and the fast end was a step count: 61 px of a real flick came to the page as 80.
        assert_eq!((-61.0f64 / 40.0).round() as i32, -2, "61 px used to be two 40 px notches");
    }

    /// A `LineDelta` counts lines, so it becomes pixels: [`LINE_PX`] of them at this window's scale, which is
    /// Servo's 76 device pixels on the 2x display it is read on.
    #[test]
    fn a_line_becomes_its_pixels_at_the_windows_scale() {
        assert_eq!(wheel_delta_px(MouseScrollDelta::LineDelta(0.0, -1.0), 2.0), (0.0, -76.0));
        assert_eq!(wheel_delta_px(MouseScrollDelta::LineDelta(1.0, 3.0), 1.0), (38.0, 114.0));
        assert_eq!(
            wheel_delta_px(MouseScrollDelta::LineDelta(-2.0, 0.0), 2.0),
            (-152.0, 0.0),
            "a sideways line is kept, as the vertical one always was"
        );
        assert_eq!(wheel_delta_px(MouseScrollDelta::LineDelta(0.0, 0.0), 2.0), (0.0, 0.0));
    }

    /// What a list is owed: it moves a row at a time, so the part of a gesture that has not made one waits
    /// rather than being thrown away, and a mouse wheel's line is a row the moment it arrives.
    #[test]
    fn a_list_is_owed_the_row_its_pixels_have_not_made_yet() {
        use winit::dpi::PhysicalPosition;
        let scale = 2.0;
        assert_eq!(wheel_notches(MouseScrollDelta::LineDelta(0.0, -1.0), scale), -1.0, "one line is one row");
        let half = MouseScrollDelta::PixelDelta(PhysicalPosition { x: 0.0, y: -crate::browser::NOTCH * scale / 2.0 });
        assert_eq!(wheel_notches(half, scale), -0.5);
        // The window's own banking, as `window_event` does it: two half gestures are one row, and leave no
        // debt for the next list to answer for.
        let mut bank = 0.0;
        for _ in 0..2 {
            bank += wheel_notches(half, scale);
        }
        let notches = bank.trunc() as i32;
        assert_eq!(notches, -1);
        assert_eq!(bank - notches as f64, 0.0);
    }

    #[test]
    fn two_presses_close_in_time_and_place_are_a_double_click() {
        let now = Instant::now();
        let at = |ms: u64, pos: (f32, f32)| Some((now - Duration::from_millis(ms), pos));
        assert!(is_double_click(at(400, (120.0, 22.0)), now, (122.0, 22.0)));
        assert!(is_double_click(at(0, (120.0, 22.0)), now, (120.0, 26.0)), "the edge: 4 points below");
        assert!(is_double_click(at(500, (120.0, 22.0)), now, (120.0, 22.0)), "the edge: 500 ms on");
    }

    #[test]
    fn a_press_late_far_or_alone_is_no_double_click() {
        let now = Instant::now();
        let at = |ms: u64, pos: (f32, f32)| Some((now - Duration::from_millis(ms), pos));
        assert!(!is_double_click(None, now, (120.0, 22.0)), "no first press");
        assert!(!is_double_click(at(501, (120.0, 22.0)), now, (120.0, 22.0)), "a ms late");
        assert!(!is_double_click(at(0, (120.0, 22.0)), now, (124.1, 22.0)), "a point wide");
        assert!(!is_double_click(at(0, (120.0, 22.0)), now, (120.0, 100.0)), "elsewhere on the bar");
    }

    /// The whole route one of a Mac's clipboard chords takes through this module: the fold, then the
    /// window's claim on it. Cmd+V, Cmd+C and Cmd+X come out as the field's paste, copy and cut chords,
    /// exactly as the same letters held with Ctrl do, and nothing else does: a bare letter types, a
    /// letter with a second modifier is somebody else's, and on a host that has no Cmd-to-`ctrl` fold the
    /// very same press stays the page's own key.
    #[test]
    fn a_macs_command_key_reaches_the_field_as_its_clipboard_chord() {
        use crate::browser::page_edit_chord;
        use crate::EditAction;
        use lucina_app::keys::{KEY_C, KEY_T, KEY_V, KEY_X};
        use winit::keyboard::ModifiersState as M;

        // Both halves come from one host flag, as they do in `resized` and `window_event`.
        let chord = |macos: bool, held: M, code: u16| page_edit_chord(Press { code, mods: mods_for(macos, held) }, macos);
        for (code, want) in [(KEY_V, EditAction::Paste), (KEY_C, EditAction::Copy), (KEY_X, EditAction::Cut)] {
            assert_eq!(chord(true, M::SUPER, code), Some(want), "a Mac's Cmd with {code} is the field's {want:?}");
            assert_eq!(chord(true, M::CONTROL, code), Some(want), "a Mac keeps Ctrl's own chord too");
            // What a Mac's `Mods` actually hold, since this is the fold and nothing else is.
            assert_eq!(mods_for(true, M::SUPER), Mods { ctrl: true, ..Mods::default() }, "Cmd came as ctrl alone");
        }
        assert_eq!(chord(true, M::SUPER, KEY_T), None, "Cmd+T is the browser's tab, not an editing command");
        assert_eq!(chord(true, M::SUPER | M::SHIFT, KEY_V), None, "Cmd+Shift+V is not the paste chord");
        assert_eq!(chord(true, M::SUPER | M::ALT, KEY_C), None, "Cmd+Alt+C is not the copy chord");
        assert_eq!(chord(true, M::SUPER | M::CONTROL, KEY_V), Some(EditAction::Paste), "Cmd and Ctrl together are one chord");
        assert_eq!(chord(true, M::empty(), KEY_V), None, "a bare v is typed");
        assert_eq!(chord(true, M::SUPER, 0), None, "no letter, no chord");

        // Every other host: Cmd is Cmd, `meta`, and the page keeps its own clipboard keys.
        assert_eq!(mods_for(false, M::SUPER), Mods { meta: true, ..Mods::default() }, "a Linux Cmd is not a Ctrl");
        for code in [KEY_V, KEY_C, KEY_X] {
            assert_eq!(chord(false, M::SUPER, code), None, "without the fold {code} is the page's own key");
            assert_eq!(chord(false, M::CONTROL, code), None, "a host that leaves the chords to the page claims no Ctrl+{code} either");
        }
    }

    /// The chord path costs no file: what a press leaves this window is the mapping above and the keystroke
    /// built from it, which is all `window_event` sends on. Running it therefore neither writes the file
    /// the toolkit shares its clipboard through nor leaves one standing where no file was. The pasteboard
    /// is the toolkit's own to carry; this window holds no copy of it.
    #[test]
    fn a_clipboard_chord_neither_writes_a_file_nor_leaves_one_behind() {
        use crate::browser::page_edit_chord;
        use lucina_app::keys::{KEY_C, KEY_V, KEY_X};
        use winit::keyboard::ModifiersState as M;

        // The file `lucina-app`'s field shares its clipboard through: looked at once, and never written here.
        let shared = std::path::Path::new("/tmp/lucina-clipboard");
        let snapshot = || std::fs::symlink_metadata(shared).ok().map(|m| (m.len(), m.modified().ok()));
        let before = snapshot();
        for macos in [false, true] {
            for flags in [M::SUPER, M::CONTROL, M::SUPER | M::SHIFT] {
                for code in [KEY_V, KEY_C, KEY_X] {
                    let press = Press { code, mods: mods_for(macos, flags) };
                    let _ = page_edit_chord(press, macos);
                }
            }
        }
        assert_eq!(snapshot(), before, "the chord path touched the clipboard file it is not supposed to own");
    }

    /// The window takes exactly one chord for itself: a Mac's `Cmd+Ctrl+F`, the green button's command. Every
    /// press near it — one modifier, a third one, an auto-repeat of the same keys, another letter — is what it
    /// was before, and on a host with no green button the F stays the page's. Both hosts' answers come from one
    /// injected flag, as [`mods_for`] above is tested.
    #[test]
    fn only_a_macs_cmd_ctrl_f_is_the_windows_fullscreen() {
        use lucina_app::keys::{KEY_C, KEY_F, KEY_T};
        use winit::keyboard::ModifiersState as M;

        let chord = |macos: bool, held: M, code: u16, repeat: bool| fullscreen_chord(macos, code as u32, repeat, held);
        let both = M::CONTROL | M::SUPER;
        assert!(chord(true, both, KEY_F, false), "Cmd+Ctrl+F is the window's to take");
        // What the fold leaves `Mods` holding, which is why the chord is not read from them.
        assert_eq!(mods_for(true, both), Mods { ctrl: true, ..Mods::default() }, "Cmd+Ctrl came as Ctrl alone");
        assert!(!chord(true, both, KEY_F, true), "a chord held down is one toggle, not one a frame");
        assert!(!chord(true, M::CONTROL, KEY_F, false), "Ctrl+F alone is the page's own Find");
        assert!(!chord(true, M::SUPER, KEY_F, false), "Cmd+F alone is the page's too");
        assert!(!chord(true, M::empty(), KEY_F, false), "a bare f is typed");
        for (extra, name) in [(M::SHIFT, "Shift"), (M::ALT, "Alt")] {
            assert!(!chord(true, both | extra, KEY_F, false), "Cmd+Ctrl+F with {name} too is somebody else's chord");
        }
        for (code, name) in [(KEY_T, "T"), (KEY_C, "C")] {
            assert!(!chord(true, both, code, false), "Cmd+Ctrl+{name} does not move the window");
        }

        // A Linux desk has no green button and its own ways into Fullscreen: the F there is the page's.
        assert!(!chord(false, both, KEY_F, false), "without a Mac there is no button to imitate");
    }
}

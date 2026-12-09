//! The engine thread: Servo, its one web view and the painting context live here and never leave it. The screen's thread
//! stays free to draw and take input whatever a page does; on one CPU the two share time, but a page
//! that lays out for a second cannot freeze the address bar.
//!
//! Commands come in through [`Engine`]; news goes out through the callback, and finished frames into
//! [`Page`], top row first, which the screen's thread copies when it next draws.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
// `Permissions::from_mode`, for the accessibility socket's owner-only mode.
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dpi::PhysicalSize;
use euclid::Scale;
use servo::{
    ClipboardAction, Code, ConsoleLogLevel, CreateNewWebViewRequest, DevicePoint, DownloadId, EmbedderControl, EmbedderControlId,
    EventLoopWaker, InputEvent, JSValue, KeyState, KeyboardEvent, LoadStatus, Location, MouseButton, MouseButtonAction,
    MouseButtonEvent, MouseMoveEvent, PrefValue, Preferences, RenderingContext, SelectElementOption,
    SelectElementOptionOrOptgroup, Servo, ServoBuilder, SimpleDialog, Theme, WebResourceLoad, WebView, WebViewBuilder,
    WebViewDelegate, WebViewId, WheelDelta, WheelEvent, WheelMode,
};
use lucinanet_ui::address::home_url;
use lucinanet_ui::browser::{VPN, VPN_ON};
use lucinanet_ui::tabs::{MAX_TABS, Tabs};
use lucinanet_ui::title::DocTitle;
use lucinanet_ui::damage::Rect;
use lucinanet_ui::{
    Answer, Cmd, Control, DialogKind, DownloadState, EditAction, Key, Modifiers, NamedKey, News, PASTE_TRACE, Page, SelectItem, Starting, TabInfo,
    VpnPeerItem, Waker, ZoomStep,
};
use crate::errlog_glue::{self, ErrLog};
use crate::settings_page::{self, SettingsStore};
use crate::soft::Pacing;
use crate::marks::{Marks, Toggled};
use crate::home;
use crate::vault::Vault;
use crate::visits::{How, Visits, now_us};
use crate::zoom::ZoomState;
use lucinanet_vpn::{
    GATEWAY_LABEL, LUBMI_NAME, GatewayState, IpType, LubmiConfig, LubmiGateway, TailscalePeer, VpnController, VpnTarget,
    discover_peers, is_safe_target,
};
use url::Url;

use crate::gpu::{wants_gpu, GpuContext};
use crate::soft::SoftContext;

// LN-C170: the content blocker and Lucina Chat. They are modules of `engine` rather than siblings of `main`, so
// `profile_dir` (which the chat's config file sits beside) and the crate's `News`/`Decision` are all in scope here.
#[path = "adblock.rs"]
mod adblock;
#[path = "chat.rs"]
mod chat;
use lucinanet_blocklist::Decision;

/// What the engine paints with: WebRender on the machine's GPU, or WebRender on the CPU through swgl. Each is
/// a Servo `RenderingContext`, and the four calls the frame loop adds to that — begin, present, damage, copy —
/// answer on both, so the two differ only in who rasterizes (`gpu.rs`, `soft.rs`).
pub enum RenderBackend {
    Gpu(Rc<GpuContext>),
    Soft(Rc<SoftContext>),
}

impl RenderBackend {
    /// The context to paint a `size` window with. The GPU is asked for when the build and the run want one
    /// ([`wants_gpu`]) and `surfman` gives a context WebRender can draw with; one that will not start, or will
    /// not say its version, is said in a line and the run paints with swgl as it always did.
    fn new(size: PhysicalSize<u32>, pacing: Arc<Pacing>) -> RenderBackend {
        let raster = std::env::var("LUCINANET_RASTER").ok();
        if wants_gpu(cfg!(feature = "desktop"), headless(), raster.as_deref()) {
            match GpuContext::new(size, pacing.clone()) {
                Ok(context) => return RenderBackend::Gpu(Rc::new(context)),
                Err(error) => eprintln!("lucinanet: no GPU context to WebRender into ({error:?}): painting with swgl"),
            }
        }
        RenderBackend::Soft(Rc::new(SoftContext::new(size, pacing)))
    }

    /// Called before each `webview.paint()`: this frame's damage starts out unknown and its pixels are owed a
    /// read, or a flush, again.
    fn begin_frame(&self) {
        match self {
            RenderBackend::Gpu(context) => context.begin_frame(),
            RenderBackend::Soft(context) => context.begin_frame(),
        }
    }

    /// The rectangle of a `w` x `h` window this frame's copy has to take.
    fn damage(&self, w: u32, h: u32) -> Rect {
        match self {
            RenderBackend::Gpu(context) => context.damage(w, h),
            RenderBackend::Soft(context) => context.damage(w, h),
        }
    }

    /// The finished frame: one BGRA u32 per pixel, and whether it is laid out top row first.
    fn with_frame<R>(&self, f: impl FnOnce(&[u32], PhysicalSize<u32>, bool) -> R) -> R {
        match self {
            RenderBackend::Gpu(context) => context.with_frame(f),
            RenderBackend::Soft(context) => context.with_frame(f),
        }
    }
}

/// Whether this run paints a page into a file and ends, with no window and no display of its own: the harness
/// `--render` form (`lucinanet_ui::Mode::Render`). A build without the harness has no such door, so it is never
/// headless by this account, and the flag stays out of its strings (`tests/harness-gate`).
#[cfg(feature = "harness")]
fn headless() -> bool {
    let args: Vec<String> = std::env::args().collect();
    matches!(lucinanet_ui::parse_mode(&args), lucinanet_ui::Mode::Render { .. })
}

#[cfg(not(feature = "harness"))]
fn headless() -> bool {
    false
}

/// Servo's `RenderingContext` for whichever of the two there is. Every call goes to the one context, so its own
/// answers stand: `GpuContext`'s `None` compositor config is what makes Servo build WebRender's hardware
/// renderer, and `SoftContext`'s `SwCompositor` is what makes it draw with swgl.
impl RenderingContext for RenderBackend {
    fn compositor_config(&self) -> Option<webrender::CompositorConfig> {
        match self {
            RenderBackend::Gpu(context) => context.compositor_config(),
            RenderBackend::Soft(context) => context.compositor_config(),
        }
    }

    fn prepare_for_rendering(&self) {
        match self {
            RenderBackend::Gpu(context) => context.prepare_for_rendering(),
            RenderBackend::Soft(context) => context.prepare_for_rendering(),
        }
    }

    fn read_to_image(&self, rect: servo::DeviceIntRect) -> Option<image::RgbaImage> {
        match self {
            RenderBackend::Gpu(context) => context.read_to_image(rect),
            RenderBackend::Soft(context) => context.read_to_image(rect),
        }
    }

    fn size(&self) -> PhysicalSize<u32> {
        match self {
            RenderBackend::Gpu(context) => context.size(),
            RenderBackend::Soft(context) => context.size(),
        }
    }

    fn resize(&self, size: PhysicalSize<u32>) {
        match self {
            RenderBackend::Gpu(context) => context.resize(size),
            RenderBackend::Soft(context) => context.resize(size),
        }
    }

    fn present(&self) {
        match self {
            RenderBackend::Gpu(context) => context.present(),
            RenderBackend::Soft(context) => context.present(),
        }
    }

    fn make_current(&self) -> Result<(), surfman::Error> {
        match self {
            RenderBackend::Gpu(context) => context.make_current(),
            RenderBackend::Soft(context) => context.make_current(),
        }
    }

    fn gleam_gl_api(&self) -> Rc<dyn gleam::gl::Gl> {
        match self {
            RenderBackend::Gpu(context) => context.gleam_gl_api(),
            RenderBackend::Soft(context) => context.gleam_gl_api(),
        }
    }

    fn glow_gl_api(&self) -> Arc<glow::Context> {
        match self {
            RenderBackend::Gpu(context) => context.glow_gl_api(),
            RenderBackend::Soft(context) => context.glow_gl_api(),
        }
    }

    fn create_texture(&self, surface: surfman::Surface) -> Option<(surfman::SurfaceTexture, u32, euclid::default::Size2D<i32>)> {
        match self {
            RenderBackend::Gpu(context) => context.create_texture(surface),
            RenderBackend::Soft(context) => context.create_texture(surface),
        }
    }

    fn destroy_texture(&self, surface_texture: surfman::SurfaceTexture) -> Option<surfman::Surface> {
        match self {
            RenderBackend::Gpu(context) => context.destroy_texture(surface_texture),
            RenderBackend::Soft(context) => context.destroy_texture(surface_texture),
        }
    }

    fn connection(&self) -> Option<surfman::Connection> {
        match self {
            RenderBackend::Gpu(context) => context.connection(),
            RenderBackend::Soft(context) => context.connection(),
        }
    }

    fn refresh_driver(&self) -> Option<Rc<dyn servo::RefreshDriver>> {
        match self {
            RenderBackend::Gpu(context) => context.refresh_driver(),
            RenderBackend::Soft(context) => context.refresh_driver(),
        }
    }

    fn adapter(&self) -> Option<surfman::Adapter> {
        match self {
            RenderBackend::Gpu(context) => context.adapter(),
            RenderBackend::Soft(context) => context.adapter(),
        }
    }
}

#[derive(Clone)]
struct Wake(Waker);

impl EventLoopWaker for Wake {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        self.0.wake();
    }
}

/// How the window reaches the engine.
struct Handle {
    commands: mpsc::Sender<Cmd>,
    waker: Waker,
}

impl lucinanet_ui::Engine for Handle {
    fn send(&self, cmd: Cmd) {
        // The engine outlives the window; if it has gone, the app is ending.
        let _ = self.commands.send(cmd);
        self.waker.wake();
    }
}

/// What the delegate saw that the loop has to act on: Servo calls the delegate with the tabs borrowed, so it
/// only notes these down.
enum Event {
    /// A pop-up's web view, built at once as Servo wants; it becomes the shown tab.
    Opened(WebView),
    /// The page closed itself (`window.close()`).
    Closed(WebView),
    Show(WebView, EmbedderControl),
    Hide(WebView, EmbedderControlId),
    Crashed(WebView, String),
    /// A download's news: it goes to the window whether its tab is shown or not.
    News(News),
    /// An address the engine asks to have opened in a tab of its own — the gateway's approval page. It is an
    /// event and not a piece of news because only `Browser` can build a tab, and the delegate that knows the
    /// address is called while the tabs are borrowed.
    OpenUrl(Url),
    /// `about:settings` moved a switch, and the pages already open have to be told. An event for the same
    /// reason as `OpenUrl`: the delegate is called with the tabs borrowed, and only the loop may walk them.
    /// The theme is the one that is now in force, so a tab opened between the press and this turn is built
    /// with it rather than catching up afterwards.
    SettingsChanged(Theme),
}

/// How long a press of the mouse or the keyboard counts as user activation for `window.open` (LN-C158). A moment,
/// not a session: 1500 ms is short enough that a page opening its tabs on a timer is refused, and long enough for
/// one that answers a click by building the window it opens.
const POPUP_ACTIVATION_MS: u64 = 1500;
/// Auxiliary views one activation pays for (LN-C158). The first `<a target="_blank">` a person clicks opens its
/// tab; a handler that calls `window.open` in a loop - what an ad does to fill the strip behind the reading - is
/// answered `null` from the second on.
const POPUPS_PER_ACTIVATION: u32 = 1;
/// Milliseconds between two "Blocked pop-up window" notes (LN-C158). The row's note is one line of a busy bar,
/// and a page that will not stop is refused many times a second.
const POPUP_NOTE_MS: u64 = 3000;

/// Whether a `window.open` may have its tab (LN-C158): `now_ms` and `activation_ms` are milliseconds of one
/// clock, the latter being the last press of the mouse or the keyboard and `None` for a run nobody has touched
/// yet; `opened` is how many views that activation already paid for. No press, a stale press or a spent one is
/// refused, and a refusal drops the request, which is what answers the page with `null`.
fn popup_allowed(now_ms: u64, activation_ms: Option<u64>, opened: u32) -> bool {
    match activation_ms {
        // `saturating_sub` rather than a comparison of the two: a clock that stepped backwards is a fresh press.
        Some(at) => now_ms.saturating_sub(at) < POPUP_ACTIVATION_MS && opened < POPUPS_PER_ACTIVATION,
        None => false,
    }
}

/// Whether to tell the person about a refused pop-up (LN-C158): the first of a burst, then one every
/// [`POPUP_NOTE_MS`] while the burst lasts.
fn note_popup_block(now_ms: u64, last_said_ms: Option<u64>) -> bool {
    last_said_ms.is_none_or(|at| now_ms.saturating_sub(at) >= POPUP_NOTE_MS)
}

/// Microseconds the engine loop waits before it starts another paint of a page that only animates, `0` to paint
/// now (LN-C158). `since_start_us` is the microseconds since the last paint started, `None` for a run that has
/// painted nothing yet; `last_paint_us` is what that paint and its present together cost; `urgent` is whether
/// anything is waiting on a frame - a press, a command, an agent request, or the first frame of a document.
///
/// The interval is the frame timer's own ([`crate::rules::pacing::next_frame_us`], the pace [`crate::soft::Pacing`]
/// gives a page that animates with nobody on the keyboard): at least `FASTEST_FRAME_US`, and twice what the last
/// frame cost, so at most half the thread goes to painting and the rest of it is left for the commands that come
/// in on it. That rule held while a frame was *requested*; `frame_ready` says only that one is *owed*, so a page
/// whose paint runs past the interval used to paint back to back and starve the `eval` and the keystroke waiting
/// in the inbox - `eval_failed: the engine gave no answer in time`. An urgent frame ignores the gate: a person's
/// press is answered at once, which is the whole point of this thread.
fn paint_gate_us(since_start_us: Option<u64>, last_paint_us: u64, urgent: bool) -> u64 {
    match since_start_us {
        None => 0,
        Some(_) if urgent => 0,
        Some(since) => crate::rules::pacing::next_frame_us(false, last_paint_us).saturating_sub(since),
    }
}

/// One delegate for every tab. News that the window shows for the page (address, title, loading, history)
/// goes out only for the tab that is shown; every tab's changes mark the tab strip for an update.
struct Delegate {
    news: Rc<dyn Fn(News)>,
    /// The page's accessibility tree, when it is on (on Juno, or with `LUCINANET_AX`).
    ax: Option<Arc<Mutex<lucinanet_ax::PageAx>>>,
    frame_ready: Cell<bool>,
    started: Cell<Option<Instant>>,
    frames: Cell<u32>,
    wants_timing: Cell<bool>,
    console: bool,
    /// The shown tab's web view.
    shown: Cell<Option<WebViewId>>,
    tabs_changed: Cell<bool>,
    /// Whether the strip is at `MAX_TABS`, so a pop-up is refused before it is built.
    full: Cell<bool>,
    /// The millisecond this run began. The popup guard's windows are measured on one monotonic clock, and a
    /// wall clock that steps - which is what `now_us` is - would either free a spent activation or hold a fresh one.
    epoch: Instant,
    /// LN-C158: the millisecond of the last press the person made, and how many auxiliary views that press has
    /// already been allowed to open. `window.open` with no press behind it is an ad, and Chrome blocks it.
    activated: Cell<Option<u64>>,
    popups: Cell<u32>,
    /// When the last "Blocked pop-up window" note went out: a page that calls `window.open` in a loop says it once.
    popup_noted: Cell<Option<u64>>,
    events: RefCell<Vec<Event>>,
    /// What a pop-up's web view is built with, as the first one.
    context: Rc<RenderBackend>,
    scale: f32,
    downloads: Downloads,
    /// Per tab: when each history entry was left, for the depth policy (docs/specs/history-depth.md).
    history: RefCell<HashMap<WebViewId, lucinanet_history::ledger::Ledger>>,
    /// A navigation began or an entry was left: the history depth is sampled next time round the loop (never on a timer).
    sample_depth: Cell<bool>,
    /// The zoom of each site, kept in the profile's `zoom.json` (`zoom.rs`).
    zoom: RefCell<ZoomState>,
    /// The visited pages, kept in the profile's `history.json` (`visits.rs`). Shared with the exit hook, which flushes it.
    visits: Arc<Mutex<Visits<WebViewId>>>,
    /// Per tab: the title of the document it shows (`lucinanet_ui::title`), reset when a navigation commits.
    titles: RefCell<HashMap<WebViewId, DocTitle>>,
    /// The bookmarks, kept in the profile's `bookmarks.json` (`marks.rs`). Shared with the exit hook, which flushes it.
    marks: Arc<Mutex<Marks>>,
    /// The session error log (`errlog_glue`): the counts its hooks keep, and the queue to its writer thread.
    errlog: RefCell<ErrLog>,
    /// The settings `about:settings` shows and writes (`settings_page.rs`), and the run reads: the theme every
    /// tab is drawn in, the default zoom the tabs that have no level of their own follow, and whether the error
    /// log records. Shared with nothing but this delegate - the page is served on the engine thread, and the
    /// `Arc` is only so a tab built later and the loop's own turn both name the same store.
    settings: Arc<Mutex<SettingsStore>>,
    /// The logins the browser offers and fills (`vault.rs`).
    vault: Rc<Vault>,
    /// The routes the toolbar's VPN pill stands or falls on.
    vpn: RefCell<Vpn>,
    /// The content blocker (`adblock.rs`): the built-in rules, the switch and the per-tab counts the bar's shield
    /// reports. Initialized from `privacy.content_blocking`, and the only thing that decides a request in the path.
    adblock: RefCell<adblock::AdblockState>,
    /// LN-C174: the tabs Lucina Chat promised a YouTube search to. A tab is in here between the ask and the load that
    /// answers it, and the promise is spent by that one load (`chat.rs`), so a page is never clicked behind a
    /// person's back twice and a tab nobody asked for is not in here at all.
    autoplay: RefCell<HashSet<WebViewId>>,
    /// LN-C175: the address each tab last finished loading, so the allocator is given back what a navigation tore
    /// down once per new document rather than on every completed load - a same-page reload, an iframe and the
    /// `Complete` a redirect chain ends with all land where the tab already stood, and a purge is not free.
    loaded_url: RefCell<HashMap<WebViewId, String>>,
}

/// The routes and, while one is being moved, the ways the answers come back.
///
/// `net` is `None` exactly while `back` is `Some`: bringing a route up waits for a port to answer — a precheck, then
/// up to four seconds for each of the four — and pointing the machine at a tailnet device waits for a daemon that may
/// not be listening, so a switch happens on a thread of its own with the controller in its pocket and the controller
/// returns through `back`. While it is away a second press has nothing to work on and is refused, rather than opening
/// a second forward under one pill.
///
/// `peers` is `Some` while the tailnet is being asked which devices are on it — a second child process, so a second
/// thread, and a press of the pill that must put a menu up whether or not any route can be moved.
///
/// `gateway` is `Some` while the gateway's own answer is owed: a `status` or `auth` press asks the box over ssh —
/// a transport that may refuse or time out — so it too is a thread, and what it heard lands in `gw` rather than
/// becoming a target. What the box says is a fact about a machine on the tailnet, and never a claim about this
/// one's traffic: only a route the controller took lights the pill, and the rows the state is drawn into say so by
/// being unmarked.
///
/// `gw` is the last answer, and only ever an answer: a `ConnectedVerified` there while `target` is `Off` is a box
/// that is connected behind a machine that is not using it, which is what the rows show and the pill does not.
/// A switch clears it when it never mentioned `lubmipc`, and a thread that died before it sent leaves nothing
/// behind but the log line.
///
/// Neither the forward nor the exit node is left standing on the way out of the process: the tunnel's own `Drop`
/// stops what it started, and the controller's clears an exit node it set and no other.
struct Vpn {
    net: Option<VpnController>,
    /// What the thread that was handed the controller sends back: the controller, and which route it ended on —
    /// or the reason it did not get there.
    back: Option<Receiver<(VpnController, Result<VpnTarget, String>)>>,
    /// What the thread that was asked about the tailnet sends back: its answer, or why there was none.
    peers: Option<Receiver<Result<Vec<TailscalePeer>, String>>>,
    /// What the thread that was asked of the gateway sends back: what the box said.
    gateway: Option<Receiver<GatewayState>>,
    /// What the gateway last said, from the ask that asked it — or from the switch that went through `lubmipc`.
    /// The menu's rows read it for the exit's verified address and country; it never lights the pill on its own,
    /// because a box that is connected is not the same claim as this machine routing through it.
    gw: Option<GatewayState>,
    /// What the machine was last known to be going out through, kept out of the controller so the pill and the
    /// menu can be drawn while the controller is on its switch thread.
    target: VpnTarget,
    /// The reason the last switch refused, if it did. The pill's capsule holds two words, so a hostname and an
    /// `ssh` complaint both have to be somebody else's problem — this is the note's.
    why: Option<String>,
}

/// The pill's word for a route, which is the window's own vocabulary (`browser::VPN`, `browser::VPN_ON`) rather than
/// a third spelling of it: anything else the engine sent would be read off `connected` anyway, so the two words are
/// the whole of what a pill can say — and the only two that fit the slot. Which route is in use is the menu's row
/// and the note's business, not the capsule's.
fn vpn_label(target: &VpnTarget) -> &'static str {
    if matches!(target, VpnTarget::Off) { VPN } else { VPN_ON }
}

/// The route in the words a person reads: the log line and the bar's note, and the only place the exit's own name
/// and a refusal's reason reach anyone. A switch that failed says where the traffic still is before it says why,
/// because the half that did work is the part that matters to the next page.
///
/// Nothing here is a secret — the proxy is a loopback port, a tailnet address is the machine's own, and neither
/// child holds a credential, since ssh authenticates from `~/.ssh/config` and the keys under it and tailscale from
/// the daemon already running.
fn vpn_words(target: &VpnTarget, why: Option<&str>) -> String {
    let name = match target {
        VpnTarget::Off => "direct".to_owned(),
        other => other.name().unwrap_or("a route").to_owned(),
    };
    match why {
        Some(why) => format!("VPN still through {name}: {why}"),
        None => format!("VPN: {name}"),
    }
}

/// The menu row's id as the route it names: the four shapes of route the panel offers, and nothing else.
///
/// The device rows are `ts:<ip>:<hostname>`, split from the right because an IPv6 address is made of the same `:`
/// that separates it from the name — `ts:fd7a::22:raffa` is the device at `fd7a::22`, not one at `fd7a::` named
/// `22:raffa`. The address passes [`is_safe_target`] here rather than at the CLI, so that an id that got here from
/// somewhere other than a row says so in the bar instead of reaching `tailscale set`.
///
/// The gateway rows are `lubmi-gw:<CC>:<residential|hosting>`, split the same way: the country is two ASCII
/// letters and the type one of the two words [`IpType::parse`] knows, so an id that got here from somewhere other
/// than a row says so in the bar instead of reaching the remote shell. `lubmi-gw:status` and `lubmi-gw:auth` are
/// not routes — they ask the gateway for its state and open its approval page — and [`vpn_action_of`] is the one
/// place that tells an id which of the three it is.
fn vpn_target_of(id: &str) -> Result<VpnTarget, String> {
    let wrong = || format!("'{id}' is not a route this menu offers");
    if id == "off" {
        return Ok(VpnTarget::Off);
    }
    if id == LUBMI_NAME {
        return Ok(VpnTarget::LubmiMysterium);
    }
    let Some(rest) = id.strip_prefix("lubmi-gw:") else {
        return ts_target_of(id, &wrong);
    };
    let (cc, kind) = rest.split_once(':').ok_or_else(wrong)?;
    let country = match cc.as_bytes() {
        [a, b] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => cc.to_ascii_uppercase(),
        _ => return Err(wrong()),
    };
    let ip_type = IpType::parse(kind).ok_or_else(wrong)?;
    Ok(VpnTarget::LubmiGateway { country, ip_type })
}

/// The `ts:` half of [`vpn_target_of`], kept separate so a row that is not a device row says so before it is
/// split.
fn ts_target_of(id: &str, wrong: &dyn Fn() -> String) -> Result<VpnTarget, String> {
    let rest = id.strip_prefix("ts:").ok_or_else(wrong)?;
    let (ip, hostname) = rest.rsplit_once(':').ok_or_else(wrong)?;
    if !is_safe_target(ip) || !is_safe_target(hostname) {
        return Err(wrong());
    }
    Ok(VpnTarget::TailscaleExit { ip: ip.to_owned(), hostname: hostname.to_owned() })
}

/// What a press of the pill's menu asks for: a route to be put in use, or — for the two gateway rows that are not
/// routes — the gateway's own answer. `status` and `auth` come back as states rather than becoming a target,
/// because neither is where this machine's traffic goes; they are how a person finds out what the box is doing
/// and gets to the approval page without pasting anything.
enum VpnAsk {
    /// The row names a route: put it in use (or take it down, when it is `off`).
    Route(VpnTarget),
    /// `lubmi-gw:status`: ask the gateway which state it is in and say so.
    GatewayStatus,
    /// `lubmi-gw:auth`: open the approval page the gateway names, or say it named none.
    GatewayAuth,
}

fn vpn_action_of(id: &str) -> Result<VpnAsk, String> {
    match id {
        "lubmi-gw:status" => Ok(VpnAsk::GatewayStatus),
        "lubmi-gw:auth" => Ok(VpnAsk::GatewayAuth),
        _ => vpn_target_of(id).map(VpnAsk::Route),
    }
}

/// The panel's rows: the routes that need no device — direct, the old residential forward, and the Mysterium
/// gateway on `lubmipc` under each of its two exit kinds — then the two that ask the gateway something instead of
/// moving this machine, then the ones the tailnet named. The route in use is the marked row, and an ask row never
/// is: nothing about the traffic changed when the box was asked a question.
///
/// `gw` is what the box last said, from the press that asked it or the switch that went through it, and it is only
/// ever shown: it marks no row and lights no pill. A tailnet that could not be read is the same rows without the
/// devices — they are switchable whatever else is true — and the reason is the note's ([`vpn_words`]), sent by
/// whoever asked.
fn route_rows(target: &VpnTarget, peers: &[TailscalePeer], gw: Option<&GatewayState>) -> Vec<VpnPeerItem> {
    let mut rows = vec![
        VpnPeerItem {
            id: "off".to_owned(),
            label: "Off (Direct)".to_owned(),
            detail: "the machine's own route".to_owned(),
            active: matches!(target, VpnTarget::Off),
        },
        VpnPeerItem {
            id: LUBMI_NAME.to_owned(),
            label: "Lubmi Mysterium".to_owned(),
            detail: "residential".to_owned(),
            active: target == &VpnTarget::LubmiMysterium,
        },
        VpnPeerItem {
            id: "lubmi-gw:DE:residential".to_owned(),
            label: "Gateway DE (Residential)".to_owned(),
            detail: gateway_row_detail(IpType::Residential, gw),
            active: target == &VpnTarget::LubmiGateway { country: "DE".to_owned(), ip_type: IpType::Residential },
        },
        VpnPeerItem {
            id: "lubmi-gw:US:residential".to_owned(),
            label: "Gateway US (Residential)".to_owned(),
            detail: gateway_row_detail(IpType::Residential, gw),
            active: target == &VpnTarget::LubmiGateway { country: "US".to_owned(), ip_type: IpType::Residential },
        },
        VpnPeerItem {
            id: "lubmi-gw:DE:hosting".to_owned(),
            label: "Gateway DE (Hosting)".to_owned(),
            detail: gateway_row_detail(IpType::Hosting, gw),
            active: target == &VpnTarget::LubmiGateway { country: "DE".to_owned(), ip_type: IpType::Hosting },
        },
        VpnPeerItem {
            id: "lubmi-gw:US:hosting".to_owned(),
            label: "Gateway US (Hosting)".to_owned(),
            detail: gateway_row_detail(IpType::Hosting, gw),
            active: target == &VpnTarget::LubmiGateway { country: "US".to_owned(), ip_type: IpType::Hosting },
        },
        VpnPeerItem {
            id: "lubmi-gw:status".to_owned(),
            label: "Ask the gateway".to_owned(),
            detail: gateway_ask_detail(gw),
            active: false,
        },
        VpnPeerItem {
            id: "lubmi-gw:auth".to_owned(),
            label: "Approve in a browser".to_owned(),
            detail: approval_row_detail(gw),
            active: false,
        },
    ];
    rows.extend(peers.iter().map(|peer| VpnPeerItem {
        id: format!("ts:{}:{}", peer.ip, peer.hostname),
        label: peer.hostname.clone(),
        detail: if peer.os.is_empty() { peer.ip.clone() } else { format!("{} ({})", peer.ip, peer.os) },
        active: matches!(target, VpnTarget::TailscaleExit { ip, .. } if *ip == peer.ip),
    }));
    rows
}

/// The second line of a gateway row: the kind of exit the row asks for, and that it is one box's shared session
/// rather than a tunnel of this machine's own — plus, when `lubmipc` has been asked and its exit was verified from
/// the public internet, the address and country it actually leaves by. Those last two are the only part of the row
/// that is not a request: the check is what the internet saw, and it is shown whatever the row asked for, because
/// every one of them is the same box.
fn gateway_row_detail(ip_type: IpType, gw: Option<&GatewayState>) -> String {
    let shared = format!("{} exit on {GATEWAY_LABEL} · one session shared with its other clients", ip_type.as_str());
    match gw {
        Some(GatewayState::ConnectedVerified { exit_ip, exit_country, .. }) => {
            format!("{shared} · verified: {exit_ip} ({exit_country})")
        },
        _ => shared,
    }
}

/// The second line of the ask row: what the box last said, or what pressing it will do the first time. The words
/// are the state's own ([`GatewayState::summary_line`]) so that a row and a note never disagree about one answer.
fn gateway_ask_detail(gw: Option<&GatewayState>) -> String {
    match gw {
        Some(state) => state.summary_line(),
        None => format!("asks {GATEWAY_LABEL} over ssh what it is doing, and says so"),
    }
}

/// The second line of the approval row, which is the row a person turns to when a connect says a session must be
/// approved. It never asks for anything to be pasted: the box names a page, and the press opens it in a tab.
///
/// A page is only promised when pressing the row would really open one — [`approval_page`] is the gate the press
/// goes through as well — so a row cannot offer to load an address the engine would refuse.
fn approval_row_detail(gw: Option<&GatewayState>) -> String {
    match gw {
        Some(GatewayState::LoginRequired { auth_url: Some(url), .. }) => match approval_page(url) {
            Some(page) => format!("opens {page} in a new tab"),
            None => format!("{GATEWAY_LABEL} named an address that is not a page to open: {url}"),
        },
        Some(GatewayState::LoginRequired { .. }) => {
            format!("{GATEWAY_LABEL} has named no page yet: asking it again is all there is")
        },
        Some(GatewayState::ConnectedVerified { .. }) => format!("{GATEWAY_LABEL} is approved and its exit is verified"),
        _ => format!("asks {GATEWAY_LABEL} for the page to approve at, if it wants approving"),
    }
}

/// The gateway's approval page, when it named one this browser may open: `https`, and nothing else.
///
/// The address is a line out of a remote machine's output, so a scheme that could run something here — a `file`,
/// a `javascript`, an `http` to a host a log line names — is refused rather than opened, and said to be
/// unopenable instead. The person approves on the page in their own browser; no cookie or token is asked for, and
/// none is carried back, because the next connect is what finds the session good.
fn approval_page(url: &str) -> Option<Url> {
    match Url::parse(url) {
        Ok(url) if url.scheme() == "https" => Some(url),
        _ => None,
    }
}

/// The downloads that have not ended, under the small ids the window knows them by: Servo's ids
/// are UUIDs, which the window has no use for.
#[derive(Default)]
struct Downloads {
    next: Cell<u64>,
    running: RefCell<HashMap<DownloadId, Download>>,
}

struct Download {
    id: u64,
    name: String,
    received: u64,
    total: Option<u64>,
}

impl Downloads {
    fn news(download: &Download, state: DownloadState) -> News {
        News::Download {
            id: download.id,
            name: download.name.clone(),
            received: download.received,
            total: download.total,
            state,
        }
    }

    fn started(&self, servo_id: DownloadId, name: String, total: Option<u64>) -> News {
        let id = self.next.get() + 1;
        self.next.set(id);
        let download = Download {
            id,
            name,
            received: 0,
            total,
        };
        let news = Self::news(&download, DownloadState::Running);
        self.running.borrow_mut().insert(servo_id, download);
        news
    }

    fn progress(&self, servo_id: DownloadId, received: u64, total: Option<u64>) -> Option<News> {
        let mut running = self.running.borrow_mut();
        let download = running.get_mut(&servo_id)?;
        download.received = received;
        download.total = total.or(download.total);
        Some(Self::news(download, DownloadState::Running))
    }

    fn finished(&self, servo_id: DownloadId, result: Result<PathBuf, String>) -> Option<News> {
        let download = self.running.borrow_mut().remove(&servo_id)?;
        let state = match result {
            Ok(path) => DownloadState::Done(path),
            Err(reason) => DownloadState::Failed(reason),
        };
        Some(Self::news(&download, state))
    }

    fn servo_id(&self, id: u64) -> Option<DownloadId> {
        let running = self.running.borrow();
        running
            .iter()
            .find(|(_, download)| download.id == id)
            .map(|(servo_id, _)| *servo_id)
    }
}

impl Delegate {
    fn is_shown(&self, webview: &WebView) -> bool {
        self.shown.get() == Some(webview.id())
    }

    fn event(&self, event: Event) {
        self.events.borrow_mut().push(event);
    }

    /// Milliseconds of this run's own clock, which is what the popup guard's windows are measured against.
    fn ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// The person pressed a button or a key (LN-C158): a fresh activation, which is the only thing that pays for
    /// a tab under `window.open`, and the reason a frame is worth starting ahead of its pace.
    fn user_activation(&self) {
        self.activated.set(Some(self.ms()));
        self.popups.set(0);
    }
}

impl Delegate {
    /// What the tab strip and the window show as `webview`'s title: its document's, else its host.
    fn title_of(&self, webview: &WebView) -> String {
        let url = webview.url().map(|u| u.to_string()).unwrap_or_default();
        let titles = self.titles.borrow();
        match titles.get(&webview.id()) {
            Some(t) => t.shown(&url),
            None => lucinanet_ui::title::title_for(webview.page_title().as_deref(), &url),
        }
    }

    /// The title `webview`'s own document reported, "" when it reported none - what it is, not what was shown before it.
    /// Without the host fallback of `title_of`, for the callers that have a fallback of their own.
    fn document_title_of(&self, webview: &WebView) -> String {
        let titles = self.titles.borrow();
        match titles.get(&webview.id()).and_then(|t| t.document_title()) {
            Some(own) => own.to_owned(),
            None => webview.page_title().unwrap_or_default(),
        }
    }

    fn visits(&self) -> std::sync::MutexGuard<'_, Visits<WebViewId>> {
        self.visits.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn marks(&self) -> std::sync::MutexGuard<'_, Marks> {
        self.marks.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn settings(&self) -> std::sync::MutexGuard<'_, SettingsStore> {
        self.settings.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The theme to build a tab with, and the one a page's `prefers-color-scheme` is answered from: read on the
    /// spot, so a tab made after a press on `about:settings` is born in the new theme and does not need a turn
    /// of the loop to catch up.
    fn theme(&self) -> Theme {
        servo_theme(self.settings().theme())
    }

    /// What a press on `about:settings` asked of the run, now rather than at the next start. The store holds the
    /// answer already - the page wrote the file before it asked for the document - so this is only the engine's
    /// half: the log switch, the zoom the tabs without a row of their own follow, and a walk of the open tabs
    /// for the theme, which the loop does because Servo holds the tabs borrowed here.
    fn apply_settings(&self, apply: settings_page::Apply) {
        if let Some(setting) = apply.error_log {
            // What it says is `errlog_glue`'s, since only it knows whether this session has a writer to switch
            // at all; the file has the value either way, and the page's own notice says that.
            eprintln!("lucinanet: error log: {}", self.errlog.borrow_mut().set_error_log(setting));
        }
        if let Some(percent) = apply.default_zoom {
            // Into `zoom.json`'s default, which is what the pages nobody zoomed open at. The engine keeps that
            // number rather than reading `prefs.json` again, so the two files cannot disagree about a level
            // this run is already obeying (`zoom.rs`).
            self.zoom.borrow_mut().set_default(percent);
        }
        if apply.theme.is_some() || apply.default_zoom.is_some() {
            self.event(Event::SettingsChanged(self.theme()));
        }
        // LN-C170: the blocker's switch follows the file the page just wrote. It is read back from the store rather than
        // carried on `Apply`, so `prefs.json` stays the one place the switch is set and an unrelated chip press simply
        // re-applies the same value at no cost. The shown page's cosmetic rules are re-run by the caller.
        let blocking = self.settings().settings().privacy.content_blocking;
        self.adblock.borrow_mut().set_enabled(blocking);
    }

    /// Whether the page the web view shows is bookmarked.
    fn is_bookmarked(&self, webview: &WebView) -> bool {
        webview.url().is_some_and(|url| self.marks().is_bookmarked(&url))
    }

    /// LN-C020: the pill was pressed, so the menu is asked which routes there are to choose. The six that need no
    /// device and the two that ask the gateway are in the answer whatever the tailnet says; the devices come from
    /// `tailscale status --json`, which is a child process waiting on a daemon, so it is a thread and not a call —
    /// the panel must come up whether or not any route can be moved.
    fn vpn_peers(&self) {
        if self.vpn.borrow().peers.is_some() {
            // Already asked: the row that is owed to the panel is the one it will show.
            return;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("lucinanet-tailnet".to_owned()).spawn(move || {
            let _ = tx.send(discover_peers());
        }) {
            Ok(_) => self.vpn.borrow_mut().peers = Some(rx),
            Err(why) => {
                // No thread, so no devices — and the routes and the asks that need nothing are still worth offering,
                // with the reason the list is short said rather than left to look like an empty tailnet.
                eprintln!("lucinanet: vpn: the tailnet could not be asked: {why}");
                let rows = {
                    let vpn = self.vpn.borrow();
                    route_rows(&vpn.target, &[], vpn.gw.as_ref())
                };
                (self.news)(News::VpnPeers(rows));
                (self.news)(News::Note(format!("No tailnet devices: {why}")));
            },
        }
    }

    /// Whatever the thread that was asked about the tailnet came back with, as the panel's rows. The loop turns at
    /// least every quarter second, so an answer is on the screen within a turn of arriving.
    fn vpn_peers_answered(&self) {
        let answered = {
            let mut vpn = self.vpn.borrow_mut();
            let Some(back) = vpn.peers.as_mut() else { return };
            match back.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(peers) => Some(peers),
                // The thread died with the ask in it, which leaves the panel owed an answer all the same.
                Err(TryRecvError::Disconnected) => None,
            }
        };
        let (peers, why) = match answered {
            Some(Ok(peers)) => (peers, None),
            Some(Err(why)) => (Vec::new(), Some(why)),
            None => (Vec::new(), Some("the device list did not come back".to_owned())),
        };
        let rows = {
            let mut vpn = self.vpn.borrow_mut();
            vpn.peers = None;
            route_rows(&vpn.target, &peers, vpn.gw.as_ref())
        };
        (self.news)(News::VpnPeers(rows));
        if let Some(why) = why {
            eprintln!("lucinanet: vpn: {why}");
            (self.news)(News::Note(format!("No tailnet devices: {why}")));
        }
    }

    /// LN-C018, LN-C020: a row of the menu was chosen. The window says which route it asked for and nothing about
    /// which route it got: a pill that lights for a forward that never came up, or a tailnet device that refused the
    /// traffic, would be saying the bytes are somewhere they are not.
    ///
    /// The switch is not done on this thread either. The residential half waits for a port to answer — a precheck,
    /// then up to four seconds for each of the four routes — and the tailnet half runs a CLI that waits on a daemon,
    /// and this thread is the one that paints. A gateway row is the same kind of wait over ssh, so it too goes to a
    /// thread: [`vpn_gateway`] below.
    fn vpn_choose(&self, id: String) {
        let ask = match vpn_action_of(&id) {
            Ok(ask) => ask,
            Err(why) => {
                eprintln!("lucinanet: vpn: {why}");
                (self.news)(News::Note(why));
                return;
            },
        };
        match ask {
            VpnAsk::GatewayStatus => self.vpn_gateway(LubmiGateway::status),
            VpnAsk::GatewayAuth => self.vpn_gateway(LubmiGateway::auth_start),
            VpnAsk::Route(to) => self.vpn_switch(to),
        }
    }

    /// The route half of a press: take the controller off this thread and hand it to one that will make the move.
    fn vpn_switch(&self, to: VpnTarget) {
        let taken = self.vpn.borrow_mut().net.take();
        let Some(mut net) = taken else {
            // The controller is on the thread moving the last route. A second switch would be two threads setting
            // one machine, and whichever finished last would be the truth the pill told about it.
            eprintln!("lucinanet: vpn: a switch is already on its way");
            (self.news)(News::Note("The last route change is still on its way".to_owned()));
            return;
        };
        let (tx, rx) = mpsc::channel();
        let asked = std::thread::Builder::new().name("lucinanet-vpn".to_owned()).spawn(move || {
            let reached = net.apply(to);
            if let Err(why) = &reached {
                // Both halves of the switch are worth reading whole: which hop refused to open its forward, or what
                // the daemon said when it was told to hand the traffic over.
                eprintln!("lucinanet: vpn: {why}");
            }
            let _ = tx.send((net, reached));
        });
        match asked {
            Ok(_) => {
                let mut vpn = self.vpn.borrow_mut();
                vpn.back = Some(rx);
                vpn.why = None;
                drop(vpn);
                // The pill keeps saying the route that is still in use, because that is what the machine is doing
                // while the switch runs; the answer corrects it as soon as it lands.
                self.vpn_said(false);
            },
            Err(why) => {
                // The closure was dropped without running, and the controller with it — its `Drop` stopping what it
                // started and clearing the exit node it set, so nothing is left standing that nobody owns. A fresh
                // controller takes its place and the pill says what it is: direct.
                eprintln!("lucinanet: vpn: no thread to switch on: {why}");
                self.vpn_reset();
                self.vpn_said(false);
                (self.news)(News::Note(format!("The route could not be changed: {why}")));
            },
        }
    }

    /// Ask the box something that is not a route: what state it is in (`lubmi-gw:status`), or which page a person
    /// has to approve at (`lubmi-gw:auth`, which is the box starting the approval and not this machine answering
    /// one). The ask goes to a thread, because it is ssh over the tailnet and may refuse or time out, and this
    /// thread paints. A second press while one is owed is refused rather than opening a second connection under
    /// one pill; the answer comes back through [`vpn_gateway_answered`].
    fn vpn_gateway(&self, ask: fn(&LubmiGateway) -> GatewayState) {
        if self.vpn.borrow().gateway.is_some() {
            // Already asked: the answer is owed and will land.
            return;
        }
        let (tx, rx) = mpsc::channel();
        match std::thread::Builder::new().name("lucinanet-gateway".to_owned()).spawn(move || {
            let _ = tx.send(ask(&LubmiGateway::new()));
        }) {
            Ok(_) => self.vpn.borrow_mut().gateway = Some(rx),
            Err(why) => {
                eprintln!("lucinanet: vpn: the gateway could not be asked: {why}");
                (self.news)(News::Note(format!("The gateway did not answer: {why}")));
            },
        }
    }

    /// Whatever the thread that was asked of the gateway came back with, as a note and as the state the menu's rows
    /// are drawn from. A `ConnectedVerified` is the only one the pill may read, and it does not: a box that is
    /// connected is not this machine routing through it, which is what a switch says and nothing here does.
    ///
    /// A `LoginRequired` that named a page has it opened in a tab of its own — the person approves in the browser
    /// they already use, and no cookie or token is asked for or carried back from it.
    fn vpn_gateway_answered(&self) {
        let answered = {
            let mut vpn = self.vpn.borrow_mut();
            let Some(back) = vpn.gateway.as_mut() else { return };
            match back.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(state) => Some(state),
                // The thread died before it sent: the ask is owed no longer, and nothing was claimed.
                Err(TryRecvError::Disconnected) => None,
            }
        };
        let state = match answered {
            Some(state) => state,
            None => {
                eprintln!("lucinanet: vpn: the thread that was asked of the gateway died with it");
                self.vpn.borrow_mut().gateway = None;
                return;
            },
        };
        // Checked before the state moves into `Vpn`: an address out of a remote log is opened only when it is
        // https, and said to be otherwise when it is not.
        let page = match &state {
            GatewayState::LoginRequired { auth_url: Some(url), .. } => approval_page(url),
            _ => None,
        };
        let line = match (&page, &state) {
            (Some(url), _) => format!("{} — the approval page is open in a new tab: {url}", state.summary_line()),
            // The box named an address and this browser will not load it: that is said rather than left out,
            // because a person watching for a tab that never came would otherwise think the press did nothing.
            (None, GatewayState::LoginRequired { auth_url: Some(url), .. }) => {
                format!("{} — {url} is not an https address, so no tab was opened", state.summary_line())
            },
            (None, _) => state.summary_line(),
        };
        {
            let mut vpn = self.vpn.borrow_mut();
            vpn.gw = Some(state);
            vpn.gateway = None;
        }
        eprintln!("lucinanet: vpn: {line}");
        (self.news)(News::Note(line));
        if let Some(url) = page {
            self.event(Event::OpenUrl(url));
        }
    }

    /// Whatever the thread that was handed the controller came back with: the controller, and the route it ended
    /// on — which is what was asked for only if every step of the switch worked.
    fn vpn_answered(&self) {
        let answered = {
            let mut vpn = self.vpn.borrow_mut();
            let Some(back) = vpn.back.as_mut() else { return };
            match back.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(answer) => Some(answer),
                // The thread died before it sent, so the controller died with it — again its `Drop`, again no orphan.
                Err(TryRecvError::Disconnected) => None,
            }
        };
        match answered {
            Some((net, reached)) => {
                // What the switch heard from the box, kept for the rows: a route change that never mentioned
                // `lubmipc` has nothing to report about it, which is the controller's rule and now this one's.
                let gw = net.gateway_report().cloned();
                let mut vpn = self.vpn.borrow_mut();
                vpn.net = Some(net);
                vpn.back = None;
                vpn.gw = gw;
                // The controller's own answer, never what was asked for: a `tailscale` that refused to let go of its
                // old exit leaves this engine saying it is still on that exit, because that is the traffic it has.
                let (target, why) = match reached {
                    Ok(target) => (target, None),
                    Err(why) => (vpn.net.as_ref().map(|net| net.target().clone()).unwrap_or(VpnTarget::Off), Some(why)),
                };
                vpn.target = target;
                vpn.why = why;
                drop(vpn);
                self.vpn_said(true);
                // A route refused because the box wants approving first has one more row to press, and saying so
                // is what turns the note from a dead end into the next step.
                let (refused, needs_approval) = {
                    let vpn = self.vpn.borrow();
                    (vpn.why.is_some(), matches!(vpn.gw, Some(GatewayState::LoginRequired { .. })))
                };
                if refused && needs_approval {
                    (self.news)(News::Note(format!(
                        "Press 'Approve in a browser' in this menu to ask {GATEWAY_LABEL} for the page to open"
                    )));
                }
            },
            None => {
                eprintln!("lucinanet: vpn: the thread that was given the route died with it");
                self.vpn_reset();
                self.vpn_said(true);
            },
        }
    }

    /// A controller that nothing has been asked of, back in the pill's hands — and with it nothing the box said,
    /// since the switch that could have heard it is gone.
    fn vpn_reset(&self) {
        let mut vpn = self.vpn.borrow_mut();
        vpn.net = Some(VpnController::new(LubmiConfig::default()));
        vpn.back = None;
        vpn.gw = None;
        vpn.target = VpnTarget::Off;
        vpn.why = None;
    }

    /// The route, once to the log and once to the window's pill. `News::Vpn` is the whole of what the pill knows —
    /// it never follows the press — and with `note` the bar says it in words as well, which is where the exit's own
    /// name and a refusal's reason go: the capsule holds two words, and a hostname is not one of them.
    ///
    /// A press asks for the note. Startup does not: a window that opens with the machine on its own address has
    /// nothing to report about it.
    fn vpn_said(&self, note: bool) {
        let (target, why) = {
            let vpn = self.vpn.borrow();
            (vpn.target.clone(), vpn.why.clone())
        };
        let line = vpn_words(&target, why.as_deref());
        eprintln!("lucinanet: vpn: {line}");
        (self.news)(News::Vpn { connected: target != VpnTarget::Off, label: vpn_label(&target).to_owned() });
        // And into the page the agent reads, since a `status` reply is the other way to ask and has no
        // window to watch: which tunnel the page's traffic goes out by is part of what she is doing.
        if let Some(ax) = &self.ax {
            ax.lock().unwrap().set_vpn(vpn_label(&target));
        }
        if note {
            (self.news)(News::Note(line));
        }
    }

    /// One thing that went wrong, into the page the agent reads beside the log's line. The `status` reply
    /// is how she learns a page broke when nobody is looking at the window, and the words are the page's
    /// own, so they are capped to one short line like everything else written by a document.
    fn ax_error(&self, line: &str) {
        if let Some(ax) = &self.ax {
            ax.lock()
                .unwrap()
                .push_error(errlog_glue::cap_page_text(line, errlog_glue::PAGE_TEXT_MAX_BYTES));
        }
    }

    /// The address `webview` shows, "" when it has none yet. What the error log files an event under.
    fn url_of(&self, webview: &WebView) -> String {
        webview.url().map(|url| url.to_string()).unwrap_or_default()
    }

    /// One of this engine's own documents, as the answer to the request it was asked for.
    fn serve(&self, load: WebResourceLoad, html: String) {
        // `WebResourceResponse::new` is a 200 OK already: these pages exist, and the only thing to add is what
        // they are written in.
        let mut response = servo::WebResourceResponse::new(load.request.url.clone().into_url());
        // The value's type is the map's, so it is parsed rather than named: `http` is not a dependency
        // of this crate, and a literal header value cannot fail to parse.
        let _ = response.headers.insert("content-type", "text/html; charset=utf-8".parse().unwrap());
        let mut intercepted = load.intercept(response);
        intercepted.send_body_data(html.into_bytes());
        intercepted.finish();
    }

    /// LN-C170: the host of the page a view shows, as the blocker keys a pause on. `""` for a page with no address yet,
    /// which no pause covers and no cosmetic rule is scoped to.
    fn page_host(&self, webview: &WebView) -> String {
        Url::parse(&self.url_of(webview))
            .ok()
            .and_then(|url| url.host_str().map(|h| h.to_owned()))
            .unwrap_or_default()
    }

    /// Tell the bar what the blocker is doing on the shown tab: the switch, whether this host is paused and how many
    /// requests this page has stopped. Background tabs get nothing — the shield is the shown tab's.
    fn report_adblock(&self, webview: &WebView) {
        if !self.is_shown(webview) {
            return;
        }
        let host = self.page_host(webview);
        let news = self.adblock.borrow().state_for(&host, webview.id());
        (self.news)(news);
    }

    /// The shown page's cosmetic rules, put in or taken out. A `<style id="lucinet-cosmetic">` carries them, and the
    /// whole rule text goes through `serde_json` so a selector can never close the tag it is written into. Off, paused
    /// or with nothing to hide, the element is removed instead: a blocker that stopped hiding must un-hide.
    fn update_cosmetic(&self, webview: &WebView) {
        if !self.is_shown(webview) {
            return;
        }
        let host = self.page_host(webview);
        let css = {
            let state = self.adblock.borrow();
            if state.is_paused(&host) {
                String::new()
            } else {
                state.cosmetic_css(&host)
            }
        };
        let script = if css.is_empty() {
            "(function(){var s=document.getElementById('lucinet-cosmetic');if(s){s.remove();}})();".to_owned()
        } else {
            let css = serde_json::to_string(&css).unwrap_or_else(|_| "''".to_owned());
            format!(
                "(function(){{var d=document;var s=d.getElementById('lucinet-cosmetic');if(!s){{\
                 s=d.createElement('style');s.id='lucinet-cosmetic';(d.head||d.documentElement).appendChild(s);}}\
                 s.textContent={css};}})();"
            )
        };
        webview.evaluate_javascript(script, |_| {});
    }

    /// Both halves of what a change to the blocker owes the shown page: re-run its cosmetic rules and re-report its state.
    fn apply_adblock_to_shown(&self, webview: &WebView) {
        self.update_cosmetic(webview);
        self.report_adblock(webview);
    }

    /// LN-C174: promise `webview` one click on the first video of a YouTube results page, the next time one of them
    /// finishes loading. The promise is made when the chat sends the tab there and spent by the load that comes back.
    fn arm_autoplay(&self, webview: &WebView) {
        self.autoplay.borrow_mut().insert(webview.id());
    }

    /// Spend the promise, if this tab holds one and this page is the results page it was made for.
    ///
    /// The click cannot happen when the chat is asked: YouTube paints its results some time after the document is
    /// done, so a link looked for at once is not there yet. Waiting for the load is also what keeps the whole thing
    /// honest — the video is started by the page's own link, on the page's own thread, exactly as a hand on the
    /// mouse would start it. Both reads are finished before the cell is borrowed and the script is sent, because a
    /// Servo call made inside a borrow is a re-entrant panic.
    fn spend_autoplay(&self, webview: &WebView) {
        let Ok(url) = Url::parse(&self.url_of(webview)) else { return };
        let on_results = url.host_str().is_some_and(chat::is_youtube_host) && url.path().starts_with("/results");
        if !on_results {
            return;
        }
        let armed = self.autoplay.borrow_mut().remove(&webview.id());
        if armed {
            webview.evaluate_javascript(YOUTUBE_AUTOPLAY_JS, |_| {});
        }
    }
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        // A background tab's frames are not painted: only the shown tab is in `Page`.
        if self.is_shown(&webview) {
            self.frame_ready.set(true);
        }
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        self.tabs_changed.set(true);
        self.titles.borrow_mut().entry(webview.id()).or_default().url_committed();
        self.visits().committed(webview.id(), &url, now_us());
        // The address committed: the host's zoom applies to this tab, which also drops the last host's.
        let wanted = self.zoom.borrow().percent_for(&url);
        if shown_percent(&webview) != wanted {
            webview.set_page_zoom(lucinanet_zoom::factor(wanted));
        }
        if self.is_shown(&webview) {
            (self.news)(News::Zoom(wanted));
        }
        if !self.is_shown(&webview) {
            return;
        }
        if let Some(ax) = &self.ax {
            let mut ax = ax.lock().unwrap();
            ax.set_origin(url.origin().ascii_serialization());
            ax.set_url(url.to_string());
        }
        (self.news)(News::Url(url.to_string()));
        (self.news)(News::Bookmarked(self.marks().is_bookmarked(&url)));
        // A committed address is a new host to report the blocker against, and a fresh page to carry its rules.
        self.apply_adblock_to_shown(&webview);
    }

    fn notify_accessibility_tree_update(&self, webview: WebView, update: servo::accesskit::TreeUpdate) {
        if let Some(ax) = &self.ax
            && self.is_shown(&webview)
        {
            ax.lock().unwrap().apply(update);
        }
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        self.tabs_changed.set(true);
        self.titles.borrow_mut().entry(webview.id()).or_default().title_changed(title.clone());
        self.visits().titled(webview.id(), title.as_deref().unwrap_or_default(), now_us());
        // The engine's own error page is the one load failure this build can see: it keeps the address
        // that failed, so the title is all the embedder gets, and the failed document and its address
        // go to the log together.
        if let Some(title) = &title && crate::visits::is_error_title(title) {
            let url = self.url_of(&webview);
            self.errlog.borrow_mut().failed_document(webview.id(), &url, errlog_glue::error_class(title));
            self.ax_error(&format!("could not load {url}: {}", errlog_glue::error_class(title)));
        }
        if self.is_shown(&webview) {
            (self.news)(News::Title(self.title_of(&webview)));
        }
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        self.tabs_changed.set(true);
        // LN-C170: a document beginning is a fresh count for its tab, whatever else the load does.
        if matches!(status, LoadStatus::Started) {
            self.adblock.borrow_mut().reset_tab(webview.id());
        }
        match status {
            LoadStatus::Started => self.titles.borrow_mut().entry(webview.id()).or_default().load_started(),
            LoadStatus::Complete | LoadStatus::Stopped => {
                self.titles.borrow_mut().entry(webview.id()).or_default().load_ended(webview.page_title());
            },
            _ => {},
        }
        // The error log waits on the load from here: `Started` is the document's own beginning, so the
        // wait is for the rest of the page, and any end of the load ends the wait.
        match status {
            LoadStatus::Started => self.errlog.borrow_mut().load_started(webview.id(), &self.url_of(&webview)),
            LoadStatus::Complete | LoadStatus::Stopped => self.errlog.borrow_mut().load_finished(webview.id()),
            _ => {},
        }
        // LN-C018: a page that finished is a page the vault can be asked about — shown only, and only once its
        // document is there, since the look runs a script to read the form and a background tab's logins are
        // nobody's to fill. What it answers with is `News::PasswordMatch`, which is what puts the row's Fill pill up.
        if matches!(status, LoadStatus::Complete) && self.is_shown(&webview) {
            let url = self.url_of(&webview);
            self.vault.detected(&webview, url);
        }
        if matches!(status, LoadStatus::Complete) {
            let title = self.document_title_of(&webview);
            self.visits().completed(webview.id(), Some(title.as_str()), now_us());
            // A finished document is one the blocker can hide adverts in: its cosmetic rules go in now, shown only.
            self.update_cosmetic(&webview);
            // LN-C174: and one the chat can act on, if it asked for a video and this is the results page it sent
            // the tab to. Asked after the cosmetic rules, so the click finds the page as the person will see it.
            self.spend_autoplay(&webview);
            self.purge_after_navigation(&webview);
        }
        if !self.is_shown(&webview) {
            return;
        }
        // The socket's `wait` and `navigate` answer on this: a load that ended is the thing they wait for.
        if let Some(ax) = &self.ax {
            // Asked before the lock, so no guard is held across a call into Servo, whose replies come back
            // to this delegate on this thread (LN-C164).
            let loaded = loading(&webview);
            ax.lock().unwrap().set_loading(loaded);
        }
        match status {
            LoadStatus::Started => {
                lucinanet_ui::phase("load started");
                lucinanet_ui::memory::FIRST_PAINT.load_started(Instant::now());
                self.sample_depth.set(true);
                self.frames.set(0);
                self.started.set(Some(Instant::now()));
                (self.news)(News::Loading(true));
            },
            LoadStatus::Complete | LoadStatus::Stopped => {
                lucinanet_ui::phase("load complete");
                self.wants_timing.set(true);
                if let Some(at) = self.started.take() {
                    let took_ms = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
                    // A page that took four seconds is the thing a person remembers, so it is worth one
                    // line of their own file — under the library's threshold this costs nothing. Only a
                    // `Complete` is measured: a `Stopped` load ended because someone left, and its length
                    // says more about the person than about the site. The address is read out before the
                    // log is borrowed, because a Servo call made inside a borrow is a re-entrant panic.
                    if matches!(status, LoadStatus::Complete) {
                        let url = self.url_of(&webview);
                        let left = available_mib().unwrap_or(0);
                        self.errlog.borrow().slow_load(&url, took_ms, left);
                    }
                    eprintln!(
                        "lucinanet: load {status:?} in {} ms, rss {}",
                        took_ms,
                        lucinanet_ui::memory::rss_text()
                    );
                }
                (self.news)(News::Loading(false));
            },
            _ => {},
        }
    }

    /// Hands the allocator back the pages the navigation that just landed tore down, once per new document.
    ///
    /// The document a completed load replaced is dead by now, but its freed pages are only *free*: `LowMemory::check`
    /// returns them when the machine runs short, which on a 24 GB Mac it never does, and jemalloc's own decay waits
    /// after that anyway. So `LinkedIn` -> `Reddit` -> `YouTube` kept the heap of all three in the resident set, where
    /// Chromium's page eviction does not (LN-C175).
    fn purge_after_navigation(&self, webview: &WebView) {
        // Read out of Servo before the map is borrowed: a Servo call made inside a borrow re-enters this delegate.
        let url = self.url_of(webview);
        let mut last = self.loaded_url.borrow_mut();
        let stayed = last.get(&webview.id()).is_some_and(|was| *was == url);
        last.insert(webview.id(), url);
        drop(last);
        if !stayed {
            servo_allocator_purge();
        }
    }

    fn notify_history_changed(&self, webview: WebView, urls: Vec<Url>, current: usize) {
        // Every tab keeps its own ledger and its own pages; the depth Servo gets is shared out between them.
        self.sample_depth.set(true);
        let urls: Vec<String> = urls.iter().map(Url::to_string).collect();
        self.history.borrow_mut().entry(webview.id()).or_default().update(&urls, current, history_clock());
        if self.is_shown(&webview) {
            (self.news)(News::History {
                back: webview.can_go_back(),
                forward: webview.can_go_forward(),
            });
        }
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _: Option<String>) {
        self.event(Event::Crashed(webview, reason));
    }

    fn notify_closed(&self, webview: WebView) {
        self.event(Event::Closed(webview));
    }

    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        if self.full.get() {
            // Dropping the request answers Servo with no web view: `window.open` returns null.
            eprintln!("lucinanet: pop-up refused, {MAX_TABS} tabs are open");
            (self.news)(News::Note(format!("A pop-up was blocked: {MAX_TABS} tabs are open")));
            return;
        }
        // LN-C158: the tab has to be paid for by a press. Servo hands the request with no activation of its own
        // on it, so this thread keeps the timestamp of the last one it took (`user_activation`, where the
        // window's own click and keystroke are) and one activation buys one view. A page that opens its tabs from
        // a timer - what `isatissalaam.cyou` did, filling the strip behind the reading while Chrome blocked it -
        // has no press to spend, and every one of its asks is dropped here.
        let now = self.ms();
        if !popup_allowed(now, self.activated.get(), self.popups.get()) {
            eprintln!("lucinanet: pop-up refused, no press behind it");
            if note_popup_block(now, self.popup_noted.get()) {
                self.popup_noted.set(Some(now));
                (self.news)(News::Note("Blocked pop-up window".to_owned()));
            }
            return;
        }
        self.popups.set(self.popups.get() + 1);
        // Built from the request, so the new page keeps its opener; shown as a tab of its own, as servoshell does.
        let webview = request
            .builder(self.context.clone())
            .hidpi_scale_factor(Scale::new(self.scale))
            .delegate(parent.delegate())
            .build();
        born_in(&webview, self);
        self.event(Event::Opened(webview));
    }

    fn show_embedder_control(&self, webview: WebView, control: EmbedderControl) {
        match control {
            EmbedderControl::SimpleDialog(_) | EmbedderControl::SelectElement(_) => {
                self.event(Event::Show(webview, control));
            },
            // Not drawn yet: each is answered "nothing" at once so the page does not wait for it.
            EmbedderControl::ColorPicker(picker) => {
                eprintln!("lucinanet: colour picker refused");
                picker.submit();
            },
            EmbedderControl::FilePicker(picker) => {
                eprintln!("lucinanet: file picker refused");
                picker.dismiss();
            },
            EmbedderControl::ContextMenu(menu) => {
                eprintln!("lucinanet: context menu refused");
                menu.dismiss();
            },
            // Only a notice that a text field has the keyboard; the window's keys already reach it.
            EmbedderControl::InputMethod(_) => log::info!("lucinanet: input method not shown"),
        }
    }

    fn hide_embedder_control(&self, webview: WebView, id: EmbedderControlId) {
        self.event(Event::Hide(webview, id));
    }

    fn show_console_message(&self, webview: WebView, level: ConsoleLogLevel, message: String) {
        if self.console {
            // The flood, which is why the cap exists: a bundle's whole stack arrives in this one
            // string, and a page that throws in a loop wrote 2.2 MB in three seconds. The page's words
            // are capped here and at every other place one of them reaches the log.
            let line = errlog_glue::cap_page_text(&message, errlog_glue::PAGE_TEXT_MAX_BYTES);
            eprintln!("console {level:?}: {line}");
        }
        // Every line the page wrote, not only its uncaught exceptions: `{"op":"console"}` answers from
        // this, and the words that say why a handler never ran are usually a `log` or a `warn`. The
        // level is the engine's own word for it, the url the script that said it, and the message is
        // page text — capped here as everywhere else it reaches, with `PageAx` keeping the newest
        // hundred (`lucinanet_ax::CONSOLE_MAX`).
        if let Some(ax) = &self.ax {
            let url = self.url_of(&webview);
            ax.lock().unwrap().push_console(
                format!("{level:?}"),
                url,
                errlog_glue::cap_page_text(&message, errlog_glue::PAGE_TEXT_MAX_BYTES),
            );
        }
        // An uncaught exception reaches the log and nothing else does: a page's own `console.error` is
        // its opinion, not a fault, and `errlog_glue` reads the engine's `Error at …` shape out of it.
        if !matches!(level, ConsoleLogLevel::Error) {
            return;
        }
        let url = self.url_of(&webview);
        self.errlog.borrow_mut().console(webview.id(), &url, &message);
        // The same line the log gets, for the agent: a page that throws on every load is the reason a
        // button never worked, and `status` is the only place she can hear about it.
        self.ax_error(&format!("{url}: {message}"));
    }

    fn load_web_resource(&self, webview: WebView, load: WebResourceLoad) {
        // `about:home`, `about:errors`, its `Clear` links and the page that asks are the documents this engine
        // serves itself. Servo asks the embedder about a request before it dispatches on the scheme
        // (`components/net/fetch/methods.rs`), which is why an internal page works here and would not
        // through a registered protocol handler: `about` is one of the schemes Servo refuses an
        // embedder (`components/net/protocols/mod.rs`).
        let referrer_is_somebody_elses = load.request.referrer_url.as_ref().is_some_and(|from| {
            matches!(from.scheme(), "http" | "https" | "ftp" | "file")
        });
        // The three cheap gates: a top-level document request, a GET (nothing else this page writes), and no
        // other site's document in front of it. None of the three can tell the bar from a link on a page —
        // see `errlog_glue::Asks` and the section in `docs/specs/wiring-errlog.md` — which is why the confirm
        // step of `about:errors` also needs a token this run minted for one thing and one use.
        let the_person_asked = load.request.is_for_main_frame && load.request.method.as_str() == "GET" && !referrer_is_somebody_elses;
        // The string comparison first, and first of every request: a page's subresources are asked about here
        // too, and all but the one address this answers for are somebody else's.
        if home::is_home(load.request.url.as_str()) {
            // A site's `<iframe src="about:home">` gets nothing at all: the page names the person's bookmarks,
            // and it is only ever the top of a window that has a right to read them. Servo's own `about:`
            // answer is what such a frame gets, the same as for an address this engine does not serve.
            if the_person_asked {
                // The store's newest bookmarks first, all of the ones the panel may list, since the grid is what
                // is left with after the addresses that are not web pages are dropped.
                let bookmarks = self.marks().recent(usize::MAX);
                self.serve(load, home::render(&bookmarks));
            }
            return;
        }
        // `about:settings`, its `?k=v` links and its reset: the same three gates as the two pages above, and
        // the same reason. A site's `<iframe src="about:settings/set?...">` is not the person pressing a chip,
        // and a cross-site referrer is not the person typing an address; the token in the link is the second
        // door, for the case where both gates would otherwise open (`settings_page.rs`).
        if let Some(request) = settings_page::route(load.request.url.as_str()) {
            if the_person_asked {
                let response = self.settings().serve(&request);
                self.apply_settings(response.apply);
                self.serve(load, response.html);
            }
            return;
        }
        // LN-C170: content blocking. The internal documents are answered above and never reach here; this is the seat
        // `lucinanet-blocklist` takes in the live request path. A `Block` cancels the fetch and a `Redirect` serves the
        // empty stub, so a page whose ad loader insists on a script paints its article rather than an error. Both raise
        // this tab's count; only the shown tab reports it back to the bar, and a non-web or main-frame request is allowed
        // inside `decide` before anything is judged (`adblock.rs`).
        //
        // The answer is bound to a name before it is matched, and that is not style: a `match` scrutinee's temporaries
        // live until the whole `match` ends, so writing `match self.adblock.borrow_mut().decide(..)` would hold the
        // `RefMut` across the arms — and both arms report to the bar, which takes its own `borrow()`. The first blocked
        // ad on a shown tab would then panic (`RefCell already mutably borrowed`). `Decision` borrows nothing from this
        // cell (its redirect payload is a `&'static` constant), so the guard can go.
        let decision = self.adblock.borrow_mut().decide(
            load.request.url.as_str(),
            load.request.referrer_url.as_ref().map(|from| from.as_str()).unwrap_or(""),
            load.request.destination,
            load.request.is_for_main_frame,
            webview.id(),
        );
        match decision {
            Decision::Allow => {},
            Decision::Block { .. } => {
                self.report_adblock(&webview);
                let response = servo::WebResourceResponse::new(load.request.url.clone().into_url());
                load.intercept(response).cancel();
                return;
            },
            Decision::Redirect { mime, body, .. } => {
                self.report_adblock(&webview);
                let mut response = servo::WebResourceResponse::new(load.request.url.clone().into_url());
                let _ = response.headers.insert("content-type", mime.parse().unwrap());
                let mut intercepted = load.intercept(response);
                intercepted.send_body_data(body.to_vec());
                intercepted.finish();
                return;
            },
        }
        let Some(request) = errlog_glue::route(load.request.url.as_str()) else { return };
        let html = self.errlog.borrow_mut().serve(&request, the_person_asked);
        self.serve(load, html);
    }

    fn notify_download_started(&self, _: WebView, id: DownloadId, file_name: String, total: Option<u64>) {
        self.event(Event::News(self.downloads.started(id, file_name, total)));
    }

    fn notify_download_progress(&self, _: WebView, id: DownloadId, received: u64, total: Option<u64>) {
        if let Some(news) = self.downloads.progress(id, received, total) {
            self.event(Event::News(news));
        }
    }

    fn notify_download_finished(&self, _: WebView, id: DownloadId, result: Result<PathBuf, String>) {
        if let Err(reason) = &result {
            // The reason quotes the address the page asked to download, which can be a `data:` whose
            // body is the page. What is kept in the download's own state is the whole reason.
            eprintln!(
                "lucinanet: download failed: {}",
                errlog_glue::cap_page_text(reason, errlog_glue::PAGE_TEXT_MAX_BYTES)
            );
        }
        if let Some(news) = self.downloads.finished(id, result) {
            self.event(Event::News(news));
        }
    }
}

/// A tab: its web view, what it asks of the person in the order it asked, and why it crashed if it did.
struct Tab {
    webview: WebView,
    controls: Vec<(u64, EmbedderControl)>,
    crashed: Option<String>,
}

impl Tab {
    fn new(webview: WebView) -> Tab {
        Tab {
            webview,
            controls: Vec::new(),
            crashed: None,
        }
    }
}

/// LN-C170: how much of the shown page's text travels with a chat ask. The local reader only quotes a snippet, and a
/// remote is only worth the tokens it can read; a page longer than this is cut short rather than shipped whole.
const CHAT_PAGE_LIMIT: usize = 8 * 1024;

/// LN-C174: what a finished YouTube results page is asked to do when the chat was told to play something — click the
/// first result's own link, which is how a hand on the mouse starts a video. Nothing is forged: no `?autoplay`
/// parameter, no watch address built here, no player API. The wait is bounded inside the page (three seconds, four
/// looks a second) because YouTube paints its results after its document is done, and a snippet that retried past
/// that would be the browser poking a page the person has already left.
const YOUTUBE_AUTOPLAY_JS: &str = r##"(() => {
  const SEL = 'ytd-video-renderer a#thumbnail[href*="/watch?v="], ytd-video-renderer a#video-title[href*="/watch?v="], a[href^="/watch?v="]';
  const until = Date.now() + 3000;
  const go = () => {
    const list = document.querySelectorAll(SEL);
    for (let i = 0; i < list.length; i++) {
      const r = list[i].getBoundingClientRect();
      if (r.width > 0 && r.height > 0) { list[i].click(); return; }
    }
    if (Date.now() < until) { setTimeout(go, 250); }
  };
  go();
})()"##;

/// LN-C174: `ScrollPage` as the page's own scrolling calls — `0` is the top, `i32::MAX` the bottom and anything else
/// that many viewports down, or up when the number is negative. The number comes from this build's own reading of a
/// command, never from the page, so it is written into the script rather than escaped.
fn scroll_script(amount: i32) -> String {
    if amount == 0 {
        "window.scrollTo(0, 0)".to_owned()
    } else if amount == i32::MAX {
        "window.scrollTo(0, document.documentElement.scrollHeight)".to_owned()
    } else {
        format!("window.scrollBy(0, {amount} * (window.innerHeight || 600))")
    }
}

/// LN-C174: `ClickByText` as a walk of the controls a page offers — a link, a button, a submit input, or anything
/// labelled as either — for the first one on screen that says what the person asked for. A label is matched whole or
/// as a phrase inside it, since a button's text carries its icon's spacing and a cookie dialog's runs to a sentence.
///
/// The words come out of a prompt, so they go through `serde_json` and arrive as one string literal: text that
/// contains a quote, a brace or a `</script>` stays the label it was and never becomes script of its own.
fn click_script(target: &str) -> String {
    let want = serde_json::to_string(target).unwrap_or_else(|_| "\"\"".to_owned());
    format!(
        "(() => {{\
           const want = {want}.replace(/\\s+/g, ' ').trim().toLowerCase();\
           if (!want) return;\
           const list = document.querySelectorAll('a, button, [role=\"button\"], [role=\"link\"], input[type=\"submit\"]');\
           for (let i = 0; i < list.length; i++) {{\
             const el = list[i];\
             const r = el.getBoundingClientRect();\
             if (r.width <= 0 || r.height <= 0) continue;\
             const said = (el.getAttribute('aria-label') || el.textContent || el.value || '')\
               .replace(/\\s+/g, ' ').trim().toLowerCase();\
             if (!said) continue;\
             if (said === want || said.indexOf(want) >= 0) {{ el.click(); return; }}\
           }}\
         }})()"
    )
}

/// What a chat ask comes back with, from the local reader or the Secretary thread: the `id` of the question it answers,
/// the prose for the bubble, the actions to carry out on the tabs and whether this is a failure to show in danger ink.
/// It is the payload the [`Browser::chat_answer`] channel carries, polled at the end of a turn like the route answers.
struct ChatOutcome {
    id: u64,
    text: String,
    actions: Vec<chat::BrowserAction>,
    error: bool,
}

/// The tabs and what they share: one Servo, one rendering context, one delegate.
struct Browser {
    servo: Servo,
    tabs: Tabs<Tab>,
    delegate: Rc<Delegate>,
    user_content: Option<Rc<servo::UserContentManager>>,
    ax: Option<Arc<Mutex<lucinanet_ax::PageAx>>>,
    /// Whether someone reads the accessibility tree: it follows the shown tab.
    ax_on: bool,
    next_control: u64,
    /// The update check's answer, when one is running: the check thread is not allowed to touch the UI, so it
    /// sends a [`News`] here and the loop below hands it over at its own pace. `None` once it has been read.
    update_check: Option<Receiver<News>>,
    /// Whether the one check this session is allowed has been started. The first page the person asks for, and
    /// nothing before it: startup makes no requests at all (`tests/zero-network`).
    update_check_started: bool,
    /// What the last `Cmd::ChatPrompt` will come back with: the local reader answers on the snippet's callback and a
    /// remote Secretary on its own thread, both through this one channel (`chat.rs`). `None` when nothing is owed.
    chat_answer: Option<Receiver<ChatOutcome>>,
}

impl Browser {
    fn news(&self, news: News) {
        (self.delegate.news)(news);
    }

    /// The session's one update check, asked for by the first page out on the web that the person named. Nothing
    /// else starts it - not startup, not the start page, not a page a link opened - and `LUCINANET_UPDATE_CHECK=0`
    /// closes the door. Whatever the check finds, it finds it off this thread; a page that is not http is not a
    /// request for anything, so an address like `file:` leaves the flag alone and the next page still asks.
    fn check_for_update(&mut self, url: &Url) {
        if !matches!(url.scheme(), "http" | "https")
            || self.update_check_started
            || std::env::var("LUCINANET_UPDATE_CHECK").as_deref() == Ok("0")
        {
            return;
        }
        self.update_check_started = true;
        let (out, back) = mpsc::channel();
        crate::updater::spawn_check(crate::updater::CURRENT_VERSION, move |version, at| {
            // A window that closed before the answer came has nobody left to tell.
            let _ = out.send(News::UpdateAvailable { version, url: at });
        });
        self.update_check = Some(back);
    }

    /// What the check thread made of its one request, taken at the end of a turn beside the route answers: an
    /// empty channel and a thread that died without an answer are both silence (`src/updater.rs`).
    fn update_answered(&mut self) {
        let Some(back) = self.update_check.as_mut() else { return };
        let answered = match back.try_recv() {
            // Nothing yet: the check is still running, and the next turn asks again.
            Err(TryRecvError::Empty) => return,
            Ok(news) => Some(news),
            // The thread ended with the request in it: no answer is the same silence as a failed one.
            Err(TryRecvError::Disconnected) => None,
        };
        self.update_check = None;
        if let Some(news) = answered {
            self.news(news);
        }
    }

    /// LN-C170: the tabs and the blocker switch, ready for a chat ask. The page text is empty here: it arrives on the
    /// `request_page_text` callback, which is what `ask_chat` waits on before it answers (`chat.rs`).
    fn chat_context(&self, active_tab_id: u32) -> chat::ChatContext {
        let tabs = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, (id, tab))| chat::TabSummary {
                id,
                index: (index + 1) as u32,
                title: self.delegate.title_of(&tab.webview),
                url: tab.webview.url().map(|u| u.to_string()).unwrap_or_default(),
                active: id == active_tab_id,
            })
            .collect();
        chat::ChatContext { tabs, page_text: String::new(), adblock_enabled: self.delegate.adblock.borrow().is_enabled() }
    }

    /// LN-C170: answer a chat prompt. The reply is built after the shown page's text arrives so a "read this page"
    /// says something true: the local reader answers in that callback, a configured Secretary answers on its own
    /// thread. Neither path blocks the loop, and nothing leaves this machine unless the person has pointed the browser
    /// at a Secretary endpoint (`LUCINA_CHAT_URL` + `_TOKEN`, or `<profile>/lucina-chat.json`).
    fn ask_chat(&mut self, id: u64, prompt: &str, active_tab_id: u32) {
        let mut context = self.chat_context(active_tab_id);
        let prompt = prompt.to_owned();
        let (out, back) = mpsc::channel();
        self.shown().request_page_text(CHAT_PAGE_LIMIT, move |page| {
            let (blocks, _) = crate::pagetext::to_blocks(page);
            context.page_text = blocks
                .iter()
                .flat_map(|block| block.runs.iter().map(|run| run.text.as_str()))
                .collect::<Vec<_>>()
                .join(" ");
            match chat::handle_local(&prompt, &context) {
                // A command the browser carries out itself: no socket is opened, and the answer names what it did.
                Some((text, actions)) => {
                    let _ = out.send(ChatOutcome { id, text, actions, error: false });
                },
                // Not a local command: ask the Secretary if one is configured, else say what the chat can do offline.
                None => match chat::current_config() {
                    Some(config) => {
                        std::thread::spawn(move || {
                            let (text, error) = match chat::ask_remote(&prompt, &context, &config) {
                                Some(text) => (text, false),
                                None => ("Lucina Chat could not reach its Secretary.".to_owned(), true),
                            };
                            let _ = out.send(ChatOutcome { id, text, actions: Vec::new(), error });
                        });
                    },
                    None => {
                        let _ = out.send(ChatOutcome { id, text: chat::fallback_reply(), actions: Vec::new(), error: false });
                    },
                },
            }
        });
        self.chat_answer = Some(back);
    }

    /// LN-C170: what the chat owed, taken at the end of a turn beside the route answers. An empty channel and a thread
    /// that died without an answer are both silence, like the update check. The actions run first, so the note names
    /// tabs as the answer described them.
    fn chat_answered(&mut self) {
        let Some(back) = self.chat_answer.as_mut() else { return };
        let outcome = match back.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Disconnected) => None,
        };
        self.chat_answer = None;
        let Some(outcome) = outcome else { return };
        let actions = outcome.actions.clone();
        self.apply_chat_actions(&actions);
        let note = chat::BrowserAction::notes(&actions);
        self.news(News::ChatReply { id: outcome.id, text: outcome.text, action_note: note, error: outcome.error });
    }

    /// LN-C170: the chat's actions, each turned into the same calls a bar button makes, so the two paths cannot
    /// drift. Nothing here is a raw Servo call the tabs' own methods do not already make.
    fn apply_chat_actions(&mut self, actions: &[chat::BrowserAction]) {
        for action in actions {
            match action {
                chat::BrowserAction::OpenTab(url) => self.open(url.clone()),
                chat::BrowserAction::SelectTab(id) => self.select(*id),
                chat::BrowserAction::CloseTab(id) => self.close(*id),
                chat::BrowserAction::Navigate(url) => self.shown().load(url.clone()),
                chat::BrowserAction::Reload => self.shown().reload(),
                chat::BrowserAction::Back => {
                    self.shown().go_back(1);
                },
                chat::BrowserAction::Forward => {
                    self.shown().go_forward(1);
                },
                chat::BrowserAction::SetAdblock(on) => {
                    self.delegate.adblock.borrow_mut().set_enabled(*on);
                    let webview = self.shown().clone();
                    self.delegate.apply_adblock_to_shown(&webview);
                },
                chat::BrowserAction::ToggleAdblockHost(host) => {
                    self.delegate.adblock.borrow_mut().toggle_host(host);
                    let webview = self.shown().clone();
                    webview.reload();
                    self.delegate.apply_adblock_to_shown(&webview);
                },
                // LN-C174: the ask for a video is the results page plus one promise. The page is opened here, and the
                // click on the first video is left to `spend_autoplay` when that page has actually loaded — asking to
                // play something and asking for a page are the same thing apart from when the video is there to click.
                chat::BrowserAction::PlayYouTube { query, new_tab } => {
                    let Some(url) = chat::youtube_results_url(query) else { continue };
                    let played = if *new_tab {
                        // A tab only earns the promise if the strip had room for it: `open` refuses a full one and
                        // leaves the shown tab where it was, and that page nobody asked to leave is not clicked.
                        let before = self.shown().id();
                        self.open(Some(url));
                        let tab = self.shown().clone();
                        (tab.id() != before).then_some(tab)
                    } else {
                        let tab = self.shown().clone();
                        tab.load(url);
                        Some(tab)
                    };
                    if let Some(webview) = played {
                        self.delegate.arm_autoplay(&webview);
                    }
                },
                chat::BrowserAction::ScrollPage(amount) => {
                    let script = scroll_script(*amount);
                    self.shown().evaluate_javascript(&script, |_| {});
                },
                chat::BrowserAction::ClickByText(target) => {
                    let script = click_script(target);
                    self.shown().evaluate_javascript(&script, |_| {});
                },
            }
        }
    }

    fn shown(&self) -> &WebView {
        &self.tabs.active().expect("there is always a tab").webview
    }

    fn open(&mut self, url: Option<Url>) {
        if self.tabs.is_full() {
            self.news(News::Note(format!("No new tab: {MAX_TABS} are open, close one first")));
            return;
        }
        // A new tab with no address is the start page, which `load_web_resource` answers out of the bookmark
        // store without asking anybody (`home.rs`). A tab closed last is still the blank one (`close`).
        let url = url.unwrap_or_else(home_url);
        let webview = build(&self.servo, &self.delegate, &self.user_content, url);
        self.add(webview);
    }

    fn add(&mut self, webview: WebView) {
        let previous = self.tabs.active_id();
        match self.tabs.open(Tab::new(webview), true) {
            Ok(_) => self.switched(previous),
            // Only the delegate's pop-ups get here past the check in `open`; dropping the web view closes it.
            Err(_) => self.news(News::Note(format!("A pop-up was blocked: {MAX_TABS} tabs are open"))),
        }
    }

    fn select(&mut self, id: u32) {
        let previous = self.tabs.active_id();
        if previous != Some(id) && self.tabs.select(id) {
            self.switched(previous);
            // LN-C018: a page that finished loading in the background was never looked at, and the tab a person
            // moved to is the one their account belongs to. The vault asks nothing of a page it holds no login for.
            let webview = self.shown().clone();
            let url = self.delegate.url_of(&webview);
            self.delegate.vault.detected(&webview, url);
        }
    }

    fn close(&mut self, id: u32) {
        let previous = self.tabs.active_id();
        // A fresh tab is built only when the last one closes, so the browser never stands empty.
        let (servo, delegate, user_content) = (&self.servo, &self.delegate, &self.user_content);
        let fresh = || Tab::new(build(servo, delegate, user_content, blank()));
        let Some(closed) = self.tabs.close(id, fresh) else { return };
        // Its pending dialogs answer Cancel as they drop.
        if self.ax_on && previous == Some(id) {
            closed.webview.set_accessibility_active(false);
        }
        self.delegate.visits().forget(closed.webview.id());
        self.delegate.titles.borrow_mut().remove(&closed.webview.id());
        self.delegate.adblock.borrow_mut().remove_tab(closed.webview.id());
        self.delegate.errlog.borrow_mut().tab_closed(closed.webview.id());
        self.delegate.loaded_url.borrow_mut().remove(&closed.webview.id());
        drop(closed);
        // LN-C175: the one moment its whole document tree is known dead. The machine is not short of memory for the
        // low-memory arm to notice - on a 24 GB Mac it never fires - so what a closed tab freed stayed part of this
        // process's resident set until it quit.
        servo_allocator_purge();
        if previous == Some(id) {
            self.switched(None);
        } else {
            self.tabs_changed();
        }
    }

    /// The window was occluded (`true`) or seen again: the shown tab is hidden as a background tab is, so the
    /// engine throttles its pipelines - no rAF, animations or frames - until the window is seen. This is Chromium's
    /// occlusion tracking (`content/browser/web_contents/web_contents_impl.cc`, `Visibility::OCCLUDED`);
    /// `LUCINANET_DISABLE_BACKGROUNDING_OCCLUDED_WINDOWS=1` keeps the page running, as Chromium's
    /// `--disable-backgrounding-occluded-windows` does.
    fn set_occluded(&mut self, occluded: bool) {
        if std::env::var_os("LUCINANET_DISABLE_BACKGROUNDING_OCCLUDED_WINDOWS").is_some() {
            return;
        }
        let webview = self.shown();
        if occluded {
            webview.hide();
        } else {
            webview.show();
        }
    }

    /// The shown tab changed from `previous`: hide that one, show this one, and tell the window all about it.
    fn switched(&mut self, previous: Option<u32>) {
        if let Some(old) = previous.and_then(|id| self.tabs.get(id)) {
            old.webview.set_focused(false);
            old.webview.hide();
            if self.ax_on {
                old.webview.set_accessibility_active(false);
            }
        }
        let webview = self.shown().clone();
        self.delegate.shown.set(Some(webview.id()));
        webview.show();
        webview.set_focused(true);
        // LN-C170: the new tab's own page needs the cosmetic rules re-run and the bar re-told its switch, pause state
        // and count; a site-level pause bites on the requests this page makes next.
        self.delegate.apply_adblock_to_shown(&webview);
        if let Some(ax) = &self.ax {
            let mut page = ax.lock().unwrap();
            page.clear();
            if let Some(url) = webview.url() {
                page.set_origin(url.origin().ascii_serialization());
                page.set_url(url.to_string());
            }
            self.fill_ax(&mut page);
            // The guard goes before the call into Servo, not after it: `set_accessibility_active` hands the
            // WebView's own root node to `Delegate::notify_accessibility_tree_update` on this thread before
            // it answers, and that reply locks `ax` again (LN-C164).
            drop(page);
            if self.ax_on {
                activate_ax(&self.ax, || webview.set_accessibility_active(true));
            }
        }
        // Its last frame may be long gone from `Page`.
        self.delegate.frame_ready.set(true);
        self.tabs_changed();
        self.news(News::Url(webview.url().map(|u| u.to_string()).unwrap_or_default()));
        self.news(News::Title(self.delegate.title_of(&webview)));
        self.news(News::Loading(loading(&webview)));
        self.news(News::History {
            back: webview.can_go_back(),
            forward: webview.can_go_forward(),
        });
        self.news(News::Zoom(shown_percent(&webview)));
        self.news(News::Bookmarked(self.delegate.is_bookmarked(&webview)));
        if let Some(reason) = self.tabs.active().and_then(|tab| tab.crashed.clone()) {
            self.news(News::Crashed(reason));
        }
        self.control();
    }

    /// What the shown tab is, for the page the agent's socket reads: the window it paints in, whether
    /// a load is in flight, and the strip. `PageAx` is the only thing this thread and that socket share,
    /// so anything a reply needs has to come through it.
    fn fill_ax(&self, ax: &mut lucinanet_ax::PageAx) {
        if let Some(viewport) = self.ax_viewport() {
            ax.set_viewport(viewport);
        }
        ax.set_loading(loading(self.shown()));
        ax.set_tabs(self.ax_tabs());
    }

    /// Push the shown tab's state into the page now, for a request that only asks (wait, find).
    fn ax_state(&self) {
        if let Some(ax) = &self.ax {
            self.fill_ax(&mut ax.lock().unwrap());
        }
    }

    /// The window the shown tab paints into, as `[x, y, width, height]` in the CSS pixels the tree's
    /// own bounds are in: Servo reports the rendering context's size in device pixels. The tree carries
    /// no scroll offset to the embedder, so `y` stays at the document's top and a snapshot names the
    /// nodes below it instead of guessing where they are.
    fn ax_viewport(&self) -> Option<[i32; 4]> {
        let webview = self.shown();
        let size = webview.size();
        let dpr = webview.device_pixels_per_css_pixel().get();
        if dpr <= 0.0 || size.width <= 0.0 || size.height <= 0.0 {
            return None;
        }
        let css = |device: f32| (device / dpr).round().clamp(0.0, i32::MAX as f32) as i32;
        Some([0, 0, css(size.width), css(size.height)])
    }

    /// The strip as the `tabs` reply shows it: the number a person counts, what the tab is called, and
    /// whether it is the one on screen.
    fn ax_tabs(&self) -> Vec<lucinanet_ax::Tab> {
        let active = self.tabs.active_id();
        self.tabs
            .iter()
            .map(|(id, tab)| {
                lucinanet_ax::Tab::new(
                    u64::from(id),
                    tab.webview.url().map(|u| u.to_string()).unwrap_or_default(),
                    self.delegate.title_of(&tab.webview),
                    Some(id) == active,
                    loading(&tab.webview),
                )
            })
            .collect()
    }

    /// `{"op":"navigate"}`: the shown tab loads the address, as the url bar's Enter does, and the visit
    /// is filed as typed so the history and the error log wait on it like any other load.
    fn agent_navigate(&mut self, url: &str) {
        let Ok(parsed) = Url::parse(url) else {
            // Nothing loads, so there is nothing to wait for: the page says it is idle at once, and the
            // window says why the way a refused address does.
            self.news(News::Note(format!("Cannot open {url}")));
            self.ax_state();
            return;
        };
        let shown = self.shown().clone();
        self.delegate.visits().intend(shown.id(), How::Typed { search: false });
        self.delegate.errlog.borrow_mut().load_started(shown.id(), &parsed.to_string());
        shown.load(parsed);
    }

    /// `{"op":"tabs"}`, on the strip this window shows: `id` is the number a person counts, and a
    /// switch or close may name a tab by its address instead, for a caller that has only that.
    fn agent_tabs(&mut self, op: &str, id: Option<u64>, url: Option<&str>) {
        let wanted = id.map(|id| id as u32).or_else(|| {
            url.and_then(|url| self.tabs.find(|tab| tab.webview.url().is_some_and(|u| u.as_str() == url)))
        });
        // The note says what was asked for, since the reply's `done: false` cannot.
        let named = match (id, url) {
            (Some(id), _) => format!("tab {id}"),
            (None, Some(url)) => url.to_string(),
            (None, None) => "that tab".to_string(),
        };
        match op {
            "new" => self.open(url.and_then(|url| Url::parse(url).ok())),
            "switch" => match wanted {
                Some(id) => self.select(id),
                None => self.news(News::Note(format!("No {named} to switch to"))),
            },
            "close" => match wanted {
                Some(id) => self.close(id),
                None => self.news(News::Note(format!("No {named} to close"))),
            },
            // `list` asks for nothing of the engine: the strip is already where the reply reads it.
            _ => {},
        }
        // `open`, `select` and `close` push the strip themselves; this covers the answers that do not.
        self.ax_state();
    }

    /// `{"op":"back"|"forward"|"reload"}`: a step of the shown tab's own session history, taken through
    /// the same `apply` as the window's Back, Forward and Reload, so a traversal is filed as one and the
    /// download gates stay where they are. The socket waits for the page the way a `navigate` does.
    fn agent_history(&mut self, action: lucinanet_ax::HistoryAction) {
        let cmd = match action {
            lucinanet_ax::HistoryAction::Back => Cmd::Back,
            lucinanet_ax::HistoryAction::Forward => Cmd::Forward,
            lucinanet_ax::HistoryAction::Reload => Cmd::Reload,
        };
        if !matches!(action, lucinanet_ax::HistoryAction::Reload) {
            self.delegate.visits().intend(self.shown().id(), How::Traversal);
        }
        apply(self.shown(), cmd, &self.delegate.news, &self.delegate.downloads);
        // The mirror first and the mark last, for the opposite order would undo the wait: the socket has
        // already said a load is in flight, and the page being left still answers "complete" until Servo
        // reports the traversal, so mirroring after would clear the promise the wait is held to.
        self.ax_state();
        if let Some(ax) = &self.ax {
            ax.lock().unwrap().history_pending();
        }
    }

    /// `{"op":"press"}`: one key to whatever the page has focused, sent exactly as the window's own typing
    /// is — a down and an up, no code, no modifiers (`Cmd::Key`). The socket lets through only the nine
    /// names of `lucinanet_ax::PRESS_KEYS`; one that reaches here unmapped means the two lists diverged,
    /// and nothing is pressed.
    fn agent_press(&self, name: &str) {
        let Some(key) = press_key_of(name) else {
            eprintln!("lucinanet: accessibility: no key named {name}");
            return;
        };
        let webview = self.shown().clone();
        for state in [KeyState::Down, KeyState::Up] {
            webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(
                state,
                key.clone(),
                Code::Unidentified,
                Location::Standard,
                Modifiers::empty(),
                false,
                false,
            )));
        }
    }

    /// `{"op":"eval"}`: one expression, run in the page shown. Script is the engine's and the tree holds
    /// none of it, so this is the only way to ask what the page itself knows. The answer is whatever it
    /// evaluated to, as JSON ([`js_json`]), and what the page threw comes back as the refusal's own
    /// reason: a diagnosis that says "undefined" for a `ReferenceError` is worse than one that says
    /// nothing. The socket waits ten seconds for this reply and answers `eval_failed` when it does not
    /// come — a page that never finishes a script is a fact worth knowing too.
    fn agent_eval(
        &self,
        expr: &str,
        reply: mpsc::Sender<Result<serde_json::Value, String>>,
    ) {
        self.shown().evaluate_javascript(expr, move |answer| {
            let _ = reply.send(answer.map(js_json).map_err(|why| js_refusal(&why)));
        });
    }

    /// `{"op":"inspect"}`: the hit-test stack at a point, what a selector matched, or what could be
    /// covering the window. Rects and computed styles are layout's, not the tree's, so one self-contained
    /// script ([`inspect_script`]) asks the page for them and stringifies the answer, which becomes the
    /// JSON a reply carries ([`inspect_answer`]). CSS pixels both ways: the point in, the rects out.
    fn agent_inspect(
        &self,
        mode: lucinanet_ax::InspectMode,
        reply: mpsc::Sender<Result<serde_json::Value, String>>,
    ) {
        let script = inspect_script(&mode);
        self.shown().evaluate_javascript(script, move |answer| {
            let _ = reply.send(inspect_answer(answer));
        });
    }

    /// `{"op":"click_at"}`: a real press and release at a point, for the place a node id does not reach —
    /// the corner of a banner the tree never named, the cookie dialog painted over the button. The point
    /// is in the CSS pixels the tree's bounds are in, and `Cmd::Button` is in the window's device pixels
    /// (the pointer as winit reports it, less the page's own origin), so it is scaled by the same factor
    /// [`Browser::ax_viewport`] divides the window's size by. What the page did in answer is mirrored,
    /// exactly as a `press` mirrors it.
    fn agent_click_at(&self, x: f32, y: f32) {
        let webview = self.shown();
        let dpr = webview.device_pixels_per_css_pixel().get();
        if !dpr.is_finite() || dpr <= 0.0 {
            eprintln!("lucinanet: accessibility: no scale factor to click at ({x}, {y}) with");
            self.ax_state();
            return;
        }
        let (x, y) = (x * dpr, y * dpr);
        for down in [true, false] {
            apply(
                webview,
                Cmd::Button { down, x, y },
                &self.delegate.news,
                &self.delegate.downloads,
            );
        }
        self.ax_state();
    }

    /// One zoom step on the shown tab: from the level it shows, by the Firefox table, kept for its host.
    fn zoom(&mut self, step: ZoomStep) {
        let webview = self.shown().clone();
        let Some(url) = webview.url() else { return };
        let new = self.delegate.zoom.borrow_mut().step(&url, shown_percent(&webview), step);
        webview.set_page_zoom(lucinanet_zoom::factor(new));
        self.news(News::Zoom(new));
    }

    /// The star on the shown tab: its bookmarks go if it has any, else it gets one. The window is told the outcome either way,
    /// and why when the star refused.
    fn toggle_bookmark(&mut self) {
        let webview = self.shown().clone();
        let outcome = match webview.url() {
            Some(url) => {
                // The document's own title, "" when it has none, so the star is never named after the page shown before it.
                let title = self.delegate.document_title_of(&webview);
                self.delegate.marks().toggle(&url, &title, now_us())
            },
            None => Toggled::Refused(crate::marks::Refusal::NotBookmarkable),
        };
        if let Toggled::Refused(why) = outcome {
            self.news(News::Note(why.note()));
        }
        self.news(News::Bookmarked(self.delegate.is_bookmarked(&webview)));
    }

    fn tabs_changed(&self) {
        self.delegate.tabs_changed.set(false);
        self.delegate.full.set(self.tabs.is_full());
        let tabs = self
            .tabs
            .iter()
            .map(|(id, tab)| {
                let url = tab.webview.url().map(|u| u.to_string()).unwrap_or_default();
                TabInfo {
                    id,
                    title: self.delegate.title_of(&tab.webview),
                    registrable_domain: crate::domains::registrable_domain_of(&url),
                    url,
                    loading: loading(&tab.webview),
                }
            })
            .collect();
        // The error log files an event under the tab number a person counts in the strip, and only the
        // strip knows them; the map is rebuilt whole, so a closed tab leaves nothing behind.
        self.delegate.errlog.borrow_mut().remember_tabs(self.tabs.iter().map(|(id, tab)| (tab.webview.id(), id)));
        // The socket's `tabs` answers from the page, so the strip is copied there as it is drawn here.
        if let Some(ax) = &self.ax {
            self.fill_ax(&mut ax.lock().unwrap());
        }
        self.news(News::Tabs {
            tabs,
            active: self.tabs.active_id().unwrap_or(0),
        });
    }

    /// Tell the window what the shown tab asks now, if anything.
    fn control(&self) {
        let tab = self.tabs.active();
        let control = tab.and_then(|tab| tab.controls.first().and_then(|(id, c)| describe(*id, &tab.webview, c)));
        self.news(News::Control(control));
    }

    fn tab_of(&self, webview: &WebView) -> Option<u32> {
        self.tabs.find(|tab| tab.webview.id() == webview.id())
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Opened(webview) => self.add(webview),
            Event::Closed(webview) => {
                if let Some(id) = self.tab_of(&webview) {
                    self.close(id);
                }
            },
            Event::Show(webview, control) => {
                let Some(id) = self.tab_of(&webview) else { return };
                let number = self.next_control;
                self.next_control += 1;
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.controls.push((number, control));
                }
                if self.tabs.active_id() == Some(id) {
                    self.control();
                }
            },
            Event::Hide(webview, servo_id) => {
                let Some(id) = self.tab_of(&webview) else { return };
                if let Some(tab) = self.tabs.get_mut(id) {
                    // Servo ignores an answer after this, so the control is dropped without one.
                    tab.controls.retain(|(_, c)| c.id() != servo_id);
                }
                if self.tabs.active_id() == Some(id) {
                    self.control();
                }
            },
            Event::Crashed(webview, reason) => {
                let Some(id) = self.tab_of(&webview) else { return };
                // A dead pipeline is the engine's own fault on a page, and the page is the whole of
                // what the log is allowed to know about it.
                let url = self.delegate.url_of(&webview);
                self.delegate.errlog.borrow_mut().crashed(id, &url, &reason);
                self.delegate.ax_error(&format!("{url}: {reason}"));
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.crashed = Some(reason.clone());
                }
                if self.tabs.active_id() == Some(id) {
                    self.news(News::Crashed(reason));
                }
            },
            // A download's, out whatever tab started it: the strip shows them all.
            Event::News(news) => self.news(news),
            // `about:settings` moved the theme or the default zoom, and a tab keeps the theme it was last given
            // and the level it was drawn at: every one of them open is told, which is the difference between a
            // setting and a preference. `WebView`'s two calls take `&self`, so the strip's own order is kept and
            // the tabs are not rebuilt. The zoom follows the rule the setting already has - a tab whose page is
            // where the default puts it follows the new number, and one the person zoomed by hand keeps its
            // host's row, as Firefox's `_onContentPrefChanged` and `lucinanet-zoom`'s `site.rs` both have it.
            Event::SettingsChanged(theme) => {
                // The shell background is the process's preference and not a per-tab one, so it moves once here and
                // every tab reads the new colour from its next paint on. It goes before the walk because
                // `notify_theme_change` is what schedules that paint (`shell_bg_for_theme`). `get`'s read guard is
                // dropped at the end of the statement, which is the one thing to keep: `set` takes the same lock.
                let mut preferences = servo::prefs::get().clone();
                preferences.shell_background_color_rgba = shell_bg_for_theme(theme);
                servo::prefs::set(preferences);
                let shown = self.shown().clone();
                // The levels are read once, before any web view is touched: a `RefCell` borrow held across a
                // call into Servo would be a panic waiting for a delegate hook to fire on the way in.
                let zoom = self.delegate.zoom.borrow().clone();
                for (_, tab) in self.tabs.iter() {
                    tab.webview.notify_theme_change(theme);
                    let Some(url) = tab.webview.url() else { continue };
                    let wanted = zoom.percent_for(&url);
                    if shown_percent(&tab.webview) != wanted {
                        tab.webview.set_page_zoom(lucinanet_zoom::factor(wanted));
                    }
                }
                // The bar's number is the shown tab's, and it moved with the rest of them. A tab with no
                // address yet is at the default, which is the number the setting just chose.
                let percent = match shown.url() {
                    Some(url) => zoom.percent_for(&url),
                    None => zoom.default_percent(),
                };
                self.news(News::Zoom(percent));
            },
            // The gateway's approval page, which the menu's `auth` row asked for: a tab like any other, and the
            // one thing in this browser that a person has to sign into by hand.
            Event::OpenUrl(url) => self.open(Some(url)),
        }
    }

    fn answer(&mut self, number: u64, answer: Answer) {
        let Some(id) = self.tabs.find(|tab| tab.controls.iter().any(|(n, _)| *n == number)) else { return };
        let Some(tab) = self.tabs.get_mut(id) else { return };
        let Some(at) = tab.controls.iter().position(|(n, _)| *n == number) else { return };
        let (_, control) = tab.controls.remove(at);
        match (control, answer) {
            (EmbedderControl::SimpleDialog(SimpleDialog::Alert(dialog)), _) => dialog.confirm(),
            (EmbedderControl::SimpleDialog(SimpleDialog::Confirm(dialog)), Answer::Ok(_)) => dialog.confirm(),
            (EmbedderControl::SimpleDialog(SimpleDialog::Prompt(mut dialog)), Answer::Ok(text)) => {
                if let Some(text) = text {
                    dialog.set_current_value(&text);
                }
                dialog.confirm();
            },
            (EmbedderControl::SimpleDialog(dialog), _) => dialog.dismiss(),
            (EmbedderControl::SelectElement(mut select), Answer::Chose(option)) => {
                select.select(vec![option]);
                select.submit();
            },
            // Dropped, a `<select>` keeps what it had: that is Cancel.
            (other, _) => drop(other),
        }
        if self.tabs.active_id() == Some(id) {
            self.control();
        }
    }
}

fn build(servo: &Servo, delegate: &Rc<Delegate>, user_content: &Option<Rc<servo::UserContentManager>>, url: Url) -> WebView {
    let mut builder = WebViewBuilder::new(servo, delegate.context.clone());
    if let Some(manager) = user_content {
        builder = builder.user_content_manager(manager.clone());
    }
    let webview = builder
        .url(url)
        .hidpi_scale_factor(Scale::new(delegate.scale))
        .delegate(delegate.clone())
        // What a page's paste reads and a page's copy writes: the system clipboard, and a `paste-trace` line
        // when either is refused (`clipboard.rs`). Servo's own default would do the same transfer silently.
        .clipboard_delegate(crate::clipboard::shared())
        .build();
    born_in(&webview, delegate);
    webview
}

/// The two switches of `about:settings` a web view is born under rather than catches up to: the theme it paints
/// with, and the level a page it has not loaded yet is worth showing at. A page's `prefers-color-scheme` is
/// answered from the theme the embedder last notified, so a tab built without this paints its first frame light
/// however the person set the browser; the internal pages read the same rule for their own palette (`home.rs`,
/// `settings_page.rs`). The zoom is the *default* and not a host's row - `notify_url_changed` puts the row over
/// it the moment an address commits. A pop-up is built by Servo's request and not by `build`, so both call this.
fn born_in(webview: &WebView, delegate: &Delegate) {
    webview.notify_theme_change(delegate.theme());
    let default = delegate.zoom.borrow().default_percent();
    if shown_percent(webview) != default {
        webview.set_page_zoom(lucinanet_zoom::factor(default));
    }
}

/// The theme Servo is told about: Night Mode, or light. `settings_page::night_mode` is the rule the page and the
/// engine share so that the two cannot disagree about what "as the build ships" means - and this build has no
/// system theme to ask, so it ships dark.
fn servo_theme(theme: lucinanet_settings::Theme) -> Theme {
    if settings_page::night_mode(theme) { Theme::Dark } else { Theme::Light }
}

/// The colour the shell is painted with, which is what a page that paints nothing shows its text on: Servo
/// clears the viewport to it (`paint::painter`), and it is the default background of a root box whose own
/// `background-color` is transparent (`layout::display_list`). A plain HTML document - a server's `404 Not
/// Found`, an error page, a page whose CSS failed to load - is all transparent `html` and `body`, so its text
/// lands here and nowhere else. Servo ships white, and Night Mode's `CanvasText` is `#e8e8e8`, so an unstyled
/// page read near-white on white: 1.22:1, not readable (LN-C065). Dark answers with the surface the internal
/// pages already use - `home.rs` and `settings_page.rs` both paint `#16161b` - and light keeps the white.
fn shell_bg_for_theme(theme: Theme) -> [f64; 4] {
    match theme {
        Theme::Dark => [22.0 / 255.0, 22.0 / 255.0, 27.0 / 255.0, 1.0],
        Theme::Light => [1.0, 1.0, 1.0, 1.0],
    }
}

/// The page zoom a web view shows now, in whole percent.
fn shown_percent(webview: &WebView) -> lucinanet_zoom::Percent {
    (webview.page_zoom() * 100.0).round() as lucinanet_zoom::Percent
}

/// Stopped counts as done, as the bar's reload button has it.
fn loading(webview: &WebView) -> bool {
    matches!(webview.load_status(), LoadStatus::Started | LoadStatus::HeadParsed)
}

/// Turn accessibility on — `activate` is the call that does it — and record which tree is the WebView's own
/// wrapper. Nothing of the `ax` guard is on the stack while `activate` runs: Servo answers
/// `WebViewDelegate::notify_accessibility_tree_update` from inside `set_accessibility_active`, on the thread
/// that called it, and that reply locks `ax` to `apply` the update. A guard held across the call waited on a
/// lock the same thread already owned, which is how switching tabs stopped the engine thread for good
/// (LN-C164).
fn activate_ax(
    ax: &Option<Arc<Mutex<lucinanet_ax::PageAx>>>,
    activate: impl FnOnce() -> Option<servo::accesskit::TreeId>,
) {
    match activate() {
        Some(tree_id) => {
            if let Some(page) = ax {
                page.lock().unwrap().set_webview_tree(tree_id);
            }
        },
        None => eprintln!("lucinanet: accessibility could not be turned on"),
    }
}

fn blank() -> Url {
    Url::parse("about:blank").expect("a valid URL")
}

/// A control as plain data for the window, which cannot hold Servo's objects. Only dialogs and `<select>`s
/// are kept for the window (`show_embedder_control`).
fn describe(number: u64, webview: &WebView, control: &EmbedderControl) -> Option<Control> {
    let control = match control {
        EmbedderControl::SelectElement(select) => {
            let rect = select.position();
            let option = |o: &SelectElementOption| SelectItem::Option {
                id: o.id,
                label: o.label.clone(),
                disabled: o.is_disabled,
            };
            let mut items = Vec::new();
            for entry in select.options() {
                match entry {
                    SelectElementOptionOrOptgroup::Option(o) => items.push(option(o)),
                    SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                        items.push(SelectItem::Group(label.clone()));
                        items.extend(options.iter().map(option));
                    },
                }
            }
            Control::Select {
                id: number,
                at: (rect.min.x, rect.min.y, rect.width(), rect.height()),
                items,
                selected: select.selected_options(),
            }
        },
        EmbedderControl::SimpleDialog(dialog) => {
            let kind = match dialog {
                SimpleDialog::Alert(_) => DialogKind::Alert,
                SimpleDialog::Confirm(_) => DialogKind::Confirm,
                SimpleDialog::Prompt(prompt) => DialogKind::Prompt(prompt.current_value().to_owned()),
            };
            // An opaque origin (a data: URL, say) shows the whole address's scheme, never the page's own words.
            let origin = webview
                .url()
                .map(|url| match url.origin() {
                    origin @ url::Origin::Tuple(..) => origin.ascii_serialization(),
                    url::Origin::Opaque(_) => format!("{}:", url.scheme()),
                })
                .unwrap_or_default();
            Control::Dialog {
                id: number,
                origin,
                message: dialog.message().to_owned(),
                kind,
            }
        },
        _ => return None,
    };
    Some(control)
}

const NAVIGATION_TIMING: &str = "JSON.stringify(performance.getEntriesByType('navigation').concat(performance.getEntriesByType('paint')).map(e => [e.name, e.domainLookupStart, e.domainLookupEnd, e.connectStart, e.secureConnectionStart, e.connectEnd, e.requestStart, e.responseStart, e.responseEnd, e.domInteractive, e.domContentLoadedEventEnd, e.domComplete, e.loadEventEnd, e.startTime]))";

/// The head of every `inspect` script: the one way an element of the live page is described, so that the
/// three modes answer the same question about it. Rects and computed styles are layout's, not the tree's —
/// which is why the page has to be asked for them at all. `style(el, html)` carries the `outerHTML` snippet
/// only for the modes that name elements rather than a point, cut to 240 bytes: enough to tell a consent
/// wall's `div` from the page's own, not enough for one answer to be a bundle.
const INSPECT_JS: &str = r##"(() => {
  const n = (v) => Math.round(v * 100) / 100;
  const style = (el, html) => {
    const c = getComputedStyle(el);
    const r = el.getBoundingClientRect();
    const o = {
      tag: el.tagName.toLowerCase(),
      id: el.id || "",
      class: typeof el.className == "string" ? el.className : "",
      rect: [n(r.x), n(r.y), n(r.width), n(r.height)],
      position: c.position,
      zIndex: c.zIndex,
      backgroundColor: c.backgroundColor,
      opacity: c.opacity,
      pointerEvents: c.pointerEvents,
      display: c.display,
      visibility: c.visibility,
    };
    if (html) { o.html = (el.outerHTML || "").slice(0, 240); }
    return o;
  };
"##;

/// The tail: the head above opens an arrow function, and the mode's body is its return.
const INSPECT_JS_END: &str = "})()";

/// `{"op":"inspect","overlays":true}`: what could be standing over the page. Only HTML elements count — an
/// SVG or a foreign object is not what covers a button — and `display: none` covers nothing at all. The two
/// bounds on the walk are not decoration: every element costs a style read on the page's own thread, and
/// the socket waits ten seconds for this answer, so a page of ten thousand nodes is not walked to the last
/// one; and thirty overlays is already more than anyone reads. A `z-index` of `auto` parses to `NaN`, which
/// is never `>= 100`, and a `backgroundColor` with no alpha channel is opaque.
const INSPECT_OVERLAYS: &str = r##"  const alpha = (c) => {
    const m = /rgba?\(([^)]*)\)/.exec(c || "");
    if (!m) { return 1; }
    const p = m[1].trim().split(/[\s,\/]+/).filter((s) => s.length > 0);
    if (p.length < 4) { return 1; }
    const a = parseFloat(p[3]);
    return Number.isNaN(a) ? 1 : a;
  };
  const screen = (window.innerWidth || 0) * (window.innerHeight || 0);
  const out = [];
  let walked = 0;
  for (const el of document.querySelectorAll("*")) {
    if (el.namespaceURI !== "http://www.w3.org/1999/xhtml") { continue; }
    if (++walked > 10000) { break; }
    const c = getComputedStyle(el);
    if (c.display === "none") { continue; }
    const r = el.getBoundingClientRect();
    const stuck = c.position === "fixed" || c.position === "sticky" || c.position === "absolute";
    const raised = parseFloat(c.zIndex) >= 100 && alpha(c.backgroundColor) > 0;
    if ((stuck && r.width * r.height >= screen * 0.5) || raised) {
      out.push(style(el, true));
      if (out.length >= 32) { break; }
    }
  }
  return JSON.stringify(out);
"##;

/// The one script a given `inspect` mode runs. Each body is self-contained: it rides on
/// [`INSPECT_JS`], which is where an element is described, and stringifies its own answer, which is what
/// [`inspect_answer`] reads back.
fn inspect_script(mode: &lucinanet_ax::InspectMode) -> String {
    let body = match mode {
        // The stack at a point, topmost first — what a click there would actually reach.
        lucinanet_ax::InspectMode::At { x, y } => format!(
            "  return JSON.stringify(Array.from(document.elementsFromPoint({x}, {y})).map((el) => style(el, false)));"
        ),
        // The elements a selector matched. Quoted through JSON, because a JSON string literal is a
        // JavaScript one too: a selector carrying a quote, a backslash or a newline stays one argument and
        // never becomes script. A selector the page cannot parse throws, and the refusal says so in the
        // page's own words.
        lucinanet_ax::InspectMode::Selector { selector, limit } => {
            let quoted = serde_json::to_string(selector).unwrap_or_else(|_| r#""""#.to_string());
            format!(
                "  return JSON.stringify(Array.from(document.querySelectorAll({quoted})).slice(0, {limit}).map((el) => style(el, true)));"
            )
        },
        lucinanet_ax::InspectMode::Overlays => INSPECT_OVERLAYS.to_string(),
    };
    format!("{INSPECT_JS}{body}\n{INSPECT_JS_END}")
}

/// A page's answer as the JSON a reply carries. The engine hands back its own `JSValue` tree, and this is
/// the one place it becomes `serde_json::Value`: strings are page text and are capped like all the rest of
/// them (a bundle that throws hands back its whole stack trace), and `NaN` and `Infinity` become null the
/// way `JSON.stringify` makes them null, since JSON has no number that is neither.
fn js_json(js: JSValue) -> serde_json::Value {
    match js {
        JSValue::Null | JSValue::Undefined => serde_json::Value::Null,
        JSValue::Boolean(on) => serde_json::Value::Bool(on),
        JSValue::Number(n) => {
            serde_json::Number::from_f64(n).map_or(serde_json::Value::Null, serde_json::Value::Number)
        },
        JSValue::String(text)
        | JSValue::Element(text)
        | JSValue::ShadowRoot(text)
        | JSValue::Frame(text)
        | JSValue::Window(text) => serde_json::Value::String(errlog_glue::cap_page_text(
            &text,
            errlog_glue::PAGE_TEXT_MAX_BYTES,
        )),
        JSValue::Array(items) => serde_json::Value::Array(items.into_iter().map(js_json).collect()),
        JSValue::Object(fields) => {
            let mut object = serde_json::Map::new();
            for (key, value) in fields {
                object.insert(key, js_json(value));
            }
            serde_json::Value::Object(object)
        },
    }
}

/// Why the page refused to answer a script, in the one line a refusal carries: the message and the place of
/// a script that threw, or the engine's own reason when nothing ran at all. The stack is left out — it is
/// page text of the kind that runs to megabytes, and the line that says where it broke is the useful part.
fn js_refusal(why: &servo::JavaScriptEvaluationError) -> String {
    use servo::JavaScriptEvaluationError as Eval;
    let line = match why {
        Eval::DocumentNotFound => "the page is gone".to_string(),
        Eval::CompilationFailure => "the script does not compile".to_string(),
        Eval::WebViewNotReady => "the page is not ready for script".to_string(),
        Eval::InternalError => "the engine could not run the script".to_string(),
        Eval::EvaluationFailure(info) => match info {
            Some(info) => format!("{}:{}: {}", info.filename, info.line_number, info.message),
            None => "the page threw".to_string(),
        },
        Eval::SerializationError(err) => format!("the page's answer cannot be serialized: {err:?}"),
    };
    errlog_glue::cap_page_text(&line, errlog_glue::PAGE_TEXT_MAX_BYTES)
}

/// What an `inspect` script answered: the JSON it stringified, or why there is none. An answer that is not
/// the script's own string is a page that replaced `JSON.stringify`, which is worth saying out loud rather
/// than passing off as an empty stack.
fn inspect_answer(
    answer: Result<JSValue, servo::JavaScriptEvaluationError>,
) -> Result<serde_json::Value, String> {
    match answer {
        Ok(JSValue::String(json)) => serde_json::from_str(&json).map_err(|why| {
            errlog_glue::cap_page_text(
                &format!("the page's answer is not JSON: {why}"),
                errlog_glue::PAGE_TEXT_MAX_BYTES,
            )
        }),
        Ok(other) => Err(errlog_glue::cap_page_text(
            &format!("the page answered {other:?}"),
            errlog_glue::PAGE_TEXT_MAX_BYTES,
        )),
        Err(why) => Err(js_refusal(&why)),
    }
}

/// The web APIs LucinaJS does not implement, in a script that runs at document start in every frame of every page:
/// `requestIdleCallback`, `scheduler`, the `PerformanceObserver` entry types, the Web Animations calls a stub
/// `Element::Animate` leaves unplayed. Each is defined only where the engine has none; `Element.prototype.animate` is
/// wrapped behind a probe that hands the calls back once the engine plays them (docs/compat-shims.md).
/// `LUCINANET_COMPAT_SHIMS=0` leaves the page as it was (crates/lucinanet-servo/src/compat.js).
const COMPAT_JS: &str = include_str!("compat.js");

/// Off by default in Servo, needed by real sites: GitHub's file view dies without IntersectionObserver and
/// adoptedStyleSheets. servoshell's experimental list, less what needs GL or a store we lack.
const WEB_FEATURES: [&str; 12] = [
    "dom_adoptedstylesheet_enabled",
    // The async Clipboard API: `navigator.clipboard`, its `readText` and its `writeText`. Off in Servo
    // (`components/config/prefs.rs`), and with it off `navigator.clipboard` is not merely broken but absent, so
    // a page that copies to the clipboard this way - a remote desktop putting the screen's selection on the
    // machine's pasteboard when its window gains focus (voxl, CO-R238) - gets a `TypeError` and no clipboard
    // instead. Still `[SecureContext]`: an http page does not get it here either.
    "dom_async_clipboard_enabled",
    "dom_fontface_enabled",
    // IndexedDB: off by default in Servo, on in Chromium and Firefox, and sites expect it (lucinanet, 2026-11-04).
    "dom_indexeddb_enabled",
    "dom_intersection_observer_enabled",
    // Web Animations: this one pref gates the engine's `Animation`, `KeyframeEffect` and `Element.prototype.animate`
    // (not `document.timeline`, which is never gated). YouTube reads `Animation` while its own polyfill loader is still
    // in flight, and threw `ReferenceError` in every run where that loader lost the race (docs/compat-shims.md, B05).
    "dom_web_animations_enabled",
    "layout_css_backdrop_filter_enabled",
    "layout_css_columns_enabled",
    "layout_css_container_queries_enabled",
    "layout_css_font_variations_enabled",
    // `-webkit-line-clamp` (and the standard `line-clamp`) for CSS: the Lucina Chat popup clamps a page's summary to a
    // few lines, and a build without this pref renders the whole snippet instead of truncating it (LN-C170).
    "layout_css_line_clamp_enabled",
    "layout_css_masking_enabled",
];

pub fn start(starting: Starting) -> Box<dyn lucinanet_ui::Engine> {
    let (commands, inbox) = mpsc::channel();
    let waker = Waker::default();
    let handle = Handle {
        commands,
        waker: waker.clone(),
    };
    std::thread::Builder::new()
        .name("engine".into())
        .spawn(move || run(starting, inbox, waker))
        .expect("the engine thread");
    Box::new(handle)
}

/// The User-Agent and `navigator.platform` from the one platform table (`lucinanet_ui::platform`), so they agree.
fn set_platform_identity(preferences: &mut Preferences) {
    preferences.user_agent = lucinanet_ui::USER_AGENT.clone();
    preferences.navigator_platform = lucinanet_ui::platform::host_identity().navigator_platform;
}

/// How many entries the HTTP cache may weigh in RAM. Servo's own default is 5000 and the number is a *weight*, not a
/// count of urls, so a heavy site never reaches it and the bundles it did take are held next to the Redb disk cache
/// under `http_cache_location` that already has them: a reload then costs a read rather than a few hundred MB of a
/// browser's RSS (`LN-C175`, RAM #3).
const RAM_HTTP_CACHE_ENTRIES: u64 = 128;

/// The preferences this engine pays for memory rather than for speed. Set before `extra_prefs` is read, so an
/// experiment that names one of them (`--pref network_http_cache_size=n`) still has the last word.
fn set_memory_prefs(preferences: &mut Preferences) {
    preferences.network_http_cache_size = RAM_HTTP_CACHE_ENTRIES;
}

fn run(starting: Starting, inbox: Receiver<Cmd>, waker: Waker) {
    let Starting {
        width,
        height,
        scale,
        first,
        page,
        incognito,
        news,
    } = starting;
    let size = PhysicalSize::new(width, height);
    let start = Instant::now();
    lucinanet_ui::phase("engine thread");
    let pacing = Arc::new(Pacing::default());
    let frame_waker = waker.clone();
    pacing.set_engine_wake(move || frame_waker.wake());
    let context = Rc::new(RenderBackend::new(size, pacing.clone()));
    let mut low_memory = LowMemory::default();
    let mut preferences = Preferences::default();
    set_platform_identity(&mut preferences);
    // Before the `extra_prefs` loop below, so a named experiment beats the default set here.
    set_memory_prefs(&mut preferences);
    // Each page kept for Back holds all its memory; further back reloads. How many follows the memory left
    // (docs/specs/history-depth.md, `HistoryDepth`).
    preferences.session_history_max_length = initial_history_depth();
    for pref in WEB_FEATURES {
        preferences.set_value(pref, PrefValue::Bool(true));
    }
    // The page's accessibility tree, served with actions by node id through Juno's AccessKit adapter (lucina-ax,
    // crates/lucinanet-ax): on Juno at /run/lucina/ax/<pid>.sock, as every app, where lucina-devd reads the app in
    // front; elsewhere only in a `harness` build, when `LUCINANET_AX=<socket path>` asks. Off otherwise: the tree costs a walk of the page
    // per change.
    // `mut` for the macOS default below, which is the third door and needs the profile first.
    #[allow(unused_mut)]
    let mut ax_socket = crate::doors::ax_socket_override(crate::doors::environment);
    #[allow(unused_mut)]
    let mut ax_wanted = ax_socket.is_some() || std::path::Path::new("/run/lucina").is_dir();
    if ax_wanted {
        preferences.set_value("accessibility_enabled", PrefValue::Bool(true));
    }
    // An experiment from the command line, as servoshell's --pref: name=value,name=value; a `harness` build only (doors.rs).
    for (name, value) in crate::doors::extra_prefs(crate::doors::environment) {
        preferences.set_value(name.as_str(), PrefValue::from_booleanish_str(&value));
    }
    lucinanet_ui::phase("rendering context");
    // Servo's own time profiler, every `LUCINANET_PROFILE` seconds to stderr: script, style, layout, paint.
    let mut opts = servo::Opts::default();
    if let Some(every) = std::env::var("LUCINANET_PROFILE").ok().and_then(|s| s.parse().ok()) {
        opts.time_profiling = Some(servo::OutputOptions::Stdout(every));
    }
    // Servo's diagnostics, as servoshell's -Z: `LUCINANET_DEBUG=relayout-event,profile-script-events`.
    if let Ok(debug) = std::env::var("LUCINANET_DEBUG") {
        let _ = opts.debug.extend_from_string(&debug);
    }
    // The profile: cookies, HSTS, localStorage, IndexedDB and the storage registry live here and survive a restart.
    // `LUCINANET_PROFILE_DIR=none` keeps everything in memory, as before 2026-11-04. An incognito session (LN-C014)
    // gets a directory of its own under the machine's temp instead - see [`ephemeral_profile_dir`], and the hook that
    // removes it below. Nothing of the session is then written where the real profile keeps its files.
    let home = if incognito { ephemeral_profile_dir() } else { profile_dir() };
    lucinanet_ui::frametimeline::configure(home.as_deref());
    opts.config_dir = home;
    if let Some(dir) = &opts.config_dir {
        if let Err(error) = std::fs::create_dir_all(dir) {
            eprintln!("lucinanet: no profile at {}: {error}; nothing will be kept", dir.display());
            opts.config_dir = None;
        }
    }
    // Where `zoom.json` lives: the same profile, so none when there is none.
    let profile = opts.config_dir.clone();
    // The settings this run obeys and `about:settings` shows (`settings_page.rs`), read from `<profile>/prefs.json`
    // once, here: the page owns the file after this and writes what it changes as it changes it, so there is
    // nothing left to flush at the end. An incognito session gets a store with no file behind it, and what is
    // pressed there is this window's own and dies with it - the same rule the ephemeral profile directory and the
    // vault below follow. The `Arc` is so the delegate and a tab built later name one store rather than two: the
    // page is served on the engine thread, and nothing else reads it. It is opened this early, before `Servo` is
    // built, because one of its switches is a preference the builder has to carry (`shell_bg_for_theme`).
    let settings = Arc::new(Mutex::new(SettingsStore::open(profile.as_deref(), incognito)));
    // The shell's background is the colour an unstyled page paints its text on, so it belongs to the theme rather
    // than to the default: a run that starts in Night Mode must already have it, because `Servo::new` installs
    // these preferences once and the first frame is painted from what it was given (LN-C065).
    let initial_theme = settings.lock().unwrap_or_else(|e| e.into_inner()).theme();
    preferences.shell_background_color_rgba = shell_bg_for_theme(servo_theme(initial_theme));
    // A Mac desktop opens the socket by default: it is the owner's own machine, `Lucinet.app` is the app
    // Lucina and `lucinet-ctl` are meant to drive at the engine level, and there is no `/run/lucina` for
    // `lucina-devd` to find it through. It goes in the profile, and `lucinanet_ui::on_exit` and the bind
    // below keep it owner-only and unleft-behind. An incognito session gets none — a private window leaves no
    // path on the disk, not even a socket's — and neither does a run with no profile directory at all.
    //
    // The preference is set here rather than with the other two because it needs the profile, and it has to
    // be set before `Servo` is built. The tree still costs nothing to have on: `lucinanet_ax::serve` turns
    // it on for the first request and off again after `IDLE_OFF` without one.
    #[cfg(target_os = "macos")]
    if ax_socket.is_none() && !incognito && let Some(dir) = &profile {
        ax_socket = Some(dir.join("ax.sock"));
        ax_wanted = true;
        preferences.set_value("accessibility_enabled", PrefValue::Bool(true));
    }
    // CO-C083: the multiprocess and force_ipc switches (`mp.rs`). Not compiled without the `mp` feature.
    #[cfg(feature = "mp")]
    crate::mp::apply(&mut opts, crate::mp::from_environment(profile.as_deref()));
    if incognito {
        // The session's directory is this process's alone - its name is its pid - so it is removed with the process.
        // A kill before the hooks run leaves it behind, which is why a later session makes itself a new one rather
        // than reading what it finds.
        if let Some(dir) = profile.clone() {
            lucinanet_ui::on_exit(Box::new(move || {
                if let Err(error) = std::fs::remove_dir_all(&dir) {
                    eprintln!("lucinanet: the incognito profile is still there: {error}");
                }
            }));
        }
    }
    // The session error log (`errlog_glue.rs`, docs/specs/wiring-errlog.md): `<profile>/errors.jsonl`,
    // one line per thing that went wrong, written by a thread of its own so that no page error costs
    // this loop a disk wait. `LUCINANET_PROFILE_DIR=none` keeps the lines in memory, and
    // `LUCINANET_ERRLOG=0` or `privacy.error_log` false keeps nothing at all — the variable wins.
    // The daily telemetry (`daily-YYYY-MM-DD.jsonl`, read back by `--daily-digest`) rides the same
    // thread, and `incognito` is handed to it here: such a run records nothing about its own frames.
    // CO-C074 (LOG-ISSUES #43): the bundle's launcher appends one `session-<stamp>.log` a start under
    // `~/Library/Logs/LucinaNet` and nothing ever removed one, so the folder reached 59 files and 237 MB. A
    // start now keeps the newest few, bounded by the two `general.log_keep_*` settings, and never takes the
    // log it is itself writing. An incognito session prunes the same folder by the same rule — the files in
    // it are past sessions', not this one's, and a private window has no leave to fill the disk either; its
    // own log is protected by the age guard rather than by a setting.
    lucinanet_ui::session::rotate_at_start(profile.as_deref());
    let errlog = errlog_glue::ErrLog::start(profile.clone(), incognito);
    // The queue on its own, outliving the delegate: a panic can happen on a thread that has no
    // delegate to ask, and it is the one fault worth a line wherever it lands.
    let errlog_sink = errlog.sink();
    errlog_glue::install_panic_hook(&errlog_sink);
    // Where the lines go, said once, because a person answering "the site is broken" has to know what
    // file to be asked for.
    if errlog.is_on() {
        match &profile {
            // The session number, said once, so that "the lines are mine" is answerable from the file.
            Some(dir) => {
                eprintln!(
                    "lucinanet: error log at {} (session {})",
                    dir.join(errlog_glue::LOG_FILE).display(),
                    errlog.session()
                );
            },
            None => eprintln!("lucinanet: error log in memory only, session {} (no profile directory)", errlog.session()),
        }
    } else {
        // Which of the two switches said no: a person who set one and sees the other in the same
        // terminal is looking at two different files, and the run should not pretend otherwise.
        eprintln!("lucinanet: error log off ({})", errlog.why().words());
    }
    // The HTTP cache on disk (`http-cache.redb`, through Servo's store). Without it every warm load refetches everything the
    // server allowed to cache; Firefox wins warm loads 2-8x on that. On Juno the file goes to tmpfs (`/run/lucina/net`), not
    // into the profile on `/data`: a successful fsync on `/data` does not prove the data is on disk yet (writeback errors are
    // not reported), and this is a bursty writer that can stall behind a sync. The cache is lost at reboot, which is fine.
    // This is INTERIM: it goes back under the profile on /data when Juno kernel patch 1242 (write errors reported at fsync)
    // and the writeback steps are on the installed generation.
    // Elsewhere it stays in the profile. `LUCINANET_HTTP_CACHE_DIR` (a directory) overrides the location;
    // `LUCINANET_HTTP_CACHE_MB` bounds it (default 256 MB in the profile, 64 MB on tmpfs since that is RAM; 0 turns it off);
    // the oldest entries go first.
    {
        // Incognito gives up both of the location's doors: the cache file goes where the session's own profile goes and
        // is removed with it, since a named directory outside it is exactly the persistent file this mode must not touch.
        // The size's door stays, `0` included - turning the cache off keeps less, which is the point.
        let dir_override = if incognito { None } else { std::env::var("LUCINANET_HTTP_CACHE_DIR").ok() };
        let mb_override = std::env::var("LUCINANET_HTTP_CACHE_MB").ok();
        let tmpfs = if incognito { None } else { juno_cache_dir() };
        if let Some((file, bytes, home)) = http_cache_location(opts.config_dir.as_deref(), tmpfs, dir_override.as_deref(), mb_override.as_deref(), incognito) {
            let dir = file.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
            match std::fs::create_dir_all(&dir) {
                Ok(()) => {
                    preferences.set_value("network_http_disk_cache", PrefValue::Str(file.to_string_lossy().into_owned()));
                    preferences.set_value("network_http_disk_cache_size", PrefValue::UInt(bytes));
                    eprintln!("lucinanet: HTTP cache at {} ({} MB bound, {})", file.display(), bytes / (1024 * 1024), home.reason());
                },
                Err(error) => eprintln!("lucinanet: no HTTP cache directory at {}: {error}", dir.display()),
            }
        } else if http_cache_bytes(mb_override.as_deref()).is_none() {
            eprintln!("lucinanet: HTTP disk cache off (LUCINANET_HTTP_CACHE_MB=0)");
        } else {
            eprintln!("lucinanet: HTTP disk cache in memory only (no profile directory)");
        }
    }
    // <video>, <audio> and WebAudio on Juno's own Rust decoders (crates/lucinanet-media, docs/media.md), not servo-media's dummy.
    #[cfg(feature = "media")]
    servo::set_media_backend(lucinanet_media::backend);
    #[cfg(feature = "media")]
    crate::media_images::install();
    crate::css_prefs::apply();
    let servo = ServoBuilder::default()
        .preferences(preferences)
        .opts(opts)
        .event_loop_waker(Box::new(Wake(waker.clone())))
        .build();
    // What the media backend decides — `no sound:`, `first frame after N ms`, `MSE sound stopped:` — goes through `log::info!`
    // and `log::warn!` in lucinanet-media. `setup_logging` below builds env_logger from `RUST_LOG` and clamps the whole process
    // to its max level; with `RUST_LOG` unset env_logger's default is error, so those lines were dropped in a normal run.
    // Default `RUST_LOG` to `error,lucinanet_media=info,paste-trace=info`: only the media target and the paste trace
    // reach info/warn on stderr, every other crate stays at error exactly as before (env_logger drops an unmatched
    // target outright, so a bare `lucinanet_media=info` would have silenced third-party errors too). The paste trace
    // is named by its `log` target rather than by a crate path, so the three crates it runs through (`lucinanet-ui`'s
    // window and browser, this engine) all reach stderr with it and nothing else that is logged at info moves.
    // The operator's `RUST_LOG` still wins.
    if std::env::var_os("RUST_LOG").filter(|v| !v.is_empty()).is_none() {
        // SAFETY: still in single-threaded setup before `setup_logging` and before the engine's threads start; env_logger reads
        // `RUST_LOG` right after, and nothing else mutates the environment here. Edition 2024 makes `set_var` unsafe for this.
        unsafe { std::env::set_var("RUST_LOG", "error,lucinanet_media=info,paste-trace=info") };
    }
    servo.setup_logging();
    lucinanet_ui::phase("servo built");
    let news: Rc<dyn Fn(News)> = Rc::new(move |n| news(n));
    let ax = ax_wanted.then(|| Arc::new(Mutex::new(lucinanet_ax::PageAx::new())));
    let (ax_control, ax_inbox) = mpsc::channel::<lucinanet_ax::Control>();
    // The vault keeps its logins in the profile (`vault.rs`), so an incognito session is handed no directory at
    // all and its logins die with the process - the ephemeral directory under the temp dir is not where a password
    // belongs, even one that is taken away again.
    let vault = Vault::new(news.clone(), if incognito { None } else { profile.as_deref() });
    let mut zoom = ZoomState::load(profile.as_deref());
    {
        // The default level is kept twice: `prefs.json` holds the number the person typed, and `zoom.json` holds
        // the level this run obeys, cut to what the profile can reach, which is the one every page is measured
        // against. The page writes the first and hands the number over; this makes the second agree before the
        // first tab is built, so a hand-edited `prefs.json` is obeyed rather than shadowed by an older
        // `zoom.json`. Equal is left alone, so a start that changes nothing writes nothing.
        let want = settings.lock().unwrap_or_else(|e| e.into_inner()).settings().appearance.default_zoom_percent;
        if zoom.default_percent() != want {
            zoom.set_default(want);
        }
    }
    // The blocker opens on the profile's switch, read the same way the zoom default is above: `about:settings` writes
    // `prefs.json`, and this is what a fresh run obeys before the page ever re-applies it (LN-C170).
    let content_blocking = settings.lock().unwrap_or_else(|e| e.into_inner()).settings().privacy.content_blocking;
    let delegate = Rc::new(Delegate {
        news,
        ax: ax.clone(),
        frame_ready: Cell::new(false),
        started: Cell::new(None),
        frames: Cell::new(0),
        wants_timing: Cell::new(false),
        console: std::env::var_os("LUCINANET_CONSOLE").is_some(),
        shown: Cell::new(None),
        tabs_changed: Cell::new(false),
        full: Cell::new(false),
        epoch: Instant::now(),
        activated: Cell::new(None),
        popups: Cell::new(0),
        popup_noted: Cell::new(None),
        events: RefCell::new(Vec::new()),
        context: context.clone(),
        scale,
        downloads: Downloads::default(),
        history: RefCell::default(),
        sample_depth: Cell::new(false),
        zoom: RefCell::new(zoom),
        visits: Arc::new(Mutex::new(Visits::load(profile.as_deref()))),
        titles: RefCell::default(),
        marks: Arc::new(Mutex::new(Marks::load(profile.as_deref()))),
        errlog: RefCell::new(errlog),
        settings,
        vault,
        // The routes are built, not asked for: direct until a row says otherwise, and the state the pill opens on.
        vpn: RefCell::new(Vpn {
            net: Some(VpnController::new(LubmiConfig::default())),
            back: None,
            peers: None,
            gateway: None,
            gw: None,
            target: VpnTarget::Off,
            why: None,
        }),
        adblock: RefCell::new(adblock::AdblockState::new(content_blocking)),
        autoplay: RefCell::new(HashSet::new()),
        loaded_url: RefCell::new(HashMap::new()),
    });
    // The pill's start state, which is the whole of what the routes are before anyone presses it (LN-C018): the
    // window has no way to know, and an absent news would leave it drawing a state it guessed.
    delegate.vpn_said(false);
    {
        // The process ends with `_exit`: what the history and the bookmarks still hold back is written here.
        let visits = delegate.visits.clone();
        lucinanet_ui::on_exit(Box::new(move || visits.lock().unwrap_or_else(|e| e.into_inner()).flush(now_us())));
        let marks = delegate.marks.clone();
        lucinanet_ui::on_exit(Box::new(move || marks.lock().unwrap_or_else(|e| e.into_inner()).flush(now_us())));
        // The error log's lines are on a queue and a thread of their own; a short wait for the writer
        // is the difference between `about:errors` tomorrow saying what happened and saying nothing.
        let errlog = errlog_sink.clone();
        lucinanet_ui::on_exit(Box::new(move || errlog.flush()));
    }
    let mut history_depth = HistoryDepth::default();
    // When the machine's state was last written down. `None` is a run that has not asked yet, so the
    // first pass of the loop samples and a run of forty seconds still leaves something to read.
    let mut last_sample: Option<Instant> = None;
    // `LUCINANET_USER_CSS=<file>` and `LUCINANET_USER_JS=<file>`: a user style sheet or script on every page, for experiments
    // and diagnosis; read only in a `harness` build (doors.rs), in any other both are None.
    let (css, js) = crate::doors::user_files(crate::doors::environment);
    // The compat shims of `COMPAT_JS` run on every page unless `LUCINANET_COMPAT_SHIMS=0` (docs/compat-shims.md).
    let compat = std::env::var("LUCINANET_COMPAT_SHIMS").as_deref() != Ok("0");
    let user_content = (compat || css.is_some() || js.is_some()).then(|| {
        let manager = Rc::new(servo::UserContentManager::new(&servo));
        // The harness doors only (docs/harness-doors.md): without the feature `css` and `js` are always None and this code is not built.
        #[cfg(feature = "harness")]
        if let Some(path) = css {
            if let (Ok(source), Ok(url)) = (std::fs::read_to_string(&path), lucinanet_ui::Url::from_file_path(&path)) {
                manager.add_stylesheet(Rc::new(servo::UserStyleSheet::new(source, url)));
            }
        }
        // First of the scripts, so the user script and the page itself both see what it defines.
        if compat {
            manager.add_script(Rc::new(servo::UserScript::new(COMPAT_JS.to_string(), None)));
        }
        #[cfg(feature = "harness")]
        if let Some(path) = js {
            if let Ok(source) = std::fs::read_to_string(&path) {
                manager.add_script(Rc::new(servo::UserScript::new(source, Some(path.into()))));
            }
        }
        manager
    });
    let mut browser = Browser {
        servo,
        tabs: Tabs::new(),
        delegate: delegate.clone(),
        user_content,
        ax: ax.clone(),
        ax_on: false,
        next_control: 1,
        update_check: None,
        update_check_started: false,
        chat_answer: None,
    };
    let webview = build(&browser.servo, &delegate, &browser.user_content, first);
    browser.add(webview);
    lucinanet_ui::phase("web view built");
    if let Some(ax) = &ax {
        // `lucina-ax`'s `bind_at` makes the directory and sets the mode, and its `Drop` removes the file.
        // Neither is enough here: the Mac socket lives in the profile, which survives a reboot, so a crash
        // leaves a stale path that binds over as a socket nobody can reach; and `serve` moves the `Server`
        // into a thread that never ends, so `Drop` never runs. Clear it, bind, and take it back on the way
        // out - and set the mode again either way, since the socket is the owner's page and their keys.
        let server = match &ax_socket {
            Some(path) => {
                if let Err(error) = std::fs::remove_file(path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    eprintln!(
                        "lucinanet: the old accessibility socket at {}: {error}",
                        path.display()
                    );
                }
                match lucinanet_ax::lucina_ax::Server::bind_at(path) {
                    Ok(server) => {
                        if let Err(error) = std::fs::set_permissions(
                            path,
                            std::fs::Permissions::from_mode(0o600),
                        ) {
                            eprintln!("lucinanet: accessibility socket permissions: {error}");
                        }
                        let socket = path.clone();
                        lucinanet_ui::on_exit(Box::new(move || {
                            let _ = std::fs::remove_file(&socket);
                        }));
                        Ok(Some(server))
                    },
                    Err(error) => Err(error),
                }
            },
            None => lucinanet_ax::lucina_ax::Server::bind(),
        };
        // The tree is built only while someone reads it (lucinanet_ax::serve turns it on and off).
        match server {
            Ok(Some(server)) => {
                let waker = waker.clone();
                let ax_control = Mutex::new(ax_control);
                let served = lucinanet_ax::serve(server, ax.clone(), move |control| {
                    // Servo lives on this thread: the socket's thread only queues the request.
                    let _ = ax_control.lock().unwrap().send(control);
                    waker.wake();
                });
                match served {
                    Ok(()) => eprintln!("lucinanet: accessibility socket open, tree off until read"),
                    Err(error) => eprintln!("lucinanet: accessibility socket thread: {error}"),
                }
            },
            Ok(None) => {},
            Err(error) => eprintln!("lucinanet: accessibility socket: {error}"),
        }
    }
    eprintln!(
        "lucinanet: engine up in {} ms, rss {}",
        start.elapsed().as_millis(),
        lucinanet_ui::memory::rss_text()
    );
    lucinanet_ui::memory::FIRST_PAINT.engine_up(start);

    let tracing = std::env::var_os("LUCINA_APP_TRACE").is_some();
    let (mut loops, mut spin_us, mut paint_total, mut last_report) = (0u32, 0u128, 0u128, Instant::now());
    // LN-C158: when the last paint started and what it cost, and whether anything is waiting on the next frame -
    // a press, a command, an agent ask, or a document that has not been painted yet. A page that animates keeps
    // `frame_ready` armed forever, and painting it back to back holds the thread that answers the window's keys
    // and the socket's `eval`: `eval_failed: the engine gave no answer in time`.
    let mut last_paint: Option<(Instant, Duration)> = None;
    let mut urgent = false;
    loop {
        match drain_commands(&inbox, &mut browser, &delegate, &pacing) {
            None => return,
            Some(handled) => urgent |= handled > 0,
        }
        urgent |= drain_agent(&ax_inbox, &mut browser, &ax, &page) > 0;
        let spun = Instant::now();
        browser.servo.spin_event_loop();
        spin_us += spun.elapsed().as_micros();
        loops += 1;
        urgent |= drain_events(&mut browser, &delegate) > 0;
        let mut webview = browser.shown().clone();
        if delegate.wants_timing.take() && lucinanet_ui::timing() {
            // The script is ours, the answer is the page's: `performance.getEntriesByType` is a name a
            // page can redefine, so what comes back is page-written text like any other.
            webview.evaluate_javascript(NAVIGATION_TIMING, |result| {
                let said = format!("{result:?}");
                eprintln!(
                    "phase navigation {}",
                    errlog_glue::cap_page_text(&said, errlog_glue::PAGE_TEXT_MAX_BYTES)
                );
            });
        }
        // LN-C158: a frame is owed. Before it is paid for, the inboxes are drained a second time - a command
        // that arrived while the loop was spinning is answered ahead of a paint that costs tens of milliseconds,
        // not queued behind it - and the frame is then started at the page's own pace rather than at once. A
        // frame that waits keeps its flag armed and is paid on a later pass of this loop.
        let mut deferred = None;
        let mut paint_now = false;
        if delegate.frame_ready.get() {
            match drain_commands(&inbox, &mut browser, &delegate, &pacing) {
                None => return,
                Some(handled) => urgent |= handled > 0,
            }
            urgent |= drain_agent(&ax_inbox, &mut browser, &ax, &page) > 0;
            // The pop-up, the dialog and the closed tab the spin or a command just raised are part of what this
            // frame is painted from, so they are acted on before it, not after it.
            urgent |= drain_events(&mut browser, &delegate) > 0;
            // And the shown tab may not be the one this turn bound: a `SelectTab` was answered above, and a tab
            // can have closed under it.
            webview = browser.shown().clone();
            let since_us = last_paint.map(|(at, _)| at.elapsed().as_micros().min(u128::from(u64::MAX)) as u64);
            let cost_us = last_paint.map_or(0, |(_, cost)| cost.as_micros().min(u128::from(u64::MAX)) as u64);
            // `frames` counts from the start of a load, so a document's first frame is never a paced one.
            let wait_us = paint_gate_us(since_us, cost_us, urgent || delegate.frames.get() == 0);
            if wait_us == 0 {
                delegate.frame_ready.set(false);
                paint_now = true;
            } else {
                deferred = Some(Duration::from_micros(wait_us));
            }
        }
        if paint_now {
            let painted = Instant::now();
            // The frame's damage starts unknown, and the flush is owed again: what WebRender's compositor
            // reports during the paint is what the copy below takes.
            context.begin_frame();
            webview.paint();
            let paint_us = painted.elapsed().as_micros() as u64;
            let presented = Instant::now();
            context.present();
            let present_us = presented.elapsed().as_micros() as u64;
            // What a frame costs the loop, which is what the pacing is about: the whole of it, not the paint.
            pacing.painted(Duration::from_micros(paint_us + present_us));
            last_paint = Some((painted, Duration::from_micros(paint_us.saturating_add(present_us))));
            urgent = false;
            paint_total += (paint_us + present_us) as u128;
            let size = context.size();
            let region = context.damage(size.width, size.height);
            let copied = Instant::now();
            let mut written = 0usize;
            context.with_frame(|px, size, top_down| {
                let mut page = page.lock().unwrap();
                written = copy_frame(px, size, top_down, region, &mut page);
            });
            let copy_us = copied.elapsed().as_micros() as u64;
            // A frame that cost three frames' worth is what "the browser stuttered" means, and it is
            // the page's host that makes the line worth reading next morning. The gate comes first
            // because looking the address up is a call into Servo, and a fast frame pays no such call;
            // the library then keeps one line a second per host, however many frames it drops between.
            if errlog_glue::is_jank(paint_us, present_us) {
                let url = delegate.url_of(&webview);
                delegate.errlog.borrow().jank_frame(&url, paint_us, present_us, copy_us);
            }
            if tracing {
                eprintln!(
                    "lucinanet: paint {paint_us} us, present {present_us} us, copy {copy_us} us, {written} px of {}",
                    size.width as usize * size.height as usize
                );
            }
            if delegate.frames.replace(delegate.frames.get() + 1) == 0 {
                lucinanet_ui::phase("first frame painted");
            }
            lucinanet_ui::frametimeline::engine_frame(paint_us, present_us, copy_us);
            (delegate.news)(News::Painted { paint_us, present_us, copy_us });
            (delegate.news)(News::Frame);
            if let Some(report) = lucinanet_ui::memory::FIRST_PAINT.frame(Instant::now()) {
                eprintln!("{}", report.line());
            }
        }
        if tracing && last_report.elapsed() >= Duration::from_secs(1) {
            eprintln!("lucinanet: each second: {loops} loops, spin {} ms, paint {} ms", spin_us / 1000, paint_total / 1000);
            (loops, spin_us, paint_total, last_report) = (0, 0, 0, Instant::now());
        }
        low_memory.check(&browser.servo, &webview, &delegate.news);
        delegate.visits().tick(now_us());
        delegate.marks().tick(now_us());
        // The loop is the error log's clock: every pass asks which page has now been loading for the
        // whole budget, which is the only way a page that never answers gets noticed.
        delegate.errlog.borrow_mut().check_never_loaded();
        if delegate.sample_depth.take() {
            let live: Vec<WebViewId> = browser.tabs.iter().map(|(_, tab)| tab.webview.id()).collect();
            history_depth.apply(&browser.servo, &delegate.history, &live);
        }
        // The machine's own state, once a minute: what it had left, how many tabs were open to keep it
        // busy and how deep the history was let to go. Read at the end of a turn beside the other clocks,
        // and gated here rather than inside the log because asking what is left costs a file — every
        // pass of this loop would be a `/proc/meminfo` read for a line the day already has.
        if last_sample.is_none_or(|at| at.elapsed() >= Duration::from_millis(errlog_glue::MEM_SAMPLE_MS)) {
            let left = available_mib().unwrap_or(0);
            let depth = u64::try_from(history_depth.set.unwrap_or(0).max(0)).unwrap_or(u64::MAX);
            delegate.errlog.borrow().mem_sample(left, browser.tabs.len() as u32, depth);
            last_sample = Some(Instant::now());
        }
        // LN-C018, LN-C020: what the switch thread made of the chosen row, what the tailnet made of the ask, and
        // what the gateway made of a status or auth press. Asking at the end of a turn, beside the other clocks, is
        // what makes the wait for a route the loop's own rather than the paint's.
        delegate.vpn_answered();
        delegate.vpn_peers_answered();
        delegate.vpn_gateway_answered();
        // The update check's answer, taken like the route answers: at the end of a turn, on this thread's side.
        browser.update_answered();
        // The chat's answer, likewise: the local reader's callback or the Secretary thread has dropped a `ChatOutcome`,
        // and the loop applies its actions and hands the bubble its text (LN-C170).
        browser.chat_answered();
        // A frame that was held back sleeps the rest of its interval here rather than the full wait, so the
        // thread is idle in that time and not painting; anything that arrives wakes it before the end of it. The
        // sleep is capped at the loop's ordinary one: a page paced at a huge interval is re-checked across it,
        // which keeps the clocks at the end of this turn - the load budget, the memory sample - on their cadence.
        waker.wait(deferred.unwrap_or(LOOP_WAIT).min(LOOP_WAIT));
    }
}

/// How long the engine thread sleeps at the end of a turn with nothing owed on it. The window and the socket
/// both wake it, so this is only the floor under a page that never says anything.
const LOOP_WAIT: Duration = Duration::from_millis(250);

/// Drains the window's commands, all of them, and returns how many were handled - or `None` when the window is
/// gone and this thread ends with the ledgers flushed.
///
/// This runs at the top of a turn AND again immediately before a frame is painted (LN-C158): what starved the
/// `eval` and the keystroke was not the loop but the paint at the end of it, and a command that lands during a
/// 40 ms spin used to wait for the whole of the next turn.
fn drain_commands(inbox: &Receiver<Cmd>, browser: &mut Browser, delegate: &Delegate, pacing: &Pacing) -> Option<usize> {
    let mut handled = 0;
    loop {
        match inbox.try_recv() {
            Ok(cmd) => {
                lucinanet_ui::frametimeline::command(&cmd);
                if matches!(cmd, Cmd::Move(..) | Cmd::Button { .. } | Cmd::Wheel { .. } | Cmd::Key { .. }) {
                    pacing.input();
                }
                if matches!(cmd, Cmd::Button { down: true, .. } | Cmd::Key { .. }) {
                    // LN-C158: the press that pays for a `window.open`. It is kept here rather than read from
                    // the page, because Servo hands the request with no activation of its own on it.
                    delegate.user_activation();
                }
                match cmd {
                    Cmd::NewTab(url) => {
                        if let Some(at) = &url {
                            browser.check_for_update(at);
                        }
                        browser.open(url)
                    },
                    Cmd::SelectTab(id) => browser.select(id),
                    Cmd::CloseTab(id) => browser.close(id),
                    Cmd::Zoom(step) => browser.zoom(step),
                    Cmd::SetOccluded(occluded) => browser.set_occluded(occluded),
                    // The window was dragged to another size, or went to Fullscreen: both the buffer every
                    // page is rasterized into and the viewport each is laid out for take the new size.
                    // `WebView::resize` reaches the painter, which resizes the one rendering context the
                    // tabs share and sets the rectangle of every view on it - the first call thus carries
                    // the rest, and each tab is asked anyway: the promise a resize makes is about every
                    // page the browser holds, and a repeat finds the context the right size already and
                    // returns. `frame_ready` is set rather than waited for, because Servo asks for its
                    // repaint on its own schedule while the window on this side has to be handed a frame
                    // of the new size now, of which it keeps nothing of the old one.
                    Cmd::Resize { width, height } => {
                        // A minimized window, and one being destroyed, are 0x0. There is no page of no
                        // pixels to lay out, and the buffer would be left empty.
                        if width > 0 && height > 0 {
                            let size = PhysicalSize::new(width, height);
                            for (_, tab) in browser.tabs.iter() {
                                tab.webview.resize(size);
                            }
                            delegate.frame_ready.set(true);
                        }
                    },
                    Cmd::LoadTyped { url, search } => {
                        browser.check_for_update(&url);
                        delegate.visits().intend(browser.shown().id(), How::Typed { search });
                        // The wait for a page starts here and not at the document: an address that
                        // never resolves never reaches the engine's load hooks at all.
                        delegate.errlog.borrow_mut().load_started(browser.shown().id(), &url.to_string());
                        browser.shown().load(url);
                    },
                    Cmd::HistoryQuery { id, text } => {
                        let entries = delegate.visits().candidates(&text);
                        (delegate.news)(News::HistoryHits { id, entries });
                        let entries = delegate.marks().candidates(&text);
                        (delegate.news)(News::BookmarkHits { id, entries });
                    },
                    Cmd::ListHistory { id, limit } => {
                        let entries = delegate.visits().recent(limit);
                        (delegate.news)(News::HistoryList { id, entries });
                    },
                    Cmd::ListBookmarks { id, limit } => {
                        let entries = delegate.marks().recent(limit);
                        (delegate.news)(News::BookmarkList { id, entries });
                    },
                    Cmd::ToggleBookmark => browser.toggle_bookmark(),
                    // Incognito, switched in a window that is already open (LN-C014). What is remembered stops here:
                    // no visit is recorded, and so none is listed. What cannot be done here is moving the session -
                    // Servo chose its profile directory before it was built, and there is no way to hand it another
                    // mid-run - so the cache, the cookies and the storage stay where the session began. A window that
                    // is to be incognito through and through is started that way ([`Starting::incognito`]).
                    Cmd::SetIncognito(on) => delegate.visits().set_recording(!on),
                    // The whole history, forgotten at one press: the list and its file. The bookmarks are not
                    // history, and the window needs no answer - it has just emptied its own copy of the list.
                    Cmd::ClearHistory => delegate.visits().clear(now_us()),
                    // The routes, asked for and chosen by the pill's menu (LN-C018, LN-C020). Neither answer is
                    // here: the rows come back on `News::VpnPeers` and the route on `News::Vpn`, each from the
                    // thread that was given the ask, which is the only way a press can be sure of what it got.
                    Cmd::ListVpnPeers => delegate.vpn_peers(),
                    Cmd::SelectVpn(id) => delegate.vpn_choose(id),
                    // A Google Password Manager export, read into the vault on the way to a screen that prints
                    // the report's counts and nothing else (`vault.rs`).
                    Cmd::ImportPasswordsCsv(path) => delegate.vault.import(&path),
                    // The Fill pill: one account, into the page that is shown. The press is the consent.
                    Cmd::AutofillPassword { url, username } => {
                        let webview = browser.shown();
                        // The page it was offered on, or nothing at all: a tab that moved between the offer and
                        // the press is not filled with an account belonging to where it had been.
                        if delegate.url_of(&webview) == url {
                            delegate.vault.fill(&webview, &url, &username);
                        } else {
                            // The address is the page's own, query and all, and a page can navigate
                            // to one as long as it likes.
                            eprintln!(
                                "lucinanet: passwords: {} was asked for on another page",
                                errlog_glue::cap_page_text(&url, errlog_glue::PAGE_TEXT_MAX_BYTES)
                            );
                        }
                    },
                    // The find bar's text of the shown page, walked by the engine itself (no page script runs): the answer
                    // goes out as news and is kept nowhere here; the log line has counts only.
                    Cmd::PageText { id } => {
                        let news = delegate.news.clone();
                        browser.shown().request_page_text(crate::pagetext::LIMIT_BYTES, move |page| {
                            crate::pagetext::answer(id, page, &*news, &mut |line| eprintln!("{line}"));
                        });
                    },
                    // LN-C170: the blocker. A whole-tool switch is bookkeeping on the shared state; the shown page's
                    // cosmetic rules must follow it, so the switch re-runs them and re-reports the bar.
                    Cmd::SetAdblock(on) => {
                        delegate.adblock.borrow_mut().set_enabled(on);
                        delegate.apply_adblock_to_shown(&browser.shown());
                    },
                    // Pausing this site lets its ads through, which only shows once the page asks for them again - so
                    // the tab reloads - and the count restarts with it.
                    Cmd::ToggleAdblockSite(host) => {
                        delegate.adblock.borrow_mut().toggle_host(&host);
                        let webview = browser.shown();
                        webview.reload();
                        delegate.apply_adblock_to_shown(&webview);
                    },
                    // Lucina Chat: a remote answer is a background thread's job and the local reader's answer is
                    // immediate; `ask_chat` picks and parks a receiver the frame loop polls. Nothing blocks here and no
                    // request leaves unless the user pressed Send with a remote configured.
                    Cmd::ChatPrompt { id, prompt, active_tab_id } => browser.ask_chat(id, &prompt, active_tab_id),
                    cmd @ (Cmd::Back | Cmd::Forward) => {
                        delegate.visits().intend(browser.shown().id(), How::Traversal);
                        apply(browser.shown(), cmd, &delegate.news, &delegate.downloads);
                    },
                    Cmd::Answer(id, answer) => browser.answer(id, answer),
                    cmd => apply(browser.shown(), cmd, &delegate.news, &delegate.downloads),
                }
                handled += 1;
            },
            Err(TryRecvError::Empty) => return Some(handled),
            Err(TryRecvError::Disconnected) => {
                delegate.visits().flush(now_us());
                delegate.marks().flush(now_us());
                delegate.errlog.borrow().flush();
                return None;
            },
        }
    }
}

/// Drains the accessibility socket's requests: what the tree and the agent asked for since the last call, and how
/// many there were. Every one of them is somebody waiting on this thread, which is why a turn that took any of
/// them paints its frame at once rather than at the animation's pace (LN-C158).
fn drain_agent(ax_inbox: &Receiver<lucinanet_ax::Control>, browser: &mut Browser, ax: &Option<Arc<Mutex<lucinanet_ax::PageAx>>>, page: &Arc<Mutex<Page>>) -> usize {
    let mut handled = 0;
    while let Ok(control) = ax_inbox.try_recv() {
        match control {
            // The tree is the shown tab's; `Browser::switched` moves it with the tab.
            lucinanet_ax::Control::On => {
                browser.ax_on = true;
                activate_ax(ax, || browser.shown().set_accessibility_active(true));
            },
            lucinanet_ax::Control::Off => {
                browser.ax_on = false;
                browser.shown().set_accessibility_active(false);
            },
            lucinanet_ax::Control::Act(request) => browser.servo.forward_accessibility_action(request),
            // The agent's tools: what only the embedder can do happens here, and the socket's thread
            // waits on the page for the rest (crates/lucinanet-ax).
            lucinanet_ax::Control::Navigate { url, .. } => browser.agent_navigate(&url),
            lucinanet_ax::Control::Tabs { op, id, url } => browser.agent_tabs(&op, id, url.as_deref()),
            lucinanet_ax::Control::History { action } => browser.agent_history(action),
            lucinanet_ax::Control::Press { key } => browser.agent_press(&key),
            // Script, layout and the pointer are the engine's and are in no tree, so the three deep
            // tools are answered here. `eval` and `inspect` come back on a reply channel, like a
            // screenshot does; `click_at` needs no channel, because the page's own answer — the tree
            // after the click — is what the socket waits for.
            lucinanet_ax::Control::Eval { expr, reply } => browser.agent_eval(&expr, reply),
            lucinanet_ax::Control::Inspect { mode, reply } => browser.agent_inspect(mode, reply),
            lucinanet_ax::Control::ClickAt { x, y } => browser.agent_click_at(x, y),
            // The window's own pixels, which the loop has already painted into `Page`: no screen capture,
            // no permission, no other window in it. The socket's thread waits on the reply, so it goes
            // back whether or not a frame exists yet.
            lucinanet_ax::Control::Screenshot { path, reply } => {
                let _ = reply.send(screenshot(page, &path));
            },
            // A wait or a find asks for nothing done, only for the page to be current.
            lucinanet_ax::Control::Wait { .. } | lucinanet_ax::Control::Find { .. } => browser.ax_state(),
        }
        handled += 1;
    }
    handled
}

/// What the delegate saw that only this thread may act on: the events it wrote down while the tabs were borrowed,
/// and the strip's dirty flag. Called after the spin and again before a frame is painted, so the picture is of the
/// tabs as the last command left them (LN-C158). Returns how many events were acted on: a pop-up, a dialog and a
/// closed tab all change what the window shows, so a frame that follows one is not an animation's frame.
fn drain_events(browser: &mut Browser, delegate: &Delegate) -> usize {
    let events = std::mem::take(&mut *delegate.events.borrow_mut());
    let acted = events.len();
    for event in events {
        browser.event(event);
    }
    if delegate.tabs_changed.get() {
        browser.tabs_changed();
    }
    acted
}

/// swgl's framebuffer is bottom row first, BGRA in memory, so its u32s are already 0xAARRGGBB.
///
/// `region` is the frame's damage, and only its rows are copied: at 2560 x 1600 the whole window is 16.4 MB, which
/// is what a video frame used to cost twice over (`REPORT-CPU.md`, CPU #3). A page whose buffer had to be made
/// over — the first frame, or a resize — has nothing stale to keep, and is copied whole whatever the damage says.
fn copy_frame(px: &[u32], size: PhysicalSize<u32>, top_down: bool, region: Rect, page: &mut Page) -> usize {
    let (w, h) = (size.width as usize, size.height as usize);
    let made_over = page.px.len() != w * h;
    page.w = size.width;
    page.h = size.height;
    page.px.resize(w * h, 0);
    let region = match made_over {
        true => Rect::whole(size.width, size.height),
        false => region,
    };
    lucinanet_ui::damage::copy_region(&mut page.px, px, w, h, top_down, region)
}

/// `{"op":"screenshot"}`: the frame the window shows, as a PNG at `path`. Not a picture of the screen —
/// these are the pixels `copy_frame` already wrote, so there is no screen-recording permission to ask for
/// and no other app's window in the answer.
///
/// The buffer is copied and the lock dropped before anything is encoded: a PNG of a 2560 x 1600 window
/// costs a tenth of a second, and the same lock is taken on every frame.
fn screenshot(page: &Arc<Mutex<Page>>, path: &str) -> lucinanet_ax::ScreenshotResult {
    let (width, height, rgba) = {
        let page = page.lock().unwrap();
        let each = page.w as usize * page.h as usize;
        if page.w == 0 || page.h == 0 || page.px.len() < each {
            return Err("no frame painted yet".into());
        }
        // The window's u32s are 0xAARRGGBB, and a PNG wants the bytes of each pixel in order.
        let mut rgba = Vec::with_capacity(each * 4);
        for px in page.px.iter().take(each) {
            rgba.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, *px as u8, 255]);
        }
        (page.w, page.h, rgba)
    };
    let mut png = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut png,
        &rgba,
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|error| error.to_string())?;
    let png = png.into_inner();
    std::fs::write(path, &png).map_err(|error| format!("{path}: {error}"))?;
    Ok(lucinanet_ax::ScreenshotInfo {
        width,
        height,
        bytes: png.len(),
    })
}

/// Whether the paste trace follows this key: the `v` of a Ctrl or Cmd chord, which is what a Mac's Cmd+V
/// and a Linux Ctrl+V both arrive as. Every other key is silent. `Modifiers::META` is the Mac's answer
/// (`browser.rs`'s `to_key_for`), `CONTROL` the rest; the engine binds its clipboard chords to
/// `CMD_OR_CONTROL`, which is one or the other depending on the build (`editing.rs`).
fn is_paste_chord(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Character(c) if (c.as_str() == "v" || c.as_str() == "V") && modifiers.intersects(Modifiers::CONTROL | Modifiers::META))
}

/// A `press` name as the key a page sees, for the nine `lucinanet_ax::PRESS_KEYS` and no other.
///
/// `Space` is `Key::Character(" ")`: keyboard-types has no `NamedKey::Space` — a space is a character the
/// layout produced, not a key with a name — and a page's handler reads `" "` from `key` either way.
fn press_key_of(name: &str) -> Option<Key> {
    Some(match name {
        "Enter" => Key::Named(NamedKey::Enter),
        "Escape" => Key::Named(NamedKey::Escape),
        "Tab" => Key::Named(NamedKey::Tab),
        "Backspace" => Key::Named(NamedKey::Backspace),
        "ArrowUp" => Key::Named(NamedKey::ArrowUp),
        "ArrowDown" => Key::Named(NamedKey::ArrowDown),
        "ArrowLeft" => Key::Named(NamedKey::ArrowLeft),
        "ArrowRight" => Key::Named(NamedKey::ArrowRight),
        "Space" => Key::Character(" ".into()),
        _ => return None,
    })
}

fn apply(webview: &WebView, cmd: Cmd, news: &Rc<dyn Fn(News)>, downloads: &Downloads) {
    match cmd {
        // Servo answers with notify_download_finished, which tells the window.
        Cmd::CancelDownload(id) => {
            if let Some(servo_id) = downloads.servo_id(id) {
                webview.cancel_download(servo_id);
            }
        },
        Cmd::Dump(path) => {
            let news = news.clone();
            webview.evaluate_javascript(lucinanet_ui::DUMP_JS, move |result| {
                match result {
                    Ok(JSValue::String(json)) => {
                        if let Err(error) = std::fs::write(&path, json) {
                            eprintln!("lucinanet: dump: {error}");
                        }
                    },
                    other => {
                        // Anything but the dump's own string is an answer the page's side of the script
                        // produced, and a `Debug` of a JS value prints what it holds.
                        let said = format!("{other:?}");
                        eprintln!(
                            "lucinanet: dump: {}",
                            errlog_glue::cap_page_text(&said, errlog_glue::PAGE_TEXT_MAX_BYTES)
                        );
                    },
                }
                news(News::Dumped);
            });
        },
        Cmd::Load(url) => webview.load(url),
        // The tabs' own, which `Browser` takes before a command reaches a web view.
        Cmd::NewTab(_)
        | Cmd::SelectTab(_)
        | Cmd::CloseTab(_)
        | Cmd::Zoom(_)
        | Cmd::Resize { .. }
        | Cmd::SetOccluded(_)
        | Cmd::Answer(..)
        | Cmd::LoadTyped { .. }
        | Cmd::HistoryQuery { .. }
        | Cmd::ListHistory { .. }
        | Cmd::ListBookmarks { .. }
        | Cmd::PageText { .. }
        // The store's own, which the loop answers before a command reaches a web view (LN-C014).
        | Cmd::SetIncognito(_)
        | Cmd::ClearHistory
        | Cmd::ToggleBookmark
        // The routes and the vault, which the loop answers itself and never by way of a page command (LN-C018).
        | Cmd::ListVpnPeers
        | Cmd::SelectVpn(_)
        | Cmd::ImportPasswordsCsv(_)
        | Cmd::AutofillPassword { .. } => {},
        // The blocker switch, the per-site pause and the chat ask: the loop owns the state, the request filter and the
        // background thread, so none of them is a message a page receives (LN-C170).
        | Cmd::SetAdblock(_)
        | Cmd::ToggleAdblockSite(_)
        | Cmd::ChatPrompt { .. } => {},
        Cmd::Back => {
            webview.go_back(1);
        },
        Cmd::Forward => {
            webview.go_forward(1);
        },
        Cmd::Reload => webview.reload(),
        Cmd::Move(x, y) => {
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                DevicePoint::new(x, y).into(),
            )));
        },
        Cmd::Button { down, x, y } => {
            let action = if down {
                MouseButtonAction::Down
            } else {
                MouseButtonAction::Up
            };
            webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                action,
                MouseButton::Primary,
                DevicePoint::new(x, y).into(),
            )));
        },
        Cmd::Wheel { dx, dy, x, y_at } => {
            let delta = WheelDelta {
                x: dx,
                y: dy,
                z: 0.0,
                mode: WheelMode::DeltaPixel,
            };
            webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                delta,
                DevicePoint::new(x, y_at).into(),
                // `Cmd::Wheel` carries no modifiers, and the engine's third argument only turns a shift-held
                // vertical wheel into a horizontal one. Empty keeps the delta exactly as the window measured it.
                Modifiers::empty(),
            )));
        },
        Cmd::Key { key, modifiers } => {
            // paste-trace: the chord as the window sent it, and the two events the page is handed. Key
            // names, modifier flags and booleans only; the letter `v` carries no page content.
            if is_paste_chord(&key, modifiers) {
                log::info!(
                    target: PASTE_TRACE,
                    "paste-trace: engine Cmd::Key key={key:?} modifiers={modifiers:?}, handing the WebView KeyboardEvent(down) and (up) with code=Unidentified location=Standard composing=false repeat=false"
                );
            }
            for state in [KeyState::Down, KeyState::Up] {
                webview.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(
                    state,
                    key.clone(),
                    Code::Unidentified,
                    Location::Standard,
                    modifiers,
                    false,
                    false,
                )));
            }
        },
        // The window's own Edit menu, ⋯ button or context-menu item, applied to the page's focused editing
        // context by the engine (document_event_handler.rs). Not a key: no page handler sees this one.
        Cmd::Edit(action) => {
            // paste-trace: the other way in, the one a menu item would take. Nothing here reads the
            // clipboard: the engine asks the web view's `ClipboardDelegate` for it, which is this repo's
            // `clipboard::SystemClipboard` (`build`), and the paste event it fires carries that answer.
            let clipboard = match action {
                EditAction::Cut => ClipboardAction::Cut,
                EditAction::Copy => ClipboardAction::Copy,
                EditAction::Paste => ClipboardAction::Paste,
            };
            log::info!(target: PASTE_TRACE, "paste-trace: engine Cmd::Edit({action:?}), handing the WebView InputEvent::EditingAction({clipboard:?})");
            webview.notify_input_event(InputEvent::EditingAction(clipboard));
        },
    }
}

/// What is left of the machine's memory. There is no swap on Juno, so running out takes everything down.
#[cfg(not(target_os = "macos"))]
fn available_mib() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|l| l.starts_with("MemAvailable:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
}

/// What is left of the machine's memory, from Mach: `/proc/meminfo` is Linux's, and without this the whole low-memory
/// policy (and the history depth that reads it) sits out a Mac run.
///
/// The pages the kernel can hand out without going to disk are the free ones, the inactive ones (paged out only if the
/// system needs them badly) and the speculative ones (read in ahead of anyone asking). `vm_page_size` is deprecated and the
/// kernel page size is not the VM's on Apple silicon, so the page size comes from `host_page_size`.
#[cfg(target_os = "macos")]
fn available_mib() -> Option<u64> {
    const HOST_VM_INFO64: i32 = 4;
    const _: () = assert!(std::mem::size_of::<VmStatistics64>() == 38 * std::mem::size_of::<u32>());
    const _: () = assert!(std::mem::offset_of!(VmStatistics64, free_count) == 0);
    const _: () = assert!(std::mem::offset_of!(VmStatistics64, inactive_count) == 2 * std::mem::size_of::<u32>());
    const _: () = assert!(std::mem::offset_of!(VmStatistics64, speculative_count) == 23 * std::mem::size_of::<u32>());
    let Some(host) = host_port() else { return None };
    let mut page = 0usize;
    // SAFETY: `host_page_size` writes one `vm_size_t` through `&mut page` and answers KERN_SUCCESS (0).
    if unsafe { host_page_size(host, &mut page) } != 0 || page == 0 {
        return None;
    }
    let mut stats = VmStatistics64::default();
    // `HOST_VM_INFO64_COUNT`, which the kernel checks the count it is given against, exactly.
    let mut count = (std::mem::size_of::<VmStatistics64>() / std::mem::size_of::<u32>()) as u32;
    let words = &mut stats as *mut VmStatistics64 as *mut u32;
    // SAFETY: `words` is a `vm_statistics64` and `count` its length in `natural_t` words, which the kernel fills in place
    // and answers KERN_SUCCESS (0).
    if unsafe { host_statistics64(host, HOST_VM_INFO64, words, &mut count) } != 0 {
        return None;
    }
    let pages = u64::from(stats.free_count) + u64::from(stats.inactive_count) + u64::from(stats.speculative_count);
    Some(pages * page as u64 / (1024 * 1024))
}

/// The host port `host_page_size` and `host_statistics64` are asked of. Taken once and kept: `mach_host_self` answers a new
/// send right every call, and these are read about once a second for the whole length of a run.
#[cfg(target_os = "macos")]
fn host_port() -> Option<u32> {
    static HOST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    // SAFETY: `mach_host_self` takes no arguments and answers a port, or 0 (`MACH_PORT_NULL`) if the kernel call failed.
    let host = *HOST.get_or_init(|| unsafe { mach_host_self() });
    (host != 0).then_some(host)
}

/// `mach/vm_statistics.h`'s `vm_statistics64`, which flavor `HOST_VM_INFO64` fills and whose count is its length in
/// `natural_t` words (38). Every field is named so that the three read here land where the kernel puts them, and
/// `available_mib` asserts that at compile time: one field added or moved would silently read a different page count.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
#[allow(dead_code)] // the names are the layout, not everything named is read
struct VmStatistics64 {
    free_count: u32,
    active_count: u32,
    inactive_count: u32,
    wire_count: u32,
    zero_fill_count: u64,
    reactivations: u64,
    pageins: u64,
    pageouts: u64,
    faults: u64,
    cow_faults: u64,
    lookups: u64,
    hits: u64,
    purges: u64,
    purgeable_count: u32,
    speculative_count: u32,
    decompressions: u64,
    compressions: u64,
    swapins: u64,
    swapouts: u64,
    compressor_page_count: u32,
    throttled_count: u32,
    external_page_count: u32,
    internal_page_count: u32,
    total_uncompressed_pages_in_compressor: u64,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    /// `mach/mach.h`: a send right to the host, which the caller is expected to give back.
    fn mach_host_self() -> u32;
    /// `mach/vm_page_size.h`: the VM's page size, which is not the kernel's on Apple silicon.
    fn host_page_size(host: u32, size: *mut usize) -> i32;
    /// `mach/host_info.h`, flavor `HOST_VM_INFO64`: `info` is a `vm_statistics64`, `count` its words in and out.
    fn host_statistics64(host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32;
    /// `sysctl.h`, for `hw.memsize`: `old` is answered `old_len` bytes of it, which the kernel shrinks to what it wrote.
    fn sysctl(
        name: *mut i32,
        namelen: u32,
        old: *mut std::ffi::c_void,
        old_len: *mut usize,
        new: *mut std::ffi::c_void,
        new_len: usize,
    ) -> i32;
}

/// The machine's whole memory: `sysctl hw.memsize`, which is `CTL_HW` (6) and `HW_MEMSIZE` (24).
#[cfg(target_os = "macos")]
fn total_mib() -> Option<u64> {
    const CTL_HW: i32 = 6;
    const HW_MEMSIZE: i32 = 24;
    let mut name = [CTL_HW, HW_MEMSIZE];
    let mut len = std::mem::size_of::<u64>();
    let mut bytes: u64 = 0;
    let out = &mut bytes as *mut u64 as *mut std::ffi::c_void;
    // SAFETY: `hw.memsize` is an `int64_t`, which `bytes` holds and `len` says it holds, and a read takes no new value.
    if unsafe { sysctl(name.as_mut_ptr(), name.len() as u32, out, &mut len, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    Some(bytes / (1024 * 1024))
}

/// The machine's whole memory, from `/proc/meminfo`.
#[cfg(not(target_os = "macos"))]
fn total_mib() -> Option<u64> {
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = meminfo.lines().find(|l| l.starts_with("MemTotal:"))?;
    Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? / 1024)
}

/// Below this the caches go, below `CLOSE_PAGE_MIB` the page does, and below `QUIT_MIB` the browser does.
/// `LUCINANET_LOW_MEMORY_SCALE` scales them, for testing.
const FREE_CACHES_MIB: u64 = 500;
const CLOSE_PAGE_MIB: u64 = 300;
const QUIT_MIB: u64 = 150;

/// Seconds on the engine's own monotonic clock, for the history ledger.
fn history_clock() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs()
}

/// The depth now, from memory and age, held to `retained_page_cap` - or `LUCINANET_HISTORY_DEPTH=n` for an experiment,
/// which is returned whole and uncapped, because an experiment that names a depth asked for that depth and not for a
/// policy. `tabs` holds the ages of each tab (behind, ahead) and is read here, when a navigation starts or an entry is
/// left, never on a timer.
fn history_depth(tabs: &[(Vec<u64>, Vec<u64>)]) -> i64 {
    if let Some(fixed) = std::env::var("LUCINANET_HISTORY_DEPTH").ok().and_then(|s| s.parse::<i64>().ok()) {
        return fixed;
    }
    cap_history_depth(policy_history_depth(tabs), tabs.len())
}

/// How many pages this process may hold *live* for Back and Forward, across the window: one with a single tab, none
/// once there is more than one.
///
/// A kept page is not a snapshot - it is its pipeline, its script heap and its layout tree still standing - and on a
/// 24 GB Mac the policy below allows three of them per side because nothing is short. Measured, `LinkedIn` ->
/// `Reddit` -> `YouTube` -> `about:blank` held 1,281 MiB for pages nobody had asked to go back to against 631 MiB at
/// no retention, and the cost is paid per tab, which is why a second tab ends the retention rather than sharing an
/// allowance. Chromium caps its `bfcache` by bytes and drops pages under pressure; there is no per-page accounting
/// here, so the page that reloads is the one that frees (LN-C175).
fn retained_page_cap(tabs: usize) -> i64 {
    if tabs <= 1 { 1 } else { 0 }
}

/// The policy's depth, narrowed by `retained_page_cap` and never raised by it.
fn cap_history_depth(depth: i64, tabs: usize) -> i64 {
    depth.min(retained_page_cap(tabs))
}

/// The depth the memory policy asks for, before `retained_page_cap` narrows it (docs/specs/history-depth.md). A
/// pressure level from the OS would replace the memory sample (docs/specs/history-depth.md, "Which layer owns the
/// signal"). Servo has one preference for all tabs, so the memory above the reserve is shared between them
/// (`shared_available`) and the deepest tab sets the value.
fn policy_history_depth(tabs: &[(Vec<u64>, Vec<u64>)]) -> i64 {
    use lucinanet_history::policy::{fresh_entries, pressure_from_available, shared_available, side_depth, ttl_secs};
    let (Some(total), Some(available)) = (total_mib(), available_mib()) else { return 2 };
    let pressure = pressure_from_available(available);
    let cap = side_depth(total, shared_available(total, available, tabs.len() as u64), pressure) as usize;
    // The value is a capacity per side, not a count: with every entry fresh it is the cap itself (so the entry about to
    // be added is not trimmed at once); with stale ones it is the fresh ones and room for one more.
    let side = |ages: &[u64]| {
        let fresh = fresh_entries(ages, ttl_secs(total));
        if fresh == ages.len() { cap } else { cap.min(fresh + 1) }
    };
    tabs.iter().map(|(past, future)| side(past).max(side(future))).max().unwrap_or(cap) as i64
}

fn initial_history_depth() -> i64 {
    history_depth(&[])
}

/// Sets Servo session_history_max_length from the policy when a navigation starts or an entry is left. Servo trims the
/// oldest pages beyond it at the navigation (constellation `trim_history`), so a lower value drops the oldest first and
/// Back to them reloads.
#[derive(Default)]
struct HistoryDepth {
    set: Option<i64>,
}

impl HistoryDepth {
    fn apply(&mut self, servo: &Servo, ledgers: &RefCell<HashMap<WebViewId, lucinanet_history::ledger::Ledger>>, live: &[WebViewId]) {
        let mut ledgers = ledgers.borrow_mut();
        ledgers.retain(|id, _| live.contains(id));
        let now = history_clock();
        let tabs: Vec<(Vec<u64>, Vec<u64>)> = live.iter().map(|id| ledgers.get(id).map_or_else(Default::default, |l| l.ages(now))).collect();
        let depth = history_depth(&tabs);
        // Released before the call: if set_preference ever reaches the delegate at once, notify_history_changed borrows the map.
        drop(ledgers);
        // A change of memory is seen when a load starts and applied at the end of that loop pass, so it takes effect for the
        // navigation AFTER the one that triggered it (Servo trims at a navigation).
        if self.set != Some(depth) {
            eprintln!("lucinanet: history depth {depth} over {} tabs (was {:?})", live.len(), self.set);
            servo.set_preference("session_history_max_length", PrefValue::Int(depth));
            self.set = Some(depth);
        }
    }
}

#[derive(Default)]
struct LowMemory {
    checked: Option<Instant>,
    caches_freed: bool,
    page_closed: bool,
}

impl LowMemory {
    fn check(&mut self, servo: &Servo, webview: &WebView, news: &Rc<dyn Fn(News)>) {
        if self.checked.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.checked = Some(Instant::now());
        let Some(available) = available_mib() else { return };
        let scale: u64 = std::env::var("LUCINANET_LOW_MEMORY_SCALE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        if available >= FREE_CACHES_MIB * scale {
            self.caches_freed = false;
            self.page_closed = false;
            return;
        }
        if !self.caches_freed {
            self.caches_freed = true;
            eprintln!("lucinanet: low memory, {available} MiB left: freeing caches");
            servo.network_manager().clear_cache();
            // The kept pages go with the depth policy, which `HistoryDepth::apply` sets at the next navigation (Servo trims only then).
            servo_allocator_purge();
        }
        if available < CLOSE_PAGE_MIB * scale && !self.page_closed {
            self.page_closed = true;
            eprintln!("lucinanet: low memory, {available} MiB left: closing the page");
            webview.load(Url::parse("about:blank").expect("a valid URL"));
            news(News::Crashed("Not enough memory for this page. It was closed.".into()));
            servo_allocator_purge();
        }
        if available < QUIT_MIB * scale {
            // Better the browser than the whole machine.
            eprintln!("lucinanet: low memory, {available} MiB left: quitting");
            std::process::exit(3);
        }
    }
}

/// Gives freed pages back to the system now.
fn servo_allocator_purge() {
    // SAFETY: the name is a valid NUL-terminated jemalloc control, which takes no arguments.
    unsafe {
        tikv_jemalloc_sys::mallctl(
            c"arena.4096.purge".as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        );
    }
}

/// What `malloc_conf` asks jemalloc for, in milliseconds: a freed page goes back to the system after a second rather
/// than after jemalloc's default three (`REPORT-CPU.md`, RAM #2).
const JEMALLOC_DECAY_MS: isize = 1000;

/// Tells a running jemalloc the decay times, rather than hoping the `malloc_conf` global `main.rs` exports was read:
/// that one is looked at once, at the allocator's own boot, and only under the name the build was configured for -
/// plain without a prefix, `_rjem_malloc_conf` with the Apple one.
///
/// `arenas.*` is the default of every arena rather than one arena's setting, so this says it to all four at once and
/// to any the engine opens later. Called first from `main`, before a window exists.
pub(crate) fn set_jemalloc_decay() {
    set_jemalloc_decay_ms(c"arenas.dirty_decay_ms");
    set_jemalloc_decay_ms(c"arenas.muzzy_decay_ms");
}

fn set_jemalloc_decay_ms(name: &std::ffi::CStr) {
    let mut value: isize = JEMALLOC_DECAY_MS;
    // SAFETY: `name` is a NUL-terminated jemalloc control and `value` is the `ssize_t` its handler asks for, which it
    // requires to be exactly `sizeof(ssize_t)` wide. A control that is absent, read-only or handed another width is
    // answered with an error code and writes nothing, so the cost of being wrong here is the line below.
    let refused = unsafe {
        tikv_jemalloc_sys::mallctl(
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::from_mut(&mut value).cast::<std::ffi::c_void>(),
            std::mem::size_of::<isize>(),
        )
    };
    if refused != 0 {
        eprintln!("lucinanet: jemalloc refused {} ({refused}), so its own decay stays", name.to_string_lossy());
    }
}

/// Brimstone's structural function cache lives in the profile (`js-fn-cache`, size-capped by the engine): scripts compiled
/// once are reused on the next visit and across a player's releases. The directory is a place compiled function records are
/// loaded from and run, so it is ours to name and never comes from the environment: this tells the engine the profile's
/// directory through `mozjs_sys::engine::cx::set_function_cache_config`, unless the profile is `none` (then nothing is kept).
/// The engine reads no environment variable for it in this build (LN-C120).
///
/// Opt-in with `LUCINANET_JS_FN_CACHE=1` (that variable is read here, by us, and is only the switch: it names no directory) until
/// the engine partitions the cache per top-level site: a cache shared across sites lets one site time another's scripts, which
/// leaks history (js-2, 2026-11-08). Measurements only until then.
///
/// Call it once, before the first JavaScript context exists: `main` calls it first.
pub(crate) fn set_js_fn_cache_dir() {
    if std::env::var("LUCINANET_JS_FN_CACHE").as_deref() != Ok("1") {
        return;
    }
    if let Some(dir) = profile_dir() {
        let config = mozjs_sys::engine::cx::FunctionCacheConfig { dir: dir.join("js-fn-cache"), max_mb: 64, enabled: true };
        if let Err(err) = mozjs_sys::engine::cx::set_function_cache_config(config) {
            eprintln!("lucinanet: the JavaScript function cache stays off: {err}");
        }
    }
}

/// Where the profile lives: `LUCINANET_PROFILE_DIR`, else `/data/lucina/net` on Juno (as other apps' `/data/lucina/<app>`),
/// else `$XDG_DATA_HOME/lucinanet` or `~/.local/share/lucinanet` on a desktop.
/// The HTTP disk cache bound in bytes from `LUCINANET_HTTP_CACHE_MB` (unset or not a number: 256 MB; 0: no disk cache).
fn http_cache_bytes(megabytes: Option<&str>) -> Option<u64> {
    let mb = megabytes.and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(256);
    (mb > 0).then(|| mb.saturating_mul(1024 * 1024))
}

/// Why the HTTP disk cache file is where it is (logged once at start).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CacheHome {
    /// Juno's tmpfs, an INTERIM measure (see `http_cache_location`).
    Tmpfs,
    /// The profile directory (every other machine).
    Profile,
    /// `LUCINANET_HTTP_CACHE_DIR`.
    Override,
    /// An incognito session's own profile directory, removed when the process ends (LN-C014).
    Ephemeral,
}

impl CacheHome {
    fn reason(self) -> &'static str {
        match self {
            CacheHome::Tmpfs => "tmpfs, interim: /data writeback errors are not reported yet",
            CacheHome::Profile => "profile",
            CacheHome::Override => "LUCINANET_HTTP_CACHE_DIR",
            CacheHome::Ephemeral => "incognito, removed at exit",
        }
    }
}

/// Juno's tmpfs directory for the HTTP disk cache, or None on every other machine. Juno is the host with
/// `/run/lucina`, the directory of the AccessKit adapter's sockets (crates/lucinanet-ax); `/run` is tmpfs there.
/// INTERIM; see `http_cache_location`.
fn juno_cache_dir() -> Option<&'static std::path::Path> {
    std::path::Path::new("/run/lucina").is_dir().then_some(std::path::Path::new("/run/lucina/net"))
}

/// Where the HTTP disk cache file goes and how big it may be, or None when there is no disk cache. Pure; the caller
/// creates the directory. `profile` is None when there is no profile directory (`LUCINANET_PROFILE_DIR=none` or an
/// unusable one); then only an explicit `dir_override` (`LUCINANET_HTTP_CACHE_DIR`, ignored when empty) gives a cache.
/// Otherwise the directory is `dir_override`, else `tmpfs_dir` (Some only on Juno), else the profile. Size:
/// `megabytes_override` (`LUCINANET_HTTP_CACHE_MB`, see `http_cache_bytes`; 0 means off) wins, else 64 MB on tmpfs and 256 MB elsewhere.
/// The tmpfs location is INTERIM: it goes back under the profile on `/data` when Juno kernel patch 1242 (write errors reported
/// at fsync) and the writeback steps are on the installed generation. The third value says why the file is where it is.
/// `ephemeral` is an incognito session (LN-C014): its profile is a directory that is removed at exit, so it is the cache's
/// home whatever the other two doors say, and the bound is the tmpfs one - the disk this session writes is a disk it leaves.
fn http_cache_location(
    profile: Option<&std::path::Path>,
    tmpfs_dir: Option<&std::path::Path>,
    dir_override: Option<&str>,
    megabytes_override: Option<&str>,
    ephemeral: bool,
) -> Option<(PathBuf, u64, CacheHome)> {
    let dir_override = if ephemeral { None } else { dir_override.map(str::trim).filter(|d| !d.is_empty()) };
    let (dir, default_mb, home) = match (dir_override, profile) {
        (Some(dir), _) => (PathBuf::from(dir), 256, CacheHome::Override),
        (None, None) => return None,
        (None, Some(profile)) if ephemeral => (profile.to_path_buf(), 64, CacheHome::Ephemeral),
        (None, Some(profile)) => match tmpfs_dir {
            Some(tmpfs) => (tmpfs.to_path_buf(), 64, CacheHome::Tmpfs),
            None => (profile.to_path_buf(), 256, CacheHome::Profile),
        },
    };
    let bytes = match megabytes_override {
        Some(_) => http_cache_bytes(megabytes_override)?,
        None => default_mb * 1024 * 1024,
    };
    Some((dir.join("http-cache.redb"), bytes, home))
}

/// The profile this process keeps. A normal build takes what the environment names and falls back to this machine's own
/// directory; a harness build (LN-C142) falls back to nothing instead, and refuses a directory that is the real one - the
/// incident behind it was a measurement build started with `--help` that opened the owner's profile and restored his
/// session. The rule is `lucinanet_ui::decide_profile`; this is the one place that reads the environment for it.
/// `pub(crate)` because `--daily-digest` asks for the directory and nothing else of a run: the report is
/// read before an engine exists, by a process that never opens a window.
pub(crate) fn profile_dir() -> Option<std::path::PathBuf> {
    #[cfg(feature = "harness")]
    {
        let requested = std::env::var_os("LUCINANET_PROFILE_DIR");
        let default = default_profile_dir();
        lucinanet_ui::harness_profile(requested.as_deref(), default.as_deref())
    }
    #[cfg(not(feature = "harness"))]
    {
        match std::env::var_os("LUCINANET_PROFILE_DIR") {
            Some(dir) if dir == "none" => return None,
            Some(dir) if !dir.is_empty() => return Some(std::path::PathBuf::from(dir)),
            _ => {},
        }
        default_profile_dir()
    }
}

/// An incognito session's profile (LN-C014): a directory under this machine's temp, named for this process, made by the
/// caller and taken away again when the process ends. Servo must put its cookies, HSTS state and storage *somewhere*,
/// and this is the somewhere that is not the profile; nothing else reads it, so there is no session in it to restore.
/// Two windows in one process is not a case here - one process, one session, one directory.
fn ephemeral_profile_dir() -> Option<std::path::PathBuf> {
    Some(std::env::temp_dir().join(format!("lucinanet-incognito-{}", std::process::id())))
}

/// Where this machine keeps its profile when the environment names nowhere: the application-support directory under the
/// home on macOS, `/data/lucina/net` on a device that has a `/data`, and `$XDG_DATA_HOME` or `~/.local/share` elsewhere.
fn default_profile_dir() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(home).join("Library/Application Support/LucinaNet"));
    }
    if std::path::Path::new("/data").is_dir() {
        return Some(PathBuf::from("/data/lucina/net"));
    }
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(data.join("lucinanet"))
}

#[cfg(test)]
mod http_cache_tests {
    use super::{CacheHome, http_cache_bytes, http_cache_location, juno_cache_dir};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_bound_defaults_to_256_mb_and_zero_turns_the_cache_off() {
        assert_eq!(http_cache_bytes(None), Some(256 * 1024 * 1024));
        assert_eq!(http_cache_bytes(Some("junk")), Some(256 * 1024 * 1024));
        assert_eq!(http_cache_bytes(Some(" 64 ")), Some(64 * 1024 * 1024));
        assert_eq!(http_cache_bytes(Some("0")), None);
        assert_eq!(http_cache_bytes(Some("18446744073709551615")), Some(u64::MAX));
    }

    const MB: u64 = 1024 * 1024;

    fn loc(
        profile: Option<&str>,
        tmpfs: Option<&str>,
        dir: Option<&str>,
        mb: Option<&str>,
    ) -> Option<(PathBuf, u64, CacheHome)> {
        http_cache_location(profile.map(Path::new), tmpfs.map(Path::new), dir, mb, false)
    }

    /// The same, for an incognito session (LN-C014), which has no doors but the size's.
    fn sloc(
        profile: Option<&str>,
        tmpfs: Option<&str>,
        dir: Option<&str>,
        mb: Option<&str>,
    ) -> Option<(PathBuf, u64, CacheHome)> {
        http_cache_location(profile.map(Path::new), tmpfs.map(Path::new), dir, mb, true)
    }

    #[test]
    fn the_logged_reason_names_the_home() {
        assert_eq!(CacheHome::Tmpfs.reason(), "tmpfs, interim: /data writeback errors are not reported yet");
        assert_eq!(CacheHome::Profile.reason(), "profile");
        assert_eq!(CacheHome::Override.reason(), "LUCINANET_HTTP_CACHE_DIR");
        assert_eq!(CacheHome::Ephemeral.reason(), "incognito, removed at exit");
    }

    /// LN-C014: an incognito session's cache is in the session's own directory and nowhere else - not on the tmpfs that
    /// outlives the process, not in the directory the environment names - with the tmpfs bound of 64 MB, and `0` still
    /// turns it off.
    #[test]
    fn incognito_caches_in_the_sessions_own_directory_only() {
        assert_eq!(sloc(Some("/var/cache/lucinanet-incognito-42"), None, None, None), Some((PathBuf::from("/var/cache/lucinanet-incognito-42/http-cache.redb"), 64 * MB, CacheHome::Ephemeral)));
        assert_eq!(sloc(Some("/var/cache/lucinanet-incognito-42"), Some("/run/lucina/net"), Some("/persistent"), None), sloc(Some("/var/cache/lucinanet-incognito-42"), None, None, None), "neither door is open");
        assert_eq!(sloc(Some("/var/cache/lucinanet-incognito-42"), None, None, Some("0")), None, "the size's door stays");
        assert_eq!(sloc(Some("/var/cache/lucinanet-incognito-42"), None, None, Some("32")), Some((PathBuf::from("/var/cache/lucinanet-incognito-42/http-cache.redb"), 32 * MB, CacheHome::Ephemeral)));
        assert_eq!(sloc(None, Some("/run/lucina/net"), None, None), None, "with no session directory there is nothing ephemeral to write to");
    }

    #[test]
    fn profile_only_is_256_mb_in_the_profile() {
        assert_eq!(
            loc(Some("/p"), None, None, None),
            Some((PathBuf::from("/p/http-cache.redb"), 256 * MB, CacheHome::Profile))
        );
    }

    #[test]
    fn tmpfs_present_is_64_mb_there() {
        assert_eq!(
            loc(Some("/p"), Some("/run/lucina/net"), None, None),
            Some((PathBuf::from("/run/lucina/net/http-cache.redb"), 64 * MB, CacheHome::Tmpfs))
        );
    }

    #[test]
    fn juno_is_the_host_with_run_lucina_and_the_cache_goes_under_it() {
        let juno = std::path::Path::new("/run/lucina").is_dir();
        assert_eq!(juno_cache_dir().is_some(), juno);
        assert_eq!(juno_cache_dir(), juno.then(|| Path::new("/run/lucina/net")));
    }

    #[test]
    fn the_cache_file_is_inside_the_chosen_directory_whatever_the_home() {
        // The caller creates the parent of the returned file, so it must be the directory the home names.
        for (got, dir) in [
            (loc(Some("/p"), None, None, None), "/p"),
            (loc(Some("/p"), Some("/run/lucina/net"), None, None), "/run/lucina/net"),
            (loc(None, None, Some("/x"), Some("64")), "/x"),
        ] {
            let (file, _, home) = got.unwrap();
            assert_eq!(file.parent(), Some(Path::new(dir)), "{home:?}");
            assert_eq!(file.file_name().unwrap(), "http-cache.redb");
        }
    }

    #[test]
    fn dir_override_wins_over_tmpfs() {
        assert_eq!(
            loc(Some("/p"), Some("/run/lucina/net"), Some("/x"), None),
            Some((PathBuf::from("/x/http-cache.redb"), 256 * MB, CacheHome::Override))
        );
    }

    #[test]
    fn megabytes_override_wins_on_tmpfs() {
        assert_eq!(
            loc(Some("/p"), Some("/run/lucina/net"), None, Some("100")),
            Some((PathBuf::from("/run/lucina/net/http-cache.redb"), 100 * MB, CacheHome::Tmpfs))
        );
    }

    #[test]
    fn zero_megabytes_turns_it_off() {
        assert_eq!(loc(Some("/p"), None, None, Some("0")), None);
        assert_eq!(loc(Some("/p"), Some("/run/lucina/net"), Some("/x"), Some("0")), None);
    }

    #[test]
    fn no_profile_and_no_override_is_no_cache_even_with_tmpfs() {
        assert_eq!(loc(None, Some("/run/lucina/net"), None, None), None);
        assert_eq!(
            loc(None, None, Some("/x"), None),
            Some((PathBuf::from("/x/http-cache.redb"), 256 * MB, CacheHome::Override))
        );
    }

    #[test]
    fn an_empty_dir_override_is_unset() {
        assert_eq!(
            loc(Some("/p"), Some("/run/lucina/net"), Some(""), None),
            Some((PathBuf::from("/run/lucina/net/http-cache.redb"), 64 * MB, CacheHome::Tmpfs))
        );
        assert_eq!(loc(None, None, Some(""), None), None);
    }
}

#[cfg(test)]
mod platform_identity_tests {
    use super::{Preferences, set_platform_identity};

    /// The preferences the engine starts with say one thing: the User-Agent's token and `navigator.platform` both
    /// come from the table row of the build target.
    #[test]
    fn user_agent_and_navigator_platform_are_the_build_targets_table_row() {
        let mut preferences = Preferences::default();
        set_platform_identity(&mut preferences);
        let id = lucinanet_ui::platform::platform_identity(std::env::consts::OS, std::env::consts::ARCH);
        assert_eq!(preferences.navigator_platform, id.navigator_platform);
        assert!(preferences.user_agent.contains(&format!("({})", id.ua_token)), "{}", preferences.user_agent);
        assert_eq!(preferences.user_agent, lucinanet_ui::USER_AGENT.as_str());
    }
}

#[cfg(test)]
mod memory_pref_tests {
    use super::{
        PrefValue, Preferences, RAM_HTTP_CACHE_ENTRIES, cap_history_depth, retained_page_cap, set_memory_prefs,
    };

    /// The engine starts on Servo's own 5000, which is the *weight* of the entries held in RAM rather than a count of
    /// urls, so a heavy site never fills it and the JS bundles and media segments it did hold stay resident beside the
    /// disk cache that already has them (LN-C175, RAM #3).
    #[test]
    fn the_in_ram_http_cache_is_capped_below_the_engine_default() {
        let mut preferences = Preferences::default();
        assert_eq!(preferences.network_http_cache_size, 5000, "the engine default is the thing being capped");
        set_memory_prefs(&mut preferences);
        assert_eq!(preferences.network_http_cache_size, RAM_HTTP_CACHE_ENTRIES);
    }

    /// The cap is a default and not a rule: the `extra_prefs` loop runs after it with the value the door's parser
    /// gives a plain number, so a measurement build still gets the number it asked for.
    #[test]
    fn an_experiment_naming_the_cache_size_outranks_the_cap() {
        let mut preferences = Preferences::default();
        set_memory_prefs(&mut preferences);
        preferences.set_value("network_http_cache_size", PrefValue::from_booleanish_str("4096"));
        assert_eq!(preferences.network_http_cache_size, 4096);
    }

    /// One tab may hold the page Back would restore. A second ends it: the kept page is a live pipeline, its cost is
    /// paid per tab, and `LinkedIn` -> `Reddit` -> `YouTube` -> `about:blank` measured 1,281 MiB against 631 MiB with
    /// nothing kept (LN-C175).
    #[test]
    fn the_history_depth_cap_keeps_one_page_for_one_tab() {
        assert_eq!(retained_page_cap(0), 1, "the window before its first tab is built still keeps one");
        assert_eq!(retained_page_cap(1), 1);
        assert_eq!(retained_page_cap(2), 0);
        assert_eq!(retained_page_cap(9), 0);
    }

    /// The cap only ever narrows what the memory policy asked for: a policy that allows less than it - on a small
    /// machine, or a pressured one - is left alone rather than raised.
    #[test]
    fn the_history_depth_cap_narrows_the_policy_and_never_raises_it() {
        assert_eq!(cap_history_depth(3, 1), 1);
        assert_eq!(cap_history_depth(3, 2), 0);
        assert_eq!(cap_history_depth(1, 1), 1);
        assert_eq!(cap_history_depth(0, 1), 0);
        assert_eq!(cap_history_depth(0, 2), 0);
    }
}

#[cfg(test)]
mod shell_background_tests {
    use super::{Theme, shell_bg_for_theme};

    /// The shell the text of an unstyled page lands on follows the theme rather than staying white, which is what
    /// put Night Mode's near-white `CanvasText` on white at 1.22:1 (LN-C065).
    #[test]
    fn the_shell_is_the_themes_own_surface() {
        // `#16161b`: the ground `about:home` and `about:settings` paint, so a bare page matches the browser.
        assert_eq!(shell_bg_for_theme(Theme::Dark), [22.0 / 255.0, 22.0 / 255.0, 27.0 / 255.0, 1.0]);
        // Light is Servo's own default, so a light run draws exactly what it drew before.
        assert_eq!(shell_bg_for_theme(Theme::Light), [1.0, 1.0, 1.0, 1.0]);
    }
}

#[cfg(test)]
mod vpn_route_tests {
    use super::{
        GATEWAY_LABEL, GatewayState, LUBMI_NAME, TailscalePeer, VPN, VPN_ON, VpnAsk, VpnPeerItem, VpnTarget, approval_page,
        approval_row_detail, gateway_row_detail, route_rows, vpn_action_of, vpn_label, vpn_target_of, vpn_words,
    };
    use lucinanet_vpn::IpType;

    fn peer(hostname: &str, ip: &str, os: &str, capable: bool) -> TailscalePeer {
        TailscalePeer {
            hostname: hostname.to_owned(),
            ip: ip.to_owned(),
            os: os.to_owned(),
            online: true,
            exit_node_option: capable,
            active_exit: false,
        }
    }

    /// The menu's ids are a vocabulary of three, and an id is the only thing a press brings back to the engine.
    /// What is not one of the three says so rather than becoming an argument to a child process.
    #[test]
    fn a_rows_id_names_the_route_it_was_built_from() {
        assert_eq!(vpn_target_of("off").unwrap(), VpnTarget::Off);
        assert_eq!(vpn_target_of(LUBMI_NAME).unwrap(), VpnTarget::LubmiMysterium);
        assert_eq!(
            vpn_target_of("ts:100.74.158.126:raffa").unwrap(),
            VpnTarget::TailscaleExit { hostname: "raffa".to_owned(), ip: "100.74.158.126".to_owned() }
        );
        // Split from the right: an IPv6 address is made of the same colons that separate it from the name.
        assert_eq!(
            vpn_target_of("ts:fd7a::22:raffa").unwrap(),
            VpnTarget::TailscaleExit { hostname: "raffa".to_owned(), ip: "fd7a::22".to_owned() }
        );
        for not_a_route in [
            "",
            "off ",
            "TOR",
            "ts:raffa",
            "ts:100.74.158.126:",
            "ts:; rm -rf /:raffa",
            "ts:100.74.158.126:raffa --exit-node=evil",
            "raffa",
        ] {
            assert!(vpn_target_of(not_a_route).is_err(), "'{not_a_route}' is not a row this menu sends");
        }
    }

    /// The rows a person reads, and the one of them the machine is on. The six that need no device — direct, the old
    /// residential forward, and the Mysterium gateway on `lubmipc` under each of its two exit kinds — plus the two
    /// that ask the box something are there whether or not the tailnet answered, which is what makes the panel worth
    /// opening on a machine that has tailscale installed and signed out.
    #[test]
    fn the_rows_are_the_routes_that_need_no_device_the_two_asks_and_whatever_the_tailnet_named() {
        let peers = [peer("raffa", "100.74.158.126", "linux", true), peer("lubmipc", "100.200.0.2", "", true)];
        let rows = route_rows(&VpnTarget::Off, &peers, None);
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            [
                "off",
                "lubmi",
                "lubmi-gw:DE:residential",
                "lubmi-gw:US:residential",
                "lubmi-gw:DE:hosting",
                "lubmi-gw:US:hosting",
                "lubmi-gw:status",
                "lubmi-gw:auth",
                "ts:100.74.158.126:raffa",
                "ts:100.200.0.2:lubmipc"
            ]
        );
        assert_eq!(
            rows[0],
            VpnPeerItem {
                id: "off".to_owned(),
                label: "Off (Direct)".to_owned(),
                detail: "the machine's own route".to_owned(),
                active: true
            }
        );
        assert_eq!(rows[1].label, "Lubmi Mysterium", "the row says what the route is, not just who runs it");
        assert_eq!(rows[2].label, "Gateway DE (Residential)", "the gateway row names its country and kind");
        assert_eq!(
            rows[2].detail,
            "residential exit on lubmipc · one session shared with its other clients",
            "the note about the one shared exit is on every gateway row, and names the box it belongs to"
        );
        assert!(
            rows[2..6].iter().all(|row| row.detail.contains(GATEWAY_LABEL)),
            "a gateway row says which box it goes to, because it is not this machine's tunnel"
        );
        assert_eq!(rows[8].label, "raffa", "a device by the name its owner gave it");
        assert_eq!(rows[8].detail, "100.74.158.126 (linux)", "and what it means for the traffic, beside it");
        assert_eq!(rows[9].detail, "100.200.0.2", "a device that did not say what it runs has its address alone");
        assert!(
            rows.iter().skip(1).all(|row| !row.active),
            "direct is on the machine's own route, and it is the row that says so"
        );

        // The device the machine is going out through is the marked row, and no other: the check is the panel's
        // answer to "where is my traffic", which is the question a menu of routes exists for.
        let on_raffa = VpnTarget::TailscaleExit { hostname: "raffa".to_owned(), ip: "100.74.158.126".to_owned() };
        let rows = route_rows(&on_raffa, &peers, None);
        assert!(
            rows[8].active && rows[..8].iter().all(|row| !row.active) && !rows[9].active,
            "one row is marked, and it is the route in use"
        );
        // The gateway route the machine is on is its own row, and no other.
        let on_gw = VpnTarget::LubmiGateway { country: "DE".to_owned(), ip_type: IpType::Residential };
        let rows = route_rows(&on_gw, &peers, None);
        assert!(
            rows[2].active && rows[..2].iter().all(|row| !row.active) && rows[3..].iter().all(|row| !row.active),
            "the gateway row is marked when the machine is on it, and the asks never are"
        );
        // A tailnet with nothing on it, or one that could not be read: the routes and the asks stay.
        assert_eq!(route_rows(&VpnTarget::LubmiMysterium, &[], None).len(), 8, "no devices, eight rows");
        let rows = route_rows(&VpnTarget::LubmiMysterium, &peers, None);
        assert!(rows[1].active && !rows[0].active && rows[2..].iter().all(|row| !row.active));
    }

    /// The two ask rows are the panel's only way of asking the box a question instead of moving this machine, so
    /// they are never marked and their second line is what the box last said — or what pressing them will do before
    /// it has ever been asked.
    #[test]
    fn the_ask_rows_belong_to_the_gateway_and_mark_nothing() {
        let rows = route_rows(&VpnTarget::Off, &[], None);
        let asks = &rows[6..8];
        assert_eq!(
            asks.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(),
            ["Ask the gateway", "Approve in a browser"]
        );
        assert!(
            asks.iter().all(|row| !row.active),
            "an answer from the box is not a route this machine took, and a marked row would say it was"
        );
        assert_eq!(
            asks[0].detail,
            "asks lubmipc over ssh what it is doing, and says so",
            "before anything has been asked, the row says what the press would do"
        );
        assert!(
            asks[1].detail.contains("the page to approve at"),
            "and the approval row says it asks for a page rather than anything pasted"
        );

        // Once the box has answered, its own words are the row's second line, so a row and a note cannot disagree.
        let rows = route_rows(
            &VpnTarget::Off,
            &[],
            Some(&GatewayState::GatewayUnreachable {
                gateway: "lubmi@100.115.40.19".to_owned(),
                detail: "ssh: connect to host timed out".to_owned(),
            }),
        );
        assert_eq!(rows[6].detail, "gateway lubmi@100.115.40.19 unreachable: ssh: connect to host timed out");
        assert!(
            rows[..6].iter().all(|row| !row.active) && rows[6].label == "Ask the gateway",
            "a dead transport says so on the ask row and changes no route row"
        );
    }

    /// What a gateway row promises and what one delivers, once the box has checked its own exit from the outside:
    /// the verified address and country are on the row, and they are the gateway's answer rather than this menu's
    /// guess. Any other state leaves the row on its promise, because an attempt is not an exit.
    #[test]
    fn a_gateway_row_shows_the_exit_the_gateway_verified_and_no_other() {
        let verified = GatewayState::ConnectedVerified {
            gateway: "lubmi@100.115.40.19".to_owned(),
            requested_country: "DE".to_owned(),
            ip_type: IpType::Residential,
            exit_ip: "5.180.81.9".to_owned(),
            exit_country: "NL".to_owned(),
        };
        assert_eq!(
            gateway_row_detail(IpType::Residential, Some(&verified)),
            "residential exit on lubmipc · one session shared with its other clients · verified: 5.180.81.9 (NL)",
            "the country that came back is shown, and it is allowed to differ from the one asked for"
        );
        // A connect that has not been checked, or was refused, says nothing about where the traffic goes.
        for not_a_route in [
            GatewayState::Off,
            GatewayState::Connecting {
                gateway: "lubmi@100.115.40.19".to_owned(),
                country: "DE".to_owned(),
                ip_type: IpType::Residential,
            },
            GatewayState::LoginRequired {
                gateway: "lubmi@100.115.40.19".to_owned(),
                auth_url: None,
                detail: "mystvpn requires authentication".to_owned(),
            },
            GatewayState::Reconnecting {
                gateway: "lubmi@100.115.40.19".to_owned(),
                country: "DE".to_owned(),
                ip_type: IpType::Residential,
                reason: "the public-address check did not answer".to_owned(),
            },
            GatewayState::Error {
                gateway: "lubmi@100.115.40.19".to_owned(),
                detail: "mystvpn down".to_owned(),
            },
        ] {
            assert_eq!(
                gateway_row_detail(IpType::Residential, Some(&not_a_route)),
                "residential exit on lubmipc · one session shared with its other clients",
                "{} is not a verified exit, so the row cannot name one",
                not_a_route.summary_line()
            );
        }
    }

    /// The approval page is a url out of a remote machine's log, and it is opened only as what it has to be: an
    /// https address. Anything else is said rather than loaded, and nothing is ever asked of the person to paste.
    #[test]
    fn only_an_https_address_is_opened_as_the_approval_page() {
        assert_eq!(
            approval_page("https://mysterium.network/approve?id=abc").map(|u| u.to_string()),
            Some("https://mysterium.network/approve?id=abc".to_owned())
        );
        for not_a_page in [
            "",
            "approve",
            "http://100.115.40.19/approve",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "https://",
        ] {
            assert!(approval_page(not_a_page).is_none(), "'{not_a_page}' is not an address to load");
        }
    }

    /// The row that asks for the approval page says which page it will open, and says there is none when the box
    /// named nothing — the same answer either way, in the note and on the row.
    #[test]
    fn the_approval_row_names_the_page_it_will_open_or_says_there_is_none() {
        let with_page = GatewayState::LoginRequired {
            gateway: "lubmi@100.115.40.19".to_owned(),
            auth_url: Some("https://mysterium.network/approve?id=abc".to_owned()),
            detail: "mystvpn requires authentication".to_owned(),
        };
        assert_eq!(approval_row_detail(Some(&with_page)), "opens https://mysterium.network/approve?id=abc in a new tab");
        let without = GatewayState::LoginRequired {
            gateway: "lubmi@100.115.40.19".to_owned(),
            auth_url: None,
            detail: "mystvpn requires authentication".to_owned(),
        };
        assert_eq!(
            approval_row_detail(Some(&without)),
            "lubmipc has named no page yet: asking it again is all there is"
        );
        // An address the engine will not load is said of rather than promised: a row cannot offer to open what
        // the press underneath it would refuse.
        let not_a_page = GatewayState::LoginRequired {
            gateway: "lubmi@100.115.40.19".to_owned(),
            auth_url: Some("http://100.115.40.19/approve".to_owned()),
            detail: "mystvpn requires authentication".to_owned(),
        };
        assert_eq!(
            approval_row_detail(Some(&not_a_page)),
            "lubmipc named an address that is not a page to open: http://100.115.40.19/approve"
        );
        assert_eq!(
            approval_row_detail(Some(&GatewayState::Off)),
            "asks lubmipc for the page to approve at, if it wants approving"
        );
    }


    /// The pill has two words, so the route's name goes to the note and the log line - and a refusal keeps its
    /// reason in the same place, which is the only way a person finds out a device would not take the traffic.
    #[test]
    fn the_pill_says_two_words_and_the_note_says_the_rest() {
        assert_eq!(vpn_label(&VpnTarget::Off), VPN);
        assert_eq!(vpn_label(&VpnTarget::LubmiMysterium), VPN_ON);
        assert_eq!(vpn_label(&VpnTarget::TailscaleExit { hostname: "raffa".into(), ip: "100.74.158.126".into() }), VPN_ON);
        assert_eq!(vpn_label(&VpnTarget::LubmiGateway { country: "DE".into(), ip_type: IpType::Residential }), VPN_ON);
        assert_eq!(vpn_words(&VpnTarget::Off, None), "VPN: direct");
        assert_eq!(vpn_words(&VpnTarget::LubmiMysterium, None), "VPN: lubmi");
        assert_eq!(vpn_words(&VpnTarget::TailscaleExit { hostname: "raffa".into(), ip: "100.74.158.126".into() }, None), "VPN: raffa");
        assert_eq!(
            vpn_words(&VpnTarget::LubmiGateway { country: "DE".into(), ip_type: IpType::Residential }, None),
            "VPN: DE",
            "the gateway route is named by the country it was asked for"
        );
        assert_eq!(
            vpn_words(&VpnTarget::Off, Some("tailscale set: not logged in")),
            "VPN still through direct: tailscale set: not logged in",
            "a switch that failed part way says where the traffic is before it says what refused"
        );
    }

    /// The gateway rows are a vocabulary of their own: `lubmi-gw:<CC>:<kind>`, with the country two ASCII letters
    /// and the kind one of the two words [`IpType::parse`] knows. An id that got here from somewhere other than a
    /// row says so rather than becoming an argument to the remote shell.
    #[test]
    fn a_gateway_rows_id_names_the_route_it_was_built_from() {
        assert_eq!(
            vpn_target_of("lubmi-gw:DE:residential").unwrap(),
            VpnTarget::LubmiGateway { country: "DE".to_owned(), ip_type: IpType::Residential }
        );
        assert_eq!(
            vpn_target_of("lubmi-gw:us:hosting").unwrap(),
            VpnTarget::LubmiGateway { country: "US".to_owned(), ip_type: IpType::Hosting },
            "the country is upper-cased on the way in, so the row and the argv agree"
        );
        for not_a_route in [
            "lubmi-gw:",
            "lubmi-gw:DE",
            "lubmi-gw:DE:residential ",
            "lubmi-gw:DE:RESIDENTIAL",
            "lubmi-gw:DE:datacenter",
            "lubmi-gw:USA:residential",
            "lubmi-gw:de; rm -rf:residential",
            "lubmi-gw:--exit-node=evil:residential",
        ] {
            assert!(vpn_target_of(not_a_route).is_err(), "'{not_a_route}' is not a row this menu sends");
        }
    }

    /// `lubmi-gw:status` and `lubmi-gw:auth` are not routes — they ask the gateway for its state and open its
    /// approval page — and [`vpn_action_of`] is the one place that tells an id which of the three it is.
    #[test]
    fn status_and_auth_are_asks_not_routes() {
        assert!(matches!(vpn_action_of("lubmi-gw:status").unwrap(), VpnAsk::GatewayStatus));
        assert!(matches!(vpn_action_of("lubmi-gw:auth").unwrap(), VpnAsk::GatewayAuth));
        assert!(matches!(
            vpn_action_of("lubmi-gw:DE:residential").unwrap(),
            VpnAsk::Route(VpnTarget::LubmiGateway { .. })
        ));
        assert!(vpn_action_of("not-a-route").is_err());
    }
}

#[cfg(test)]
mod paint_gate_tests {
    use super::{LOOP_WAIT, paint_gate_us};
    use crate::rules::pacing::{FASTEST_FRAME_US, UNPACED_FRAMES, frame_wait, next_frame_us};
    use std::time::Duration;

    /// A run that has painted nothing, and an urgent frame of one that has, are never made to wait: the first
    /// picture of a document, a press and a screenshot are what this thread exists to answer (`REPORT-CPU.md`,
    /// the animation that starved the `eval`).
    #[test]
    fn the_first_frame_and_any_urgent_frame_paint_at_once() {
        assert_eq!(paint_gate_us(None, 0, false), 0, "nothing painted yet");
        assert_eq!(paint_gate_us(None, 40_000, false), 0);
        for cost in [0, 1, 40_000, u64::MAX] {
            assert_eq!(paint_gate_us(Some(0), cost, true), 0, "urgent pays no gate at {cost} us");
            assert_eq!(paint_gate_us(Some(999_999), cost, true), 0);
        }
    }

    /// A page that only animates is paced at the frame timer's own interval: no faster than `FASTEST_FRAME_US`,
    /// and at least twice what the last frame cost, so at most half this thread goes to painting.
    #[test]
    fn an_animation_is_paced_at_the_frame_timers_interval() {
        // A cheap frame, 3 ms into a 16 ms interval: the remaining 13 ms.
        assert_eq!(paint_gate_us(Some(3000), 1000, false), FASTEST_FRAME_US - 3000);
        // A 40 ms frame is paced at 80 ms: 45 ms into it, the remaining 35.
        assert_eq!(paint_gate_us(Some(45000), 40000, false), 35000);
        // The gate is exactly the interval minus what has passed, whatever the interval.
        for cost in [0u64, 8000, 8001, 20000, 100000] {
            let since = cost / 3;
            assert_eq!(paint_gate_us(Some(since), cost, false), next_frame_us(false, cost) - since, "{cost} us");
        }
    }

    /// The gate is the frame timer's rule read from the other side: a paced frame is started one interval after
    /// the last start, which is what `frame_wait` answers for the same run. A page cannot be paced one way by
    /// the thread that requests a frame and another by the thread that paints it.
    #[test]
    fn the_gate_and_the_frame_timer_agree_on_one_interval() {
        for cost in [0u64, 8000, 20000, 100000, u64::MAX / 2] {
            let since = 3500;
            let interval = next_frame_us(false, cost);
            assert_eq!(paint_gate_us(Some(since), cost, false), frame_wait(Some(since), UNPACED_FRAMES, interval).0);
        }
    }

    /// A frame already past its interval is paid at once rather than queued, and a wait is never longer than the
    /// interval it came from, so the loop sleeps a frame's time rather than the page's whole backlog.
    #[test]
    fn a_late_frame_waits_nothing_and_a_wait_is_bounded() {
        assert_eq!(paint_gate_us(Some(16000), 1000, false), 0, "the interval is exactly up");
        assert_eq!(paint_gate_us(Some(16001), 1000, false), 0);
        assert_eq!(paint_gate_us(Some(u64::MAX), 40000, false), 0, "a clock that ran long");
        assert!(paint_gate_us(Some(0), 1000, false) <= next_frame_us(false, 1000));
        assert_eq!(paint_gate_us(Some(0), u64::MAX, false), u64::MAX);
        assert_eq!(paint_gate_us(Some(10), u64::MAX, false), u64::MAX - 10);
    }

    /// A gate answer becomes a sleep, so it has to survive the trip, and it must not outrun the loop's own
    /// clocks: `Duration::from_micros` takes any u64 the predicate can answer, and the wait the loop sleeps is
    /// capped at [`LOOP_WAIT`], so a page paced at a huge interval is re-checked across it rather than leaving
    /// the thread asleep past the error log's load budget.
    #[test]
    fn a_gate_answer_is_a_sleep_and_never_a_stall() {
        for wait in [0u64, 1, FASTEST_FRAME_US, u64::MAX / 2, u64::MAX] {
            assert_eq!(Duration::from_micros(wait).as_micros(), u128::from(wait), "{wait} us");
            assert!(Duration::from_micros(wait).min(LOOP_WAIT) <= LOOP_WAIT);
        }
        // A 16 ms interval is slept out in one wake rather than re-checked: the thread is idle in it, not
        // turning, and a press or a command ends the wait at once.
        assert!(Duration::from_micros(FASTEST_FRAME_US) < LOOP_WAIT);
    }
}

#[cfg(test)]
mod popup_guard_tests {
    use super::{POPUP_ACTIVATION_MS, POPUP_NOTE_MS, POPUPS_PER_ACTIVATION, note_popup_block, popup_allowed};

    /// A `window.open` with no press behind it is refused, and the refusal is what answers the page `null`:
    /// the popunder that filled five tabs behind the reading while Chrome blocked it (LN-C158).
    #[test]
    fn a_pop_up_needs_a_press_behind_it() {
        assert!(!popup_allowed(10_000, None, 0), "a run nobody has touched");
        assert!(popup_allowed(10_000, Some(10_000), 0), "a link clicked this millisecond");
        assert!(popup_allowed(10_000, Some(9_000), 0));
        // The window's last microsecond and its first past the end.
        assert!(popup_allowed(10_000, Some(10_000 - POPUP_ACTIVATION_MS + 1), 0));
        assert!(!popup_allowed(10_000, Some(10_000 - POPUP_ACTIVATION_MS), 0));
        // A click on the far side of a clock that stepped backwards is a fresh press, not an expired one.
        assert!(popup_allowed(10_000, Some(11_000), 0));
    }

    /// One auxiliary view per activation: the `<a target="_blank">` a person clicked opens its tab, and the
    /// handler that calls `window.open` in a loop is answered `null` from the second on. A press of its own is
    /// what starts the count again, which is the delegate's `user_activation` rather than this predicate.
    #[test]
    fn one_press_pays_for_one_window() {
        assert_eq!(POPUPS_PER_ACTIVATION, 1);
        assert!(popup_allowed(10_000, Some(10_000), 0));
        for opened in 1..=10 {
            assert!(!popup_allowed(10_000, Some(10_000), opened), "{opened} already opened by this press");
        }
        // A spent activation stays spent to the end of its window, and a fresh one opens again.
        assert!(!popup_allowed(11_499, Some(10_000), 1));
        assert!(popup_allowed(11_499, Some(11_499), 0), "the second click of a person is their own");
    }

    /// The note is one line of a busy bar: the first refusal of a burst says so, and a page that will not stop
    /// is then refused quietly until the bar has had its `POPUP_NOTE_MS` of peace.
    #[test]
    fn a_burst_is_noted_once_and_then_throttled() {
        assert!(note_popup_block(1_000, None), "the first refusal is the one a person wants to see");
        assert!(!note_popup_block(1_001, Some(1_000)));
        assert!(!note_popup_block(3_999, Some(1_000)));
        assert!(note_popup_block(4_000, Some(1_000)), "a burst as long as this one says so again");
        // A clock that stepped backwards is a quiet one: no note, and no panic.
        assert!(!note_popup_block(500, Some(10_000)));
        for at in [0u64, 1, POPUP_NOTE_MS - 1] {
            assert!(!note_popup_block(POPUP_NOTE_MS - 1, Some(at)), "{at} ms is inside the quiet");
        }
        assert!(note_popup_block(POPUP_NOTE_MS, Some(0)));
    }

    /// The two windows are independent: a guard that refuses every second of a page's life still notes once a
    /// `POPUP_NOTE_MS`, and one that allows every press is silent, so a person clicking links never sees it.
    #[test]
    fn the_guard_and_its_note_do_not_tell_on_a_person() {
        // A person clicking a link every second for a minute: each press is its own activation, each pays for
        // its one tab, and a guard that is never crossed is a guard that never says anything.
        let mut refused = 0;
        for click in (0u64..60_000).step_by(1000) {
            if !popup_allowed(click, Some(click), 0) {
                refused += 1;
            }
            // The same click's handler opening a second window is the only refusal, and it is the page's.
            assert!(!popup_allowed(click, Some(click), 1));
        }
        assert_eq!(refused, 0);
        // A script popping under at ten a second: refused, noted twenty times over a minute rather than
        // six hundred.
        let (mut said, mut note) = (0, None);
        for now in (0u64..60_000).step_by(100) {
            if !popup_allowed(now, None, 0) && note_popup_block(now, note) {
                said += 1;
                note = Some(now);
            }
        }
        assert_eq!(said, 60_000 / POPUP_NOTE_MS);
    }
}

#[cfg(test)]
mod ax_switch_tests {
    use super::activate_ax;
    use servo::accesskit::{Node, NodeId, Role, Tree, TreeId, TreeUpdate};
    use std::sync::{Arc, Mutex};

    fn tree_id(last: u8) -> TreeId {
        serde_json::from_str(&format!("\"00000000-0000-0000-0000-0000000000{last:02x}\"")).unwrap()
    }

    /// What `WebView::send_accessibility_root_node` answers from inside `set_accessibility_active`: the
    /// WebView's own root and the node that grafts the document's tree under it.
    fn wrapper_update(webview_tree: TreeId, document_tree: TreeId) -> TreeUpdate {
        let mut root = Node::new(Role::ScrollView);
        root.set_children(vec![NodeId(1)]);
        let mut graft = Node::new(Role::GenericContainer);
        graft.set_tree_id(document_tree);
        TreeUpdate {
            nodes: vec![(NodeId(0), root), (NodeId(1), graft)],
            tree: Some(Tree::new(NodeId(0))),
            tree_id: webview_tree,
            focus: NodeId(0),
        }
    }

    /// LN-C164: a tab switch asked the WebView for accessibility while holding the `PageAx` lock, and the
    /// tree update Servo sends from inside that call wanted the same lock on the same thread, so the engine
    /// thread waited on itself for the rest of the run. `try_lock` is how this says the same thing without
    /// hanging: a guard still held would answer `WouldBlock` instead of deadlocking.
    #[test]
    fn activating_ax_leaves_the_page_lock_free_for_the_callback() {
        let ax = Some(Arc::new(Mutex::new(lucinanet_ax::PageAx::new())));
        let (webview_tree, document_tree) = (tree_id(1), tree_id(2));
        let callback = ax.as_ref().unwrap().clone();
        let mut answered = false;
        activate_ax(&ax, || {
            if let Ok(mut page) = callback.try_lock() {
                page.apply(wrapper_update(webview_tree, document_tree));
                answered = true;
            }
            Some(webview_tree)
        });
        assert!(answered, "the update sent from inside the call could not lock the page");
        let mut page = ax.as_ref().unwrap().lock().unwrap();
        assert!(!page.has_page(), "the WebView's wrapper tree was taken for the page");
        assert!(page.page_update().is_none());
        // The id is recorded, so the wrapper's next update is dropped as it arrives.
        page.apply(wrapper_update(webview_tree, document_tree));
        assert!(!page.has_page(), "a wrapper update after the id is recorded is not the page either");
    }
}

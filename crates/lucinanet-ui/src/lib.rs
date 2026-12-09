//! LucinaNet's window and the seam under it: the bar and the input live here, and an engine (Servo, Blitz)
//! is a thread behind [`Engine`] that takes [`Cmd`]s, reports [`News`] and leaves frames in [`Page`].
//! An engine's binary calls [`run`] with its `start`.

pub mod address;
pub mod browser;
pub mod chrome;
pub mod damage;
#[cfg(feature = "desktop")]
pub mod desktop;
pub mod display;
pub mod fonts;
pub mod frametimeline;
pub mod glass;
pub mod keymap;
mod lucide;
pub mod memory;
pub mod onebar;
pub mod platform;
pub mod scrollbench;
/// What a run says about itself — which build, how it ended — and how much of the log the next run keeps (CO-C074).
pub mod session;
pub mod shot;
pub mod tabs;
pub mod title;

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

pub use keyboard_types::{Key, Modifiers, NamedKey};
pub use url::Url;

/// The `log` target of the paste trace, and the prefix of every line it writes.
///
/// `lucinanet-servo`'s `start` puts `paste-trace=info` in the `RUST_LOG` it defaults to, so an INFO line
/// on this target reaches stderr in a release build with nothing set by the operator. The prefix is in the
/// message as well, so the lines can be grepped out of a session log whatever the logger's format.
pub const PASTE_TRACE: &str = "paste-trace";

/// The page's pixels, `0x00RRGGBB`, top row first.
#[derive(Default)]
pub struct Page {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

/// One press of Ctrl +, Ctrl - or Ctrl 0 on the shown tab (`lucinanet-zoom` holds the levels and the rules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomStep {
    In,
    Out,
    /// Back to the default level, and the site forgotten (not "100": the default is a setting).
    Reset,
}

/// What a [`Cmd::Edit`] asks the focused field of the page to do with the system clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditAction {
    Cut,
    Copy,
    Paste,
}

#[derive(Debug)]
pub enum Cmd {
    Load(Url),
    /// A load that began in the address bar. `search` when the typed text became a search. The engine records the visit as
    /// typed (`Load` is a link, a script or the first page).
    LoadTyped { url: Url, search: bool },
    /// The pages and bookmarks the address bar may suggest for this text; the engine answers with [`News::HistoryHits`] and
    /// [`News::BookmarkHits`], both with the same id.
    HistoryQuery { id: u64, text: String },
    Back,
    Forward,
    Reload,
    Move(f32, f32),
    Button { down: bool, x: f32, y: f32 },
    /// Device pixels, both axes, as the window's wheel gave them: `dy` positive scrolls towards the top of
    /// the page and `dx` positive towards its left edge, which is Servo's own reading of a wheel delta. No
    /// notch is in it - a trackpad's move is smaller than one, and rounding it to a notch drops the scroll
    /// (`desktop::wheel_delta_px`). `x` and `y_at` are where the pointer is, in the page's own pixels.
    Wheel { dx: f64, dy: f64, x: f32, y_at: f32 },
    /// A key went down and up.
    Key { key: Key, modifiers: Modifiers },
    /// The window changed size, and the page area under its bar is now `width` x `height` device pixels:
    /// what [`Starting`] was given at the first pass, told again. The engine takes it for every tab it holds
    /// and for the buffer a frame is rasterized into, so a background tab is not left at the old viewport.
    Resize { width: u32, height: u32 },
    /// The window is occluded (fully covered, minimized, on another Space) or seen again. Chromium's occlusion
    /// tracking marks such a page hidden, which stops its frames: requestAnimationFrame, animations and painting.
    SetOccluded(bool),
    /// A clipboard command the window chose itself: what an Edit menu, the ⋯ button or a context-menu Paste sends.
    /// Not a key - the page's own handlers still get the keystroke through [`Cmd::Key`], and this is the part of
    /// it that moves text between the page's focused field and the system clipboard.
    Edit(EditAction),
    /// Write the page's title, text and element boxes as JSON (`dump.js`), then report [`News::Dumped`].
    Dump(std::path::PathBuf),
    /// A tab with this address, or the start page when there is none, shown at once.
    NewTab(Option<Url>),
    SelectTab(u32),
    CloseTab(u32),
    /// The person's answer to the [`Control`] with this id.
    Answer(u64, Answer),
    /// Stop a running download (by its [`News::Download`] id); the engine deletes what it wrote.
    CancelDownload(u64),
    /// One zoom step on the shown tab. The engine keeps the level per site and answers with [`News::Zoom`].
    Zoom(ZoomStep),
    /// The star: bookmark the shown page, or remove its bookmarks if it has any. The engine answers with
    /// [`News::Bookmarked`] (and a [`News::Note`] when it refused).
    ToggleBookmark,
    /// The local history for the history panel (Ctrl+H): the pages last visited, newest first, at most `limit` of them and
    /// never more than [`HISTORY_LIST_MAX`]. The engine answers with [`News::HistoryList`] and the same id; it reads the
    /// local store only and sends no request.
    ListHistory { id: u64, limit: usize },
    /// The local bookmarks for the bookmarks panel (Ctrl+Shift+O, Ctrl+B): the bookmarks last added first, at most `limit` of
    /// them and never more than [`BOOKMARK_LIST_MAX`]. The engine answers with [`News::BookmarkList`] and the same id; it
    /// reads the local store only and sends no request.
    ListBookmarks { id: u64, limit: usize },
    /// The find bar (Ctrl+F) wants the shown page's text: the engine asks the page for it (a walk of its own, no script runs
    /// in the page) and answers with [`News::PageText`] and the same id. The text goes to the find bar only.
    PageText { id: u64 },
    /// Incognito on or off, for a window that is already open. The engine stops recording with it; what it cannot do
    /// is move a profile that is already open, so a switch made after the first page leaves that profile's files
    /// alone rather than reopening elsewhere. [`Starting::incognito`] is the clean case: the whole session ephemeral.
    SetIncognito(bool),
    /// Forget the whole history: the engine empties its store and rewrites its file, and answers with nothing -
    /// the window's history panel says what an empty store says. The bookmarks stay where they are.
    ClearHistory,
    /// The VPN pill: the panel goes up and asks the engine what it can route through. The engine answers with
    /// [`News::VpnPeers`] (the tailnet's devices take a moment to name, so the answer is not the command) and
    /// with [`News::Vpn`] whenever the route changes, at startup included.
    ListVpnPeers,
    /// A row of the VPN panel was chosen: `"off"`, `"lubmi"`, `"ts:<ip>:<hostname>"` for a device on the
    /// tailnet, or one of the `"lubmi-gw:…"` ids for the gateway on `lubmipc`. The window does not decide which
    /// route that is - it repeats the `id` the engine put on the row, and the engine answers with [`News::Vpn`]
    /// once the switch has been made.
    SelectVpn(String),
    /// Read this Google Password Manager CSV and put its logins in the local vault. A start-time thing: the path comes
    /// from [`IMPORT_PASSWORDS_FLAG`] or [`IMPORT_PASSWORDS_ENV`], and the counts - never a password - come back as a
    /// [`News::Note`].
    ImportPasswordsCsv(std::path::PathBuf),
    /// Fill the shown page's login form with this account: the engine finds the credential by the address and the
    /// username, and writes it into the page with `lucinanet_passwords`' own fill script. The press of the Fill pill is
    /// the consent, so nothing here asks the person again, and nothing submits.
    AutofillPassword { url: String, username: String },
    /// Block everywhere, or nowhere. The bar's Adblock shield is the ask and its popup the answer, so the button shows
    /// what the engine last reported ([`News::AdblockState`]) rather than what the press hoped for: a rule the engine
    /// applies elsewhere - a site list that failed to load, a policy - cannot leave the shield lit over an off blocker.
    SetAdblock(bool),
    /// Stop blocking on this host, or start again. `host` is the shown page's, and only that: what pausing one site
    /// costs the rest of the session is the engine's business, and the window's only job is to say which host the pill
    /// was pressed on.
    ToggleAdblockSite(String),
    /// Ask Lucina about the open tabs and the page shown on `active_tab_id`. `id` ties the [`News::ChatReply`] back to
    /// the bubble it belongs to: an answer that arrives after the person sent a second question is still the answer to
    /// the question it was asked for, and the popup shows them in the order they were answered.
    ChatPrompt { id: u64, prompt: String, active_tab_id: u32 },
}

/// What `--import-passwords <path>` is, with `LUCINANET_IMPORT_PASSWORDS=<path>` as its other spelling: a Google CSV
/// imported into the vault as the browser starts. A start flag and not an address, because importing is something a
/// browser does before it has a page to fill.
pub const IMPORT_PASSWORDS_FLAG: &str = "--import-passwords";

/// `LUCINANET_IMPORT_PASSWORDS=<csv path>`: the same as [`IMPORT_PASSWORDS_FLAG`], for a desktop file and a
/// `.bashrc`. The flag wins when both are given.
pub const IMPORT_PASSWORDS_ENV: &str = "LUCINANET_IMPORT_PASSWORDS";

/// The most bookmarks one [`Cmd::ListBookmarks`] is answered with, cut before the answer is built.
pub const BOOKMARK_LIST_MAX: usize = 200;

/// The most pages one [`Cmd::ListHistory`] is answered with: a panel shows a few at a time and the store holds up to twenty
/// thousand, so the answer is cut before it is built.
pub const HISTORY_LIST_MAX: usize = 200;

#[derive(Debug)]
pub enum News {
    Frame,
    /// A frame this engine painted, with what its three parts took in microseconds: `paint` (WebRender's
    /// update and render), `present` (the rasterizer flushing what the frame drew) and `copy` (the finished
    /// frame into [`Page`]). Sent just before the [`News::Frame`] of the same frame, for
    /// [`crate::scrollbench`]; a window that shows the page on a screen ignores it.
    Painted { paint_us: u64, present_us: u64, copy_us: u64 },
    Url(String),
    Title(String),
    Loading(bool),
    History { back: bool, forward: bool },
    Crashed(String),
    Dumped,
    /// A navigation is being saved as a file instead of shown. Sent when it starts, as it goes
    /// and when it ends; `id` is the engine's, for [`Cmd::CancelDownload`].
    Download {
        id: u64,
        name: String,
        received: u64,
        total: Option<u64>,
        state: DownloadState,
    },
    /// The tabs in strip order and the one shown, whenever one opens, closes, is chosen or changes its title,
    /// address or loading. The other news above is the shown tab's only.
    Tabs { tabs: Vec<TabInfo>, active: u32 },
    /// What the shown tab asks of the person, drawn by the window over the page; `None` when it no longer
    /// asks anything. Sent again whenever another tab is shown, so a background tab's dialog waits for it.
    Control(Option<Control>),
    /// A short line for the bar, such as why a tab was not opened.
    Note(String),
    /// The shown tab's zoom in whole percent, sent whenever it changes or another tab is shown. 100 is no zoom.
    Zoom(u16),
    /// The answer to [`Cmd::HistoryQuery`]: visited pages that match the text, best first. Empty without a history.
    HistoryHits { id: u64, entries: Vec<lucinanet_omnibox::HistoryEntry> },
    /// The other half of the answer to [`Cmd::HistoryQuery`], with the same id: the bookmarks that match the text.
    BookmarkHits { id: u64, entries: Vec<lucinanet_omnibox::BookmarkEntry> },
    /// Whether the shown tab's page is bookmarked, sent whenever its address changes, another tab is shown or the star was
    /// pressed.
    Bookmarked(bool),
    /// The answer to [`Cmd::ListHistory`]: the visited pages by last visit, newest first, with the title (possibly empty),
    /// the address and the time of the last visit in microseconds since the Unix epoch. Empty without a history.
    HistoryList { id: u64, entries: Vec<lucinanet_omnibox::HistoryEntry> },
    /// The answer to [`Cmd::ListBookmarks`]: the bookmarks, the last added first, with the title (possibly empty) and the
    /// address. Not [`News::BookmarkHits`]: that one is the address bar's and never carries a list for the panel.
    BookmarkList { id: u64, entries: Vec<lucinanet_omnibox::BookmarkEntry> },
    /// The answer to [`Cmd::PageText`]: the shown page's text as blocks of runs, for the find bar and nothing else. `partial`
    /// when the engine's byte limit cut the text short. Empty when the page went away before it was walked. The text is
    /// never logged, never kept but by the open find bar, and dropped with it.
    PageText { id: u64, blocks: Vec<lucinanet_find::Block>, partial: bool },
    /// What the route is, as the engine knows it: the answer to [`Cmd::SelectVpn`], and what the window is told at
    /// startup so that its pill says the truth about a forward that was already open. `label` is the word for the pill
    /// (`VPN`, `VPN ON`) and `connected` is whether it is bright, so the window never has to guess what `label` means.
    /// The name of the exit itself is on the panel's rows ([`News::VpnPeers`]) and in the note a switch leaves.
    Vpn { connected: bool, label: String },
    /// The answer to [`Cmd::ListVpnPeers`]: every way out the engine can offer, in the order the panel shows them -
    /// direct, the residential tunnel, the gateway box under each kind of exit it offers and the two rows that ask it
    /// something, then the devices on the tailnet. The row marked `active` is the route in use; an ask row never is,
    /// because asking the gateway a question moves nobody's traffic. Asking twice answers twice, and the last answer
    /// is the newest tailnet.
    VpnPeers(Vec<VpnPeerItem>),
    /// The shown page has a login form and this vault has accounts for its site: the usernames, best match first. The
    /// window answers with a Fill pill, and a press of it is [`Cmd::AutofillPassword`]. No password is in here, and no
    /// password ever travels from the vault to the window.
    PasswordMatch { url: String, usernames: Vec<String> },
    /// A release newer than this build is out. Sent once per session at most, by the check that starts on the first
    /// page the person asks for - never at startup, which is bare of requests by rule (`tests/zero-network`). `version`
    /// is the tag's three numbers, not the tag itself: nothing the network said reaches the window as text it did not
    /// rebuild. `url` is the release page, and the only thing the button opens.
    UpdateAvailable { version: String, url: String },
    /// What the blocker says about itself, which is all the Adblock popup shows (LN-C169): whether it is on, whether
    /// this host is paused, how many requests it has stopped and which host `site_paused` and `blocked_count` are
    /// about. The bar's shield is lit by `enabled && !site_paused`, so a paused site reads as "not here" without the
    /// global switch having moved.
    AdblockState { enabled: bool, site_paused: bool, blocked_count: u64, host: String },
    /// Lucina's answer to a [`Cmd::ChatPrompt`], with the same `id` as the question. `action_note` is what the browser
    /// did about it - "closed 2 tabs" - said apart from the text because a done action is a fact and the answer is
    /// prose. `error` marks a failure: the bubble shows it in the danger ink, and an unanswered question must not look
    /// like an answer.
    ChatReply { id: u64, text: String, action_note: Option<String>, error: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabInfo {
    pub id: u32,
    pub title: String,
    pub url: String,
    pub loading: bool,
    /// The address host's registrable domain (eTLD+1), as the engine's Public Suffix List answers for it: what the field
    /// draws in its strong ink inside the host. `None` is an answer, not a failure - `localhost`, a single label, an IP
    /// literal, a bare suffix, and no host at all - and the field then emphasises the whole host. Computed by the engine
    /// (`lucinanet-servo`'s `domains`), which is where the list lives; the UI has no copy of it.
    pub registrable_domain: Option<String>,
}

/// One row of the VPN panel: a way the browser's traffic can leave, as the engine offers it.
///
/// The window draws these and sends their `id` back unchanged ([`Cmd::SelectVpn`]) - which route an id is,
/// whether it is a tailnet device that has since gone offline, and what choosing it takes down first, are all
/// the engine's business. `label` and `detail` are the panel's two columns, and the engine has already made
/// them safe to show: a device's name comes from what the tailnet reported, not from a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VpnPeerItem {
    /// What [`Cmd::SelectVpn`] is asked to choose: `"off"`, `"lubmi"`, `"ts:<ip>:<hostname>"` for a tailnet
    /// device, or one of the `"lubmi-gw:…"` ids for the gateway box.
    pub id: String,
    /// The row's own words: `Off (Direct)`, `Lubmi Mysterium`, `raffa`.
    pub label: String,
    /// The dimmed line beside it: where it exits, or what choosing it costs. Empty draws one column.
    pub detail: String,
    /// Whether this is the route in use now, which is the row the panel marks.
    pub active: bool,
}

/// What the address field's mark says about the page it is on, and nothing else: it is not a claim about the page's
/// content, only about how it arrived.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// The lock: the address came over a scheme that is encrypted on the wire.
    Secure,
    /// The warning: it did not.
    NotSecure,
}

/// The shown address's [`Security`].
///
/// The scheme is the only input today. The engine reports nothing about the certificate: no [`News`] variant carries one
/// (`News::Crashed` is a dead tab, `News::Note` a line about a refused action), so an `https` page whose chain does not
/// verify still shows the lock. When the engine does say, this is the one function that changes and the chromes do not.
pub fn security_of(url: &str) -> Security {
    // Read the scheme by hand rather than parsing: `Url` refuses what has none, and everything that is not an encrypted
    // scheme is not secure, so a failure to parse is an answer rather than a question.
    let head = url.trim_start().split([':', '/', '?', '#']).next().unwrap_or("");
    if head.eq_ignore_ascii_case("https") || head.eq_ignore_ascii_case("wss") { Security::Secure } else { Security::NotSecure }
}

/// A question from the page that the window answers with [`Cmd::Answer`] and the same id.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// `alert`, `confirm` or `prompt`. `origin` is the page's, shown as the title: the message is the page's
    /// own words and must not pass for the browser's.
    Dialog {
        id: u64,
        origin: String,
        message: String,
        kind: DialogKind,
    },
    /// A `<select>`'s list, under the element at `at` (x, y, width, height in the page's pixels).
    Select {
        id: u64,
        at: (i32, i32, i32, i32),
        items: Vec<SelectItem>,
        /// The option ids chosen now.
        selected: Vec<usize>,
    },
}

impl Control {
    pub fn id(&self) -> u64 {
        match self {
            Control::Dialog { id, .. } | Control::Select { id, .. } => *id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogKind {
    Alert,
    Confirm,
    /// With the text the field starts with.
    Prompt(String),
}

/// A row of a `<select>`'s list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectItem {
    /// An `<optgroup>`'s label: shown, never chosen.
    Group(String),
    Option { id: usize, label: String, disabled: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// OK, with the prompt's text.
    Ok(Option<String>),
    Cancel,
    /// The option id chosen in a `<select>`.
    Chose(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadState {
    Running,
    /// Complete, at this path.
    Done(std::path::PathBuf),
    /// Failed or cancelled, and why; nothing is left on disk.
    Failed(String),
}

/// The parity harness's questions, for engines with JavaScript.
pub const DUMP_JS: &str = include_str!("dump.js");

/// How the window reaches its engine.
pub trait Engine {
    fn send(&self, cmd: Cmd);
}

/// What an engine starts from.
pub struct Starting {
    pub width: u32,
    pub height: u32,
    /// Device pixels per CSS pixel: the toolkit's own scale.
    pub scale: f32,
    pub first: Url,
    pub page: Arc<Mutex<Page>>,
    pub news: Box<dyn Fn(News) + Send>,
    /// The session asks for nothing to be kept: no visit in the history, and a profile that is a temporary directory
    /// removed when the process ends (`crates/lucinanet-servo/src/engine.rs`). The window sets it from
    /// [`incognito_from_process`] - `--incognito` or `LUCINANET_INCOGNITO=1` - and from [`Cmd::SetIncognito`]
    /// afterwards, which an engine already running can only partly honour.
    pub incognito: bool,
}

pub type Start = fn(Starting) -> Box<dyn Engine>;

/// Wakes an engine's loop from any thread.
#[derive(Clone, Default)]
pub struct Waker(Arc<(Mutex<bool>, Condvar)>);

impl Waker {
    pub fn wait(&self, timeout: Duration) {
        let (lock, cond) = &*self.0;
        let mut woken = lock.lock().unwrap();
        if !*woken {
            woken = cond.wait_timeout(woken, timeout).unwrap().0;
        }
        *woken = false;
    }

    pub fn wake(&self) {
        let (lock, cond) = &*self.0;
        *lock.lock().unwrap() = true;
        cond.notify_all();
    }
}

/// The quiet window and the longest wait, in milliseconds, from the two settings (None = unset): a quiet window of 0
/// keeps the old fixed 800 ms, and the longest wait is never shorter than the quiet window.
#[cfg(feature = "harness")]
fn settle_windows(quiet: Option<u64>, max: Option<u64>) -> (u64, u64) {
    let quiet = quiet.unwrap_or(1500);
    if quiet == 0 {
        return (800, 800);
    }
    (quiet, max.unwrap_or(12_000).max(quiet))
}

/// Whether a loaded page has settled: no frame for `quiet` ms, or `max` ms since load.
#[cfg(feature = "harness")]
fn settled(since_last_frame_ms: u64, since_load_ms: u64, quiet: u64, max: u64) -> bool {
    since_last_frame_ms >= quiet || since_load_ms >= max
}

/// The argument of a `LUCINANET_LOADS` `edit` step: the window's own clipboard command, which is what a person's
/// Cmd+V becomes on a Mac window and what an Edit menu or a context-menu Paste sends (`Cmd::Edit`). Only these
/// three words; anything else sends nothing and the step says so (`render`), so a misspelt step cannot be read as
/// a passing one. Pure, so the door is testable without an engine (`door_tests`).
#[cfg(feature = "harness")]
pub fn loads_edit(action: &str) -> Option<EditAction> {
    match action {
        "paste" => Some(EditAction::Paste),
        "copy" => Some(EditAction::Copy),
        "cut" => Some(EditAction::Cut),
        _ => None,
    }
}

/// The argument of a `LUCINANET_LOADS` `key` step: one keystroke as the window would have handed it over, spelled
/// `<mods>+<key>` - `ctrl+v`, `cmd+shift+c`, `enter`. `ctrl` is the modifier a Linux page's own shortcut matcher
/// looks for, `cmd` (`META`) the one a Mac window sends after folding Cmd; `shift` and `alt` are modifiers, not
/// part of the key. A key is one character, as the layout gave it, or one of the few named keys a page's
/// clipboard and form behaviour turns on. Only what is listed here: an unknown name sends nothing and says so.
#[cfg(feature = "harness")]
pub fn loads_key(spec: &str) -> Option<(Key, Modifiers)> {
    let mut modifiers = Modifiers::empty();
    let parts: Vec<&str> = spec.split('+').collect();
    if parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let (last, mods) = parts.split_last()?;
    for mod_name in mods {
        match *mod_name {
            "ctrl" | "control" => modifiers |= Modifiers::CONTROL,
            "cmd" | "meta" | "command" => modifiers |= Modifiers::META,
            "shift" => modifiers |= Modifiers::SHIFT,
            "alt" | "option" => modifiers |= Modifiers::ALT,
            _ => return None,
        }
    }
    let key = match *last {
        "enter" => Key::Named(NamedKey::Enter),
        "tab" => Key::Named(NamedKey::Tab),
        "escape" | "esc" => Key::Named(NamedKey::Escape),
        "backspace" => Key::Named(NamedKey::Backspace),
        "delete" => Key::Named(NamedKey::Delete),
        "arrowup" => Key::Named(NamedKey::ArrowUp),
        "arrowdown" => Key::Named(NamedKey::ArrowDown),
        "arrowleft" => Key::Named(NamedKey::ArrowLeft),
        "arrowright" => Key::Named(NamedKey::ArrowRight),
        name => {
            let mut chars = name.chars();
            let (Some(ch), None) = (chars.next(), chars.next()) else {
                return None;
            };
            Key::Character(ch.to_string().into())
        },
    };
    Some((key, modifiers))
}

/// Load a page without a screen, write a PNG and, if asked, the dump. Timings go to stderr.
///
/// `LUCINANET_SCALE` is the device pixels per CSS pixel: a window on a screen gets that from the toolkit, and
/// an offscreen run has no toolkit to ask, so the benchmark says (1.0 when unset, as it always was).
#[cfg(feature = "harness")]
pub fn render(start: Start, url: &str, out: &str, width: u32, height: u32, dump: Option<&str>) {
    let started = std::time::Instant::now();
    let scale = scrollbench::parse_scale(std::env::var("LUCINANET_SCALE").ok().as_deref());
    frametimeline::set_geometry(width, height, scale, None);
    let page = Arc::new(Mutex::new(Page::default()));
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = Mutex::new(tx);
    // Running downloads, kept here because the waits below drop the news they do not need.
    let downloads = Arc::new(Mutex::new(std::collections::HashSet::new()));
    let running = downloads.clone();
    // `LUCINANET_CHROME_SHOT=<png>`: also write the window with its bars (shot.rs), from the news the engine sends.
    let shot_out = std::env::var("LUCINANET_CHROME_SHOT").ok();
    let shot = shot_out.is_some();
    let recorded_news = Arc::new(Mutex::new(Vec::new()));
    let recorded = recorded_news.clone();
    let engine = start(Starting {
        width,
        height,
        scale,
        first: Url::parse(url).expect("a valid URL"),
        page: page.clone(),
        incognito: incognito_from_process(),
        news: Box::new(move |news| {
            if let News::Download { id, name, state, .. } = &news {
                let mut running = running.lock().unwrap();
                match state {
                    DownloadState::Running => {
                        if running.insert(*id) {
                            eprintln!("render: download {name} started");
                        }
                    },
                    DownloadState::Done(path) => {
                        running.remove(id);
                        eprintln!("render: download {name} saved to {}", path.display());
                    },
                    DownloadState::Failed(reason) => {
                        running.remove(id);
                        eprintln!("render: download {name} failed: {reason}");
                    },
                }
            }
            if shot {
                if let Some(r) = shot::record(&news) {
                    recorded.lock().unwrap().push(r);
                }
            }
            let _ = tx.lock().unwrap().send(news);
        }),
    });
    // `LUCINANET_LOADS=<file>` with a `timing` line: the first load is timed too and the fixed settle below is skipped.
    let loads_text = std::env::var_os("LUCINANET_LOADS").and_then(|path| std::fs::read_to_string(path).ok());
    let timing_mode = loads_text.as_deref().is_some_and(|t| t.lines().any(|l| l.trim() == "timing"));
    let deadline = started + Duration::from_secs(120);
    let mut done = false;
    let (mut first_frame, mut first_complete) = (None, None);
    while !done && std::time::Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(if timing_mode { 5 } else { 200 })) {
            Ok(News::Frame) if first_frame.is_none() => first_frame = Some(started.elapsed()),
            Ok(News::Loading(false)) => {
                done = true;
                first_complete = Some(started.elapsed());
            },
            _ => {},
        }
    }
    if timing_mode {
        // A frame that came after the signal is still the first frame; a page with none in a second has none to report.
        let limit = std::time::Instant::now() + Duration::from_millis(1000);
        while first_frame.is_none() && std::time::Instant::now() < limit {
            if let Ok(News::Frame) = rx.recv_timeout(Duration::from_millis(5)) {
                first_frame = Some(started.elapsed());
            }
        }
        step_line(0, "load", url, None, first_frame, first_complete, !done, "cold");
        quiet(&rx, Duration::from_millis(500), Duration::from_secs(5));
    } else {
        // What a finished page still paints. A single-page app fills in icons, rows and images after `load` (YouTube's
        // icons arrive 4-6 s after it), so the snapshot waits until the page has painted no new frame for a quiet window,
        // and at most `max_ms` after load. `LUCINANET_RENDER_QUIET_MS` (default 1500) and `LUCINANET_RENDER_SETTLE_MAX_MS`
        // (default 12000); a quiet window of 0 is the old fixed 800 ms.
        let (quiet_ms, max_ms) = settle_windows(
            std::env::var("LUCINANET_RENDER_QUIET_MS").ok().and_then(|s| s.parse().ok()),
            std::env::var("LUCINANET_RENDER_SETTLE_MAX_MS").ok().and_then(|s| s.parse().ok()),
        );
        let loaded = std::time::Instant::now();
        let mut last_frame = loaded;
        let mut frames = 0u32;
        loop {
            if let Ok(News::Frame) = rx.recv_timeout(Duration::from_millis(100)) {
                last_frame = std::time::Instant::now();
                frames += 1;
            }
            let now = std::time::Instant::now();
            if settled(
                now.duration_since(last_frame).as_millis() as u64,
                now.duration_since(loaded).as_millis() as u64,
                quiet_ms,
                max_ms,
            ) {
                break;
            }
        }
        eprintln!(
            "render: settled {} ms after load ({frames} frames, quiet {quiet_ms} ms, at most {max_ms} ms)",
            loaded.elapsed().as_millis()
        );
    }
    eprintln!(
        "render: complete {done} in {} ms, rss {}, rss peak {}",
        started.elapsed().as_millis(),
        memory::rss_text(),
        memory::peak_text()
    );
    // `LUCINANET_RENDER_HOLD=s`: keep the engine running s seconds more before the hard exit, as a browser that is
    // used for a while and then killed: what the profile keeps across that is what a restart finds.
    if let Some(hold) = std::env::var("LUCINANET_RENDER_HOLD").ok().and_then(|s| s.parse::<u64>().ok()) {
        let until = std::time::Instant::now() + Duration::from_secs(hold);
        while std::time::Instant::now() < until {
            let _ = rx.recv_timeout(Duration::from_millis(200));
        }
        eprintln!("render: held {hold} s");
    }
    // `LUCINANET_SCROLL_TEST=n`: n wheel steps of `LUCINANET_SCROLL_PX` down and back up, each timed to the
    // frame it paints. Going back up repaints nothing WebRender still has.
    let step: f64 = std::env::var("LUCINANET_SCROLL_PX").ok().and_then(|n| n.parse().ok()).unwrap_or(285.0);
    let scrolls: u32 = std::env::var("LUCINANET_SCROLL_TEST").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    for i in 0..scrolls * 2 {
        while rx.try_recv().is_ok() {}
        let sent = std::time::Instant::now();
        engine.send(Cmd::Wheel {
            dx: 0.0,
            dy: if i < scrolls { -step } else { step },
            x: 200.0,
            y_at: 200.0,
        });
        let limit = sent + Duration::from_secs(2);
        while std::time::Instant::now() < limit {
            if let Ok(News::Frame) = rx.recv_timeout(Duration::from_millis(50)) {
                eprintln!("render: {} to frame {} us", if i < scrolls { "down" } else { "up" }, sent.elapsed().as_micros());
                break;
            }
        }
        // Wheel steps as a hand sends them, inside the time animations hold for input.
        std::thread::sleep(Duration::from_millis(100));
    }
    // `LUCINANET_SCROLL_BENCH=<steps>x<delta CSS px>`: the same scrolling, measured frame by frame.
    let bench_spec = std::env::var("LUCINANET_SCROLL_BENCH").ok();
    if let Some((steps, delta)) = scrollbench::parse_spec(bench_spec.as_deref()) {
        scroll_bench(
            engine.as_ref(),
            &rx,
            scrollbench::Meta {
                url: url.to_string(),
                steps: steps as usize,
                delta_css_px: delta,
                scale,
                width,
                height,
                paced: std::env::var("LUCINANET_SCROLL_BENCH_PACE").ok().as_deref() != Some("0"),
                raster: {
                    let raster = std::env::var("LUCINANET_RASTER").unwrap_or_default();
                    if raster.trim().is_empty() { "rust".to_string() } else { raster }
                },
                raster_threads: std::env::var("LUCINANET_RASTER_THREADS").unwrap_or_else(|_| "default".to_string()),
                layout_diag: std::env::var_os("LUCINANET_LAYOUT_PHASES").is_some(),
                log: Some(std::path::PathBuf::from(
                    std::env::var("LUCINANET_SCROLL_BENCH_LOG").unwrap_or_else(|_| "/dev/stderr".to_string()),
                )),
            },
        );
    } else if let Some(raw) = bench_spec.as_deref().filter(|s| !s.trim().is_empty()) {
        // A set-but-unreadable spec has to say so: the run otherwise finishes looking like it measured something.
        eprintln!("scroll-bench: LUCINANET_SCROLL_BENCH={raw} is not <steps> or <steps>x<delta CSS px>, so nothing was measured");
    }
    // `LUCINANET_LOADS=<file>`: a line each, in turn, with the memory it leaves: a URL, `back`, `forward`, `click <x> <y>`
    // (a press and release of the left button), `typed <url>` (a load that counts as typed in the history), `newtab <url>` (a tab with that address, shown at once), `bookmark` (the star on the shown page: adds it, or removes it if it is bookmarked), `pagetext` (the find bar's page text, printed as counts), `wait <ms>`, `edit paste|copy|cut` (the window's own clipboard command), `key <mods>+<key>` (one keystroke, as `key ctrl+v`). A line `timing` turns on the timing output: per step one line
    // `timing step=N cmd=.. arg=.. phase=cold|warm url_ms=.. frame_ms=.. complete_ms=.. loading=0|1 timed_out=0|1 rss_mib=..
    // load1=..` (ms from the command to the first URL news, the first frame and the load-complete signal; `-` where it
    // never came, as for a Back from the cache, which sends no Loading signal), and no fixed settle after a step.
    if let Some(list) = loads_text {
        let mut step = 0;
        for line in list.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let mut words = line.split_whitespace();
            let cmd = words.next().unwrap_or_default();
            let (name, sent_cmd): (&str, Vec<Cmd>) = match cmd {
                "timing" => continue,
                "wait" => {
                    std::thread::sleep(Duration::from_millis(words.next().and_then(|n| n.parse().ok()).unwrap_or(0)));
                    continue;
                },
                "back" => ("back", vec![Cmd::Back]),
                "forward" => ("forward", vec![Cmd::Forward]),
                // `typed <url>`: a load as if it came from the address bar (the visit is recorded as typed).
                "typed" => match words.next().map(Url::parse) {
                    Some(Ok(next)) => {
                        phase(&format!("load sent {line}"));
                        ("load", vec![Cmd::LoadTyped { url: next, search: false }])
                    },
                    _ => continue,
                },
                // `bookmark`: the star on the shown page; waits for the engine's answer (it always gives one).
                "bookmark" => {
                    step += 1;
                    engine.send(Cmd::ToggleBookmark);
                    let limit = std::time::Instant::now() + Duration::from_secs(5);
                    let mut on = None;
                    while on.is_none() && std::time::Instant::now() < limit {
                        if let Ok(News::Bookmarked(now)) = rx.recv_timeout(Duration::from_millis(50)) {
                            on = Some(now);
                        }
                    }
                    eprintln!("render: bookmark {step} on {on:?}");
                    continue;
                },
                // `pagetext`: the same request Ctrl+F makes; waits for the answer and prints its counts, never its text
                // (`render: pagetext blocks=N runs=M partial=B`). For `tests/web/page-text-unobserved.sh`.
                "pagetext" => {
                    step += 1;
                    engine.send(Cmd::PageText { id: step as u64 });
                    let limit = std::time::Instant::now() + Duration::from_secs(5);
                    let mut counts = None;
                    while counts.is_none() && std::time::Instant::now() < limit {
                        if let Ok(News::PageText { blocks, partial, .. }) = rx.recv_timeout(Duration::from_millis(50)) {
                            counts = Some((blocks.len(), blocks.iter().map(|b| b.runs.len()).sum::<usize>(), partial));
                        }
                    }
                    match counts {
                        Some((blocks, runs, partial)) => eprintln!("render: pagetext blocks={blocks} runs={runs} partial={partial}"),
                        None => eprintln!("render: pagetext no answer"),
                    }
                    continue;
                },
                "newtab" => match words.next().map(Url::parse) {
                    Some(Ok(next)) => ("newtab", vec![Cmd::NewTab(Some(next))]),
                    _ => continue,
                },
                "click" => {
                    let (Some(x), Some(y)) = (
                        words.next().and_then(|n| n.parse::<f32>().ok()),
                        words.next().and_then(|n| n.parse::<f32>().ok()),
                    ) else {
                        continue;
                    };
                    ("click", vec![Cmd::Move(x, y), Cmd::Button { down: true, x, y }, Cmd::Button { down: false, x, y }])
                },
                // `edit paste` | `edit copy` | `edit cut`: the clipboard command the window would run for a person's
                // chord. For `tests/web/clipboard.sh`.
                "edit" => match words.next().and_then(loads_edit) {
                    Some(action) => ("edit", vec![Cmd::Edit(action)]),
                    None => {
                        eprintln!("render: {line} is not one of edit paste, edit copy, edit cut, so nothing was sent");
                        continue;
                    },
                },
                // `key ctrl+v` and the like: the keystroke itself, so a test can drive what the page's own handler
                // binds rather than the command the shell chose for it.
                "key" => match words.next().and_then(loads_key) {
                    Some((key, modifiers)) => ("key", vec![Cmd::Key { key, modifiers }]),
                    None => {
                        eprintln!("render: {line} is not a key this door knows (<mods>+<key>), so nothing was sent");
                        continue;
                    },
                },
                _ => match Url::parse(line) {
                    Ok(next) => {
                        phase(&format!("load sent {line}"));
                        ("load", vec![Cmd::Load(next)])
                    },
                    Err(_) => continue,
                },
            };
            step += 1;
            if timing_mode {
                quiet(&rx, Duration::from_millis(500), Duration::from_secs(5));
            }
            let sent = std::time::Instant::now();
            for cmd in sent_cmd {
                engine.send(cmd);
            }
            let seen = watch_step(&rx, sent, Duration::from_secs(40), name == "load" || name == "newtab");
            if timing_mode {
                step_line(step, name, line, seen.url, seen.frame, seen.complete, seen.timed_out, "warm");
                continue;
            }
            let done = sent.elapsed().as_millis();
            std::thread::sleep(Duration::from_millis(1000));
            while rx.try_recv().is_ok() {}
            eprintln!(
                "render: load {step} {} {done} ms rss {} {line}",
                seen.complete.is_some(),
                memory::rss_kib().map_or("n/a".to_owned(), |k| format!("{} MiB", k / 1024))
            );
        }
    }
    // `LUCINANET_IDLE_TEST=<seconds>`: frames and CPU per thread while nothing is asked of the page.
    if let Some(seconds) = std::env::var("LUCINANET_IDLE_TEST").ok().and_then(|n| n.parse::<u64>().ok()) {
        while rx.try_recv().is_ok() {}
        let before = thread_ticks();
        let until = std::time::Instant::now() + Duration::from_secs(seconds);
        let mut frames = 0;
        while std::time::Instant::now() < until {
            if let Ok(News::Frame) = rx.recv_timeout(Duration::from_millis(100)) {
                frames += 1;
            }
        }
        let mut used: Vec<(u64, String)> = thread_ticks()
            .into_iter()
            .map(|(name, ticks)| (ticks - before.get(&name).copied().unwrap_or(0), name))
            .filter(|(ticks, _)| *ticks > 0)
            .collect();
        used.sort();
        used.reverse();
        used.truncate(8);
        eprintln!("render: idle {seconds} s: {frames} frames, ticks {used:?}");
    }
    // The process ends with a hard exit, which would leave a running download as a `.part`.
    let limit = std::time::Instant::now() + Duration::from_secs(120);
    while !downloads.lock().unwrap().is_empty() && std::time::Instant::now() < limit {
        let _ = rx.recv_timeout(Duration::from_millis(100));
    }
    if let Some(dump) = dump {
        engine.send(Cmd::Dump(dump.into()));
        let limit = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < limit {
            if let Ok(News::Dumped) = rx.recv_timeout(Duration::from_millis(200)) {
                break;
            }
        }
    }
    let page = page.lock().unwrap();
    if let Some(out) = &shot_out
        && page.w > 0
    {
        shot::write(url, width, height, &page, std::mem::take(&mut *recorded_news.lock().unwrap()), out);
    }
    if page.w == 0 || page.h == 0 {
        // A navigation that became a download paints no page, so there is no PNG to write.
        eprintln!("render: no page was painted, no PNG written");
        return;
    }
    let mut rgba = Vec::with_capacity(page.px.len() * 4);
    for px in &page.px {
        rgba.extend_from_slice(&[(px >> 16) as u8, (px >> 8) as u8, *px as u8, 255]);
    }
    let file = std::fs::File::create(out).expect("create the PNG");
    let mut encoder = png::Encoder::new(file, page.w, page.h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("a PNG header");
    writer.write_image_data(&rgba).expect("write the PNG");
}

/// The scroll benchmark: [`scrollbench`] says what the numbers mean.
///
/// A step goes through [`Cmd::Wheel`], the command the window's own wheel sends, so script sees a wheel event
/// first, the engine may swallow it, and the page moves in the scroll tree: what is measured is a user's
/// scroll, not `window.scrollBy` called from script.
///
/// The steps are paced at the nominal 60 Hz, which is what a hand asks of a page. With
/// `LUCINANET_SCROLL_BENCH_PACE=0` the next step goes as soon as a frame has been presented, which is the same
/// scroll at the machine's own pace: the run then says how fast the engine can go, not how well it holds 60 Hz.
#[cfg(feature = "harness")]
fn scroll_bench(engine: &dyn Engine, rx: &std::sync::mpsc::Receiver<News>, meta: scrollbench::Meta) {
    use scrollbench::{Frame, Line, NOMINAL_MS};
    // The wheel counts device pixels; the page moves by that many over the scale, in CSS pixels. The point is
    // the middle of the window, where a hand holds a page: a corner would hit a scroll chain of its own.
    let wheel = |down: bool| Cmd::Wheel {
        dx: 0.0,
        dy: if down { -meta.delta_css_px } else { meta.delta_css_px } * meta.scale as f64,
        x: meta.width as f32 / 2.0,
        y_at: meta.height as f32 / 2.0,
    };
    let mut tail = match &meta.log {
        Some(path) => scrollbench::Tail::new(path),
        None => scrollbench::Tail::new(std::path::Path::new("/dev/null")),
    };
    let mut frames: Vec<Frame> = Vec::new();
    // The diagnostics said between two frames, and the swgl windows, which are the run's and not a frame's.
    let mut windows: Vec<Vec<Line>> = Vec::new();
    let mut window: Vec<Line> = Vec::new();
    let mut swgl: Vec<(f64, f64)> = Vec::new();
    // The parts of the frame being presented, from the news that comes just before it.
    let mut painted = None;
    let mut last: Option<std::time::Instant> = None;
    // The newest step no frame has shown yet, and the count of steps a frame never showed: their offsets were
    // replaced by a later step before the engine got to them, which is what a slow page looks like to a hand.
    let mut waiting: Option<(usize, std::time::Instant)> = None;
    let mut without = 0usize;
    // What the load painted is not part of the run.
    while rx.try_recv().is_ok() {}
    let _ = tail.lines();
    let began = std::time::Instant::now();
    let tick = |step: usize| Duration::from_secs_f64(step as f64 * NOMINAL_MS / 1000.0);
    // The steps go out on their ticks until the run has `steps` frames to report, so a slow engine is measured
    // over the frames it actually presented rather than over the two the first second of ticks happened to
    // finish. The caps are the wall clock and, more usefully, silence: a page that has run out stops damaging
    // the window, and there is no point waiting for a frame that is not coming.
    let budget = tick(meta.steps) * 10 + Duration::from_secs(30);
    let mut sent = 0usize;
    loop {
        let now = std::time::Instant::now();
        // Paced: the next step at its tick, whether or not the page answered the last one, which is what a hand
        // does to a page that is too slow. Unpaced: the next step only once a frame has shown the last one.
        let due = frames.len() < meta.steps
            && if meta.paced { now >= began + tick(sent) } else { waiting.is_none() };
        if due {
            if waiting.take().is_some() {
                without += 1;
            }
            engine.send(wheel(true));
            waiting = Some((sent, now));
            sent += 1;
        }
        // Up to the next step, but never asleep for long: a presented frame is read the moment it comes.
        let slice = if meta.paced && frames.len() < meta.steps {
            (began + tick(sent)).saturating_duration_since(std::time::Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(5))
        } else {
            Duration::from_millis(2)
        };
        match rx.recv_timeout(slice) {
            Ok(News::Painted { paint_us, present_us, copy_us }) => {
                painted = Some((paint_us, present_us, copy_us));
            },
            Ok(News::Frame) => {
                let at = std::time::Instant::now();
                // WebRender says the stages of a frame inside the paint that ends with it, so read them here
                // and not later: they belong to this frame.
                for line in tail.lines() {
                    match scrollbench::parse_line(&line) {
                        Some(Line::SwglWindow { window_ms, swgl_ms }) => swgl.push((window_ms, swgl_ms)),
                        Some(line) => window.push(line),
                        None => {},
                    }
                }
                let (step, since_step) = match waiting.take() {
                    Some((step, when)) => (Some(step), Some(when.elapsed().as_secs_f64() * 1000.0)),
                    None => (None, None),
                };
                let (paint, present, copy) = painted.take().unwrap_or((0, 0, 0));
                frames.push(Frame {
                    step,
                    interval_ms: last.map(|was| at.duration_since(was).as_secs_f64() * 1000.0),
                    since_step_ms: since_step,
                    paint_ms: paint as f64 / 1000.0,
                    present_ms: present as f64 / 1000.0,
                    copy_ms: copy as f64 / 1000.0,
                    ..Default::default()
                });
                windows.push(std::mem::take(&mut window));
                last = Some(at);
            },
            _ => {},
        }
        let since_frame = last.map(|at| at.elapsed()).unwrap_or_else(|| began.elapsed());
        if frames.len() >= meta.steps && since_frame >= Duration::from_millis(300) {
            break;
        }
        if since_frame >= scrollbench::STEP_TIMEOUT {
            eprintln!("scroll-bench: {} frames, no frame for {since_frame:?}: the page stopped repainting", frames.len());
            break;
        }
        if began.elapsed() > budget {
            eprintln!("scroll-bench: {} frames after {sent} steps and {budget:?}: the run is out of time", frames.len());
            break;
        }
    }
    if waiting.take().is_some() {
        without += 1;
    }
    scrollbench::attribute(&mut frames, windows);
    use std::io::Write;
    print!("{}", scrollbench::table(&frames, &meta, sent, without));
    std::io::stdout().flush().ok();
    if let Some(out) = std::env::var_os("LUCINANET_SCROLL_BENCH_OUT") {
        if let Err(e) = std::fs::write(&out, scrollbench::json(&frames, &meta, sent, without, &swgl)) {
            eprintln!("scroll-bench: {out:?}: {e}");
        }
    }
    // Back to the top, unrecorded: what the caller writes as a PNG is the page it loaded, not its bottom.
    for _ in 0..sent {
        engine.send(wheel(false));
        std::thread::sleep(Duration::from_millis(2));
    }
    quiet(rx, Duration::from_millis(300), Duration::from_secs(3));
}

/// What one step of `LUCINANET_LOADS` showed, each as the time since the command.
#[cfg(feature = "harness")]
struct Seen {
    url: Option<Duration>,
    frame: Option<Duration>,
    complete: Option<Duration>,
    timed_out: bool,
}

/// Waits for a step to show itself: the load-complete signal (and a frame, up to a second after it), or, when no load began
/// (a Back from the cache sends no Loading signal; a load always waits for its signal), the first frame and 300 ms without news about the navigation.
#[cfg(feature = "harness")]
fn watch_step(rx: &std::sync::mpsc::Receiver<News>, sent: std::time::Instant, limit: Duration, expect_load: bool) -> Seen {
    let mut seen = Seen { url: None, frame: None, complete: None, timed_out: false };
    let mut loading = false;
    let mut last_news = std::time::Instant::now();
    loop {
        let now = std::time::Instant::now();
        if now >= sent + limit {
            seen.timed_out = true;
            return seen;
        }
        match seen.complete {
            Some(at) if seen.frame.is_some() || now >= sent + at + Duration::from_millis(1000) => return seen,
            _ => {},
        }
        if !expect_load && !loading && seen.frame.is_some() && now >= last_news + Duration::from_millis(300) {
            return seen;
        }
        match rx.recv_timeout(Duration::from_millis(2)) {
            Ok(News::Frame) => {
                if seen.frame.is_none() {
                    seen.frame = Some(sent.elapsed());
                    last_news = std::time::Instant::now();
                }
            },
            Ok(News::Loading(true)) => {
                loading = true;
                last_news = std::time::Instant::now();
            },
            Ok(News::Loading(false)) => {
                if seen.complete.is_none() {
                    seen.complete = Some(sent.elapsed());
                }
                last_news = std::time::Instant::now();
            },
            Ok(News::Url(_) | News::Title(_) | News::History { .. }) => {
                if seen.url.is_none() {
                    seen.url = Some(sent.elapsed());
                }
                last_news = std::time::Instant::now();
            },
            _ => {},
        }
    }
}

/// Reads and drops the news until `quiet` has passed without any, or `max` has.
#[cfg(feature = "harness")]
fn quiet(rx: &std::sync::mpsc::Receiver<News>, quiet: Duration, max: Duration) {
    let end = std::time::Instant::now() + max;
    let mut last = std::time::Instant::now();
    while std::time::Instant::now() < end && last.elapsed() < quiet {
        if rx.recv_timeout(Duration::from_millis(20)).is_ok() {
            last = std::time::Instant::now();
        }
    }
}

#[cfg(feature = "harness")]
fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().map(str::to_owned))
        .unwrap_or_else(|| "-".into())
}

/// One parseable line per step (see `LUCINANET_LOADS`).
#[allow(clippy::too_many_arguments)]
#[cfg(feature = "harness")]
fn step_line(
    step: u32,
    cmd: &str,
    arg: &str,
    url: Option<Duration>,
    frame: Option<Duration>,
    complete: Option<Duration>,
    timed_out: bool,
    phase: &str,
) {
    let ms = |d: Option<Duration>| d.map_or("-".to_owned(), |d| format!("{:.1}", d.as_secs_f64() * 1000.0));
    eprintln!(
        "timing step={step} cmd={cmd} arg={} phase={phase} url_ms={} frame_ms={} complete_ms={} loading={} timed_out={} rss_mib={} load1={}",
        arg.trim().replace(" ", "_"),
        ms(url),
        ms(frame),
        ms(complete),
        u8::from(complete.is_some()),
        u8::from(timed_out),
        memory::rss_mib_text(),
        load_average()
    );
}

static EXIT_HOOKS: Mutex<Vec<Box<dyn Fn() + Send>>> = Mutex::new(Vec::new());

/// Run `hook` when the program ends through [`exit_now`], which every way out of `main` and `desktop::run` uses: the
/// process ends with `_exit`, so a store that keeps writes back (the history) flushes here and not in a destructor.
pub fn on_exit(hook: Box<dyn Fn() + Send>) {
    EXIT_HOOKS.lock().unwrap_or_else(|e| e.into_inner()).push(hook);
}

/// Run the exit hooks, then end the process without running destructors.
pub fn exit_now() -> ! {
    for hook in EXIT_HOOKS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        hook();
    }
    // CO-C074 (LOG-ISSUES section B): a log that stops mid-sentence reads the same as a crash. The session's
    // own last word says it came home, so the next one can tell a quit from a silent exit.
    session::close();
    // SpiderMonkey's destructors abort if run with its threads alive.
    unsafe { libc::_exit(0) }
}

/// What the command line asks for (see [`parse_mode`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Mode<'a> {
    /// `--version`: the version line, then exit.
    Version,
    /// `--help` or `-h`: [`USAGE`], then exit, with nothing started (a harness build only; a normal build has no doors to
    /// list and refuses both flags as it has always refused an unknown option).
    #[cfg(feature = "harness")]
    Usage,
    /// `--render <url> <out.png> [WxH] [dump.json]`: a harness run, no window (harness builds only).
    #[cfg(feature = "harness")]
    Render { url: &'a str, out: &'a str, width: u32, height: u32, dump: Option<&'a str> },
    /// An `-option` this build does not have: exit with an error and the usage, and start nothing.
    Refused(&'a str),
    /// The browser; the first argument that is not a start flag (`--desktop`, `--incognito`) is the start address.
    Browser(Option<&'a str>),
}

/// The flag of the unattended page load. Compared as data (`black_box`), not folded into an integer compare, so a harness
/// binary holds the string and `tests/harness-gate/check-release-binary.sh` can tell it from a build without the door.
#[cfg(feature = "harness")]
const RENDER_FLAG: &str = "--render";

/// The flag that starts the window in incognito mode. `LUCINANET_INCOGNITO=1` is the same ask from the environment;
/// [`incognito_requested`] reads the two, and [`browser::Browser::new`] is the window's side of it.
pub const INCOGNITO_FLAG: &str = "--incognito";

/// Whether the command line or the environment asks for incognito: [`INCOGNITO_FLAG`] anywhere after the program name,
/// or `LUCINANET_INCOGNITO` set to anything but empty or `0`. Pure - no process, no variable read - so the window's
/// test can stand in for both.
pub fn incognito_requested(args: &[String], env: Option<&str>) -> bool {
    args.iter().skip(1).any(|arg| arg.as_str() == INCOGNITO_FLAG) || env.is_some_and(|value| !value.is_empty() && value != "0")
}

/// [`incognito_requested`] read against the real process: its own arguments and `LUCINANET_INCOGNITO`.
pub fn incognito_from_process() -> bool {
    incognito_requested(&std::env::args().collect::<Vec<String>>(), std::env::var("LUCINANET_INCOGNITO").ok().as_deref())
}

/// The options the browser takes before an address, and how many arguments each of them consumes: the launcher's
/// `--desktop` and [`INCOGNITO_FLAG`], which stand alone, and [`IMPORT_PASSWORDS_FLAG`], which is followed by the CSV's
/// path. Anything else that starts with a dash is not this build's, and is refused rather than searched for.
fn start_flag_cites(arg: &str) -> usize {
    match arg {
        "--desktop" | INCOGNITO_FLAG => 1,
        IMPORT_PASSWORDS_FLAG => 2,
        _ => 0,
    }
}

fn is_start_flag(arg: &str) -> bool {
    start_flag_cites(arg) > 0
}

/// The path the browser is asked to import logins from: [`IMPORT_PASSWORDS_FLAG`] with the path after it, or
/// [`IMPORT_PASSWORDS_ENV`] holding it, the flag first when both are given. A flag with nothing after it - or with
/// another option after it - names no path, and is not read as one: importing from nothing would say `0 rows` where
/// the caller mistyped a line. Pure, so a test can stand in for the command line and the variable.
pub fn import_passwords_asked(args: &[String], env: Option<&str>) -> Option<std::path::PathBuf> {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        if arg == IMPORT_PASSWORDS_FLAG {
            return args.next().filter(|path| !path.is_empty() && !path.starts_with('-')).map(std::path::PathBuf::from);
        }
    }
    env.filter(|value| !value.is_empty()).map(std::path::PathBuf::from)
}

/// [`import_passwords_asked`] read against the real process: its own arguments and the variable.
pub fn import_passwords_from_process() -> Option<std::path::PathBuf> {
    import_passwords_asked(
        &std::env::args().collect::<Vec<String>>(),
        std::env::var_os(IMPORT_PASSWORDS_ENV).as_deref().and_then(|v| v.to_str()),
    )
}

/// The start address on the line: the first argument after the program name that is not one of the flags above or the
/// path a flag takes. A harness build gets here only with the flags it knows left, so nothing else is filtered.
fn address_arg(args: &[String]) -> Option<&str> {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        let cites = start_flag_cites(arg);
        if cites > 0 {
            for _ in 1..cites {
                args.next();
            }
            continue;
        }
        return Some(arg);
    }
    None
}

/// Reads the command line: which mode, and nothing else (no engine is started and no variable is read).
pub fn parse_mode(args: &[String]) -> Mode<'_> {
    match args.get(1).map(String::as_str) {
        Some("--version") => Mode::Version,
        // LN-C142: the usage, asked for by name. It answers ahead of every other reading of the line, so a `--help` that
        // follows or precedes an address still only prints the usage.
        #[cfg(feature = "harness")]
        Some(flag) if flag == "--help" || flag == "-h" => Mode::Usage,
        #[cfg(feature = "harness")]
        Some(flag) if args.len() >= 4 && flag == std::hint::black_box(RENDER_FLAG) => {
            let (width, height) = args
                .get(4)
                .and_then(|s| s.split_once('x'))
                .map_or((1920, 1000), |(w, h)| (w.parse().unwrap(), h.parse().unwrap()));
            Mode::Render { url: &args[2], out: &args[3], width, height, dump: args.get(5).map(String::as_str) }
        },
        // A `--render` with no page and no file to write has no run to make: refused, the way every other unknown option
        // is, rather than loaded as the address the caller forgot to give.
        #[cfg(feature = "harness")]
        Some(flag) if flag == std::hint::black_box(RENDER_FLAG) => Mode::Refused(flag),
        // LN-C142: the same refusal a normal build makes, here for the single-dash form too. Before it these arguments
        // fell through to `Browser`, so `lucinanet --help` (until the arm above) or a mistyped probe name opened a window
        // and searched for the option. A start flag first (`--desktop`, `--incognito`) says nothing about the mode by
        // itself, so what it is followed by is read the same way whatever stands in first place.
        #[cfg(feature = "harness")]
        Some(option) if is_start_flag(option) && args.get(2).is_some_and(|o| o.starts_with('-') && !is_start_flag(o)) => {
            Mode::Refused(&args[2])
        },
        #[cfg(feature = "harness")]
        Some(option) if option.starts_with('-') && !is_start_flag(option) => Mode::Refused(option),
        // A normal build has no `--option` of its own besides `--desktop`, `--incognito` and `--version`: any other is
        // refused, so `--render` or a probe flag is not taken for an address either (that would be a search request).
        // A harness build reads the line as before.
        #[cfg(not(feature = "harness"))]
        Some(option) if is_start_flag(option) && args.get(2).is_some_and(|o| o.starts_with("--") && !is_start_flag(o)) => {
            Mode::Refused(&args[2])
        },
        #[cfg(not(feature = "harness"))]
        Some(option) if option.starts_with("--") && !is_start_flag(option) => Mode::Refused(option),
        first => Mode::Browser(first),
    }
}

/// The version line `--version` prints. A harness build says so, with the marker that tools/release, the packagers and the
/// scripts that need the doors look for in a binary (`LUCINANET-HARNESS-BUILD`).
#[cfg(not(feature = "harness"))]
pub const VERSION_LINE: &str = concat!("lucinanet ", env!("CARGO_PKG_VERSION"));
#[cfg(feature = "harness")]
pub const VERSION_LINE: &str = concat!(
    "lucinanet ",
    env!("CARGO_PKG_VERSION"),
    " harness build (LUCINANET-HARNESS-BUILD: for tests and measurements, never to be installed or shipped)"
);

/// The window's title: a harness build says what it is, so it cannot be taken for the browser.
#[cfg(not(feature = "harness"))]
pub const WINDOW_TITLE: &str = "Lucinet";
#[cfg(feature = "harness")]
pub const WINDOW_TITLE: &str = "Lucinet (harness)";

/// What a harness build accepts: what `--help` prints, and what the refusal of an unknown option prints with it. A normal
/// build has no usage text at all - its `--help` is an unknown option, and the doors this text names are not in it. Every
/// name here is a real option of this build (docs/harness-doors.md); the argument shapes are the ones `parse_mode` and
/// `probes::dispatch` actually read.
#[cfg(feature = "harness")]
pub const USAGE: &str = r#"lucinanet (harness build): a measurement build, never to be installed or shipped.

Usage:
  lucinanet [ADDRESS]                    the browser, at ADDRESS or at the start page
  lucinanet --desktop [ADDRESS]          the same, the way the launcher starts it
  lucinanet --incognito [ADDRESS]        the same with nothing kept: no visit in the history, and a profile that is a
                                         temporary directory removed when the process ends. LUCINANET_INCOGNITO=1 is
                                         the same ask from the environment; Cmd+Shift+N turns it on and off in a window
  lucinanet --version                    the version line, which names this as a harness build
  lucinanet --import-passwords <csv>     imports a Google Password Manager export into the vault as the browser
                                         starts, and prints how many rows it read - never a password.
                                         LUCINANET_IMPORT_PASSWORDS=<csv> is the same ask from the environment
  lucinanet --help | -h                  this text
  lucinanet --render <url> <out.png> [WxH] [dump.json]
                                         load <url> with no window, write the picture, optionally the display tree

Diagnostic probes, the browser not started:
  --netprobe <host> [path]               every step of reaching a site, TLS included
  --dnsprobe <host>                      one lookup, as the resolver answers it
  --asyncprobe <host>                    the same steps on blocking and on async sockets
  --dnsparallel <host> <n>               n lookups at the same moment, each timed
  --udpdns <server> <host> <n> <mode>    n sockets each send an A and an AAAA query: threads|onethread
  --udpconnect <addr:port> ...           a UDP connect to each socket address, each timed
  --libcdns <host> <n> <how>             n threads at musl's own resolver: query|inet|inet6|unspec|unspecnull
  --pollgap <gap ms>                     what one poll costs between two loopback datagrams

Harness doors, compiled in only by the cargo feature `harness` (no build a user runs has them):
  LUCINANET_USER_JS=<file>               a user script on every page, before the page's own
  LUCINANET_USER_CSS=<file>              a user style sheet on every page
  LUCINANET_PREFS=<name=value,...>       any engine preference by name
  LUCINANET_AX=<socket path>             where the accessibility socket opens
  LUCINANET_SCRIPT=<file>                replays typed input, loads and clicks, no window
  LUCINANET_LOADS=<file>                 a scripted session, for --render
  LUCINANET_RENDER_HOLD=<s>              keeps the engine up s seconds longer, for --render

The profile:
  LUCINANET_PROFILE_DIR=<dir>            where the profile is kept. Unset, this build keeps it in memory only and says
                                         so; set to this machine's real profile directory, it refuses to start.
"#;

/// The one line a harness build prints when it finds nobody told it where to keep a profile: it says what the build is, so
/// a log names the cause, and it says what to set to keep one.
#[cfg(feature = "harness")]
const MEMORY_ONLY_LINE: &str = "lucinanet (harness build): memory-only profile; set LUCINANET_PROFILE_DIR=<dir> to keep one";

/// What a harness build does with the profile the environment asks for (see [`decide_profile`], which is the rule alone).
#[cfg(feature = "harness")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HarnessProfile<'a> {
    /// Nothing is kept: the same as `LUCINANET_PROFILE_DIR=none`.
    Memory,
    /// Keep the profile in this directory.
    Dir(&'a std::ffi::OsStr),
    /// This directory is the real profile of the machine, which a measurement build does not open.
    Refused(&'a std::path::Path),
}

/// The rule of [`HarnessProfile`], from the value of `LUCINANET_PROFILE_DIR` as the environment gave it (`None` when it is
/// unset) and this platform's own default profile directory (`None` when the machine names nowhere to keep one).
///
/// Only the comparison with the default folds a spelling away - a trailing slash, doubled separators, a `.` step, a `..`
/// step - so the same directory cannot be reached past the guard by writing it another way. A directory that is kept is
/// returned exactly as it was given, and nothing here expands `~` or resolves a symlink: `..` of a path whose parent is a
/// symlink is the caller's own business, and a script that plants a symlink at its throwaway path deserves the directory
/// it points at.
#[cfg(feature = "harness")]
pub fn decide_profile<'a>(
    requested: Option<&'a std::ffi::OsStr>,
    default: Option<&'a std::path::Path>,
) -> HarnessProfile<'a> {
    // Unset, empty and `none` all keep nothing; `none` because that is how the test scripts already say so.
    let Some(requested) = requested else {
        return HarnessProfile::Memory;
    };
    if requested.is_empty() || requested == std::ffi::OsStr::new("none") {
        return HarnessProfile::Memory;
    }
    let given = std::path::Path::new(requested);
    if let Some(default) = default {
        if profile_key(given) == profile_key(default) {
            return HarnessProfile::Refused(default);
        }
    }
    HarnessProfile::Dir(requested)
}

/// A path with every spelling that does not change the directory folded away, so two ways of writing one directory
/// compare equal. Lexical, no disk: see [`decide_profile`].
#[cfg(feature = "harness")]
fn profile_key(path: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};
    let mut key = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {},
            // A `..` folds into the directory before it when there is one; one that climbs out of a relative path is kept
            // as it stands, since it is a different directory from anything absolute and can never spell the default.
            Component::ParentDir => {
                if !key.pop() {
                    key.push(part.as_os_str());
                }
            },
            other => key.push(other.as_os_str()),
        }
    }
    key
}

/// What a harness build's `profile_dir` returns, the whole of [`HarnessProfile`] read against the process: the directory
/// to keep, or none when it keeps nothing. The memory-only line prints once however many callers ask, and the refusal of
/// the real profile directory ends the process there - before any file of it is opened.
#[cfg(feature = "harness")]
pub fn harness_profile(
    requested: Option<&std::ffi::OsStr>,
    default: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    match decide_profile(requested, default) {
        // The line is for the caller that set nothing at all. One that said `none` chose this and does not want telling.
        HarnessProfile::Memory => {
            if requested.is_none() {
                static ANNOUNCED: std::sync::Once = std::sync::Once::new();
                ANNOUNCED.call_once(|| eprintln!("{MEMORY_ONLY_LINE}"));
            }
            None
        },
        HarnessProfile::Dir(dir) => Some(std::path::Path::new(dir).to_path_buf()),
        HarnessProfile::Refused(dir) => {
            eprintln!("lucinanet (harness build): refusing the real profile directory {}", dir.display());
            std::process::exit(2)
        },
    }
}

/// An engine's `main`: the browser, `--version`, or in a harness build `<bin> --render <url> <out.png> [WxH] [dump.json]`.
pub fn main(start: Start) -> ! {
    install_crash_report();
    // Before any engine thread starts: a font directory the list missed is a page of boxes.
    fonts::ensure_font_env();
    let args: Vec<String> = std::env::args().collect();
    match parse_mode(&args) {
        Mode::Version => {
            println!("{VERSION_LINE}");
            exit_now()
        },
        // LN-C142: the usage and the refusal, both before anything starts. The refusal says the same thing a normal build
        // says and adds the usage, since a harness build does have options worth listing.
        #[cfg(feature = "harness")]
        Mode::Usage => {
            println!("{USAGE}");
            exit_now()
        },
        #[cfg(feature = "harness")]
        Mode::Refused(option) => {
            eprintln!("lucinanet: unknown option {option}");
            eprintln!("{USAGE}");
            std::process::exit(2)
        },
        #[cfg(not(feature = "harness"))]
        Mode::Refused(option) => {
            eprintln!("lucinanet: unknown option {option}");
            std::process::exit(2)
        },
        #[cfg(feature = "harness")]
        Mode::Render { url, out, width, height, dump } => {
            render(start, url, out, width, height, dump);
            exit_now()
        },
        // The address, not the flags: `--desktop` and `--incognito` may stand in either order before it, and the
        // window reads the incognito ask itself (`browser::Browser::new`).
        // CO-C074: a session starts saying which build it is here, and not for `--version`, `--help` or a
        // refused option — those never open a window, so there is no session to account for.
        #[cfg(feature = "desktop")]
        Mode::Browser(..) => {
            session::begin();
            desktop::run(address::start_url(address_arg(&args)), start)
        },
        #[cfg(not(feature = "desktop"))]
        Mode::Browser(..) => {
            session::begin();
            run("lucinanet", address_arg(&args), start)
        },
    }
}

/// A crash on Juno says where: the kernel only logs the signal.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
extern "C" fn report_crash(signal: i32, info: *mut libc::siginfo_t, context: *mut core::ffi::c_void) {
    // SAFETY: the kernel passes valid pointers to a SA_SIGINFO handler. Not async-signal-safe in general,
    // but the process is ending and this is its last word.
    unsafe {
        let pc = (*context.cast::<libc::ucontext_t>()).uc_mcontext.pc;
        let addr = (*info).si_addr() as u64;
        let instruction = if signal == libc::SIGILL {
            (pc as *const u32).read_unaligned()
        } else {
            0
        };
        eprintln!(
            "lucinanet: signal {signal} at pc {pc:#x}, address {addr:#x}, instruction {instruction:#010x}"
        );
        libc::signal(signal, libc::SIG_DFL);
    }
}

pub fn install_crash_report() {
    // CO-C074: which signal took the session, said before the process dies of it. First, so that the Juno
    // handler below — which has more to say about the three it covers — wins where both could answer.
    #[cfg(unix)]
    session::install_signal_notes();
    #[cfg(all(target_arch = "aarch64", target_os = "linux"))]
    for signal in [libc::SIGILL, libc::SIGBUS, libc::SIGSEGV] {
        // SAFETY: a zeroed sigaction with a valid handler and SA_SIGINFO, on its own stack for overflows.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = report_crash as usize;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// The test script's file (`LUCINANET_SCRIPT=<file>`, a harness build only) from `get`, the environment as a lookup so a test
/// can stand in for it.
#[cfg(feature = "harness")]
fn script_door(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    get("LUCINANET_SCRIPT")
}

/// Without `harness` the variable is not read: its name is not in the program.
#[cfg(not(feature = "harness"))]
fn script_door(_get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<std::ffi::OsString> {
    None
}

/// The window, until it ends. In a harness build `LUCINANET_SCRIPT=<file>` replays test input (`Browser::script`): one
/// command a line, `wait <ms>` between them.
pub fn run(name: &str, first: Option<&str>, start: Start) -> ! {
    let first = address::start_url(first);
    lucina_app::run(name, |tx| {
        // `None` unless this is a harness build (see `script_door`); the thread itself is not built otherwise.
        let script_file = script_door(|name| std::env::var_os(name));
        #[cfg(feature = "harness")]
        if let Some(path) = script_file {
            let tx = tx.clone();
            std::thread::spawn(move || script(path, tx));
        }
        #[cfg(not(feature = "harness"))]
        let _ = script_file;
        browser::Browser::new(tx, first, start)
    })
}

#[cfg(feature = "harness")]
fn script(path: std::ffi::OsString, tx: lucina_app::Sender<browser::Msg>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    for line in text.lines() {
        match line.split_once(' ') {
            Some(("wait", ms)) => {
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
            },
            _ => tx.send(browser::Msg::Script(line.to_owned())),
        }
    }
}

/// What both engines say they are (Chromium's form, the platform token from the build target: `platform.rs`).
pub use platform::USER_AGENT;

/// CPU ticks so far per thread name, adding up threads with the same name.
#[cfg(feature = "harness")]
fn thread_ticks() -> std::collections::HashMap<String, u64> {
    let mut ticks = std::collections::HashMap::new();
    for task in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
        let Ok(stat) = std::fs::read_to_string(task.path().join("stat")) else { continue };
        let Some((name, rest)) = stat.split_once(" (").and_then(|(_, r)| r.rsplit_once(") ")) else { continue };
        let fields: Vec<&str> = rest.split(' ').collect();
        let used: u64 = fields.get(11).and_then(|f| f.parse::<u64>().ok()).unwrap_or(0)
            + fields.get(12).and_then(|f| f.parse::<u64>().ok()).unwrap_or(0);
        *ticks.entry(name.to_owned()).or_insert(0) += used;
    }
    ticks
}

/// `LUCINANET_TIMING`: each phase of a start and a load, on the clock of /proc/uptime.
pub fn timing() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LUCINANET_TIMING").is_some())
}

pub fn phase(name: &str) {
    if timing() {
        // CLOCK_MONOTONIC to the microsecond: /proc/uptime has 10 ms steps, too coarse for one navigation. Servo's
        // `netphase` lines use the same clock.
        let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: a valid clock id and a timespec to fill.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        eprintln!("phase {}.{:06} {name}", now.tv_sec, now.tv_nsec / 1000);
    }
}

#[cfg(all(test, feature = "harness"))]
mod settle_tests {
    use super::{settle_windows, settled};

    #[test]
    fn a_quiet_page_settles_and_a_busy_one_is_cut_off() {
        assert!(!settled(0, 0, 1500, 12_000));
        assert!(!settled(1499, 3000, 1500, 12_000));
        assert!(settled(1500, 3000, 1500, 12_000));
        // Frames never stop (an animation): the cap ends the wait.
        assert!(!settled(10, 11_999, 1500, 12_000));
        assert!(settled(10, 12_000, 1500, 12_000));
    }

    #[test]
    fn the_windows_default_and_zero_means_the_old_fixed_wait() {
        assert_eq!(settle_windows(None, None), (1500, 12_000));
        assert_eq!(settle_windows(Some(0), Some(30_000)), (800, 800));
        assert_eq!(settle_windows(Some(3000), Some(1000)), (3000, 3000));
        assert_eq!(settle_windows(Some(2500), None), (2500, 12_000));
    }
}

#[cfg(test)]
mod security_tests {
    use super::{Security, security_of};

    /// What the field marks each address it can be left showing. Only the two encrypted schemes get the lock; the plain
    /// ones, the ones that never left the machine, and what is not an address at all are the warning. Case belongs to the
    /// scheme, not to the machine.
    ///
    /// The answer for the pages whose field is empty is what the function says, not what the row shows: both chromes put
    /// the search glass over `about:home` before they read this (`browser.rs`'s `Mark::of`, `glass.rs`'s `field_icon`),
    /// since a page nobody fetched is not an unsafe one.
    #[test]
    fn the_scheme_alone_decides_the_marks_security() {
        use Security::{NotSecure, Secure};
        const TABLE: [(&str, Security); 17] = [
            ("https://example.com/", Secure),
            ("HTTPS://example.com/", Secure),
            ("HtTpS://Example.COM/a?b#c", Secure),
            ("wss://echo.example/stream", Secure),
            ("WSS://echo.example/stream", Secure),
            ("http://example.com/", NotSecure),
            ("HTTP://example.com/", NotSecure),
            ("ws://echo.example/stream", NotSecure),
            ("ftp://files.example/pub", NotSecure),
            ("file:///home/nez/index.html", NotSecure),
            ("data:text/html,<b>hi</b>", NotSecure),
            ("blob:https://example.com/6b7a", NotSecure),
            ("about:blank", NotSecure),
            ("about:home", NotSecure),
            ("", NotSecure),
            ("   ", NotSecure),
            ("example.com:8080", NotSecure),
        ];
        for (url, want) in TABLE {
            assert_eq!(security_of(url), want, "{url}");
        }
    }
}

/// LN-C116: the doors that start a request or run script from the command line or the environment exist only in a
/// `harness` build. The environment is a lookup here, so no test sets a variable.
#[cfg(test)]
mod door_tests {
    use super::{
        IMPORT_PASSWORDS_ENV, IMPORT_PASSWORDS_FLAG, INCOGNITO_FLAG, Mode, VERSION_LINE, WINDOW_TITLE, address_arg,
        import_passwords_asked, incognito_requested, parse_mode, script_door,
    };
    #[cfg(feature = "harness")]
    use super::USAGE;
    #[cfg(feature = "harness")]
    use super::{EditAction, Key, Modifiers, NamedKey, loads_edit, loads_key};

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_owned()).collect()
    }

    /// F5: `LUCINANET_SCRIPT`.
    #[cfg(not(feature = "harness"))]
    #[test]
    fn without_harness_the_script_variable_does_nothing() {
        assert_eq!(script_door(|_| Some("planted/script".into())), None);
    }

    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_the_script_variable_names_the_script() {
        let get = |name: &str| (name == "LUCINANET_SCRIPT").then(|| std::ffi::OsString::from("planted/script"));
        assert_eq!(script_door(get), Some("planted/script".into()));
        assert_eq!(script_door(|_| None), None);
    }

    /// CO-R238: the two `LUCINANET_LOADS` steps a clipboard test drives. `edit` is the command the window runs for
    /// a person's chord (what `Cmd::Edit` is), `key` the chord itself (what the page's own handler sees), and a step
    /// that names neither sends nothing rather than something near.
    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_the_loads_edit_step_names_a_clipboard_command() {
        use EditAction::{Copy, Cut, Paste};
        assert_eq!(loads_edit("paste"), Some(Paste));
        assert_eq!(loads_edit("copy"), Some(Copy));
        assert_eq!(loads_edit("cut"), Some(Cut));
        for not in ["", "Paste", "PASTE", "paste ", "copyall", "selectall", "paste extra"] {
            assert_eq!(loads_edit(not), None, "{not}");
        }
    }

    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_the_loads_key_step_names_one_keystroke() {
        let key = |c: char| Key::Character(c.to_string().into());
        let (got, modifiers) = loads_key("ctrl+v").unwrap();
        assert_eq!((got, modifiers), (key('v'), Modifiers::CONTROL));
        // A Mac's Cmd is META, and the page's own matcher asks for it with no Ctrl folded in (`to_key_for`).
        let (got, modifiers) = loads_key("cmd+shift+c").unwrap();
        assert_eq!((got, modifiers), (key('c'), Modifiers::META | Modifiers::SHIFT));
        let (got, modifiers) = loads_key("enter").unwrap();
        assert_eq!((got, modifiers), (Key::Named(NamedKey::Enter), Modifiers::empty()));
        let (got, _) = loads_key("alt+arrowdown").unwrap();
        assert_eq!(got, Key::Named(NamedKey::ArrowDown));
        // A misspelt modifier or an unknown name is a step that does not happen, not a keystroke nobody asked for.
        for not in ["", "v+", "ctr+v", "meta2+v", "fn+v", "whatever", "+", "ctrl+", "ctrl+vv", "enter+x"] {
            assert_eq!(loads_key(not), None, "{not}");
        }
    }

    /// F6: `--render`, and with it `LUCINANET_LOADS` and `LUCINANET_RENDER_HOLD`, which are read inside it.
    #[cfg(not(feature = "harness"))]
    #[test]
    fn without_harness_render_is_refused_not_taken_for_an_address() {
        let args = argv(&["lucinanet", "--render", "http://127.0.0.1:9/", "out.png"]);
        assert_eq!(parse_mode(&args), Mode::Refused("--render"));
        // Through the launcher (`--desktop` first) it is refused the same way, not taken for an address.
        let args = argv(&["lucinanet", "--desktop", "--render", "http://127.0.0.1:9/", "out.png"]);
        assert_eq!(parse_mode(&args), Mode::Refused("--render"));
    }

    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_render_is_parsed_as_before() {
        let args = argv(&["lucinanet", "--render", "http://127.0.0.1:9/", "out.png", "800x600", "dump.json"]);
        assert_eq!(
            parse_mode(&args),
            Mode::Render { url: "http://127.0.0.1:9/", out: "out.png", width: 800, height: 600, dump: Some("dump.json") }
        );
        let args = argv(&["lucinanet", "--render", "http://127.0.0.1:9/", "out.png"]);
        assert_eq!(
            parse_mode(&args),
            Mode::Render { url: "http://127.0.0.1:9/", out: "out.png", width: 1920, height: 1000, dump: None }
        );
    }

    /// F7 (the diagnostic subcommands of the binary crate reach `main` here when it does not take them): any other
    /// `--option` is refused in a normal build, so none becomes a search.
    #[cfg(not(feature = "harness"))]
    #[test]
    fn without_harness_an_unknown_option_is_refused() {
        for option in ["--netprobe", "--udpdns", "--dnsprobe", "--whatever"] {
            assert_eq!(parse_mode(&argv(&["lucinanet", option, "example.org"])), Mode::Refused(option));
        }
    }

    /// LNCI-02: the same refusal in a harness build. Before it an option there fell through to `Browser`, so
    /// `lucinanet-servo --help` opened a window and searched for `--help`.
    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_an_unknown_option_is_refused() {
        for option in ["--netprbe", "--whatever", "-x", "--render-dir"] {
            assert_eq!(parse_mode(&argv(&["lucinanet", option, "example.org"])), Mode::Refused(option), "{option}");
        }
        // Through the launcher (`--desktop` first) it is refused the same way, not taken for an address.
        assert_eq!(parse_mode(&argv(&["lucinanet", "--desktop", "--whatever"])), Mode::Refused("--whatever"));
        // `--render` without the page and the file to write has no load to make: refused, not searched for.
        assert_eq!(parse_mode(&argv(&["lucinanet", "--render", "http://127.0.0.1:9/"])), Mode::Refused("--render"));
    }

    /// LNCI-02: `--help` is the usage, and a plain address is still an address.
    #[cfg(feature = "harness")]
    #[test]
    fn with_harness_help_is_the_usage_and_an_address_is_still_the_browser() {
        for flag in ["--help", "-h"] {
            assert_eq!(parse_mode(&argv(&["lucinanet", flag])), Mode::Usage, "{flag}");
            assert_eq!(parse_mode(&argv(&["lucinanet", flag, "example.org"])), Mode::Usage, "{flag} with more arguments");
        }
        assert_eq!(parse_mode(&argv(&["lucinanet"])), Mode::Browser(None));
        assert_eq!(parse_mode(&argv(&["lucinanet", "https://example.org/"])), Mode::Browser(Some("https://example.org/")));
        assert_eq!(parse_mode(&argv(&["lucinanet", "--desktop", "https://example.org/"])), Mode::Browser(Some("--desktop")));
    }

    /// LNCI-02: what `--help` says. Everything it names is a real option of a harness build (docs/harness-doors.md) - the
    /// doors it does not name are the ones a normal build does not have either, and nothing here is invented.
    #[cfg(feature = "harness")]
    #[test]
    fn the_usage_names_what_a_harness_build_accepts() {
        assert!(USAGE.contains("measurement"), "the usage must say this is a measurement build: {USAGE}");
        assert!(USAGE.contains("harness"), "the usage must say which build it is: {USAGE}");
        for name in [
            "--version",
            "--desktop",
            "--incognito",
            "LUCINANET_INCOGNITO",
            "--import-passwords",
            "LUCINANET_IMPORT_PASSWORDS",
            "--render",
            "ADDRESS",
            "LUCINANET_PROFILE_DIR",
            "LUCINANET_USER_JS",
            "LUCINANET_USER_CSS",
            "LUCINANET_PREFS",
            "LUCINANET_AX",
            "LUCINANET_SCRIPT",
            "LUCINANET_LOADS",
            "LUCINANET_RENDER_HOLD",
            "--netprobe",
            "--dnsprobe",
            "--dnsparallel",
            "--asyncprobe",
            "--udpdns",
            "--udpconnect",
            "--libcdns",
            "--pollgap",
        ] {
            assert!(USAGE.contains(name), "the usage must name {name}: {USAGE}");
        }
    }

    #[test]
    fn an_address_a_desktop_flag_and_no_argument_still_start_the_browser() {
        assert_eq!(parse_mode(&argv(&["lucinanet"])), Mode::Browser(None));
        assert_eq!(parse_mode(&argv(&["lucinanet", "--desktop", "https://example.org/"])), Mode::Browser(Some("--desktop")));
        assert_eq!(parse_mode(&argv(&["lucinanet", "https://example.org/"])), Mode::Browser(Some("https://example.org/")));
        assert_eq!(parse_mode(&argv(&["lucinanet", "--version"])), Mode::Version);
    }

    /// LN-C014: `--incognito` is a start flag exactly as `--desktop` is - it starts the browser, says nothing of the mode
    /// by itself, and is never mistaken for the start address. `LUCINANET_INCOGNITO` is the same ask from the
    /// environment: set to anything but nothing or `0`, it means yes.
    #[test]
    fn incognito_is_a_start_flag_and_not_an_address() {
        assert_eq!(INCOGNITO_FLAG, "--incognito");
        assert_eq!(parse_mode(&argv(&["lucinanet", "--incognito"])), Mode::Browser(Some("--incognito")));
        assert_eq!(parse_mode(&argv(&["lucinanet", "--incognito", "https://example.org/"])), Mode::Browser(Some("--incognito")));
        assert_eq!(parse_mode(&argv(&["lucinanet", "--desktop", "--incognito", "https://example.org/"])), Mode::Browser(Some("--desktop")));
        assert_eq!(address_arg(&argv(&["lucinanet", "--desktop", "--incognito"])), None, "neither flag is an address");
        assert_eq!(address_arg(&argv(&["lucinanet", "--incognito", "https://example.org/"])), Some("https://example.org/"), "the address past the flag is");
        for (args, env, want) in [
            (vec!["lucinanet"], None, false),
            (vec!["lucinanet", "--incognito"], None, true),
            (vec!["lucinanet", "https://example.org/"], None, false),
            (vec!["lucinanet", "--incognito", "https://example.org/"], None, true),
            (vec!["lucinanet"], Some("1"), true),
            (vec!["lucinanet"], Some("0"), false),
            (vec!["lucinanet"], Some(""), false),
            (vec!["lucinanet", "--desktop"], Some("yes"), true),
        ] {
            assert_eq!(incognito_requested(&argv(&args), env), want, "{args:?} with LUCINANET_INCOGNITO {env:?}");
        }
    }

    /// LN-C018: `--import-passwords` is a start flag like the other two, and takes the next argument with it - so the
    /// path is neither the start address nor a flag of its own. `LUCINANET_IMPORT_PASSWORDS` is the same ask from the
    /// environment, and the flag wins where both name a file.
    #[test]
    fn importing_passwords_names_a_file_and_not_an_address() {
        assert_eq!(IMPORT_PASSWORDS_FLAG, "--import-passwords");
        assert_eq!(IMPORT_PASSWORDS_ENV, "LUCINANET_IMPORT_PASSWORDS");
        assert_eq!(
            parse_mode(&argv(&["lucinanet", "--import-passwords", "logins.csv"])),
            Mode::Browser(Some("--import-passwords")),
            "the flag starts the browser, as `--desktop` does"
        );
        for (args, want) in [
            (vec!["lucinanet"], None),
            (vec!["lucinanet", "--import-passwords"], None),
            (vec!["lucinanet", "--import-passwords", "logins.csv"], Some("logins.csv")),
            (vec!["lucinanet", "--desktop", "--import-passwords", "logins.csv", "https://example.org/"], Some("logins.csv")),
        ] {
            assert_eq!(
                import_passwords_asked(&argv(&args), None).map(|p| p.to_string_lossy().into_owned()),
                want.map(str::to_owned),
                "{args:?}"
            );
            assert!(
                want.is_none_or(|w| address_arg(&argv(&args)) != Some(w)),
                "{args:?}: a path is never the address"
            );
        }
        assert_eq!(
            address_arg(&argv(&["lucinanet", "--import-passwords", "logins.csv", "https://example.org/"])),
            Some("https://example.org/"),
            "the address is what stands past the flag and its path"
        );
        assert_eq!(address_arg(&argv(&["lucinanet", "--import-passwords", "logins.csv"])), None, "and there is none");
        assert_eq!(
            import_passwords_asked(&argv(&["lucinanet"]), Some("/home/nez/logins.csv")).map(|p| p.to_string_lossy().into_owned()),
            Some("/home/nez/logins.csv".to_owned()),
            "the environment asks on its own"
        );
        assert_eq!(
            import_passwords_asked(&argv(&["lucinanet", "--import-passwords", "flag.csv"]), Some("/home/nez/env.csv"))
                .map(|p| p.to_string_lossy().into_owned()),
            Some("flag.csv".to_owned()),
            "and the line wins where both speak"
        );
        assert_eq!(
            import_passwords_asked(&argv(&["lucinanet", "--import-passwords", "--other"]), Some("/home/nez/env.csv")),
            None,
            "an option where the path belongs is not a path, and is not the variable's either"
        );
    }

    /// A harness build says so in its version line (and its window title); a normal build does not.
    #[test]
    fn the_version_line_says_harness_only_in_a_harness_build() {
        assert_eq!(VERSION_LINE.contains("harness"), cfg!(feature = "harness"));
        assert_eq!(VERSION_LINE.contains("LUCINANET-HARNESS-BUILD"), cfg!(feature = "harness"));
        assert_eq!(WINDOW_TITLE.contains("harness"), cfg!(feature = "harness"));
        assert!(VERSION_LINE.starts_with("lucinanet "));
    }
}

/// LNCI-02: the table behind a harness build's profile, on the default directory of each platform and on the directories
/// that are not it. [`decide_profile`] is the rule alone - no disk, no process, no variable read - so the whole table runs
/// windowless, and `profile_dir` in `crates/lucinanet-servo/src/engine.rs` is the only caller.
#[cfg(all(test, feature = "harness"))]
mod harness_profile_tests {
    use super::{HarnessProfile, decide_profile};
    use std::ffi::OsStr;
    use std::path::Path;

    /// One row of the table: the value of `LUCINANET_PROFILE_DIR` as the environment gives it, and this platform's own
    /// default profile directory (`None`: the machine names nowhere to keep one).
    fn decide<'a>(requested: Option<&'a str>, default: Option<&'a str>) -> HarnessProfile<'a> {
        decide_profile(requested.map(OsStr::new), default.map(Path::new))
    }

    const MAC: &str = "/Users/nez/Library/Application Support/LucinaNet";
    const JUNO: &str = "/data/lucina/net";
    const DESK: &str = "/home/nez/.local/share/lucinanet";
    const THROWAWAY: &str = "/home/nez/scratch/tmp/lucinanet-profile";

    /// The same directory written three other ways, none of which needs a symlink: a trailing slash, a `.` step and a
    /// `..` step that folds back into the directory before it.
    fn spellings(dir: &str) -> [String; 3] {
        let (head, tail) = dir.rsplit_once('/').unwrap();
        [format!("{dir}/"), format!("{head}/./{tail}"), format!("{head}/x/../{tail}")]
    }

    #[test]
    fn unset_empty_and_none_keep_nothing_whatever_the_default_is() {
        for default in [Some(MAC), Some(JUNO), Some(DESK), None] {
            assert_eq!(decide(None, default), HarnessProfile::Memory, "unset, default {default:?}");
            assert_eq!(decide(Some(""), default), HarnessProfile::Memory, "empty, default {default:?}");
            assert_eq!(decide(Some("none"), default), HarnessProfile::Memory, "none, default {default:?}");
        }
    }

    #[test]
    fn a_directory_that_is_not_the_default_is_the_profile_as_it_was_given() {
        for default in [MAC, JUNO, DESK] {
            let given: &OsStr = OsStr::new(THROWAWAY);
            assert_eq!(decide(Some(THROWAWAY), Some(default)), HarnessProfile::Dir(given), "{default}");
        }
        // Named like the default but not it: a test profile under the same parent stays open to a harness run.
        assert_eq!(decide(Some("/data/lucina/net-test"), Some(JUNO)), HarnessProfile::Dir(OsStr::new("/data/lucina/net-test")));
        assert_eq!(decide(Some("/home/nez/.local/share"), Some(DESK)), HarnessProfile::Dir(OsStr::new("/home/nez/.local/share")));
        // A relative path and a `~` are used as they stand, as they always were: nothing is expanded here.
        assert_eq!(decide(Some("profile"), Some(DESK)), HarnessProfile::Dir(OsStr::new("profile")));
        assert_eq!(decide(Some("~/scratch/p"), Some(MAC)), HarnessProfile::Dir(OsStr::new("~/scratch/p")));
        // A machine with no default directory of its own refuses nothing.
        assert_eq!(decide(Some(MAC), None), HarnessProfile::Dir(OsStr::new(MAC)));
    }

    #[test]
    fn the_default_directory_of_this_platform_is_refused_however_it_is_written() {
        for default in [MAC, JUNO, DESK] {
            let want = HarnessProfile::Refused(Path::new(default));
            assert_eq!(decide(Some(default), Some(default)), want, "as it stands");
            for spelling in spellings(default) {
                assert_eq!(decide(Some(spelling.as_str()), Some(default)), want, "{spelling}");
            }
            // Doubled separators and a leading `.` step too.
            let doubled = format!("/{}/", default.strip_prefix('/').unwrap().replace('/', "//"));
            assert_eq!(decide(Some(doubled.as_str()), Some(default)), want, "{doubled}");
        }
    }

    /// A directory a caller names with a trailing slash is still usable, and stays the string it was given: only the
    /// comparison with the default folds a spelling away.
    #[test]
    fn a_directory_keeps_the_spelling_it_was_given() {
        let given = format!("{THROWAWAY}/");
        assert_eq!(decide(Some(given.as_str()), Some(MAC)), HarnessProfile::Dir(OsStr::new(&given)));
    }
}

/// The Servo fork pin, where it is spelled: the `LucinaNet-servo` revs of the manifests that link the fork
/// (`crates/lucinanet-servo`, `crates/lucinanet-media`) and the `LucinaNet-servo` sources of `Cargo.lock`. Two questions,
/// and neither is answered against a commit id written into this test:
///
/// - is it one rev everywhere? The manifest rev is what the resolver is asked for and the lock is what the build compiles,
///   so a bump that moves a manifest and leaves the lock behind builds the fork the tree did not ask for.
/// - is that rev on the fork's `lucinanet` trunk? Being *behind* the trunk head is legal and normal - the tree then has
///   the older engine, which is how this pin came to lack the find scroll-to-match and the disk HTTP cache (LN-C138,
///   LN-C154) - so the head is never named here and never compared against. It moves on its own, and a test that required
///   equality with it would go red on every fork merge, wanted or not.
///
/// The ancestry question needs the fork repository, whose path is read from the pin rather than guessed. Where it cannot
/// be read - a lane fence that hides `/home/nez/Projects`, a build host carrying only `~/.cargo` - the test prints why it
/// skipped and passes; run it with `-- --nocapture` to see that line, since libtest keeps the stdout of a passing test.
#[cfg(test)]
mod pin_tests {
    /// The fork's trunk branch, spelled as the fork repository has it. `refs/heads/` only, never a remote-tracking ref:
    /// `origin/lucinanet` can sit days behind the trunk, and an ancestry answer read off a stale ref is a wrong answer.
    const TRUNK: &str = "refs/heads/lucinanet";

    /// Every full commit id written on a cargo URL that names the fork repository, with the file and line it was read on
    /// and the repository path that line asks cargo for. The files are found on disk, not listed by hand, so a crate that
    /// starts to link the fork is covered without anyone remembering to add it - and a `[patch]` entry for the fork in the
    /// root manifest is read too. Only a 40-character id on a `file://` URL counts: the short ids in the comments above
    /// the pins are prose, not revs, and a comment naming the repository is not a pin.
    fn fork_revs() -> Vec<(String, usize, String, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let crates = root.join("crates");
        let mut files = vec![root.join("Cargo.toml"), root.join("Cargo.lock")];
        let mut pinned: Vec<_> = std::fs::read_dir(&crates).unwrap_or_else(|e| panic!("{}: {e}", crates.display()))
            .map(|entry| entry.unwrap().path().join("Cargo.toml"))
            .filter(|path| path.is_file())
            .collect();
        pinned.sort();
        files.extend(pinned);
        let mut found = Vec::new();
        for file in files {
            let name = file.strip_prefix(&root).unwrap_or(file.as_path()).display().to_string();
            for (n, line) in std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display())).lines().enumerate() {
                if !line.contains("LucinaNet-servo") {
                    continue;
                }
                let Some(at) = line.find("file://") else { continue };
                let url = &line[at + "file://".len()..];
                let repo = url[..url.find(['?', '"']).unwrap_or(url.len())].trim_end_matches('/').to_string();
                for rev in line.split(|c: char| !c.is_ascii_hexdigit() || c.is_ascii_uppercase()).filter(|token| token.len() == 40) {
                    found.push((name.clone(), n + 1, rev.to_string(), repo.clone()));
                }
            }
        }
        found
    }

    /// The one rev the tree pins and the fork repository it asks cargo for, or why there is no single answer to check.
    fn the_pin() -> Result<(String, String), String> {
        let revs = fork_revs();
        if revs.is_empty() {
            return Err("no fork rev is written on any cargo URL of the tree: the pin moved, or the scan stopped working".into());
        }
        // Eleven today: three in the engine manifest (`servo`, `servo-net-traits`, `servo-allocator`) and eight in
        // `lucinanet-media` (the `servo-*` family). Fewer means a manifest that links the fork went unread.
        let in_manifests = revs.iter().filter(|(file, _, _, _)| file.ends_with("Cargo.toml")).count();
        if in_manifests < 11 {
            return Err(format!("the manifests named only {in_manifests} fork revs, where the engine and the media crate name eleven between them"));
        }
        let distinct: std::collections::BTreeSet<&str> = revs.iter().map(|(_, _, rev, _)| rev.as_str()).collect();
        if distinct.len() != 1 {
            return Err(format!("the tree pins the fork at {} different revs: {}", distinct.len(), distinct.into_iter().collect::<Vec<_>>().join(", ")));
        }
        Ok((revs[0].2.clone(), revs[0].3.clone()))
    }

    /// `git` run in the fork repository. An `Err` carries the command and its stderr, so a failure says what was asked.
    fn fork_git(repo: &str, args: &[&str]) -> Result<String, String> {
        let asked = format!("git -C {repo} {}", args.join(" "));
        let out = std::process::Command::new("git").arg("-C").arg(repo).args(args).output().map_err(|e| format!("{asked}: {e}"))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
        }
        Err(format!("{asked} exited with {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }

    #[test]
    fn every_manifest_and_the_lock_pin_the_servo_fork_to_one_and_the_same_rev() {
        let revs = fork_revs();
        // The three files that spell the pin must have been read, or the loop below proves nothing.
        for want in ["crates/lucinanet-servo/Cargo.toml", "crates/lucinanet-media/Cargo.toml", "Cargo.lock"] {
            assert!(revs.iter().any(|(file, _, _, _)| file == want), "{want} names no fork rev: the pin moved out of it, or the scan stopped working");
        }
        let (rev, _) = the_pin().unwrap_or_else(|why| panic!("the Servo fork pin is not sound: {why}"));
        for (file, line, every, _) in &revs {
            assert_eq!(every, &rev, "{file}:{line} pins the Servo fork at {every}, not at {rev}");
        }
    }

    #[test]
    fn the_pinned_servo_fork_rev_is_on_the_fork_trunk() {
        let (rev, repo) = match the_pin() {
            Ok(pin) => pin,
            Err(why) => return println!("skipped the_pinned_servo_fork_rev_is_on_the_fork_trunk: {why}"),
        };
        if !std::path::Path::new(&repo).is_dir() {
            return println!("skipped the_pinned_servo_fork_rev_is_on_the_fork_trunk: {repo} is not readable from here, so the fork trunk cannot be asked");
        }
        if let Err(why) = fork_git(&repo, &["rev-parse", "--git-dir"]) {
            return println!("skipped the_pinned_servo_fork_rev_is_on_the_fork_trunk: {why}");
        }
        // A rev the fork repository does not have is not a trunk that moved on: it is a pin cargo cannot fetch.
        if let Err(why) = fork_git(&repo, &["cat-file", "-e", &format!("{rev}^{{commit}}")]) {
            panic!("{repo} has no commit {rev}, so the Servo fork pin cannot be fetched from it: {why}");
        }
        let Ok(head) = fork_git(&repo, &["rev-parse", "--verify", "--quiet", TRUNK]) else {
            return println!("skipped the_pinned_servo_fork_rev_is_on_the_fork_trunk: {repo} has no {TRUNK}, so its trunk cannot be asked");
        };
        if let Err(why) = fork_git(&repo, &["merge-base", "--is-ancestor", &rev, &head]) {
            panic!("{rev}, the Servo fork pin, is not an ancestor of {TRUNK} ({head}) in {repo}: {why}");
        }
    }
}

//! The browser's window: a bar in the shell's style over the page. It draws what it knows and sends the
//! rest to the engine; nothing in `view` waits for a page.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucina_app::app::Core;
use lucina_app::keys::{self, Press};
use lucina_app::ui::Input;
use lucina_app::{App, Face, Hit, Rect, Rgb, Sender, TextEdit, Theme, Ui};
use keyboard_types::{Key, Modifiers, NamedKey};
use url::Url;

use lucinanet_omnibox::Kind;

use crate::chrome::{self, Mode};
use crate::onebar::{BTN, BarInput, BarLayout, Part, Placed, Slot, icon_slots};
use crate::glass::{self, GlassChrome};
use crate::address::{self, Dropdown, Go, Key as OmniKey, Omnibox, Step, to_url};
use crate::keymap::{self, Action};
use crate::tabs::MAX_TABS;
use crate::lucide::LucideIcon;
use crate::{
    Answer, Cmd, Control, DialogKind, DownloadState, EditAction, Engine, News, Page, Security, SelectItem, Start, Starting,
    TabInfo, VpnPeerItem, security_of,
};

const FIELD: &str = "address";
const PAGE: &str = "page";
const PROMPT: &str = "prompt";
/// The find bar's field.
const FIND: &str = "find";
/// The Lucina Chat popup's field. Its own id, so the keys it has are neither the address bar's nor the
/// page's: `shortcuts` counts it as a field being edited, and `text_field_at` gives it to `chat_input` alone.
const CHAT_FIELD: &str = "chat field";

/// The Adblock popup's width in reference points: the longest line it says is `"Adblock - Paused"` over a host and a
/// count, and the two pills under them.
pub(crate) const ADBLOCK_W: f32 = 250.0;
/// The Lucina Chat popup's height: about ten lines of history and the field under them. A fixed height, so the
/// popup's rectangle is known before it is drawn and a press in it is the popup's on the same pass the page is told
/// not to have it (`on_strip`).
pub(crate) const CHAT_W: f32 = 380.0;
pub(crate) const CHAT_H: f32 = 360.0;
/// The dark ground both popups are cut from - the same `#16161b` the start page and the settings page are painted on
/// (`lucinanet-servo`'s `home.rs`), so a panel over a page reads as the browser's own and not as the page's.
pub(crate) const PANEL_GROUND: u32 = 0x16161b;
/// The gap between a popup's top edge and the bar's bottom: it hangs from the row, at its right end.
pub(crate) const POPUP_GAP: f32 = 6.0;
/// A popup's edge measure, and the padding inside it.
pub(crate) const POPUP_PAD: f32 = 10.0;
/// The Adblock popup's height: its two lines of state and the two pills under them, and nothing else. Fixed, so the
/// panel's rectangle is known before it is drawn (`view`, `popup_rect`).
pub(crate) const ADBLOCK_H: f32 = 134.0;
/// A popup pill's height, and the close mark's square.
const PILL_H: f32 = 28.0;
const CLOSE_SQ: f32 = 22.0;
/// The popups' own inks. The ground is fixed (`PANEL_GROUND`), so the theme's text colour cannot be used: a light
/// theme would put near-black words on a near-black panel, and both popups are dark in either chrome.
const PANEL_INK: u32 = 0xf2f2f5;
const PANEL_DIM: u32 = 0x9a9aa6;
const PANEL_EDGE: u32 = 0x2c2c36;
/// What the chat popup says while an answer is on its way, and what its field asks for.
const THINKING: &str = "Thinking...";
const CHAT_HINT: &str = "Ask about this page";

/// How long a note stays in the strip.
const NOTE_FOR: std::time::Duration = std::time::Duration::from_secs(4);

/// Wheel notch in reference pixels, as Firefox's three lines. [`crate::desktop`] banks a trackpad's pixels
/// against it when a toolkit list, rather than the page, is under the pointer.
pub const NOTCH: f64 = 57.0;

/// A row of the address bar's dropdown.
const OMNI_ROW_PX: f32 = 34.0;


/// Microseconds since the Unix epoch.
fn now_us() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

/// How long an ended download stays in the strip, so "Saved to" can be read.
const DOWNLOAD_SHOWN: Duration = Duration::from_secs(10);
/// Rows in the downloads strip, newest at the bottom; more would hide too much of the page.
const DOWNLOAD_ROWS: usize = 3;
const DOWNLOAD_ROW_PX: f32 = 40.0;
/// What the panel says when the command opens it with nothing downloaded and nothing running.
const NO_DOWNLOADS: &str = "No downloads";
/// Rows of the history panel in view at once; the selection scrolls the list when it leaves them.
const HISTORY_ROWS: usize = 8;
/// What the history panel says when the store has nothing to list.
const NO_HISTORY: &str = "No history";
/// What the bookmarks panel says when the store has nothing to list.
const NO_BOOKMARKS: &str = "No bookmarks";
/// What the row's incognito control is named: the mode's name, its glyph, its accessibility label and its switch at
/// once (`onebar::icon_slots` places the square, `draw_icon` and `glass::state_icon` draw the hat, and `bar` gives Lucina
/// the word). LN-C022 took the word off the row itself; it is what the tree says.
pub(crate) const INCOGNITO: &str = "Incognito";
/// What the row's History button is named: the way into the panel for anybody who has not memorised Ctrl+H.
pub(crate) const HISTORY: &str = "History";
/// What the row's VPN control is named, either way the traffic goes: `VPN` while it leaves as it came, `VPN ON` while
/// something stands between the browser and its own address — the Lubmi forward or a device on the tailnet. The
/// engine holds the route, so which of the two is the case comes back on [`crate::News::Vpn`] rather than
/// following the press — these two strings are the engine's vocabulary too, which is why they are
/// public: `vpn_label` is the only place they are chosen. Which route is in use is the panel's row and the
/// bar's note, since the shield says only that the tunnel is up.
pub const VPN: &str = "VPN";
pub const VPN_ON: &str = "VPN ON";
/// What the row's Lucina Chat button is named, which is the popup's own title as well: the bubble is the
/// assistant, so the row, the tree and the panel say the one word.
pub const CHAT: &str = "Lucina";
/// What the row's Adblock button is named, and the two other ways it can read: `Adblock off` while it blocks
/// nowhere, `Adblock paused` while it blocks everywhere but here - the second is not the first, and a person who has
/// just pressed "Pause on site" needs the row to say which of the two they are looking at.
pub const ADBLOCK: &str = "Adblock";
pub const ADBLOCK_OFF: &str = "Adblock off";
pub const ADBLOCK_PAUSED: &str = "Adblock paused";
/// What the VPN panel says while the engine is still asking the tailnet which devices are on it. There is
/// always something to choose, so this is the only line the panel has to invent.
const VPN_ASKING: &str = "Asking the tailnet";
/// What the history panel's button says. One press and the store is empty, so it says what it does.
const CLEAR_HISTORY: &str = "Clear history";
/// The find strip's height in reference pixels, at the top of the page.
const FIND_STRIP_PX: f32 = 44.0;
/// What the counter says after the count when the engine's byte limit cut the page's text short.
const PARTIAL: &str = " (partial)";

pub enum Msg {
    News(News),
    /// A line of the test script (`LUCINANET_SCRIPT`): acts as the person at the keyboard would.
    Script(String),
    /// The window changed size. Nothing to do on the message itself: the pass `Core::message` runs next is
    /// made on the window's new frame, and `view` - which is where a page's rectangle under the row is
    /// worked out - is what takes the new size and tells the engine ([`Cmd::Resize`]).
    Resize,
    /// The window became fully covered, minimized or moved to another Space (`true`), or was seen again
    /// (`false`): the engine throttles the shown page as it does a background tab ([`Cmd::SetOccluded`]).
    Occluded(bool),
}

pub struct Browser {
    tell: Arc<dyn Fn(News) + Send + Sync>,
    first: Url,
    start: Start,
    engine: Option<Box<dyn Engine>>,
    page: Arc<Mutex<Page>>,
    address: TextEdit,
    title: String,
    loading: bool,
    back: bool,
    forward: bool,
    crashed: Option<String>,
    /// The page is in element fullscreen (`News::PageFullscreen`): no row, the page is the whole window.
    page_fullscreen: bool,
    /// What the window should do about full screen for the page, taken by the host (`take_window_fullscreen`).
    window_fullscreen: Option<bool>,
    page_rect: Rect,
    scale: f32,
    /// What the engine was last told the page area is: [`Starting`]'s numbers at the window's first pass, and
    /// [`Cmd::Resize`]'s ever after. Compared each pass, so only a move of the page under the row costs it.
    engine_size: (u32, u32),
    typing: bool,
    /// A scripted input and when it was sent: its next frame gives the time from input to painted page.
    waiting: Option<(String, std::time::Instant)>,
    report_frame: bool,
    /// The engine's tabs as it last told them, and the shown one.
    tabs: Vec<TabInfo>,
    active: u32,
    /// Ctrl+T or the + button asked for a tab to type an address into: it keeps the address field's focus.
    typing_new_tab: bool,
    /// The shown tab changed: its page gets the keys.
    focus_page: bool,
    /// What the shown tab asks, drawn over it; nothing reaches the page meanwhile.
    control: Option<Asking>,
    /// A press closed a `<select>`'s list: its release is not the page's either.
    swallow_up: bool,
    /// The page holds the button: a press of the page's went to the engine and its release has not come back yet,
    /// wherever the pointer has got to meanwhile. `page_button` is the only reader and writer.
    page_press: bool,
    note: Option<(String, std::time::Instant)>,
    /// When Enter on the bar was last refused: the field shakes and flashes for [`address::SHAKE_FOR`] after it.
    refused_at: Option<Instant>,
    downloads: Vec<DownloadRow>,
    /// Whether the downloads panel is put up by the command rather than by a download of its own: the
    /// `downloads_open` the keymap resolves Esc against, and the reason a strip is drawn over the page with nothing
    /// in it but the note that says so.
    downloads_open: bool,
    /// Whether the history panel is up (Ctrl+H): never together with the downloads panel.
    history_open: bool,
    /// The pages the engine last listed for the panel, newest first, and the row Enter would open.
    history: Vec<lucinanet_omnibox::HistoryEntry>,
    history_sel: usize,
    /// The engine has answered the last request, so an empty list is an empty store and not a list still on its way.
    history_ready: bool,
    /// The id of the list asked for last; an answer with another id is an old one.
    history_ask: u64,
    /// the tunnel, as the engine last said it ([`News::Vpn`]) - which way the shield is lit, and the word the
    /// row names it with. The window keeps no opinion of its own: a press only asks, and what comes back is what the
    /// icon shows, so a tunnel that refused to come up is shown as a tunnel that refused to come up.
    vpn_on: bool,
    vpn_label: String,
    /// the VPN panel, which the shield puts up. The press opens a menu rather than switching a route:
    /// one press cannot do both, and a route that will not come up - or a tailnet device that has gone
    /// offline since it was listed - is the engine's to say so about, on [`News::Vpn`].
    vpn_open: bool,
    /// The routes the engine last offered, in the order they are drawn: direct, the residential tunnel, then
    /// the devices on the tailnet with the one in use marked ([`VpnPeerItem::active`]).
    vpn_peers: Vec<VpnPeerItem>,
    /// The row the arrows are on, and the one Enter chooses.
    vpn_sel: usize,
    /// The engine has answered this panel's ask, so a list of two rows is a tailnet with nothing on it and
    /// not a list still on its way.
    vpn_ready: bool,
    /// what the vault answered for the page being shown, and which account the Fill key is on. Usernames
    /// only - a password never comes to the window, and the engine is the one that reads one out of the vault.
    passwords: Matches,
    /// whether the Adblock popup is up under the bar's shield.
    adblock_open: bool,
    /// the blocker, as the engine last said it ([`News::AdblockState`]). `adblock_on` starts on because that is
    /// what the blocker is by default, and every field is replaced by the first answer the engine gives - the window
    /// keeps no opinion of its own, so a rule applied elsewhere cannot leave the shield lit over an off blocker.
    adblock_on: bool,
    /// Whether the shown host is paused, which is the shield's other off: nothing is blocked here, and the switch
    /// beside it did not move.
    adblock_paused: bool,
    adblock_blocked: u64,
    /// The host `adblock_paused` and `adblock_blocked` are about, as the popup names it.
    adblock_host: String,
    /// Where the Adblock popup was drawn this pass; the page gets no input there, and a press off it takes it down.
    adblock_rect: Option<Rect>,
    /// the Lucina Chat popup, its field, and what has been said in it so far. The history is the window's -
    /// the engine answers a question ([`News::ChatReply`]) and keeps no transcript of the ones before it.
    chat_open: bool,
    chat_input: TextEdit,
    chat_messages: Vec<ChatEntry>,
    /// The id of the question asked last: an answer with another id answers an older question, and the popup shows
    /// them in the order they were answered rather than the order they were asked.
    chat_ask: u64,
    /// A question is out and not answered, which is what the "Thinking..." line says.
    chat_pending: bool,
    /// Where the chat popup was drawn this pass; the page gets no input there.
    chat_rect: Option<Rect>,
    /// The bookmarks panel (Ctrl+Shift+O, Ctrl+B): the same state as the history panel's, over the bookmarks list.
    bookmarks_open: bool,
    bookmarks: Vec<lucinanet_omnibox::BookmarkEntry>,
    bookmarks_sel: usize,
    bookmarks_ready: bool,
    bookmarks_ask: u64,
    /// Where the downloads strip is drawn over the page this pass; the page gets no input there.
    strip: Option<Rect>,
    /// The shown tab's zoom in whole percent, as the engine last told it; 100 draws nothing.
    zoom: u16,
    /// Whether the shown tab's page is bookmarked, as the engine last told it; the star is filled when it is.
    bookmarked: bool,
    /// Whether the find bar is up: the `find_bar_open` the keymap resolves its find keys against.
    find_open: bool,
    /// What the find bar's field holds.
    find_text: TextEdit,
    /// The page's text, held here and nowhere else: taken for the open bar, replaced on each request, dropped
    /// when the bar closes, the page changes, the tab changes or the page crashes.
    find_blocks: Vec<lucinanet_find::Block>,
    /// The engine's byte limit cut the text short.
    find_partial: bool,
    /// The id of the page text asked for last; an answer with another id is an old one.
    find_ask: u64,
    /// A request is out and not answered.
    find_pending: bool,
    /// The last request was answered, so the blocks (possibly none) are the page's text and typing searches them.
    find_ready: bool,
    /// The matches over `find_blocks` and the current one.
    finder: lucinanet_find::Finder,
    /// The address of the shown page, as the engine last told it: another address is another page.
    page_url: String,
    /// Where the find strip is drawn this pass; the page gets no input there.
    find_rect: Option<Rect>,
    /// The address bar's suggestions and the engine it searches with (`address.rs`).
    omni: Omnibox,
    /// Where the dropdown was drawn this pass; a press there picks a row and the page gets nothing.
    omni_at: Option<Rect>,
    /// The key that last reached the address field was Backspace or Delete: nothing is completed after it.
    deleting: bool,
    /// Which top bar is drawn and the tab strip's left inset: read once at startup (`chrome.rs`).
    chrome: chrome::Settings,
    /// The glass bar's canvas and backdrop; only in glass mode.
    glass: Option<GlassChrome>,
    /// Where the row was laid out this pass: what both chromes draw from, what both hit-test, and what the tests read.
    layout: BarLayout,
    /// Which tab the pointer is over, so its slot shows a close mark; only a full slot has room for one.
    tab_close_hover: Option<usize>,
    /// The row's empty stretch, as laid out this pass: a window host may drag the window from there. The controls cut
    /// out of its right end (`onebar::icon_slots`) are not part of it: a press on one is not a window drag.
    drag_area: Rect,
    /// Incognito mode, which the window owns: the bar's tint and the hat's ink show it, the engine is told with
    /// [`Cmd::SetIncognito`], and an engine not started yet starts with it ([`Starting::incognito`]). `--incognito`,
    /// `LUCINANET_INCOGNITO=1` and Cmd/Ctrl+Shift+N are the three ways it changes, and the icon is the fourth.
    incognito: bool,
    /// The Google export `--import-passwords` or `LUCINANET_IMPORT_PASSWORDS` named, kept until there is
    /// an engine to hand it to and taken then, so a file is read into the vault once and not once a frame. The
    /// window holds the ask and not the logins: the vault is the engine's, and what comes back from it is
    /// [`crate::News::PasswordMatch`] for the page being shown.
    import_logins: Option<std::path::PathBuf>,
    /// Whether the page's clipboard chords are the window's editing commands rather than the page's keys:
    /// a Mac window sets it (`desktop.rs`), where Cmd is folded into `ctrl`.
    page_edit_chords: bool,
    /// A release newer than this build, as the engine's one check said it; `None` until it answers and once the
    /// person has dismissed it, whichever way. Nothing is asked again: one check per session, one card.
    update_banner: Option<UpdateBanner>,
    /// Where the card floats this pass; the page gets neither a hover nor a press there.
    update_at: Option<Rect>,
    /// Layout-composed text for the current desktop Key event (e.g. `@` via Option/AltGr).
    pending_key_text: Option<String>,
}

/// The card's content, as the engine sent it: the three numbers of the tag and the release page. `url` is the only
/// address the card can open, and the engine kept it only because it begins with the releases path of the one
/// repository this browser is published from (`lucinanet-servo`'s `updater`).
struct UpdateBanner {
    version: String,
    url: String,
}

/// One line of the Lucina Chat popup: what was said, by whom, and what the browser did about it.
///
/// The window keeps the transcript, not the engine: [`News::ChatReply`] carries one answer to one question, and the
/// popup's history is what the person sees of the session. `user` is the person's own line, drawn on the other side and
/// in the other ink, so a page's words cannot pass for Lucina's - and Lucina's words cannot pass for the person's.
#[derive(Clone, Debug, PartialEq)]
struct ChatEntry {
    user: bool,
    text: String,
    /// What the browser did about the answer - "closed 2 tabs" - said apart from the prose because a done action is a
    /// fact and the text around it is opinion.
    action_note: Option<String>,
    /// A refusal or a failure, in the danger ink rather than the accent's.
    error: bool,
}

/// The Adblock popup's parts, device px (`Browser::adblock_plate`): the panel, its close mark, the two lines of
/// state and the two pills. One struct for the press and the drawing, so neither can be a pixel off the other.
#[derive(Debug)]
struct AdblockPlate {
    all: Rect,
    close: Rect,
    head: Rect,
    host: Rect,
    site: Rect,
    global: Rect,
}

/// The Lucina Chat popup's parts, device px (`Browser::chat_plate`): the panel, its header, the transcript's box,
/// the field and the send.
#[derive(Debug)]
struct ChatPlate {
    all: Rect,
    close: Rect,
    head: Rect,
    log: Rect,
    field: Rect,
    send: Rect,
}

/// A [`Control`] as the window shows it.
struct Asking {
    control: Control,
    /// A prompt's field.
    text: TextEdit,
    /// A `<select>`'s list.
    menu: Option<Menu>,
    /// Its first pass gives the prompt's field the keys.
    fresh: bool,
}

struct DownloadRow {
    id: u64,
    name: String,
    received: u64,
    total: Option<u64>,
    state: DownloadState,
    ended: Option<Instant>,
}

impl DownloadRow {
    /// What the row says right of the name.
    fn status(&self) -> String {
        match &self.state {
            DownloadState::Running => match self.total {
                Some(total) => format!("{} of {}", bytes(self.received), bytes(total)),
                None => bytes(self.received),
            },
            DownloadState::Done(path) => format!("Saved to {}", path.display()),
            DownloadState::Failed(reason) => reason.clone(),
        }
    }
}

/// A size as people read it.
fn bytes(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", n >> 10),
        n => format!("{n} B"),
    }
}

/// The rows still shown at `now`, and when the next ended one is due to go.
fn shown_downloads(rows: &mut Vec<DownloadRow>, now: Instant) -> Option<Instant> {
    rows.retain(|row| row.ended.is_none_or(|ended| now < ended + DOWNLOAD_SHOWN));
    rows.iter().filter_map(|row| row.ended).min().map(|ended| ended + DOWNLOAD_SHOWN)
}

/// The rows the panel draws: the last [`DOWNLOAD_ROWS`], newest at the bottom. The one place that decides which of
/// the chrome's rows reach the page, so a test can read the same slice the draw loops over.
fn shown_rows(rows: &[DownloadRow]) -> &[DownloadRow] {
    &rows[rows.len().saturating_sub(DOWNLOAD_ROWS)..]
}

/// The line an empty panel says, if this one is empty: the command opens the panel on demand, and a bare band over
/// the page would read as a draw that failed rather than as nothing to show.
fn panel_note(rows: &[DownloadRow]) -> Option<&'static str> {
    rows.is_empty().then_some(NO_DOWNLOADS)
}

/// The rows of the history panel in view: `rows` of the `len` listed, the window that keeps `selected` in sight and
/// moves no further than it has to.
fn history_window(len: usize, selected: usize, rows: usize) -> std::ops::Range<usize> {
    let end = len.min(selected.saturating_add(1).max(rows));
    end.saturating_sub(rows)..end
}

/// The line an empty history panel says, if this one is empty.
fn history_note(entries: &[lucinanet_omnibox::HistoryEntry]) -> Option<&'static str> {
    entries.is_empty().then_some(NO_HISTORY)
}

/// What a history row says: the title (the address when the page has none) and the host, dimmed beside it.
fn history_row(entry: &lucinanet_omnibox::HistoryEntry) -> (String, String) {
    let host = Url::parse(&entry.url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let title = if entry.title.trim().is_empty() { entry.url.clone() } else { entry.title.clone() };
    (title, host)
}

/// The line an empty bookmarks panel says, if this one is empty.
fn bookmark_note(entries: &[lucinanet_omnibox::BookmarkEntry]) -> Option<&'static str> {
    entries.is_empty().then_some(NO_BOOKMARKS)
}

/// What a bookmarks row says: the title (the address when it has none) and the host, dimmed beside it.
fn bookmark_row(entry: &lucinanet_omnibox::BookmarkEntry) -> (String, String) {
    let host = Url::parse(&entry.url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let title = if entry.title.trim().is_empty() { entry.url.clone() } else { entry.title.clone() };
    (title, host)
}

impl Browser {
    /// What the find bar's counter says: the finder's words (Firefox's, the profile the keymap follows), the wrap message
    /// after the count, and "(partial)" when the engine cut the text. Empty with no query or no text held.
    fn find_counter(&self) -> String {
        let mut text = self.finder.counter_text(lucinanet_find::CounterStyle::Firefox);
        if self.find_partial && !text.is_empty() {
            text.push_str(PARTIAL);
        }
        text
    }

    /// Let go of the page's text and everything found in it: the blocks, the matches, and any request still out (its answer
    /// is an old one from now on). The text is held nowhere else, so this is the whole of it.
    fn drop_find_text(&mut self) {
        self.find_blocks = Vec::new();
        self.find_partial = false;
        self.find_pending = false;
        self.find_ready = false;
        self.finder = lucinanet_find::Finder::new();
        self.find_ask += 1;
    }

    /// Ask the engine for the shown page's text, dropping what the last request brought: one text at a time.
    fn find_request(&mut self) {
        self.drop_find_text();
        self.find_pending = true;
        self.send(Cmd::PageText { id: self.find_ask });
    }

    /// Run the typed query over the blocks, from where the current match starts so a longer query stays put.
    fn find_search(&mut self) {
        let from = self.finder.current_match().map(|m| (m.block, m.start));
        self.finder.search(&self.find_blocks, &self.find_text.text, lucinanet_find::Options::default(), from);
    }

    /// Enter, Shift+Enter, F3 and Shift+F3: one match on, or back. With no bar up there is nothing to move through.
    fn find_step(&mut self, forward: bool) {
        if self.find_open && self.find_ready {
            if forward { self.finder.next() } else { self.finder.previous() };
        }
    }

    /// The bar goes down and takes the page's text with it.
    fn close_find(&mut self) {
        self.find_open = false;
        self.find_rect = None;
        self.drop_find_text();
    }

    pub fn new(tx: Sender<Msg>, first: Url, start: Start) -> Browser {
        Browser::with_news(Arc::new(move |news| tx.send(Msg::News(news))), first, start)
    }

    pub fn with_news(tell: Arc<dyn Fn(News) + Send + Sync>, first: Url, start: Start) -> Browser {
        Browser::with_chrome(tell, first, start, chrome::Settings::from_env())
    }

    /// As [`with_news`](Self::with_news) with the chrome settings given (they are read from the environment once, by it).
    pub fn with_chrome(tell: Arc<dyn Fn(News) + Send + Sync>, first: Url, start: Start, chrome: chrome::Settings) -> Browser {
        let omni = Omnibox::default();
        // The hint an empty field shows is what the engines allow (`address::placeholder_for`); it is read again every
        // pass below, because the omnibox's engines are what a settings reload hands over.
        let mut address = TextEdit::new().placeholder(address::placeholder_for(&omni.engines));
        // The pages that are not places — the start page and the blank one — leave the field empty for its placeholder.
        address.set(address::field_text(first.as_str()));
        Browser {
            tell,
            first,
            start,
            engine: None,
            page: Arc::default(),
            address,
            title: String::new(),
            loading: true,
            back: false,
            forward: false,
            crashed: None,
            page_fullscreen: false,
            window_fullscreen: None,
            page_rect: Rect::new(0, 0, 0, 0),
            scale: 1.0,
            // Nothing has been told to an engine that does not exist yet; the first pass says it, and never
            // sends it.
            engine_size: (0, 0),
            typing: false,
            waiting: None,
            report_frame: false,
            tabs: Vec::new(),
            active: 0,
            typing_new_tab: false,
            focus_page: false,
            control: None,
            swallow_up: false,
            page_press: false,
            note: None,
            refused_at: None,
            downloads: Vec::new(),
            downloads_open: false,
            history_open: false,
            history: Vec::new(),
            history_sel: 0,
            history_ready: false,
            history_ask: 0,
            vpn_on: false,
            vpn_label: VPN.to_owned(),
            vpn_open: false,
            vpn_peers: Vec::new(),
            vpn_sel: 0,
            vpn_ready: false,
            passwords: Matches::default(),
            adblock_open: false,
            // On, because that is what the blocker is when nobody has said otherwise. The first
            // [`News::AdblockState`] replaces it, and a window that never gets one says what it started with.
            adblock_on: true,
            adblock_paused: false,
            adblock_blocked: 0,
            adblock_host: String::new(),
            adblock_rect: None,
            chat_open: false,
            chat_input: TextEdit::new(),
            chat_messages: Vec::new(),
            chat_ask: 0,
            chat_pending: false,
            chat_rect: None,
            bookmarks_open: false,
            bookmarks: Vec::new(),
            bookmarks_sel: 0,
            bookmarks_ready: false,
            bookmarks_ask: 0,
            strip: None,
            zoom: lucinanet_zoom::DEFAULT,
            bookmarked: false,
            find_open: false,
            find_text: TextEdit::new(),
            find_blocks: Vec::new(),
            find_partial: false,
            find_ask: 0,
            find_pending: false,
            find_ready: false,
            finder: lucinanet_find::Finder::new(),
            page_url: String::new(),
            find_rect: None,
            omni,
            omni_at: None,
            deleting: false,
            chrome,
            glass: (chrome.mode == Mode::Glass).then(GlassChrome::new),
            layout: BarLayout::new(&BarInput { width: 1024.0, scale: 1.0, left_inset: 0.0, tabs: 0, active: 0, editing: false, can_back: false, can_forward: false }),
            tab_close_hover: None,
            drag_area: Rect::new(0, 0, 0, 0),
            // The ask of the line and the environment, read once here as the chrome's own settings are: the window is
            // the owner of the state, and an engine it starts is told (`Starting::incognito`).
            incognito: crate::incognito_from_process(),
            import_logins: crate::import_passwords_from_process(),
            page_edit_chords: false,
            update_banner: None,
            update_at: None,
            pending_key_text: None,
        }
    }

    /// Supply layout-composed printable text for the immediately following `Input::Key` event.
    pub fn set_pending_key_text(&mut self, text: Option<String>) {
        self.pending_key_text = text;
    }

    /// What the glass bar did so far, for the render shot: draws, unchanged frames, the last draw's and the last cached call's ms.
    pub fn glass_stats(&self) -> Option<(u32, u32, f32, f32)> {
        self.glass.as_ref().map(|g| (g.draws, g.cached, g.last_draw_ms, g.last_cached_ms))
    }

    /// What the last pass laid the row out as, and where the page begins: what a picture is measured against (`shot.rs`).
    pub(crate) fn one_bar(&self) -> (BarLayout, Rect) {
        (self.layout.clone(), self.page_rect)
    }

    /// The id the omnibox last asked the engine with, so a picture can answer it as the engine would.
    pub(crate) fn omni_query(&self) -> u64 {
        self.omni.latest_query()
    }

    /// dp kept free at the row's left end (a host with window buttons over it sets this).
    pub fn set_left_inset(&mut self, dp: f32) {
        self.chrome.left_inset = chrome::parse_inset(Some(&dp.to_string()));
    }

    /// Whose route the page's clipboard chords take: see [`page_edit_chord`]. A Mac window says true,
    /// because it folds Cmd into `ctrl` (`desktop.rs`) and the page's field wants the editing command
    /// rather than the chord. Left false, V, C and X stay the page's own keys, which is what Linux has.
    pub fn set_page_edit_chords(&mut self, edits: bool) {
        self.page_edit_chords = edits;
    }

    /// Whether a press at (x, y) is on the row's empty stretch, which a window host may use to drag the window.
    pub fn drags_window(&self, x: i32, y: i32) -> bool {
        self.drag_area.contains(x, y)
    }

    fn note(&mut self, text: String) {
        self.note = Some((text, std::time::Instant::now()));
    }

    /// The bar refused to act on what was typed: nothing is loaded or sent; it says why, and the field shakes.
    fn refuse(&mut self, why: &str) {
        self.omni.close();
        self.note(why.to_owned());
        self.refused_at = Some(Instant::now());
    }

    /// The field's sideways push (points) and red flash (0 to 1) at `now`: a pure function of the time since the last
    /// refusal, `(0.0, 0.0)` when there was none or it is over.
    fn shake_at(&self, now: Instant) -> (f32, f32) {
        self.refused_at.map_or((0.0, 0.0), |at| {
            let elapsed = now.saturating_duration_since(at);
            (address::shake_offset(elapsed), address::shake_flash(elapsed))
        })
    }

    fn new_tab(&mut self) {
        // The engine refuses too, but the window knows first and says why at once.
        if self.tabs.len() >= MAX_TABS {
            self.note(format!("No new tab: {MAX_TABS} are open, close one first"));
            return;
        }
        self.typing_new_tab = true;
        self.omni.close();
        self.address.clear();
        self.send(Cmd::NewTab(None));
    }

    /// The settings page, asked of the engine as a load of the shown tab: `about:settings` is the engine's document
    /// the way `about:home` is (`home.rs` there), so the window draws nothing of its own and guesses nothing about
    /// the answer — `News::Url` says where the tab ended up. The dropdown goes down first: the press asked for a
    /// page, not for a completion of what is in the field.
    fn open_settings(&mut self) {
        self.omni.close();
        self.send(Cmd::Load(address::settings_url()));
    }

    fn select_tab(&mut self, id: u32) {
        if id != self.active {
            self.send(Cmd::SelectTab(id));
        }
    }

    /// Answer what the shown tab asks, and stop drawing it until the engine says what comes next.
    fn answer(&mut self, answer: Answer) {
        if let Some(asking) = self.control.take() {
            self.send(Cmd::Answer(asking.control.id(), answer));
            // The keys were the dialog's; they are the page's again.
            self.focus_page = true;
        }
    }

    /// OK on a dialog, or the highlighted row of a `<select>`.
    fn confirm(&mut self) {
        let Some(asking) = &self.control else { return };
        let answer = match (&asking.control, &asking.menu) {
            (Control::Dialog { kind: DialogKind::Prompt(_), .. }, _) => Answer::Ok(Some(asking.text.text.clone())),
            (Control::Dialog { .. }, _) => Answer::Ok(None),
            (Control::Select { .. }, Some(menu)) => match menu.chosen() {
                Some(id) => Answer::Chose(id),
                None => Answer::Cancel,
            },
            (Control::Select { .. }, None) => Answer::Cancel,
        };
        self.answer(answer);
    }

    /// The shortcuts, before anything else sees the key: `lucinanet-shortcuts` says which command a press is
    /// (`keymap`), the window does what it can about it. A press that is a command is taken, wired or not;
    /// the rest goes on to the page or the field.
    fn shortcuts(&mut self, ui: &mut Ui) {
        // paste-trace: the first consumer of a key. Exactly one of these three lines is written for a
        // clipboard chord that reaches here; the last one is the case where the browser eats the page's key.
        let Some(Input::Key(press)) = ui.input() else { return };
        let chord = is_paste_chord(press);
        // Whichever panel is up owns Esc, and the VPN menu is one of them: the table has no row of its own
        // for an overlay, so the same boolean says "an overlay of the window's own is up" here too. The two LN-C169
        // popups are overlays of exactly that kind, and the chat field is a text field the table must not type over.
        let panel_up = self.downloads_open
            || self.history_open
            || self.bookmarks_open
            || self.vpn_open
            || self.adblock_open
            || self.chat_open;
        let typing = ui.is_focused(FIELD) || ui.is_focused(CHAT_FIELD);
        let Some(command) = keymap::command(press, self.loading, self.find_open, typing, panel_up) else {
            // The one chord no table can name, tried only after the table refused the press, so a row Firefox
            // really has still wins (`keymap::settings_chord`).
            if keymap::settings_chord(press) {
                ui.take_input();
                self.run(Action::OpenSettings, ui);
                return;
            }
            if chord {
                log::info!(
                    target: crate::PASTE_TRACE,
                    "paste-trace: browser shortcut table: no command for the chord, it goes on to the page or the field"
                );
            }
            return;
        };
        let action = keymap::plan(command, self.find_open, panel_up, &self.tabs, self.active, self.back, self.forward);
        if action == Action::PassToPage {
            if chord {
                log::info!(target: crate::PASTE_TRACE, "paste-trace: browser shortcut table: the chord is {command:?}, passed to the page");
            }
            return;
        }
        if chord {
            log::info!(target: crate::PASTE_TRACE, "paste-trace: browser shortcut table: the chord is {command:?}, taken here as {action:?}");
        }
        ui.take_input();
        self.run(action, ui);
    }

    fn run(&mut self, action: Action, ui: &mut Ui) {
        match action {
            Action::FocusAddress => {
                self.address.select_all();
                ui.focus(FIELD);
            },
            Action::NewTab => {
                self.new_tab();
                ui.focus(FIELD);
            },
            Action::CloseTab(id) => self.send(Cmd::CloseTab(id)),
            Action::SelectTab(id) => self.select_tab(id),
            Action::Back => self.send(Cmd::Back),
            Action::Forward => self.send(Cmd::Forward),
            Action::Reload => self.send(Cmd::Reload),
            Action::Zoom(step) => self.send(Cmd::Zoom(step)),
            Action::ToggleBookmark => self.send(Cmd::ToggleBookmark),
            // The bar's own state, and the only thing this pass can do for it: up on Ctrl+F, down when Esc was the
            // bar's key rather than the load's. The repeat has nothing to move through while there is no bar.
            // The bar up asks the engine for the page's text, as often as the key is pressed (the text of a page changes), and
            // the field has the keys; down, the text goes with it and the page has the keys again.
            Action::FindOpen => {
                self.find_open = true;
                self.find_text.select_all();
                self.find_request();
                ui.focus(FIND);
                ui.repaint();
            },
            Action::FindClose => {
                self.close_find();
                ui.focus(PAGE);
                ui.repaint();
            },
            Action::FindNext => {
                self.find_step(true);
                ui.repaint();
            },
            Action::FindPrev => {
                self.find_step(false);
                ui.repaint();
            },
            // The panel's own state, and all this pass can do for it: the command is a toggle, so the key up puts
            // the rows over the page and the key up again is the way out; Esc while they are up is theirs too. What
            // is drawn is what the chrome already holds, so the engine is asked for nothing - and the strip keeps
            // standing on its own rule (a download running or just ended) when the command's flag goes back down.
            Action::ShowDownloads => {
                self.downloads_open = !self.downloads_open;
                // One panel at a time: this one takes the history and bookmarks lists down.
                self.history_open = false;
                self.bookmarks_open = false;
                self.vpn_open = false;
                self.adblock_open = false;
                self.chat_open = false;
                ui.repaint();
            },
            // Esc closes whichever of the panels is up.
            Action::CloseDownloads => {
                // The chat popup had the keys: its field was the focus, and a panel that is gone cannot keep them.
                let was_typing = self.chat_open && ui.is_focused(CHAT_FIELD);
                self.downloads_open = false;
                self.history_open = false;
                self.bookmarks_open = false;
                self.vpn_open = false;
                self.adblock_open = false;
                self.chat_open = false;
                if was_typing {
                    ui.focus(PAGE);
                }
                ui.repaint();
            },
            // the Adblock popup, which the shield puts up and nothing else. It changes no setting by itself:
            // the two pills inside it are the asks (`Cmd::SetAdblock`, `Cmd::ToggleAdblockSite`), and what the popup
            // says is the answer the engine gave before the press ([`News::AdblockState`]).
            // The shield is the blocker's switch: one press turns it off or back on, and the engine's
            // [`News::AdblockState`] answer is what the shield then shows. The popup (per-site pause, count) stays
            // reachable as `ShowAdblockPanel`.
            Action::ShowAdblock => {
                let on = !self.adblock_on;
                self.adblock_on = on;
                self.send(Cmd::SetAdblock(on));
                ui.repaint();
            },
            Action::ShowAdblockPanel => {
                if std::mem::take(&mut self.adblock_open) {
                    ui.focus(PAGE);
                    ui.repaint();
                    return;
                }
                self.downloads_open = false;
                self.history_open = false;
                self.bookmarks_open = false;
                self.vpn_open = false;
                self.chat_open = false;
                self.adblock_open = true;
                // Nothing is asked of the engine to show it: the shield, the count and the paused word are all
                // [`News::AdblockState`], which the engine sends when it starts and whenever the blocker's state
                // changes - so what is on the screen is the engine's last word, not a hope the press left behind.
                ui.focus(PAGE);
                ui.repaint();
            },
            // the Lucina Chat popup. The transcript is the window's, so opening it asks the engine for
            // nothing; the field has the keys from the press, which is what a bubble for typing into is for.
            Action::ShowChat => {
                if std::mem::take(&mut self.chat_open) {
                    ui.focus(PAGE);
                    ui.repaint();
                    return;
                }
                self.downloads_open = false;
                self.history_open = false;
                self.bookmarks_open = false;
                self.vpn_open = false;
                self.adblock_open = false;
                self.chat_open = true;
                ui.focus(CHAT_FIELD);
                ui.repaint();
            },
            // VPN panel: the shield's press, and nothing else. It asks the engine which routes there are to
            // choose - which is a `tailscale status` away, so the answer comes when the tailnet gives it - and
            // choosing a row is the press that actually switches (`vpn_keys`, `choose_vpn`). The
            // tunnel is not toggled by opening the menu: one press cannot both put a list up and change where
            // the traffic goes, and a route that will not come up is the engine's to report ([`News::Vpn`]).
            Action::ShowVpnPeers => {
                if std::mem::take(&mut self.vpn_open) {
                    ui.repaint();
                    return;
                }
                self.downloads_open = false;
                self.history_open = false;
                self.bookmarks_open = false;
                self.adblock_open = false;
                self.chat_open = false;
                self.vpn_open = true;
                self.vpn_ready = false;
                self.vpn_peers.clear();
                self.vpn_sel = 0;
                self.send(Cmd::ListVpnPeers);
                ui.focus(PAGE);
                ui.repaint();
            },
            // The history panel: up on the key (the list is asked of the engine, which reads its local store and
            // sends nothing out), down on the key again. The page has the focus meanwhile, so the arrows are the
            // panel's and not the address field's.
            Action::ShowHistory => {
                if std::mem::take(&mut self.history_open) {
                    ui.repaint();
                    return;
                }
                self.downloads_open = false;
                self.bookmarks_open = false;
                self.vpn_open = false;
                self.adblock_open = false;
                self.chat_open = false;
                self.history_open = true;
                self.history_ready = false;
                self.history.clear();
                self.history_sel = 0;
                self.history_ask += 1;
                self.send(Cmd::ListHistory { id: self.history_ask, limit: crate::HISTORY_LIST_MAX });
                ui.focus(PAGE);
                ui.repaint();
            },
            // The toolkit's own end: the desktop host reads it as `core.quit_requested()` and exits the event loop,
            // the call a `WindowEvent::CloseRequested` makes. There is no second way out to keep in step with this one.
            Action::Quit => ui.quit(),
            // The bookmarks panel is the history panel's twin: up on the key (the engine lists its local bookmarks), down on
            // the key again, and never together with another panel.
            Action::ShowBookmarks => {
                if std::mem::take(&mut self.bookmarks_open) {
                    ui.repaint();
                    return;
                }
                self.downloads_open = false;
                self.history_open = false;
                self.vpn_open = false;
                self.adblock_open = false;
                self.chat_open = false;
                self.bookmarks_open = true;
                self.bookmarks_ready = false;
                self.bookmarks.clear();
                self.bookmarks_sel = 0;
                self.bookmarks_ask += 1;
                self.send(Cmd::ListBookmarks { id: self.bookmarks_ask, limit: crate::BOOKMARK_LIST_MAX });
                ui.focus(PAGE);
                ui.repaint();
            },
            // Incognito is the window's own state, so the key needs nothing of the engine to change it: the badge and
            // the bar's tint follow `self.incognito`, and `set_incognito` is the one way it changes.
            Action::ToggleIncognito => self.set_incognito(!self.incognito, ui),
            // The settings page: the bar's ⋮ and the `,` chord, one action for both.
            Action::OpenSettings => self.open_settings(),
            Action::Unwired | Action::PassToPage => {},
        }
    }

    /// Incognito on or off: the hat, the chord and the script all come through here. The window's own state changes
    /// now - the bar's tint and the badge follow it, and the engine is told, which is where the recording actually
    /// stops. What the history already holds is still listed: a session that keeps nothing adds nothing to it and does
    /// not hide what was kept before. An engine not started yet is told by being started
    /// ([`Starting::incognito`]), and `send` says nothing to a window that has none.
    fn set_incognito(&mut self, on: bool, ui: &mut Ui) {
        if self.incognito == on {
            return;
        }
        self.incognito = on;
        self.send(Cmd::SetIncognito(on));
        ui.repaint();
    }

    /// A row of the VPN panel: the switch is the engine's, and this only says which route was chosen
    /// ([`Cmd::SelectVpn`]). The panel goes down with the press because the answer is not immediate — a tailnet
    /// device takes a moment to take the traffic over — and the shield is redrawn from [`News::Vpn`] when it has.
    /// A route that refused is the engine's to say so about, and it does.
    fn choose_vpn(&mut self, id: String, ui: &mut Ui) {
        self.vpn_open = false;
        self.send(Cmd::SelectVpn(id));
        ui.focus(PAGE);
        ui.repaint();
    }

    /// Where the VPN shield sits, or `None` when the row has no stretch of its own left to hold it.
    /// [`bar_icons`] is the layout's answer and this only picks the shield's own square out of it — the same call
    /// the bar makes before it takes the press, so the menu and the shield cannot disagree about where it is.
    fn vpn_icon(&self, l: &BarLayout) -> Option<Rect> {
        let drag = l.parts.iter().find(|part| matches!(part.part, Part::DragRegion))?;
        Some(bar_icons(drag, l.scale, self.passwords.shown(&self.page_url)).4)
    }

    /// Where one of the row's two LN-C169 controls sits, or `None` when the stretch has no square for it: the same
    /// read-back the shield's menu does, so a press that put a popup up is not also the press that takes it down.
    fn popup_icon(&self, l: &BarLayout, chat: bool) -> Option<Rect> {
        let drag = l.parts.iter().find(|part| matches!(part.part, Part::DragRegion))?;
        let (_, _, bubble, ban, _, _) = bar_icons(drag, l.scale, self.passwords.shown(&self.page_url));
        Some(if chat { bubble } else { ban })
    }

    /// The Fill key: this page's next account, asked of the engine as [`Cmd::AutofillPassword`]. The press is the
    /// consent - the vault's own rule is that a script cannot fill a form the person did not ask to fill, and this is
    /// the person asking - and nothing here submits the form once the fields hold the account. The note says which
    /// account went in, because a page that filled itself looks exactly like a page that did not.
    fn fill_password(&mut self, ui: &mut Ui) {
        let Some(username) = self.passwords.take() else { return };
        let url = self.passwords.url.clone();
        self.note(format!("Filling {username}"));
        self.send(Cmd::AutofillPassword { url, username });
        ui.repaint();
    }

    /// The event, while the shown tab asks something: the dialog's or the list's, never the page's. The
    /// bar and the tabs still work, so another tab can be read meanwhile.
    fn control_input(&mut self, ui: &mut Ui) {
        let Some(asking) = &mut self.control else { return };
        let input = ui.input();
        if let Some(menu) = &mut asking.menu {
            let list = menu.rect;
            match input {
                Some(Input::Key(press)) if !ui.is_focused(FIELD) => {
                    // paste-trace: a `<select>`'s list is up: it takes every key that is not the bar's.
                    if is_paste_chord(press) {
                        log::info!(target: crate::PASTE_TRACE, "paste-trace: browser a select list had the keys: the chord is taken here and the list only reads arrows, Enter and Esc");
                    }
                    ui.take_input();
                    match menu.key(press.code) {
                        Some(answer) => self.answer(answer),
                        None => ui.repaint(),
                    }
                },
                Some(Input::Move(x, y)) if list.contains(x, y) => {
                    if menu.hover(y) {
                        ui.repaint();
                    }
                },
                Some(Input::Wheel(notches)) if list.contains(ui.pointer().0, ui.pointer().1) => {
                    ui.take_input();
                    menu.scroll(-notches);
                    ui.repaint();
                },
                Some(Input::Down(x, y)) if list.contains(x, y) => ui.take_input(),
                Some(Input::Up(x, y)) if list.contains(x, y) => {
                    ui.take_input();
                    if let Some(id) = menu.at(y) {
                        self.answer(Answer::Chose(id));
                    }
                },
                // A press anywhere else closes the list, as in other browsers; the press itself goes no further.
                Some(Input::Down(..)) | Some(Input::Secondary(..)) => {
                    ui.take_input();
                    self.swallow_up = matches!(input, Some(Input::Down(..)));
                    self.answer(Answer::Cancel);
                },
                Some(Input::Wheel(_)) => ui.take_input(),
                _ => {},
            }
            return;
        }
        match input {
            Some(Input::Key(press)) if !ui.is_focused(FIELD) => match dialog_key(press.code) {
                Some(true) => {
                    ui.take_input();
                    self.confirm();
                },
                Some(false) => {
                    ui.take_input();
                    self.answer(Answer::Cancel);
                },
                // Typing for the prompt's field, which is drawn after this; nothing else.
                None if ui.is_focused(PROMPT) => {
                    if is_paste_chord(press) {
                        log::info!(target: crate::PASTE_TRACE, "paste-trace: browser a dialog is up and its prompt has the keys: the chord is the field's, not the page's");
                    }
                },
                None => {
                    if is_paste_chord(press) {
                        log::info!(target: crate::PASTE_TRACE, "paste-trace: browser a dialog is up: the chord is taken here and only Enter and Esc do anything");
                    }
                    ui.take_input()
                },
            },
            // The dialog's own buttons take the pointer when they are drawn; the page never does.
            Some(Input::Wheel(_)) => ui.take_input(),
            _ => {},
        }
    }

    /// This pass's row: the window's width and scale, the tabs, and what the field is doing. Both chromes draw and
    /// hit-test from the same answer, and `view` gives the engine the same height (`onebar.rs`, `docs/design/one-bar.md`).
    /// Whether the shown page holds element fullscreen.
    pub fn page_fullscreen(&self) -> bool {
        self.page_fullscreen
    }

    /// The window's part of element fullscreen, once per change: `Some(true)` to take the whole screen, `Some(false)`
    /// to give it back.
    pub fn take_window_fullscreen(&mut self) -> Option<bool> {
        self.window_fullscreen.take()
    }

    /// The window left full screen on its own (green button, the chord) while the page held it.
    pub fn exit_page_fullscreen(&mut self) {
        if self.page_fullscreen {
            self.send(Cmd::ExitFullscreen);
        }
    }

    fn row_layout(&self, ui: &mut Ui) -> BarLayout {
        let t = ui.theme();
        BarLayout::new(&BarInput {
            width: ui.area().w as f32 / t.k,
            scale: t.k,
            left_inset: self.chrome.left_inset,
            tabs: self.tabs.len(),
            active: self.tabs.iter().position(|tab| tab.id == self.active).unwrap_or(0),
            editing: self.typing,
            can_back: self.back,
            can_forward: self.forward,
        })
    }

    /// The row's presses, in both chromes: the same ids on the same rectangles, since the same layout places them.
    /// Returns the address field's editable rectangle. Nothing is drawn here in glass mode (`glass.rs` paints the row
    /// into its own canvas at the end of the pass); classic paints its solid version first.
    fn bar(&mut self, ui: &mut Ui, l: &BarLayout, band: Rect) -> Rect {
        let (mx, my) = ui.pointer();
        // The row's empty stretch, with its controls cut off the right end: what is left is the window's drag area, so
        // a press on one of them is never a window drag (`drags_window`). The Fill key is the leftmost of them when
        // the page has an account to fill, and stands at the hat's edge when it has not (`onebar::RowIcons`).
        let fill = self.passwords.shown(&self.page_url);
        self.drag_area = l.placed(Part::DragRegion).map_or(Rect::new(0, 0, 0, 0), |b| {
            let (left, _, _, _, _, _) = bar_icons(&b, l.scale, fill);
            let band = rect(&b);
            Rect::new(band.x, band.y, (left.x - band.x).max(0), band.h)
        });
        // The mark appears under the pointer and is the press that closes; a compact slot has no room for one, and
        // Ctrl+Tab and Ctrl+W reach those tabs.
        self.tab_close_hover = l.parts.iter().find(|b| {
            matches!(b.part, Part::Tab(_)) && !b.compact && b.contains(mx as f32, my as f32)
        }).and_then(|b| match b.part {
            Part::Tab(i) => Some(i),
            _ => None,
        });
        if self.chrome.mode == Mode::Classic {
            self.draw_row(ui, l, band);
        }
        let close_w = ui.px(24.0);
        let mut field = Rect::new(0, 0, 0, 0);
        let mut chosen = None;
        let mut closed = None;
        for b in &l.parts {
            let r = rect(b);
            match b.part {
                // The row's controls are the toolkit's own buttons in both chromes: that is what puts them in the
                // tab chain, and the glass paints over their drawing with its own version of the row.
                Part::Back => {
                    if ui.button_at(r, "back", "\u{2190}") && self.back {
                        self.send(Cmd::Back);
                    }
                },
                Part::Forward => {
                    if ui.button_at(r, "forward", "\u{2192}") && self.forward {
                        self.send(Cmd::Forward);
                    }
                },
                Part::Tab(i) => {
                    if !b.compact {
                        let close = Rect::new(r.right() - close_w, r.y, close_w, r.h);
                        if ui.hit(("close tab", i), close).clicked {
                            closed = self.tabs.get(i).map(|tab| tab.id);
                        }
                    }
                    // The tab's own area stops short of the mark, which took its press first.
                    let body = Rect::new(r.x, r.y, (r.w - if b.compact { 0 } else { close_w }).max(0), r.h);
                    if ui.hit(("tab", i), body).clicked {
                        chosen = self.tabs.get(i).map(|tab| tab.id);
                    }
                },
                Part::Field => {
                    field = r;
                    // The field is editable where its text is. A click there from the host view takes the keys and
                    // the whole address, as the row is read while it is being edited (`one-bar.md`). Once the field
                    // has them the press is the editor's own — its `Down` is what places the caret and, held,
                    // selects from it — and asking here would eat that press before `text_field_at` is reached.
                    if !ui.is_focused(FIELD) {
                        self.take_address(ui, "field", r);
                    }
                },
                // The icon end of the capsule: a click there is meant for the address, not for the state it shows.
                Part::FieldIcon => self.take_address(ui, "field icon", r),
                Part::FieldReload => {
                    if ui.button_at(r, "reload", if self.loading { "\u{00d7}" } else { "\u{21bb}" }) {
                        self.send(Cmd::Reload);
                    }
                },
                Part::NewTab => {
                    if ui.button_at(r, "new tab", "+") {
                        self.new_tab();
                        ui.focus(FIELD);
                    }
                },
                // The shown tab, as Cmd+W and the agent's closetab command close it.
                Part::CloseTab => {
                    if ui.button_at(r, "close tab", "x") {
                        self.send(Cmd::CloseTab(self.active));
                    }
                },
                Part::OverflowChip => {
                    if ui.button_at(r, "overflow", &self.tabs.len().saturating_sub(l.parts.iter().filter(|b| matches!(b.part, Part::Tab(_))).count()).to_string()) {
                        // There is no tab list sheet yet; the chip says what is not shown and how to reach it.
                        self.note(format!("{} tabs are hidden: Ctrl+Tab moves between them", self.tabs.len().saturating_sub(l.overflow.len())));
                    }
                },
                // The row's own stretch of nothing, which holds the state controls of LN-C014 and LN-C018 at its right
                // end and says the rest of what the bar has to say (`draw_row`, `glass.rs`). `drags_window` reads back
                // only what is left of it, which is why the press of one of them is never the drag of a window.
                // Each is a square the star's own size, asked and painted in the same call so the plate the pointer
                // warms is the plate that takes the press. They are named, not labelled: the word is gone from the
                // row but it stays with Lucina (`vpn_label`, `FILL`, `INCOGNITO`, `HISTORY`).
                Part::DragRegion => {
                    let (fill, hat, bubble, ban, shield, clock) =
                        bar_icons(b, l.scale, self.passwords.shown(&self.page_url));
                    let classic = self.chrome.mode == Mode::Classic;
                    if icon_shown(fill) {
                        let h = ui.hit("fill", fill);
                        if classic {
                            draw_icon(ui, fill, Glyph::Fill, h, true);
                        }
                        ui.describe(FILL);
                        if h.clicked {
                            self.fill_password(ui);
                        }
                    }
                    if icon_shown(hat) {
                        let h = ui.hit("incognito", hat);
                        if classic {
                            draw_icon(ui, hat, Glyph::Incognito, h, self.incognito);
                        }
                        ui.describe(INCOGNITO);
                        if h.clicked {
                            self.set_incognito(!self.incognito, ui);
                        }
                    }
                    if icon_shown(bubble) {
                        let h = ui.hit("chat", bubble);
                        if classic {
                            draw_icon(ui, bubble, Glyph::Chat, h, self.chat_open);
                        }
                        ui.describe(CHAT);
                        if h.clicked {
                            // The bubble's press is the popup's, and nothing else: no question is asked of the engine to
                            // open it, because what it shows is what this window has already been told.
                            self.run(Action::ShowChat, ui);
                        }
                    }
                    if icon_shown(ban) {
                        let h = ui.hit("adblock", ban);
                        // Lit while it blocks here, which is on and not paused: the same reading the glass takes
                        // (`glass.rs`), so one state cannot make the two chromes disagree.
                        if classic {
                            draw_icon(ui, ban, Glyph::Adblock, h, self.adblock_on && !self.adblock_paused);
                        }
                        ui.describe(adblock_label(self.adblock_on, self.adblock_paused));
                        if h.clicked {
                            self.run(Action::ShowAdblock, ui);
                        }
                    }
                    if icon_shown(shield) {
                        let h = ui.hit("vpn", shield);
                        if classic {
                            draw_icon(ui, shield, Glyph::Vpn, h, self.vpn_on);
                        }
                        ui.describe(vpn_label(&self.vpn_label, self.vpn_on));
                        if h.clicked {
                            // The menu, not the switch: which route the machine ends up on is the engine's to say,
                            // on [`News::Vpn`], since a tailnet device that will not carry traffic is not one the
                            // window can rule out from the press.
                            self.run(Action::ShowVpnPeers, ui);
                        }
                    }
                    if icon_shown(clock) {
                        let h = ui.hit("history", clock);
                        if classic {
                            draw_icon(ui, clock, Glyph::History, h, self.history_open);
                        }
                        ui.describe(HISTORY);
                        if h.clicked {
                            self.run(Action::ShowHistory, ui);
                        }
                    }
                },
                Part::Star => {
                    if ui.button_at(r, "star", if self.bookmarked { "\u{2605}" } else { "\u{2606}" }) {
                        self.send(Cmd::ToggleBookmark);
                    }
                },
                Part::Menu => {
                    // ⋮ is the settings, in both chromes: the same `Action` the `,` chord plans, so the button and
                    // the key cannot disagree about where they go.
                    if ui.button_at(r, "menu", "\u{22ef}") {
                        self.run(Action::OpenSettings, ui);
                    }
                },
            }
        }
        if let Some(id) = closed {
            self.send(Cmd::CloseTab(id));
        } else if let Some(id) = chosen {
            self.select_tab(id);
        }
        if let Some((_, at)) = &self.note {
            if at.elapsed() < NOTE_FOR {
                ui.wake_after(NOTE_FOR - at.elapsed());
            } else {
                self.note = None;
            }
        }
        if let Some(at) = self.refused_at {
            if at.elapsed() < address::SHAKE_FOR {
                ui.wake_after(Duration::from_millis(16));
            } else {
                self.refused_at = None;
            }
        }
        field
    }

    /// A press in the field that is not editing: the keys and the whole address, so what is there can be replaced.
    fn take_address(&mut self, ui: &mut Ui, id: &'static str, r: Rect) {
        if ui.hit(id, r).clicked && !ui.is_focused(FIELD) {
            self.address.select_all();
            ui.focus(FIELD);
        }
    }

    /// The classic row: the same rectangles as the glass, solid fills, and DejaVu's own glyphs. The toolkit draws no
    /// favicons, so a tab is its title and the field is its host; the glass has both pictures (`glass.rs`).
    fn draw_row(&mut self, ui: &mut Ui, l: &BarLayout, band: Rect) {
        let t = ui.theme();
        ui.fill(band, bar_ink(t.bar, self.incognito));
        // One hairline under the row; the page starts below it.
        ui.fill(Rect::new(band.x, band.bottom() - 1, band.w, 1), t.panel);
        let editing = ui.is_focused(FIELD);
        // The capsule the field, its mark and the reload sit in: one step brighter than the row, and behind all three.
        // While editing, the toolkit draws the field's own box and needs no capsule under it.
        if !editing && let Some(cap) = l.field_capsule() {
            let cap = rect(&cap);
            ui.fill_round(cap, cap.h / 2, t.panel_hi);
        }
        for b in &l.parts {
            let r = rect(b);
            let rad = r.h / 2;
            match b.part {
                Part::Back | Part::Forward | Part::FieldReload | Part::NewTab | Part::CloseTab | Part::OverflowChip | Part::Star | Part::Menu => {},
                Part::Tab(i) => {
                    let (label, shown, host) = match self.tabs.get(i) {
                        Some(tab) => (tab_label(tab), tab.id == self.active, chrome::host_of(&tab.url)),
                        None => continue,
                    };
                    ui.fill_round(r, rad, if shown { t.panel_hi } else { t.panel });
                    if b.compact {
                        // The compact form is the site's initial, as the glass chrome draws it: 30 dp holds no title, and
                        // an ellipsised one reads as a control with nothing to say.
                        let initial = host.chars().next().unwrap_or('?').to_ascii_uppercase().to_string();
                        let w = ui.measure(Face::Sans, t.pt(13.0), &initial);
                        ui.text_in(Rect::new(r.x + (r.w - w) / 2, r.y, w.max(1), r.h), Face::Sans, t.pt(13.0), t.item, &initial);
                    } else {
                        // The last 24 dp of a full slot are the close mark's, shown only under the pointer; the title is
                        // cut short of them either way, so nothing moves when the mark appears.
                        let mark = ui.px(24.0);
                        let text = Rect::new(r.x + ui.px(10.0), r.y, (r.w - ui.px(20.0) - mark).max(0), r.h);
                        ui.text_in(text, Face::Sans, t.pt(13.0), if shown { t.text } else { t.item }, &label);
                        if self.tab_close_hover == Some(i) {
                            ui.text_in(Rect::new(r.right() - mark, r.y, mark, r.h), Face::Sans, t.pt(14.0), t.dim, "\u{00d7}");
                        }
                    }
                },
                // What the field says is the toolkit's own text, or `draw_classic_field`'s host over the capsule.
                Part::Field => {},
                Part::FieldIcon => field_mark(ui, r, Mark::of(editing, &self.address.text, self.at_home()), t.item, if editing { t.bar } else { t.panel_hi }),
                // What the row has to say in its own empty stretch: the page's zoom, or a note that has not gone away,
                // in what the controls at its right end leave of it. The controls themselves are `bar`'s, since the
                // plate they warm is the plate that takes the press.
                Part::DragRegion => {
                    let (fill, _, _, _, _, _) = bar_icons(b, l.scale, self.passwords.shown(&self.page_url));
                    let (text, colour, px) = match &self.note {
                        Some((n, at)) if at.elapsed() < NOTE_FOR => (n.clone(), t.danger, t.pt(13.0)),
                        _ if self.zoom != lucinanet_zoom::DEFAULT => (lucinanet_zoom::label(self.zoom), t.item, t.pt(11.0)),
                        _ => (String::new(), t.item, t.pt(13.0)),
                    };
                    let room = (fill.x - r.x).max(0);
                    if !text.is_empty() && room >= ui.px(40.0) {
                        ui.text_in(Rect::new(r.x + ui.px(8.0), r.y, (room - ui.px(16.0)).max(0), r.h), Face::Sans, px, colour, &text);
                    }
                },
            }
        }
    }

    /// The field of the classic row, after the toolkit's own box: the address's display - `https://` and all dropped, the
    /// registrable domain the engine named in its own ink - centred while nobody is editing, and the load's line along the
    /// capsule's bottom edge. `one-bar.md`: no spinner anywhere else.
    fn draw_classic_field(&mut self, ui: &mut Ui, l: &BarLayout, editing: bool) {
        let Some(cap) = l.field_capsule() else { return };
        let (cap, text) = (rect(&cap), rect(&l.placed(Part::Field).expect("a field")));
        let t = ui.theme();
        let (dx, flash) = self.shake_at(Instant::now());
        let dx = (dx * t.k).round() as i32;
        let cap = Rect::new(cap.x + dx, cap.y, cap.w, cap.h);
        if flash > 0.0 {
            // A red ring round the capsule that fades with the shake: the refusal, seen.
            let ring = mix(if editing { t.bar } else { t.panel_hi }, t.danger, flash);
            let w = ui.px(2.0);
            ui.fill(Rect::new(cap.x, cap.y, cap.w, w), ring);
            ui.fill(Rect::new(cap.x, cap.bottom() - w, cap.w, w), ring);
            ui.fill(Rect::new(cap.x, cap.y, w, cap.h), ring);
            ui.fill(Rect::new(cap.right() - w, cap.y, w, cap.h), ring);
        }
        if !editing {
            let px = t.pt(15.0);
            let display = crate::address::field_display(&self.address.text, self.field_domain(), text.w as f32, |s| ui.measure(Face::Sans, px, s) as f32);
            let (before, strong, after) = crate::address::field_pieces(&display);
            // The whole text in one ink when there is nothing to emphasise inside it (no host at all); otherwise the site
            // in the row's own text colour and the rest of the address - scheme, subdomain, path - dimmed beside it.
            let rest = if display.domain.is_none() { t.text } else { t.dim };
            let widths = [before, strong, after].map(|s| ui.measure(Face::Sans, px, s).max(0));
            let mut x = cap.x + (cap.w - widths.iter().sum::<i32>()) / 2;
            for ((run, ink), w) in [(before, rest), (strong, t.text), (after, rest)].iter().zip(widths) {
                if !run.is_empty() {
                    ui.text_in(Rect::new(x, cap.y, w.max(1), text.h), Face::Sans, px, *ink, run);
                }
                x += w;
            }
        }
        if self.loading {
            let line = ui.px(2.0);
            ui.fill(Rect::new(cap.x, cap.bottom() - line, cap.w, line), t.accent);
        }
    }

    /// The shown tab's registrable domain, the engine's answer from its Public Suffix List.
    ///
    /// Trusted only for the address it describes: the tabs are a snapshot of a load, and the field's text is what the
    /// person has in it, so an emphasis taken from another page's host - or from an earlier page in this tab - would mark
    /// out a piece of the address that is not the site. `None` then means the whole host is emphasised, which is what the
    /// field did before there was a list.
    fn field_domain(&self) -> Option<&str> {
        self.tabs
            .iter()
            .find(|tab| tab.id == self.active && tab.url == self.address.text)
            .and_then(|tab| tab.registrable_domain.as_deref())
    }

    /// The dialog or the list the shown tab asks for, over the page.
    fn draw_control(&mut self, ui: &mut Ui) {
        let page = self.page_rect;
        let Some(asking) = &mut self.control else { return };
        let t = ui.theme();
        let px = t.pt(15.0);
        if let Some(menu) = &mut asking.menu {
            menu.place(ui, page);
            menu.draw(ui);
            return;
        }
        let Control::Dialog { origin, message, kind, .. } = &asking.control else { return };
        // The page dims under the box: the box is the window's, and says whose words it holds.
        let w = ui.px(460.0).min(page.w - ui.px(16.0));
        let pad = ui.px(16.0);
        let line = ui.line_height(Face::Sans, px);
        let lines = ui.wrap_count(Face::Sans, px, message, w - pad * 2).clamp(1, 12);
        let field = if matches!(kind, DialogKind::Prompt(_)) { ui.px(34.0) + pad } else { 0 };
        let h = pad * 3 + line + line * lines + field + ui.px(34.0) + pad;
        let r = Rect::new(page.x + (page.w - w) / 2, page.y + ui.px(48.0).min((page.h - h).max(0) / 3), w, h);
        ui.fill_round(Rect::new(r.x - 2, r.y - 2, r.w + 4, r.h + 4), ui.px(10.0), t.accent);
        ui.fill_round(r, ui.px(10.0), t.panel);
        let inner = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2, r.h - pad * 2);
        let title = if origin.is_empty() { "This page says".to_owned() } else { format!("{origin} says") };
        ui.text_in(Rect::new(inner.x, inner.y, inner.w, line), Face::Bold, px, t.text, &title);
        let body = Rect::new(inner.x, inner.y + line + pad, inner.w, line * lines);
        ui.within(body, |ui| ui.wrapped(Face::Sans, px, t.item, message));
        let mut y = body.bottom() + pad;
        let mut submitted = false;
        if matches!(kind, DialogKind::Prompt(_)) {
            let f = Rect::new(inner.x, y, inner.w, ui.px(34.0));
            if std::mem::take(&mut asking.fresh) {
                asking.text.select_all();
                ui.focus(PROMPT);
            }
            submitted = ui.text_field_at(f, PROMPT, &mut asking.text).submitted;
            y += f.h + pad;
        } else if std::mem::take(&mut asking.fresh) {
            ui.focus(("dialog", 0));
        }
        let bw = ui.px(96.0);
        let ok = Rect::new(inner.right() - bw, y, bw, ui.px(34.0));
        let cancel = Rect::new(ok.x - bw - pad / 2, y, bw, ui.px(34.0));
        let mut cancelled = false;
        if !matches!(kind, DialogKind::Alert) && ui.button_at(cancel, ("dialog", 1), "Cancel") {
            cancelled = true;
        }
        if ui.button_at(ok, ("dialog", 0), "OK") {
            submitted = true;
        }
        if cancelled {
            self.answer(Answer::Cancel);
        } else if submitted {
            self.confirm();
        }
    }

    fn download_news(&mut self, id: u64, name: String, received: u64, total: Option<u64>, state: DownloadState) {
        let ended = (state != DownloadState::Running).then(Instant::now);
        let row = DownloadRow {
            id,
            name,
            received,
            total,
            state,
            ended,
        };
        match self.downloads.iter_mut().find(|row| row.id == id) {
            Some(old) => *old = row,
            None => self.downloads.push(row),
        }
    }

    /// The strip over the bottom of the page while a download runs or has just ended, and while the command has the
    /// panel up: the page keeps its size, as the engine has no way to be resized.
    fn downloads_strip(&mut self, ui: &mut Ui) {
        if let Some(next) = shown_downloads(&mut self.downloads, Instant::now()) {
            ui.wake_after(next.saturating_duration_since(Instant::now()));
        }
        let Some(strip) = self.strip else { return };
        let t = ui.theme();
        ui.fill(strip, t.bar);
        let row_h = ui.px(DOWNLOAD_ROW_PX);
        let gap = ui.px(8.0);
        let side = row_h - gap;
        if self.history_open {
            self.history_panel(ui, strip);
            return;
        }
        if self.bookmarks_open {
            self.bookmarks_panel(ui, strip);
            return;
        }
        if self.vpn_open {
            self.vpn_peers_panel(ui, strip);
            return;
        }
        if let Some(note) = panel_note(&self.downloads) {
            let at = Rect::new(strip.x + gap * 2, strip.y + gap / 2, (strip.w - gap * 4).max(0), row_h);
            ui.text_in(at, Face::Sans, t.pt(15.0), t.dim, note);
            return;
        }
        let mut cancel = None;
        for (i, row) in shown_rows(&self.downloads).iter().enumerate() {
            let r = Rect::new(strip.x, strip.y + gap / 2 + i as i32 * row_h, strip.w, row_h);
            let name_w = (r.w * 2 / 5).min(ui.px(360.0));
            let name = Rect::new(r.x + gap * 2, r.y, name_w, r.h);
            ui.text_in(name, Face::Sans, t.pt(15.0), t.text, &row.name);
            let mut x = name.right() + gap * 2;
            let right = r.right() - gap * 2;
            if row.state == DownloadState::Running {
                let button = Rect::new(right - side, r.y + (r.h - side) / 2, side, side);
                if ui.button_at(button, ("download-cancel", row.id as usize), "\u{00d7}") {
                    cancel = Some(row.id);
                }
                // A bar for the part that is known; without a size it stays empty and the text counts.
                let track_w = ((button.x - gap * 2 - x) / 2).max(0);
                let track = Rect::new(x, r.y + (r.h - ui.px(6.0)) / 2, track_w, ui.px(6.0));
                ui.fill_round(track, track.h / 2, t.panel_hi);
                if let Some(total) = row.total.filter(|total| *total > 0) {
                    let done = (track.w as u64 * row.received.min(total) / total) as i32;
                    ui.fill_round(Rect::new(track.x, track.y, done, track.h), track.h / 2, t.accent);
                }
                x = track.right() + gap * 2;
                let status = Rect::new(x, r.y, (button.x - gap - x).max(0), r.h);
                ui.text_in(status, Face::Sans, t.pt(13.0), t.dim, &row.status());
            } else {
                let colour = match row.state {
                    DownloadState::Failed(_) => t.danger,
                    _ => t.dim,
                };
                let status = Rect::new(x, r.y, (right - x).max(0), r.h);
                ui.text_in(status, Face::Sans, t.pt(13.0), colour, &row.status());
            }
        }
        if let Some(id) = cancel {
            self.send(Cmd::CancelDownload(id));
        }
    }

    /// Up, Down, Enter while the history panel is up: the panel's, never the page's or the field's. Enter opens the
    /// selected page in the shown tab the way an address-bar row is opened, and the panel goes down.
    fn history_keys(&mut self, ui: &mut Ui) {
        if !self.history_open || ui.is_focused(FIELD) {
            return;
        }
        let Some(Input::Key(press)) = ui.input() else { return };
        if press.mods.ctrl || press.mods.alt || press.mods.meta || press.mods.shift {
            return;
        }
        // The panel's own button takes Enter for itself when it has the keys; the list keeps Up and Down either way.
        if matches!(press.code, keys::KEY_ENTER | keys::KEY_KPENTER) && ui.is_focused("clear history") {
            return;
        }
        match press.code {
            keys::KEY_DOWN => self.history_sel = (self.history_sel + 1).min(self.history.len().saturating_sub(1)),
            keys::KEY_UP => self.history_sel = self.history_sel.saturating_sub(1),
            keys::KEY_ENTER | keys::KEY_KPENTER => {
                if let Some(url) = self.history.get(self.history_sel).and_then(|e| Url::parse(&e.url).ok()) {
                    self.history_open = false;
                    self.open(Go { url, search: false });
                }
            },
            _ => return,
        }
        ui.take_input();
        ui.repaint();
    }

    /// Esc while the find bar is up is the bar's own key, whatever else is loading or focused: down it goes, the page's text with
    /// it, and the page has the keys again.
    fn find_keys(&mut self, ui: &mut Ui) {
        if !self.find_open {
            return;
        }
        let Some(Input::Key(press)) = ui.input() else { return };
        if press.code == keys::KEY_ESC && !(press.mods.ctrl || press.mods.alt || press.mods.meta || press.mods.shift) {
            ui.take_input();
            self.close_find();
            ui.focus(PAGE);
            ui.repaint();
        }
    }

    /// The find strip: the field the query is typed into and the counter after it. Typing searches the page's text the bar
    /// holds (and asks for it when it holds none); Enter goes to the next match, Shift+Enter to the one before. Nothing is
    /// highlighted or scrolled to in the page yet: that needs the matches' nodes handed back to it.
    fn find_strip(&mut self, ui: &mut Ui) {
        let Some(bar) = self.find_rect else { return };
        let t = ui.theme();
        ui.fill(bar, t.bar);
        let gap = ui.px(8.0);
        let h = ui.px(32.0);
        let field = Rect::new(bar.x + gap * 2, bar.y + (bar.h - h) / 2, ui.px(360.0).min(bar.w / 2), h);
        // The field takes the key with its modifiers, so Shift is read before it does.
        let shifted = shift_return(ui.input());
        let typed = ui.text_field_at(field, FIND, &mut self.find_text);
        if typed.changed {
            if self.find_ready {
                self.find_search();
            } else if !self.find_pending {
                self.find_request();
            }
            ui.repaint();
        }
        if typed.submitted {
            self.find_step(!shifted);
            ui.repaint();
        }
        let x = field.right() + gap * 2;
        let counter = self.find_counter();
        ui.text_in(Rect::new(x, bar.y, (bar.right() - gap * 2 - x).max(0), bar.h), Face::Sans, t.pt(14.0), t.dim, &counter);
    }

    /// where a popup of this size hangs - under the bar's bottom edge, at the window's right, inside the page.
    /// Said before the pass draws anything (`view`), so the same rectangle gates the page's input on the frame the
    /// popup goes up and not one frame later. `k` is the theme's scale, asked rather than read from a `Ui` so that a
    /// test - which has the window's `scale` and no toolkit - can ask the same question and get the same answer.
    fn popup_rect(&self, k: f32, w: f32, h: f32) -> Rect {
        let px = |v: f32| (v * k).round() as i32;
        let page = self.page_rect;
        let (w, h) = (px(w).min(page.w), px(h).min(page.h));
        Rect::new(page.right() - w - px(POPUP_GAP), page.y + px(POPUP_GAP), w, h)
    }

    /// The shown address's host, for the two popups that speak about "this site": the popup's own ask
    /// ([`Cmd::ToggleAdblockSite`]) is a host, not a whole URL with its path and query on the end of it.
    fn shown_host(&self) -> String {
        Url::parse(&self.page_url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
    }

    /// The host the Adblock popup names: the engine's word when it has given one ([`News::AdblockState`]) and the
    /// shown page's when it has not, since a person who has just opened the popup wants to pause the site they are
    /// reading either way.
    fn adblock_subject(&self) -> String {
        if self.adblock_host.is_empty() { self.shown_host() } else { self.adblock_host.clone() }
    }

    /// the Adblock popup's parts. `view` asks for the panel before the page is given the event and the drawer
    /// asks for all of it from the same function, so a press lands on what is drawn.
    fn adblock_plate(&self, k: f32) -> AdblockPlate {
        let px = |v: f32| (v * k).round() as i32;
        let all = self.popup_rect(k, ADBLOCK_W, ADBLOCK_H);
        let pad = px(POPUP_PAD);
        let (row, line, pill, gap) = (px(22.0), px(18.0), px(PILL_H), px(6.0));
        let close = px(CLOSE_SQ);
        let head = Rect::new(all.x + pad, all.y + pad, all.w - pad * 2 - close - gap, row);
        let host = Rect::new(all.x + pad, head.bottom() + px(4.0), all.w - pad * 2 - close - gap, line);
        let site = Rect::new(all.x + pad, host.bottom() + px(8.0), all.w - pad * 2, pill);
        let global = Rect::new(all.x + pad, site.bottom() + gap, all.w - pad * 2, pill);
        AdblockPlate {
            all,
            close: Rect::new(all.right() - pad - close, all.y + pad, close, row),
            head,
            host,
            site,
            global,
        }
    }

    /// the chat popup's parts, and the same one source for the press and the drawing.
    fn chat_plate(&self, k: f32) -> ChatPlate {
        let px = |v: f32| (v * k).round() as i32;
        let all = self.popup_rect(k, CHAT_W, CHAT_H);
        let pad = px(POPUP_PAD);
        let (row, field_h, send_w, gap) = (px(22.0), px(30.0), px(56.0), px(6.0));
        let close = px(CLOSE_SQ);
        let head = Rect::new(all.x + pad, all.y + pad, all.w - pad * 2 - close - gap, row);
        let field = Rect::new(all.x + pad, all.bottom() - pad - field_h, all.w - pad * 2 - gap - send_w, field_h);
        let send = Rect::new(field.right() + gap, field.y, send_w, field_h);
        let log = Rect::new(
            all.x + pad,
            head.bottom() + px(8.0),
            all.w - pad * 2,
            (field.y - px(8.0) - head.bottom() - px(8.0)).max(0),
        );
        ChatPlate { all, close: Rect::new(all.right() - pad - close, all.y + pad, close, row), head, log, field, send }
    }

    /// a press on one of the two popups is the popup's, and its release goes with it - the toolkit hands an
    /// `Up` to whatever is under the pointer when it arrives, not to the panel that took the press, so a pill released
    /// over the page would be a click on a link nobody meant to touch. Read before `page_input`, which is told the
    /// popups' rectangles as it is told the strips' (`on_strip`), so neither the press nor the release reaches the
    /// page. A press off the panel takes it down and is passed on, as the VPN menu's is - except on the shield or the
    /// bubble that put it up, whose own press is the way out and would otherwise put the panel straight back up.
    fn popup_click(&mut self, ui: &mut Ui, l: &BarLayout) {
        let Some(Input::Down(x, y)) = ui.input() else { return };
        if self.adblock_open {
            let p = self.adblock_plate(ui.theme().k);
            if !p.all.contains(x, y) {
                if self.popup_icon(l, false).is_none_or(|s| !s.contains(x, y)) {
                    self.adblock_open = false;
                    ui.repaint();
                }
                return;
            }
            self.swallow_up = true;
            if p.close.contains(x, y) {
                self.adblock_open = false;
                ui.focus(PAGE);
            } else if p.site.contains(x, y) && !self.adblock_subject().is_empty() {
                self.send(Cmd::ToggleAdblockSite(self.adblock_subject()));
            } else if p.global.contains(x, y) {
                let on = !self.adblock_on;
                self.send(Cmd::SetAdblock(on));
            }
            ui.take_input();
            ui.repaint();
            return;
        }
        if self.chat_open {
            let p = self.chat_plate(ui.theme().k);
            if !p.all.contains(x, y) {
                if self.popup_icon(l, true).is_none_or(|s| !s.contains(x, y)) {
                    self.chat_open = false;
                    if ui.is_focused(CHAT_FIELD) {
                        ui.focus(PAGE);
                    }
                    ui.repaint();
                }
                return;
            }
            self.swallow_up = true;
            if p.close.contains(x, y) {
                self.chat_open = false;
                ui.focus(PAGE);
            } else if p.send.contains(x, y) {
                self.ask_chat(ui);
            } else if p.field.contains(x, y) {
                // Clickable to focus: the field's own caret placement comes after this, in the drawing pass, and a
                // press here is the ask for the keys - nothing else in the window has them while this is up.
                ui.focus(CHAT_FIELD);
            }
            ui.take_input();
            ui.repaint();
        }
    }

    /// the question goes to the engine and what was typed goes into the popup at once - a bubble that waited
    /// for the answer to show the question would read as a press that did nothing. An empty field asks nothing, so
    /// Enter on one is not a send.
    fn ask_chat(&mut self, ui: &mut Ui) {
        let prompt = self.chat_input.text.trim().to_owned();
        if prompt.is_empty() {
            return;
        }
        self.chat_ask += 1;
        self.chat_messages.push(ChatEntry { user: true, text: prompt.clone(), action_note: None, error: false });
        self.chat_input.set("");
        self.chat_pending = true;
        self.send(Cmd::ChatPrompt { id: self.chat_ask, prompt, active_tab_id: self.active });
        ui.repaint();
    }

    /// A popup's ground and edge: the same dark panel in both chromes, over any page. Filled twice - the wider round
    /// is the edge, the inset one the ground - because the toolkit has no stroke.
    fn popup_plate(ui: &mut Ui, r: Rect) {
        ui.fill_round(r, ui.px(10.0), Rgb::hex(PANEL_EDGE));
        ui.fill_round(
            Rect::new(r.x + 1, r.y + 1, (r.w - 2).max(0), (r.h - 2).max(0)),
            (ui.px(9.0)).max(1),
            Rgb::hex(PANEL_GROUND),
        );
    }

    /// One of a popup's pills: the plate the pointer warms and the word on it. Drawn here rather than by
    /// [`Ui::button_at`] because the ground is the popup's own, not the theme's: a light theme's button on a dark
    /// panel is a grey smudge.
    fn popup_pill(ui: &mut Ui, r: Rect, id: &str, label: &str, ink: Rgb) {
        let t = ui.theme();
        let h = ui.hit(id, r);
        let plate = if h.pressed {
            Rgb::hex(0x34343f)
        } else if h.hovered {
            Rgb::hex(0x282832)
        } else {
            Rgb::hex(0x1f1f27)
        };
        ui.fill_round(r, ui.px((r.h / 2).max(1) as f32), plate);
        ui.text_in(r, Face::Sans, t.pt(13.0), ink, label);
        ui.describe(label);
    }

    /// the Adblock popup. What the blocker is doing here, which site that is about, how much it has stopped,
    /// and the two asks - this site, and everywhere.
    fn adblock_popup(&mut self, ui: &mut Ui) {
        if !self.adblock_open {
            self.adblock_rect = None;
            return;
        }
        let p = self.adblock_plate(ui.theme().k);
        self.adblock_rect = Some(p.all);
        let t = ui.theme();
        let (on, paused) = (self.adblock_on, self.adblock_paused);
        let head = if !on {
            "Adblock — Off"
        } else if paused {
            "Adblock — Paused"
        } else {
            "Adblock — Active"
        };
        Self::popup_plate(ui, p.all);
        let bright = Rgb::hex(PANEL_INK);
        ui.text_in(p.head, Face::Sans, t.pt(14.0), if on && !paused { t.accent } else { Rgb::hex(PANEL_DIM) }, head);
        ui.text_in(p.close, Face::Sans, t.pt(15.0), Rgb::hex(PANEL_DIM), "\u{d7}");
        ui.describe("Close");
        let host = self.adblock_subject();
        ui.text_in(p.host, Face::Sans, t.pt(12.0), Rgb::hex(PANEL_DIM), &host);
        let count = format!("{} blocked", self.adblock_blocked);
        let w = ui.measure(Face::Sans, t.pt(12.0), &count) + ui.px(4.0);
        ui.text_in(
            Rect::new(p.all.right() - ui.px(POPUP_PAD) - w, p.host.y, w, p.host.h),
            Face::Sans,
            t.pt(12.0),
            bright,
            &count,
        );
        if !host.is_empty() {
            let word = if paused { "Resume on site" } else { "Pause on site" };
            Self::popup_pill(ui, p.site, "adblock site", word, bright);
        }
        let word = if on { "Turn Off" } else { "Turn On" };
        Self::popup_pill(ui, p.global, "adblock global", word, if on { Rgb::hex(0xff8a8a) } else { t.accent });
    }

    /// the Lucina Chat popup - the transcript, the field and the ask. Compact by rule (`CHAT_W`, `CHAT_H`),
    /// and its history is the window's own: what the engine answers arrives on [`News::ChatReply`].
    fn chat_popup(&mut self, ui: &mut Ui) {
        if !self.chat_open {
            self.chat_rect = None;
            return;
        }
        let p = self.chat_plate(ui.theme().k);
        self.chat_rect = Some(p.all);
        let t = ui.theme();
        Self::popup_plate(ui, p.all);
        let bright = Rgb::hex(PANEL_INK);
        // "Lucina" and the count of tabs the question is about, then the page's own host: the bubble answers about
        // what is open, so the popup says what it takes as open.
        let name_w = ui.measure(Face::Sans, t.pt(14.0), CHAT) + ui.px(8.0);
        ui.text_in(Rect::new(p.head.x, p.head.y, name_w, p.head.h), Face::Sans, t.pt(14.0), t.accent, CHAT);
        let badge = format!("{} tabs", self.tabs.len());
        let badge_w = ui.measure(Face::Sans, t.pt(11.0), &badge) + ui.px(12.0);
        let at = Rect::new(p.head.x + name_w, p.head.y + (p.head.h - ui.px(18.0)) / 2, badge_w, ui.px(18.0));
        ui.fill_round(at, ui.px(9.0), Rgb::hex(0x26262f));
        ui.text_in(at, Face::Sans, t.pt(11.0), Rgb::hex(PANEL_DIM), &badge);
        let host = self.shown_host();
        ui.text_in(
            Rect::new(at.right() + ui.px(8.0), p.head.y, (p.head.right() - at.right() - ui.px(8.0)).max(0), p.head.h),
            Face::Sans,
            t.pt(12.0),
            Rgb::hex(PANEL_DIM),
            &host,
        );
        ui.text_in(p.close, Face::Sans, t.pt(15.0), Rgb::hex(PANEL_DIM), "\u{d7}");
        ui.describe("Close");

        // Newest at the bottom: the log is measured first and then drawn from a top that puts its last line on the
        // box's bottom edge, so a transcript longer than the box runs off the top and is clipped there - what a
        // scrollback is. `within` twice: the outer box is the clip, the shifted one the flow.
        let (px, npx) = (t.pt(13.0), t.pt(11.0));
        let lw = p.log.w;
        let mut need = 0;
        for e in &self.chat_messages {
            need += ui.wrap_count(Face::Sans, px, &e.text, lw) * ui.line_height(Face::Sans, px) + ui.px(8.0);
            if let Some(note) = &e.action_note {
                need += ui.wrap_count(Face::Sans, npx, note, lw) * ui.line_height(Face::Sans, npx) + ui.px(8.0);
            }
        }
        if self.chat_pending {
            need += ui.wrap_count(Face::Sans, px, THINKING, lw) * ui.line_height(Face::Sans, px) + ui.px(8.0);
        }
        let h = need.max(p.log.h);
        let top = p.log.bottom() - h;
        ui.within(p.log, |ui| {
            ui.within(Rect::new(p.log.x, top, p.log.w, h), |ui| {
                for e in &self.chat_messages {
                    let ink = if e.error {
                        Rgb::hex(0xff8a8a)
                    } else if e.user {
                        bright
                    } else {
                        t.accent
                    };
                    ui.wrapped(Face::Sans, px, ink, &e.text);
                    if let Some(note) = &e.action_note {
                        ui.wrapped(Face::Sans, npx, Rgb::hex(PANEL_DIM), &format!("\u{2713} {note}"));
                    }
                }
                if self.chat_pending {
                    ui.wrapped(Face::Sans, px, Rgb::hex(PANEL_DIM), THINKING);
                }
            });
        });

        // The field and the send. The field has the keys while it is focused - `text_field_at` takes them out of the
        // event before the page or the address bar can see them, and it is the only widget that reads this one.
        ui.fill_round(
            p.field,
            ui.px((p.field.h / 2).max(1) as f32),
            Rgb::hex(0x1b1b22),
        );
        self.chat_input.placeholder = CHAT_HINT.to_owned();
        let typed = ui.text_field_at(p.field, CHAT_FIELD, &mut self.chat_input);
        if typed.changed {
            ui.repaint();
        }
        if typed.submitted {
            self.ask_chat(ui);
            return;
        }
        Self::popup_pill(ui, p.send, "chat send", "Send", if self.chat_pending { Rgb::hex(PANEL_DIM) } else { t.accent });
    }

    /// Up, Down, Enter while the bookmarks panel is up: the history panel's keys over the bookmarks list.
    fn bookmarks_keys(&mut self, ui: &mut Ui) {
        if !self.bookmarks_open || ui.is_focused(FIELD) {
            return;
        }
        let Some(Input::Key(press)) = ui.input() else { return };
        if press.mods.ctrl || press.mods.alt || press.mods.meta || press.mods.shift {
            return;
        }
        match press.code {
            keys::KEY_DOWN => self.bookmarks_sel = (self.bookmarks_sel + 1).min(self.bookmarks.len().saturating_sub(1)),
            keys::KEY_UP => self.bookmarks_sel = self.bookmarks_sel.saturating_sub(1),
            keys::KEY_ENTER | keys::KEY_KPENTER => {
                if let Some(url) = self.bookmarks.get(self.bookmarks_sel).and_then(|e| Url::parse(&e.url).ok()) {
                    self.bookmarks_open = false;
                    self.open(Go { url, search: false });
                }
            },
            _ => return,
        }
        ui.take_input();
        ui.repaint();
    }

    /// The bookmarks panel's rows in the strip, drawn as the history panel's are: the title (the address when there is none)
    /// and the host dimmed beside it; one line when there is nothing.
    fn bookmarks_panel(&mut self, ui: &mut Ui, strip: Rect) {
        let t = ui.theme();
        let row_h = ui.px(DOWNLOAD_ROW_PX);
        let gap = ui.px(8.0);
        if let Some(note) = bookmark_note(&self.bookmarks).filter(|_| self.bookmarks_ready) {
            let at = Rect::new(strip.x + gap * 2, strip.y + gap / 2, (strip.w - gap * 4).max(0), row_h);
            ui.text_in(at, Face::Sans, t.pt(15.0), t.dim, note);
            return;
        }
        let window = history_window(self.bookmarks.len(), self.bookmarks_sel, HISTORY_ROWS);
        for (i, at) in window.enumerate() {
            let r = Rect::new(strip.x, strip.y + gap / 2 + i as i32 * row_h, strip.w, row_h);
            if at == self.bookmarks_sel {
                ui.fill(r, t.panel_hi);
            }
            let (title, host) = bookmark_row(&self.bookmarks[at]);
            let title_w = (r.w * 3 / 5).max(0);
            ui.text_in(Rect::new(r.x + gap * 2, r.y, title_w, r.h), Face::Sans, t.pt(15.0), t.text, &title);
            let x = r.x + gap * 2 + title_w + gap * 2;
            ui.text_in(Rect::new(x, r.y, (r.right() - gap * 2 - x).max(0), r.h), Face::Sans, t.pt(13.0), t.dim, &host);
        }
    }

    /// Up, Down, Enter while the VPN panel is up: the same keys the bookmarks list answers, over the routes.
    /// Enter chooses the row, which is the switch; it does not close a load or open a page.
    fn vpn_keys(&mut self, ui: &mut Ui) {
        if !self.vpn_open || ui.is_focused(FIELD) {
            return;
        }
        let Some(Input::Key(press)) = ui.input() else { return };
        if press.mods.ctrl || press.mods.alt || press.mods.meta || press.mods.shift {
            return;
        }
        match press.code {
            keys::KEY_DOWN => self.vpn_sel = (self.vpn_sel + 1).min(self.vpn_peers.len().saturating_sub(1)),
            keys::KEY_UP => self.vpn_sel = self.vpn_sel.saturating_sub(1),
            keys::KEY_ENTER | keys::KEY_KPENTER => {
                if let Some(id) = self.vpn_peers.get(self.vpn_sel).map(|row| row.id.clone()) {
                    self.choose_vpn(id, ui);
                }
            },
            _ => return,
        }
        ui.take_input();
        ui.repaint();
    }

    /// The routes on offer, one per row: the name the person would say out loud, and what it means for the traffic
    /// dimmed beside it. The row the machine is going out through now is marked in both halves — the check and the
    /// accent — because a menu that shows a route the user is already on has to show it as the one it is on.
    ///
    /// The list is the engine's ([`crate::News::VpnPeers`]) and while it is on its way the panel says so rather than
    /// showing two rows that would read as a tailnet with nothing on it.
    fn vpn_peers_panel(&mut self, ui: &mut Ui, strip: Rect) {
        let t = ui.theme();
        let row_h = ui.px(DOWNLOAD_ROW_PX);
        let gap = ui.px(8.0);
        if !self.vpn_ready {
            let at = Rect::new(strip.x + gap * 2, strip.y + gap / 2, (strip.w - gap * 4).max(0), row_h);
            ui.text_in(at, Face::Sans, t.pt(15.0), t.dim, VPN_ASKING);
            return;
        }
        let mut chosen = None;
        for (i, at) in history_window(self.vpn_peers.len(), self.vpn_sel, HISTORY_ROWS).enumerate() {
            let row = &self.vpn_peers[at];
            let r = Rect::new(strip.x, strip.y + gap / 2 + i as i32 * row_h, strip.w, row_h);
            if at == self.vpn_sel {
                ui.fill(r, t.panel_hi);
            }
            let name = if row.active { format!("\u{2713} {}", row.label) } else { row.label.clone() };
            let colour = if row.active { t.accent } else { t.text };
            let title_w = (r.w * 3 / 5).max(0);
            ui.text_in(Rect::new(r.x + gap * 2, r.y, title_w, r.h), Face::Sans, t.pt(15.0), colour, &name);
            let x = r.x + gap * 2 + title_w + gap * 2;
            ui.text_in(Rect::new(x, r.y, (r.right() - gap * 2 - x).max(0), r.h), Face::Sans, t.pt(13.0), t.dim, &row.detail);
            if ui.hit(("vpn peer", at), r).clicked {
                chosen = Some(row.id.clone());
            }
        }
        if let Some(id) = chosen {
            self.choose_vpn(id, ui);
        }
    }

    /// The history panel's rows in the strip: the title (the address when there is none) and the host dimmed beside it,
    /// the selected row on the raised fill; one line when the store has nothing.
    fn history_panel(&mut self, ui: &mut Ui, strip: Rect) {
        let t = ui.theme();
        let row_h = ui.px(DOWNLOAD_ROW_PX);
        let gap = ui.px(8.0);
        if let Some(note) = history_note(&self.history).filter(|_| self.history_ready) {
            let at = Rect::new(strip.x + gap * 2, strip.y + gap / 2, (strip.w - gap * 4).max(0), row_h);
            ui.text_in(at, Face::Sans, t.pt(15.0), t.dim, note);
            return;
        }
        let window = history_window(self.history.len(), self.history_sel, HISTORY_ROWS);
        for (i, at) in window.enumerate() {
            let r = Rect::new(strip.x, strip.y + gap / 2 + i as i32 * row_h, strip.w, row_h);
            if at == self.history_sel {
                ui.fill(r, t.panel_hi);
            }
            let (title, host) = history_row(&self.history[at]);
            let title_w = (r.w * 3 / 5).max(0);
            ui.text_in(Rect::new(r.x + gap * 2, r.y, title_w, r.h), Face::Sans, t.pt(15.0), t.text, &title);
            let x = r.x + gap * 2 + title_w + gap * 2;
            ui.text_in(Rect::new(x, r.y, (r.right() - gap * 2 - x).max(0), r.h), Face::Sans, t.pt(13.0), t.dim, &host);
        }
        // The panel's one button, in a row under the list it acts on: forgetting the history is a thing a person can
        // decide to do, and the way to say so is a control rather than a key to remember. An empty store - which said
        // so in the line above and returned - has nothing for it to do, and the strip keeps its one row.
        if !self.history.is_empty() {
            let rows = self.history.len().clamp(1, HISTORY_ROWS) as i32;
            let r = Rect::new(strip.x, strip.y + gap / 2 + rows * row_h, strip.w, row_h);
            let w = ui.measure(Face::Sans, t.pt(13.0), CLEAR_HISTORY) + gap * 2;
            let button = Rect::new(r.right() - gap - w, r.y + gap / 2, w, (r.h - gap).max(1));
            if ui.button_at(button, "clear history", CLEAR_HISTORY) {
                self.clear_history(ui);
            }
        }
    }

    /// The history, forgotten: the engine empties its store and rewrites its file, and the panel says what an empty
    /// store says. The bookmarks are not history and stay where they are; the bar's stretch reports it (`Cmd`).
    fn clear_history(&mut self, ui: &mut Ui) {
        self.send(Cmd::ClearHistory);
        self.history.clear();
        self.history_sel = 0;
        self.history_ready = true;
        self.note("History cleared".to_owned());
        ui.repaint();
    }

    fn send(&self, cmd: Cmd) {
        if let Some(engine) = &self.engine {
            engine.send(cmd);
        }
    }

    /// Cut, copy or paste on the page's focused field, asked of the engine as an editing command and not as a key:
    /// the route an Edit menu, the ⋯ button or a context-menu item takes. `shortcuts` never tables a clipboard
    /// chord, so on Linux the keystroke itself stays the page's own; on a Mac `page_input` brings it here, where
    /// the folded Cmd leaves the page no chord its own delegate knows.
    fn edit(&mut self, action: EditAction) {
        self.send(Cmd::Edit(action));
    }

    /// Enter on the typed text: what `classify` makes of it, loaded as a typed address.
    fn go(&mut self, typed: &str) {
        if let Some(go) = address::go_for(typed, &self.omni.engines) {
            self.open(go);
        } else if let Some(why) = address::refusal_for(typed, &self.omni.engines) {
            // Nothing to act on (no engine to search with, or text the bar never opens): nothing is loaded or sent.
            self.refuse(why);
        }
    }

    /// Shift-Return on the typed text: the same refusals as Return, an address opened as Return opens it, and a search sent
    /// verbatim to the second engine (when there is none this is [`Browser::go`]).
    fn go_shift(&mut self, typed: &str) {
        if let Some(go) = address::go_shift_for(typed, &self.omni.engines) {
            self.open(go);
        } else if let Some(why) = address::refusal_shift_for(typed, &self.omni.engines) {
            self.refuse(why);
        }
    }

    /// Load `go` as an address from the bar and close the dropdown.
    fn open(&mut self, go: Go) {
        self.omni.close();
        self.address.set(address::field_text(go.url.as_str()));
        self.send(go.command());
    }

    /// The address the shown tab is at: before the engine has named any tab it is the one the window was opened on.
    fn shown_url(&self) -> &str {
        self.tabs.iter().find(|t| t.id == self.active).map_or(self.first.as_str(), |t| t.url.as_str())
    }

    /// Whether the shown page is the start page. The field is empty there and the row's mark is the search glass: the
    /// page has no address to report, which is not the same as an unsafe one (`Mark::of`, `glass::field_icon`).
    fn at_home(&self) -> bool {
        self.shown_url() == address::HOME_URL
    }

    /// The address the shown tab is at, as the field shows it when nothing is being typed.
    fn page_address(&self) -> String {
        address::field_text(self.shown_url()).to_owned()
    }

    /// Up, Down and Esc while the dropdown is open and the field has the keyboard (they move over the rows, or revert
    /// and close); and what the last key was, for the completion.
    fn omnibox_keys(&mut self, ui: &mut Ui) {
        if !ui.is_focused(FIELD) {
            return;
        }
        let Some(Input::Key(press)) = ui.input() else { return };
        self.deleting = matches!(press.code, keys::KEY_BACKSPACE | keys::KEY_DELETE);
        let key = match press.code {
            keys::KEY_DOWN => OmniKey::Down,
            keys::KEY_UP => OmniKey::Up,
            keys::KEY_ESC => OmniKey::Escape,
            _ => return,
        };
        if press.mods.ctrl || press.mods.alt || press.mods.meta {
            return;
        }
        let Some(dropdown) = &mut self.omni.dropdown else { return };
        ui.take_input();
        match dropdown.key(key) {
            Step::Text(text) => self.address.set(&text),
            Step::Revert => {
                self.omni.close();
                let url = self.page_address();
                self.address.set(&url);
            },
        }
    }

    /// A press on a row of the dropdown opens it; its release is not the page's either.
    fn omnibox_click(&mut self, ui: &mut Ui) {
        let (Some(at), Some(Input::Down(x, y))) = (self.omni_at, ui.input()) else { return };
        if !at.contains(x, y) {
            return;
        }
        ui.take_input();
        self.swallow_up = true;
        let row = ((y - at.y) / ui.px(OMNI_ROW_PX).max(1)) as usize;
        if let Some(go) = self.omni.dropdown.as_ref().and_then(|d| d.pick(row)) {
            self.open(go);
            ui.focus(PAGE);
        }
    }

    /// A press on the update card is the card's. It is taken here, before the page is asked for anything, because the
    /// toolkit gives an input to the first area that claims the pixels under it and the page claims all of them; the
    /// release goes with the press, since a page that never saw the press must not see the end of it either. Outside
    /// the two marks the card swallows and does nothing: it is a card, and not a sheet over the page.
    fn update_click(&mut self, ui: &mut Ui) {
        let (Some(card), Some(Input::Down(x, y))) = (self.update_at, ui.input()) else { return };
        if !card.contains(x, y) {
            return;
        }
        ui.take_input();
        self.swallow_up = true;
        let (pill, cross) = update_parts(&ui.theme(), card);
        if cross.contains(x, y) {
            self.update_banner = None;
        } else if pill.contains(x, y) {
            let url = self.update_banner.as_ref().map(|banner| banner.url.clone());
            self.update_banner = None;
            if let Some(url) = url {
                self.open_release(&url);
            }
        }
        ui.repaint();
    }

    /// The release page in a tab of its own. The address is the engine's, kept by it only because it begins where
    /// this browser's releases begin; the limit and the saying of it are the window's own, the same as the + button's.
    fn open_release(&mut self, url: &str) {
        let Ok(at) = Url::parse(url) else {
            self.note("That update address cannot be opened".to_owned());
            return;
        };
        if self.tabs.len() >= MAX_TABS {
            self.note(format!("No new tab: {MAX_TABS} are open, close one first"));
            return;
        }
        self.omni.close();
        self.send(Cmd::NewTab(Some(at)));
    }

    /// The card: a panel at the page's top-right corner, under the bar. Its face is the `#16161b` the start and
    /// settings pages paint, so a card over a page that has not arrived meets it without a jump, and its words are
    /// the `#f2f2f7` of the day ground. One colour is strong on it, and it is the periwinkle of the pill.
    fn draw_update(&self, ui: &mut Ui) {
        let (Some(card), Some(banner)) = (self.update_at, self.update_banner.as_ref()) else { return };
        let t = ui.theme();
        let (pill, cross) = update_parts(&t, card);
        let (pad, px) = (ui.px(14.0), t.pt(15.0));
        let ring = mix(UPDATE_FACE, t.accent, 0.45);
        // The border is a second rounded fill 2 px larger than the face, painted first: `Ui` fills and no path.
        ui.fill_round(Rect::new(card.x - 2, card.y - 2, card.w + 4, card.h + 4), ui.px(14.0), ring);
        ui.fill_round(card, ui.px(12.0), UPDATE_FACE);
        let title = format!("Update available \u{2014} v{}", banner.version);
        let line = ui.line_height(Face::Sans, px);
        let text = Rect::new(card.x + pad, card.y + pad, (cross.x - card.x - pad * 2).max(0), line);
        ui.text_in(text, Face::Bold, px, UPDATE_INK, &title);
        // The pill is a `hit` and not a `button_at`: the press was taken above, so this reads the pointer for the
        // warmer face alone. Its ink is the card's, the way the start page's search button is made.
        let h = ui.hit(("update release", 0usize), pill);
        let accent = if h.pressed {
            mix(t.accent, Rgb::hex(0x000000), 0.22)
        } else if h.hovered {
            mix(t.accent, Rgb::hex(0xffffff), 0.12)
        } else {
            t.accent
        };
        ui.fill_round(pill, pill.h / 2, accent);
        let w = ui.measure(Face::Sans, px, UPDATE_ACTION);
        let label = Rect::new(pill.x + (pill.w - w).max(0) / 2, pill.y, w, pill.h);
        ui.text_in(label, Face::Sans, px, UPDATE_FACE, UPDATE_ACTION);
        let close = ui.hit(("update dismiss", 0usize), cross);
        let w = ui.measure(Face::Sans, px, CROSS);
        let mark = Rect::new(cross.x + (cross.w - w).max(0) / 2, cross.y, w, cross.h);
        ui.text_in(mark, Face::Sans, t.pt(17.0), if close.hovered { UPDATE_INK } else { t.dim }, CROSS);
    }

    /// The tail of the first row's address, selected after the typed text, once the history has answered. Only while the
    /// field still holds exactly what was typed, with the caret at its end.
    fn complete_inline(&mut self) {
        let Some(dropdown) = &self.omni.dropdown else { return };
        let Some(tail) = dropdown.completion() else { return };
        let at_end = self.address.cursor == self.address.text.len() && self.address.anchor == self.address.cursor;
        if !self.typing || !at_end || self.address.text != dropdown.typed() {
            return;
        }
        let typed_len = self.address.text.len();
        self.address.text.push_str(tail);
        self.address.anchor = typed_len;
        self.address.cursor = self.address.text.len();
    }

    /// What the glass row is drawn from: everything of the browser's that the frame shows, read out of it. The hint of an
    /// empty field comes from the engines the omnibox holds ([`address::placeholder_for`], the same call the classic field
    /// makes), so the glass says what the bar can really do. A function of its own so a test can read the frame's inputs
    /// without a window.
    fn glass_state(&self) -> glass::State {
        let shake = self.shake_at(Instant::now());
        glass::State {
            tabs: self.tabs.clone(),
            active: self.active,
            address: self.address.text.clone(),
            domain: self.field_domain().map(str::to_owned),
            typing: self.typing,
            home: self.at_home(),
            cursor: self.address.cursor,
            anchor: self.address.anchor,
            placeholder: address::placeholder_for(&self.omni.engines).to_owned(),
            loading: self.loading,
            close_hover: self.tab_close_hover,
            zoom: (self.zoom != lucinanet_zoom::DEFAULT).then(|| lucinanet_zoom::label(self.zoom)),
            bookmarked: self.bookmarked,
            note: self.note.as_ref().filter(|(_, at)| at.elapsed() < NOTE_FOR).map(|(n, _)| n.clone()),
            shake: shake.0,
            flash: shake.1,
            incognito: self.incognito,
            history_open: self.history_open,
            vpn_on: self.vpn_on,
            fill: self.passwords.shown(&self.page_url),
            chat_open: self.chat_open,
            adblock_on: self.adblock_on,
            adblock_paused: self.adblock_paused,
            adblock_blocked: self.adblock_blocked,
        }
    }

    /// The glass row over `band`: the page's top rows are the backdrop, the pixels go over what the toolkit drew there.
    fn draw_glass(&mut self, ui: &mut Ui, l: &BarLayout, band: Rect) {
        let k = ui.theme().k;
        let (bw, bh) = glass::band_px(l);
        let state = self.glass_state();
        let Some(g) = self.glass.as_mut() else { return };
        {
            let page = self.page.lock().unwrap();
            g.backdrop.sample(&page.px, page.w as usize, page.h as usize, bw, bh, k);
        }
        let frame = g.frame(&state, l);
        ui.pixels(band, frame.w as usize, frame.px);
        if let Some(d) = g.wake_after() {
            ui.wake_after(d);
        }
    }

    /// The dropdown, over the page and under the bar's field. Basic drawing with the toolkit's own parts.
    fn omnibox_draw(&self, ui: &mut Ui) {
        let (Some(dropdown), Some(at)) = (&self.omni.dropdown, self.omni_at) else { return };
        let mut t = ui.theme();
        // Under the glass bar the list takes the bar's tint and ink, so it does not clash (a plain list; glass is the next slice).
        if let Some(g) = &self.glass {
            let c = glass::dropdown_colours(&g.look);
            (t.panel, t.text, t.dim, t.selection, t.accent) = (Rgb(c[0]), Rgb(c[1]), Rgb(c[2]), Rgb(c[3]), Rgb(c[4]));
        }
        let (px, pad, row_h) = (t.pt(15.0), ui.px(10.0), ui.px(OMNI_ROW_PX));
        ui.fill(Rect::new(at.x - 1, at.y - 1, at.w + 2, at.h + 2), t.accent);
        ui.fill(at, t.panel);
        ui.within(at, |ui| {
            for (i, row) in dropdown.rows().iter().enumerate() {
                let r = Rect::new(at.x, at.y + i as i32 * row_h, at.w, row_h);
                if i == dropdown.selected() {
                    ui.fill(r, t.selection);
                }
                // A page shows its title and, dim at the right, its address; the rest are one line.
                let page = matches!(row.kind, Kind::History | Kind::Bookmark) && !row.title.is_empty();
                let main = if row.title.is_empty() { &row.text } else { &row.title };
                let left = if page { r.w * 3 / 5 } else { r.w };
                ui.text_in(Rect::new(r.x + pad, r.y, (left - pad * 2).max(0), r.h), Face::Sans, px, t.text, main);
                if page {
                    let x = r.x + left;
                    ui.text_in(Rect::new(x, r.y, (r.right() - x - pad).max(0), r.h), Face::Sans, t.pt(13.0), t.dim, &row.text);
                }
            }
        });
    }

    fn inside(&self, x: i32, y: i32) -> (f32, f32) {
        (
            (x - self.page_rect.x) as f32,
            (y - self.page_rect.y) as f32,
        )
    }

    /// The button the page is owed, and the point to hand it at: the one place that decides, press and release
    /// both. `down` says which of the two the event is, `on_strip` that a panel row covers the point.
    ///
    /// A press is the page's when it lands on the page and not on a panel over it, and [`Browser::page_press`] is
    /// the memory of it. A release is the page's wherever the pointer has got to by then — into the bar, onto a
    /// panel, off the window's edge — because an engine handed a press and never a release holds that button down,
    /// and every click after it arrives as a drag: B8's dead slider. A release with no press of the page's behind
    /// it is nobody's, since a drag that started in the chrome can well end over the page.
    ///
    /// The release is brought to the page's edge rather than handed over as it came: an engine hit-tests the point
    /// it is given, and outside its viewport there is no page under the point to take the release — Servo's paint
    /// hit test drops it, and the slider stays held. The press needs no such care; it is already inside.
    fn page_button(&mut self, down: bool, x: i32, y: i32, on_strip: bool) -> Option<(f32, f32)> {
        let r = self.page_rect;
        if down {
            if on_strip || !r.contains(x, y) {
                return None;
            }
            self.page_press = true;
            return Some(self.inside(x, y));
        }
        if !std::mem::take(&mut self.page_press) {
            return None;
        }
        let (cx, cy) = (x.clamp(r.x, (r.right() - 1).max(r.x)), y.clamp(r.y, (r.bottom() - 1).max(r.y)));
        Some(self.inside(cx, cy))
    }

    fn script(&mut self, line: &str) {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        match word {
            "load" => self.go(rest),
            "back" => self.send(Cmd::Back),
            "forward" => self.send(Cmd::Forward),
            "reload" => self.send(Cmd::Reload),
            "wheel" => {
                let notches: f64 = rest.parse().unwrap_or(-1.0);
                self.send(Cmd::Wheel {
                    dx: 0.0,
                    dy: notches * NOTCH * self.scale as f64,
                    x: 200.0,
                    y_at: 200.0,
                });
            },
            "click" => {
                if let Some((x, y)) = rest.split_once(' ') {
                    let (x, y) = (x.parse().unwrap_or(0.0), y.parse().unwrap_or(0.0));
                    self.send(Cmd::Move(x, y));
                    self.send(Cmd::Button { down: true, x, y });
                    self.send(Cmd::Button { down: false, x, y });
                }
            },
            "type" => {
                for c in rest.chars() {
                    self.send(Cmd::Key {
                        key: Key::Character(c.to_string()),
                        modifiers: Modifiers::empty(),
                    });
                }
            },
            "key" => {
                if let Some(key) = named(rest) {
                    self.send(Cmd::Key {
                        key,
                        modifiers: Modifiers::empty(),
                    });
                }
            },
            // `newtab [address]`, `tab <n>` (the n-th in the strip, from 1), `closetab` (the shown one).
            "newtab" => match to_url(rest) {
                Some(url) => {
                    self.address.set(address::field_text(url.as_str()));
                    self.send(Cmd::NewTab(Some(url)));
                },
                None => self.new_tab(),
            },
            "tab" => {
                let n: usize = rest.trim().parse().unwrap_or(0);
                if let Some(id) = n.checked_sub(1).and_then(|i| self.tabs.get(i)).map(|t| t.id) {
                    self.select_tab(id);
                }
            },
            "closetab" => self.send(Cmd::CloseTab(self.active)),
            // `dialog ok`, `dialog cancel`, `dialog text <s>`: what the person would do with the dialog or list
            // the shown tab asks for. `text` fills a prompt's field, or highlights a `<select>`'s option by its
            // label; `ok` then answers with it.
            "dialog" => {
                let (what, text) = rest.split_once(' ').unwrap_or((rest, ""));
                match what {
                    "ok" => self.confirm(),
                    "cancel" => self.answer(Answer::Cancel),
                    "text" => match &mut self.control {
                        Some(Asking { menu: Some(menu), .. }) => menu.highlight_label(text),
                        Some(asking) => asking.text.set(text),
                        None => {},
                    },
                    _ => eprintln!("lucinanet: unknown script line: {line}"),
                }
            },
            _ => eprintln!("lucinanet: unknown script line: {line}"),
        }
    }

    /// The event, if it is the page's. Runs before the bar's widgets; the page goes first in the
    /// focus order, so a new window's keys go to the page.
    fn page_input(&mut self, ui: &mut Ui) {
        let r = self.page_rect;
        let input = ui.input();
        let strip = self.strip;
        let find = self.find_rect;
        let card = self.update_at;
        // The two LN-C169 popups are over the page in the same sense the strips are: what is drawn there is the
        // browser's, so neither a press, a release nor a hover belongs to the page under it.
        let adblock = self.adblock_rect;
        let chat = self.chat_rect;
        let on_strip = |x, y| {
            strip.is_some_and(|strip| strip.contains(x, y))
                || find.is_some_and(|bar| bar.contains(x, y))
                || card.is_some_and(|card| card.contains(x, y))
                || adblock.is_some_and(|r| r.contains(x, y))
                || chat.is_some_and(|r| r.contains(x, y))
        };
        match input {
            // The strip's own buttons take a hover and a press: a row is chrome over the page, and the page has
            // nothing under that pointer. A release is not one of them — see `page_button`.
            Some(Input::Move(x, y)) if on_strip(x, y) => {},
            Some(Input::Key(press)) if ui.is_focused(PAGE) => {
                // paste-trace: the page's turn: what `to_key` made of the chord, and whether it went out.
                let chord = is_paste_chord(press);
                if let Some(action) = page_edit_chord(press, self.page_edit_chords) {
                    if chord {
                        log::info!(
                            target: crate::PASTE_TRACE,
                            "paste-trace: browser page: the chord is the window's own Edit({action:?}), so the page is asked for the clipboard rather than handed the key"
                        );
                    }
                    self.edit(action);
                } else if !press.mods.ctrl
                    && !press.mods.meta
                    && let Some(text) = self.pending_key_text.take()
                {
                    let modifiers = if press.mods.shift { Modifiers::SHIFT } else { Modifiers::empty() };
                    self.send(Cmd::Key { key: Key::Character(text), modifiers });
                } else if let Some((key, modifiers)) = to_key(press) {
                    if chord {
                        log::info!(
                            target: crate::PASTE_TRACE,
                            "paste-trace: browser to_key: Some(({key:?}, {modifiers:?})), sent Cmd::Key to the engine"
                        );
                    }
                    self.send(Cmd::Key { key, modifiers });
                } else if chord {
                    log::info!(
                        target: crate::PASTE_TRACE,
                        "paste-trace: browser to_key: None, the chord died here and never reached the engine"
                    );
                }
                ui.take_input();
            },
            Some(Input::Move(x, y)) if r.contains(x, y) => {
                let (x, y) = self.inside(x, y);
                self.send(Cmd::Move(x, y));
            },
            Some(Input::Down(x, y)) => {
                if let Some((x, y)) = self.page_button(true, x, y, on_strip(x, y)) {
                    self.send(Cmd::Button { down: true, x, y });
                }
            },
            Some(Input::Up(x, y)) => {
                if let Some((x, y)) = self.page_button(false, x, y, on_strip(x, y)) {
                    self.send(Cmd::Button { down: false, x, y });
                }
            },
            Some(Input::Wheel(notches)) => {
                let (x, y) = ui.pointer();
                let (x, y) = self.inside(x, y);
                self.send(Cmd::Wheel {
                    dx: 0.0,
                    dy: notches as f64 * NOTCH * self.scale as f64,
                    x,
                    y_at: y,
                });
                ui.take_input();
            },
            _ => {},
        }
        // Above the strip only, or the page would take the press meant for a strip button.
        let above_strip = strip.map_or(r, |strip| Rect::new(r.x, r.y, r.w, strip.y - r.y));
        ui.focus_area(PAGE, above_strip);
    }

    /// A wheel the window measured in device pixels, given to the page as they came: `dx` and `dy` are the
    /// trackpad's own two axes, unrounded, and `pointer` is the window's pixel the hand is over. True when the
    /// page took them, so the command is what the engine sees and a scroll of two pixels moves it two pixels.
    ///
    /// A false answer is the window's cue to fall back on [`Input::Wheel`] notches, because what the pointer is
    /// over is not the page: while the shown tab asks something the wheel is the dialog's or the `<select>`
    /// list's and its rows move a whole row at a time (`control_input` reads them, and nothing reaches the page
    /// meanwhile), and a pointer outside the page is over the bar, whose wheel has always scrolled the page a
    /// notch at a time.
    pub fn wheel_pixels(&mut self, dx: f64, dy: f64, pointer: (f32, f32)) -> bool {
        let (x, y) = (pointer.0 as i32, pointer.1 as i32);
        if self.control.is_some() || !self.page_rect.contains(x, y) {
            return false;
        }
        let (x, y) = self.inside(x, y);
        self.send(Cmd::Wheel { dx, dy, x, y_at: y });
        true
    }
}

impl App for Browser {
    type Msg = Msg;

    fn message(&mut self, msg: Msg) {
        match msg {
            Msg::News(News::Frame) => {
                if std::mem::take(&mut self.report_frame) {
                    crate::phase("first frame reached the window");
                }
                if let Some((line, sent)) = self.waiting.take() {
                    eprintln!("lucinanet: {line} to frame {} ms", sent.elapsed().as_millis());
                }
            },
            // What a frame's parts cost, for the scroll benchmark (`scrollbench.rs`): a window draws from the
            // page and does not care how the frame was made.
            Msg::News(News::Painted { .. }) => {},
            // What someone is typing stays.
            // Another address is another page: what the find bar took from the last one is no answer for this one.
            Msg::News(News::Url(url)) => {
                if url != self.page_url {
                    self.page_url.clone_from(&url);
                    self.drop_find_text();
                }
                if !self.typing {
                    self.address.set(address::field_text(&url));
                }
            },
            Msg::News(News::Title(title)) => self.title = title,
            Msg::News(News::PageFullscreen(on)) => {
                if on != self.page_fullscreen {
                    self.page_fullscreen = on;
                    self.window_fullscreen = Some(on);
                }
            },
            Msg::News(News::Loading(loading)) => {
                if loading {
                    self.report_frame = true;
                    // A load that starts replaces the page under the bar, the same address or not.
                    self.drop_find_text();
                }
                self.loading = loading;
            },
            Msg::News(News::History { back, forward }) => {
                self.back = back;
                self.forward = forward;
            },
            Msg::News(News::Crashed(reason)) => {
                self.crashed = Some(reason);
                self.drop_find_text();
            },
            Msg::News(News::Dumped) => {},
            Msg::News(News::Tabs { tabs, active }) => {
                if active != self.active {
                    // Another tab's page: its own address, and no crash notice from the last one.
                    self.crashed = None;
                    self.omni.close();
                    // The bar belonged to the other tab's page, and so does the text it holds.
                    self.close_find();
                    if let Some(tab) = tabs.iter().find(|t| t.id == active) {
                        if std::mem::take(&mut self.typing_new_tab) {
                            self.address.clear();
                        } else {
                            self.address.set(address::field_text(&tab.url));
                            self.focus_page = true;
                        }
                    }
                    self.active = active;
                }
                self.tabs = tabs;
            },
            Msg::News(News::Control(control)) => {
                // The same question again (a tab shown anew) keeps what was typed.
                if self.control.as_ref().map(|a| a.control.id()) != control.as_ref().map(Control::id) {
                    self.focus_page |= self.control.is_some() && control.is_none();
                    self.control = control.map(Asking::new);
                }
            },
            Msg::News(News::Note(note)) => self.note(note),
            Msg::News(News::Zoom(percent)) => self.zoom = percent,
            Msg::News(News::Bookmarked(on)) => self.bookmarked = on,
            // what the tunnel is, as the engine says it is. The window has no opinion of its own - a press
            // asks and this answers - so a forward that was already open reads as open, and one that refused to come up
            // reads as the refusal rather than as a tunnel the person switched on.
            Msg::News(News::Vpn { connected, label }) => {
                self.vpn_on = connected;
                self.vpn_label = vpn_label(&label, connected).to_owned();
            },
            // The routes the engine offered, for the panel that asked. No id comes back with them, so the rule is
            // the panel's own: an answer that arrives after it went down is a stale one and is dropped, and the
            // next press asks again. The check mark and the note come from `News::Vpn`, not from here.
            Msg::News(News::VpnPeers(peers)) => {
                if self.vpn_open {
                    self.vpn_peers = peers;
                    self.vpn_ready = true;
                    self.vpn_sel = 0;
                }
            },
            // the vault holds accounts for this page, which is the only thing that puts a Fill key on the
            // row. Usernames are all that comes over: a password stays in the vault and goes from there into the page.
            // An answer for another address is kept and waits, since the key is shown only while it names the page.
            Msg::News(News::PasswordMatch { url, usernames }) => {
                self.passwords = Matches { url, usernames };
            },
            // The session's one check found a newer release. The card asks nothing and blocks nothing: it waits for
            // a press of its pill or of its cross, and a page that loads or changes leaves it where it floats.
            Msg::News(News::UpdateAvailable { version, url }) => {
                self.update_banner = Some(UpdateBanner { version, url });
            },
            // the blocker's own report, which is the whole of what the shield says and the popup shows. The
            // window keeps no state of its own about it, so a press is an ask and this is the answer.
            Msg::News(News::AdblockState { enabled, site_paused, blocked_count, host }) => {
                self.adblock_on = enabled;
                self.adblock_paused = site_paused;
                self.adblock_blocked = blocked_count;
                self.adblock_host = host;
            },
            // Lucina's answer. Any other id answers a question this popup has moved on from, and is dropped
            // rather than misfiled: a reply put under the wrong question is worse than a reply that never came.
            Msg::News(News::ChatReply { id, text, action_note, error }) => {
                if id == self.chat_ask {
                    self.chat_pending = false;
                    self.chat_messages.push(ChatEntry { user: false, text, action_note, error });
                }
            },
            // The page's text, for the bar that asked. An answer to any other request is an old one, and so is one that comes
            // when no bar is up: dropped here, never kept for later.
            Msg::News(News::PageText { id, blocks, partial }) => {
                if self.find_open && self.find_pending && id == self.find_ask {
                    self.find_blocks = blocks;
                    self.find_partial = partial;
                    self.find_pending = false;
                    self.find_ready = true;
                    self.find_search();
                }
            },
            Msg::News(News::BookmarkList { id, entries }) => {
                if self.bookmarks_open && id == self.bookmarks_ask {
                    self.bookmarks = entries;
                    self.bookmarks_ready = true;
                    self.bookmarks_sel = 0;
                }
            },
            Msg::News(News::HistoryList { id, entries }) => {
                if self.history_open && id == self.history_ask {
                    self.history = entries;
                    self.history_ready = true;
                    self.history_sel = 0;
                }
            },
            Msg::News(News::BookmarkHits { id, entries }) => {
                self.omni.bookmarks_answered(id, entries, now_us());
                self.complete_inline();
            },
            Msg::News(News::HistoryHits { id, entries }) => {
                self.omni.answered(id, entries, now_us());
                self.complete_inline();
            },
            Msg::News(News::Download {
                id,
                name,
                received,
                total,
                state,
            }) => self.download_news(id, name, received, total, state),
            // The frame this message comes with is already the window's new one, and `view` reads the page's
            // rectangle out of it; there is nothing to remember here.
            Msg::Resize => {},
            Msg::Occluded(occluded) => self.send(Cmd::SetOccluded(occluded)),
            Msg::Script(line) => {
                self.waiting = Some((line.clone(), std::time::Instant::now()));
                self.script(&line);
            },
        }
    }

    fn view(&mut self, ui: &mut Ui) {
        let t = ui.theme();
        let l = self.row_layout(ui);
        // One row, in both chromes, and the engine is told exactly its height: criterion 7 of `one-bar.md`.
        // Element fullscreen: the page is the whole window and Esc is the way out, as in every browser.
        let full = self.page_fullscreen;
        if full && matches!(ui.input(), Some(Input::Key(press)) if press.code == keys::KEY_ESC) {
            ui.take_input();
            self.send(Cmd::ExitFullscreen);
        }
        let band = ui.cut_top(if full { 0 } else { l.band_h.round() as i32 });
        self.layout = l.clone();
        self.page_rect = ui.area();
        self.scale = t.k;
        if std::mem::take(&mut self.focus_page) {
            ui.focus(PAGE);
        }
        self.shortcuts(ui);
        self.omnibox_keys(ui);
        self.omnibox_click(ui);
        if let Some(Input::Up(..)) = ui.input()
            && std::mem::take(&mut self.swallow_up)
        {
            ui.take_input();
        }
        shown_downloads(&mut self.downloads, Instant::now());
        // The strip is over the page while a download runs or has just ended, and for as long as the command has the
        // panel up - one row of the note when there is nothing in it, the rows themselves when there is.
        self.strip = (!self.downloads.is_empty()
            || self.downloads_open
            || self.history_open
            || self.bookmarks_open
            || self.vpn_open)
            .then(|| {
                // The history panel, while it is up, has the strip to itself: its rows or its one line.
                let rows = if self.history_open {
                    self.history.len().clamp(1, HISTORY_ROWS)
                } else if self.bookmarks_open {
                    self.bookmarks.len().clamp(1, HISTORY_ROWS)
                } else if self.vpn_open {
                    // The routes on offer, or the one line that says the tailnet has not answered yet.
                    self.vpn_peers.len().clamp(1, HISTORY_ROWS)
                } else {
                    self.downloads.len().clamp(1, DOWNLOAD_ROWS)
                } as i32;
                let h = rows * ui.px(DOWNLOAD_ROW_PX) + ui.px(8.0);
                // The history panel's list is one row taller than its own rows, for the button under them (`history_panel`):
                // an empty store says so in its single line and has nothing to clear.
                let h = if self.history_open && !self.history.is_empty() { h + ui.px(DOWNLOAD_ROW_PX) } else { h };
                let page = self.page_rect;
                Rect::new(page.x, page.bottom() - h, page.w, h)
            });
        // The find strip is a row along the top of the page while the bar is up: one row in both chromes, over the page.
        self.find_rect = self.find_open.then(|| {
            let page = self.page_rect;
            Rect::new(page.x, page.y, page.w, ui.px(FIND_STRIP_PX))
        });
        // The update card floats at the page's top-right, and its answer is wanted before the page is asked for the
        // same click. It stands down while the page asks something of the person - a card is not a dialog's peer - and
        // hangs below the find strip when that row is up, so the two never share a pixel.
        self.update_at = (self.update_banner.is_some() && self.control.is_none())
            .then(|| update_rect(&t, self.find_rect.unwrap_or(self.page_rect)));
        // the two popups' rectangles, said before anything reads the event: `page_input` is told them as it is
        // told the strips, and `popup_click` answers a press on one of them before the page has the chance.
        self.adblock_rect = self.adblock_open.then(|| self.adblock_plate(ui.theme().k).all);
        self.chat_rect = self.chat_open.then(|| self.chat_plate(ui.theme().k).all);
        self.popup_click(ui, &l);
        // A press that is neither the shield's nor one of the menu's rows is "somewhere else", and a menu goes down at
        // that. The shield is read back out of the layout rather than waved through: its own press is the other way out,
        // and taking the panel down here would leave the very same click to put it back up.
        if self.vpn_open
            && let Some(Input::Down(x, y)) = ui.input()
        {
            let shield = self.vpn_icon(&l).filter(|r| icon_shown(*r));
            let on_menu = self.strip.is_some_and(|strip| strip.contains(x, y));
            if !on_menu && !shield.is_some_and(|s| s.contains(x, y)) {
                self.vpn_open = false;
                ui.repaint();
            }
        }
        // The card's own press, taken before the page is offered the pixels under it and before the keys go anywhere.
        self.update_click(ui);
        if self.control.is_none() {
            self.history_keys(ui);
            self.bookmarks_keys(ui);
            self.vpn_keys(ui);
            self.find_keys(ui);
        }
        if self.control.is_some() {
            self.control_input(ui);
        } else {
            self.page_input(ui);
        }
        // Whether the field has the keys: the row is laid out for it (`editing` in `row_layout`) and the classic field
        // either lets the toolkit draw (editing) or shows its host centred (not). The glass paints the row over the
        // band at the end of the pass either way.
        let editing = ui.is_focused(FIELD);
        let field = if full { Rect::new(0, 0, 0, 0) } else { self.bar(ui, &l, band) };
        let box_rect = if editing || self.chrome.mode == Mode::Glass { field } else { Rect::new(field.x, field.y, 0, 0) };
        // The hint follows the engines the omnibox holds: read again every pass, so an engine that appears or goes is
        // said by the next frame rather than frozen at the window's start. The glass takes the same string from the
        // engines in `glass_state`, so neither chrome can show a hint the other does not.
        let hint = address::placeholder_for(&self.omni.engines).to_owned();
        self.address.placeholder = hint;
        // The field takes the key (and its modifiers with it), so Shift is read before it does.
        let shifted = shift_return(ui.input());
        // paste-trace: does the chord reach the address field, and does the toolkit's editor take it?
        // The field pastes on `ctrl` (`lucina-app`'s `text_field_at`), which on a Mac is what Cmd became in
        // `desktop.rs`, so a chord that gets here is the bar's own and never the page's.
        let chord_for_field = matches!(ui.input(), Some(Input::Key(press)) if is_paste_chord(press));
        let mut text_injected = false;
        if editing
            && let Some(Input::Key(press)) = ui.input()
            && !press.mods.ctrl
            && !press.mods.meta
            && let Some(text) = self.pending_key_text.take()
        {
            self.address.insert(&text);
            ui.take_input();
            self.deleting = false;
            text_injected = true;
        }
        let mut typed = ui.text_field_at(box_rect, FIELD, &mut self.address);
        typed.changed |= text_injected;
        if chord_for_field {
            log::info!(
                target: crate::PASTE_TRACE,
                "paste-trace: browser address field: field_has_focus={editing}, took_the_chord={}, changed={}",
                ui.input().is_none(),
                typed.changed,
            );
        }
        if typed.changed {
            let text = self.address.text.clone();
            let at_end = self.address.cursor == text.len() && self.address.anchor == self.address.cursor;
            if let Some(query) = self.omni.typed(&text, self.deleting, at_end, now_us()) {
                self.send(query);
            }
        }
        if typed.submitted && shifted {
            // Shift-Return: the text as typed (no row the arrows moved to, no inline completion) to the second engine.
            let text = self.omni.literal(&self.address.text).to_owned();
            self.go_shift(&text);
            ui.focus(PAGE);
        } else if typed.submitted {
            // A row the arrows moved to is what Enter opens; on the first row it is the field's text.
            match self.omni.dropdown.as_ref().and_then(Dropdown::chosen) {
                Some(go) => self.open(go),
                None => {
                    let text = self.address.text.clone();
                    // A completion left in place opens the origin as stored; any other text is what Enter classifies.
                    match self.omni.completed_go(&text, now_us()) {
                        Some(go) => self.open(go),
                        None => self.go(&text),
                    }
                },
            }
            ui.focus(PAGE);
        }
        self.typing = ui.is_focused(FIELD);
        if !self.typing {
            self.omni.close();
        }
        if self.chrome.mode == Mode::Classic && !full {
            self.draw_classic_field(ui, &l, self.typing);
        }
        // The list hangs from the field's bottom edge, the capsule's width, at most eight rows (`one-bar.md`),
        // and the row is never drawn over: the band is above it.
        let rows = self.omni.dropdown.as_ref().map_or(0, |d| d.rows().len().min(chrome::DROPDOWN_ROWS) as i32);
        let drop = l.field_capsule().map_or(field, |cap| rect(&cap));
        self.omni_at = (rows > 0).then(|| Rect::new(drop.x, drop.bottom(), drop.w, rows * ui.px(OMNI_ROW_PX)));

        // The viewport, told again whenever the window moves it: `Starting` is said once, at the engine's
        // birth, and nothing else ever says it. So a window dragged wider kept a page laid out for the old
        // one - short of the frame it grew into, cut off by a frame that shrank - and Fullscreen, which is
        // the whole screen at once, showed a corner of the page. Compared, so a pass that left the row and
        // the page where they were costs the engine a relayout it does not need.
        let viewport = (self.page_rect.w.max(0) as u32, self.page_rect.h.max(0) as u32);
        if viewport != self.engine_size {
            self.engine_size = viewport;
            // Nothing to tell an engine there is not yet: its own `Starting` below is the same numbers.
            if self.engine.is_some() {
                self.send(Cmd::Resize { width: viewport.0, height: viewport.1 });
            }
        }

        // The page takes the rest of the screen, at the toolkit's scale.
        if self.engine.is_none() {
            let tell = self.tell.clone();
            self.engine = Some((self.start)(Starting {
                width: viewport.0,
                height: viewport.1,
                scale: t.k,
                first: self.first.clone(),
                page: self.page.clone(),
                incognito: self.incognito,
                news: Box::new(move |news| tell(news)),
            }));
            // The logins `--import-passwords` named, asked of the engine that has just been started.
            // Taken, not read again: one file is imported once per session, whatever the rest of this pass does.
            if let Some(path) = self.import_logins.take() {
                self.send(Cmd::ImportPasswordsCsv(path));
            }
        }
        {
            let page = self.page.lock().unwrap();
            if page.w > 0 {
                ui.pixels(self.page_rect, page.w as usize, &page.px);
            }
        }
        if self.chrome.mode == Mode::Glass && ui.painting() && !full {
            self.draw_glass(ui, &l, band);
        }
        if let Some(reason) = &self.crashed {
            ui.within(self.page_rect, |ui| {
                ui.heading("This page crashed");
                ui.paragraph(reason);
            });
        }
        self.downloads_strip(ui);
        self.find_strip(ui);
        self.draw_update(ui);
        self.adblock_popup(ui);
        self.chat_popup(ui);
        self.draw_control(ui);
        self.omnibox_draw(ui);
        // paste-trace: still there at the end of the pass, so nothing in the window or the toolkit claimed
        // it and the event is dropped when the pass ends. What the page had at that moment is the answer.
        if let Some(Input::Key(press)) = ui.input()
            && is_paste_chord(press)
        {
            log::info!(
                target: crate::PASTE_TRACE,
                "paste-trace: browser nothing took the chord: page_has_focus={} field_has_focus={} find_has_focus={} dialog={}",
                ui.is_focused(PAGE),
                ui.is_focused(FIELD),
                ui.is_focused(FIND),
                self.control.is_some(),
            );
        }
        self.pending_key_text = None;
    }
}

impl Asking {
    fn new(control: Control) -> Asking {
        let mut text = TextEdit::new();
        if let Control::Dialog { kind: DialogKind::Prompt(value), .. } = &control {
            text.set(value);
        }
        let menu = match &control {
            Control::Select { items, selected, at, .. } => Some(Menu::new(items.clone(), selected, *at)),
            Control::Dialog { .. } => None,
        };
        Asking {
            control,
            text,
            menu,
            fresh: true,
        }
    }
}

/// What a key does to a simple dialog: `Some(true)` is OK, `Some(false)` Cancel.
pub fn dialog_key(code: u16) -> Option<bool> {
    match code {
        keys::KEY_ENTER | keys::KEY_KPENTER => Some(true),
        keys::KEY_ESC => Some(false),
        _ => None,
    }
}

/// The most rows a `<select>`'s list shows at once; it scrolls for the rest.
const MENU_ROWS: usize = 12;

/// A `<select>`'s list: its rows, the highlighted one, and the first row in view.
pub struct Menu {
    items: Vec<SelectItem>,
    selected: Vec<usize>,
    highlight: Option<usize>,
    top: usize,
    /// The element, in the page's pixels.
    at: (i32, i32, i32, i32),
    /// Where the list is on the screen, and its row height, from the last draw.
    rect: Rect,
    row: i32,
}

impl Menu {
    pub fn new(items: Vec<SelectItem>, selected: &[usize], at: (i32, i32, i32, i32)) -> Menu {
        let current = items
            .iter()
            .position(|item| matches!(item, SelectItem::Option { id, .. } if selected.contains(id)));
        let mut menu = Menu {
            highlight: None,
            items,
            selected: selected.to_vec(),
            top: 0,
            at,
            rect: Rect::new(0, 0, 0, 0),
            row: 1,
        };
        menu.highlight = current.or_else(|| menu.next_choosable(0, 1));
        menu.keep_in_view();
        menu
    }

    fn choosable(&self, i: usize) -> bool {
        matches!(self.items.get(i), Some(SelectItem::Option { disabled: false, .. }))
    }

    /// The first choosable row from `from` going `dir` (1 or -1), `from` included.
    fn next_choosable(&self, from: usize, dir: i32) -> Option<usize> {
        let mut i = from as i64;
        while i >= 0 && (i as usize) < self.items.len() {
            if self.choosable(i as usize) {
                return Some(i as usize);
            }
            i += dir as i64;
        }
        None
    }

    /// Moves the highlight `by` rows, landing on a choosable one; stays put if there is none that way.
    fn step(&mut self, by: i32) {
        let dir = by.signum();
        let Some(at) = self.highlight else {
            self.highlight = self.next_choosable(0, 1);
            return;
        };
        let target = (at as i64 + by as i64).clamp(0, self.items.len() as i64 - 1) as usize;
        self.highlight = self
            .next_choosable(target, dir)
            .or_else(|| self.next_choosable(target, -dir))
            .or(Some(at));
        self.keep_in_view();
    }

    fn keep_in_view(&mut self) {
        if let Some(h) = self.highlight {
            if h < self.top {
                self.top = h;
            } else if h >= self.top + MENU_ROWS {
                self.top = h + 1 - MENU_ROWS;
            }
        }
    }

    /// What a key does: `Some` answers the page, `None` only moved the highlight (or did nothing).
    pub fn key(&mut self, code: u16) -> Option<Answer> {
        match code {
            keys::KEY_ENTER | keys::KEY_KPENTER | keys::KEY_SPACE => {
                return Some(self.chosen().map_or(Answer::Cancel, Answer::Chose));
            },
            keys::KEY_ESC => return Some(Answer::Cancel),
            keys::KEY_DOWN => self.step(1),
            keys::KEY_UP => self.step(-1),
            keys::KEY_PAGEDOWN => self.step(MENU_ROWS as i32),
            keys::KEY_PAGEUP => self.step(-(MENU_ROWS as i32)),
            keys::KEY_HOME => {
                self.highlight = self.next_choosable(0, 1).or(self.highlight);
                self.keep_in_view();
            },
            keys::KEY_END => {
                self.highlight = self.next_choosable(self.items.len().saturating_sub(1), -1).or(self.highlight);
                self.keep_in_view();
            },
            _ => {},
        }
        None
    }

    /// Highlights the first choosable option with this label.
    fn highlight_label(&mut self, label: &str) {
        let found = (0..self.items.len())
            .find(|&i| self.choosable(i) && matches!(&self.items[i], SelectItem::Option { label: l, .. } if l == label));
        if found.is_some() {
            self.highlight = found;
            self.keep_in_view();
        }
    }

    /// The option id of the highlighted row.
    pub fn chosen(&self) -> Option<usize> {
        match self.items.get(self.highlight?) {
            Some(SelectItem::Option { id, disabled: false, .. }) => Some(*id),
            _ => None,
        }
    }

    pub fn scroll(&mut self, rows: i32) {
        let most = self.items.len().saturating_sub(MENU_ROWS) as i64;
        self.top = (self.top as i64 + rows as i64).clamp(0, most) as usize;
    }

    fn row_at(&self, y: i32) -> Option<usize> {
        if y < self.rect.y || self.row <= 0 {
            return None;
        }
        let i = self.top + ((y - self.rect.y) / self.row) as usize;
        (i < self.items.len()).then_some(i)
    }

    /// Highlights the choosable row under the pointer; true if that changed it.
    fn hover(&mut self, y: i32) -> bool {
        match self.row_at(y) {
            Some(i) if self.choosable(i) && self.highlight != Some(i) => {
                self.highlight = Some(i);
                true
            },
            _ => false,
        }
    }

    /// The option id under the pointer, if that row can be chosen.
    fn at(&self, y: i32) -> Option<usize> {
        let i = self.row_at(y)?;
        match &self.items[i] {
            SelectItem::Option { id, disabled: false, .. } => Some(*id),
            _ => None,
        }
    }

    /// Under the element, or over it when there is no room below; inside the page either way.
    fn place(&mut self, ui: &Ui, page: Rect) {
        self.row = ui.px(28.0);
        let rows = self.items.len().clamp(1, MENU_ROWS) as i32;
        let h = (self.row * rows).min(page.h);
        let w = self.at.2.max(ui.px(160.0)).min(page.w);
        let x = (page.x + self.at.0).clamp(page.x, page.right() - w);
        let below = page.y + self.at.1 + self.at.3;
        let y = if below + h <= page.bottom() {
            below
        } else {
            (page.y + self.at.1 - h).max(page.y)
        };
        self.rect = Rect::new(x, y, w, h);
    }

    fn draw(&self, ui: &mut Ui) {
        let t = ui.theme();
        let px = t.pt(15.0);
        let r = self.rect;
        ui.fill(Rect::new(r.x - 1, r.y - 1, r.w + 2, r.h + 2), t.accent);
        ui.fill(r, t.panel);
        let pad = ui.px(10.0);
        ui.within(r, |ui| {
            for (n, item) in self.items.iter().enumerate().skip(self.top).take(MENU_ROWS) {
                let row = Rect::new(r.x, r.y + (n - self.top) as i32 * self.row, r.w, self.row);
                if self.highlight == Some(n) {
                    ui.fill(row, t.selection);
                }
                match item {
                    SelectItem::Group(label) => {
                        let text = Rect::new(row.x + pad, row.y, row.w - pad * 2, row.h);
                        ui.text_in(text, Face::Bold, px, t.dim, label);
                    },
                    SelectItem::Option { id, label, disabled } => {
                        // The current choice has a tick; options in a group sit under its label.
                        let indent = if self.items[..n].iter().any(|i| matches!(i, SelectItem::Group(_))) {
                            pad * 3
                        } else {
                            pad * 2
                        };
                        if self.selected.contains(id) {
                            ui.text_in(Rect::new(row.x + pad / 2, row.y, indent, row.h), Face::Sans, px, t.accent, "\u{2713}");
                        }
                        let text = Rect::new(row.x + indent, row.y, row.w - indent - pad, row.h);
                        ui.text_in(text, Face::Sans, px, if *disabled { t.dim } else { t.text }, label);
                    },
                }
            }
        });
    }
}

/// A placed part of the row, which `onebar.rs` already gave in physical pixels, as the toolkit's rectangle: edges rounded,
/// so boxes that touch still touch.
fn rect(b: &Placed) -> Rect {
    let (x0, y0) = (b.x.round() as i32, b.y.round() as i32);
    Rect::new(x0, y0, (b.right().round() as i32) - x0, (b.bottom().round() as i32) - y0)
}

/// What the row's Fill key is named to Lucina while the shown page has an account in the vault: one word, since which
/// account it will use is in the note the press leaves behind (`fill_password`).
pub(crate) const FILL: &str = "Fill";

/// The accounts the vault holds for one page, as [`News::PasswordMatch`] brought them. A page with three stored
/// accounts has three passwords and one key, so a press takes the first and turns the list over: the next press asks
/// for the next account, and no row has to grow a control for each of them.
#[derive(Clone, Debug, Default)]
struct Matches {
    url: String,
    usernames: Vec<String>,
}

impl Matches {
    /// Whether there is a key to show: an answer that is for the address on the bar now, and names somebody.
    fn shown(&self, page: &str) -> bool {
        self.url == page && !self.usernames.is_empty()
    }

    /// The account a press now asks for, which is the front of the list, and the list turned over behind it.
    fn take(&mut self) -> Option<String> {
        let first = self.usernames.first()?.clone();
        let mut rest = self.usernames.split_off(1);
        rest.push(first.clone());
        self.usernames = rest;
        Some(first)
    }
}

/// What the VPN shield is named to Lucina: the engine's own word for the route, which is `VPN ON` while it carries the
/// traffic and `VPN` while it does not ([`VPN`], [`VPN_ON`]). A reply that named nothing — or named a device, which the
/// row has no room for even as a word — falls back on which way `connected` says the traffic goes, so the control is
/// never left unnamed now that nothing is written on it ([`draw_icon`]).
pub(crate) fn vpn_label(label: &str, connected: bool) -> &'static str {
    match label {
        VPN => VPN,
        VPN_ON => VPN_ON,
        _ => {
            if connected {
                VPN_ON
            } else {
                VPN
            }
        },
    }
}

/// Which way the Adblock shield is named: the same three readings the glass lights it by, said in words for
/// the tree, the tooltip and any test that asks what the row's third control is.
pub(crate) fn adblock_label(on: bool, paused: bool) -> &'static str {
    if !on {
        ADBLOCK_OFF
    } else if paused {
        ADBLOCK_PAUSED
    } else {
        ADBLOCK
    }
}

/// The row's state controls as the toolkit's rectangles, cut from the right end of the drag stretch: the Fill key,
/// the incognito hat, the Chat bubble and the Adblock shield beside it, the VPN shield, then the history clock next to
/// the star (`onebar::icon_slots` is where they sit,
/// each in a square the star's own width). The hit-test and the classic drawer both come here, so neither can be a
/// pixel off the other. A window with no room gets an empty rectangle, which is drawn as nothing and takes no press.
/// `fill` is whether the page has an account to fill, which is the only thing that puts the first of them on the row.
fn bar_icons(drag: &Placed, scale: f32, fill: bool) -> (Rect, Rect, Rect, Rect, Rect, Rect) {
    let p = icon_slots(drag.x, drag.w, scale, fill);
    // The height of the row's other controls, centred in the band the stretch fills the whole height of.
    let h = (BTN * scale).min(drag.h);
    let y = drag.y + (drag.h - h) / 2.0;
    let at = |s: Slot| {
        let (x0, x1) = (s.x.round() as i32, (s.x + s.w).round() as i32);
        Rect::new(x0, y.round() as i32, (x1 - x0).max(0), h.round() as i32)
    };
    (at(p.fill), at(p.incognito), at(p.chat), at(p.adblock), at(p.vpn), at(p.history))
}

/// Whether one of the row's state controls has a square to sit in. A stretch with no room for it is cut down to
/// nothing by `onebar::icon_slots`, and a control with no box would be a press on nothing, so the same question is
/// asked before the press is taken and before the glyph is drawn. A word had to be measured to know whether it still
/// fitted; a glyph only needs the square it was cut into.
fn icon_shown(r: Rect) -> bool {
    r.w > 0 && r.h > 0
}

/// Which of the row's state controls is being drawn. The same six the glass chrome outlines on its canvas
/// (`glass.rs`'s `state_icon`), named here so the two chromes cannot drift into different sets of controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Glyph {
    /// The key: this page's next account.
    Fill,
    /// The hat and its glasses.
    Incognito,
    /// the bubble, which is the chat popup's way in.
    Chat,
    /// the shield with the slash through it.
    Adblock,
    /// The shield.
    Vpn,
    /// The clock.
    History,
}

/// One of the row's state controls: the star's own plate - plain, brighter under the pointer, darker under the press -
/// with its Lucide icon on it, in the bar's ink while what it names is off and in the accent while it is on. The mask is
/// the same file the glass draws and the same measure ([`crate::lucide`]); the toolkit fills rectangles and no path, so
/// the icon arrives one pixel at a time and each is mixed into the plate behind it. `h` comes from the same [`Ui::hit`]
/// call that takes the press, so the plate that warms is the plate that answers, and `on` is which way the state reads.
fn draw_icon(ui: &mut Ui, r: Rect, glyph: Glyph, h: Hit, on: bool) {
    let t = ui.theme();
    let base = if h.pressed {
        Rgb::hex(0x000000).over(t.panel_hi, 64)
    } else if h.hovered {
        Rgb::hex(0xffffff).over(t.panel_hi, 20)
    } else {
        t.panel_hi
    };
    // The lit plate is the glass's `color::ACCENT_SOFT` by another route: the same accent a quarter of the way in.
    let plate = if on { mix(base, t.accent, 0.28) } else { base };
    ui.fill_round(r, (r.h / 2).max(1), plate);
    let icon = match glyph {
        Glyph::Fill => LucideIcon::KeyRound,
        Glyph::Incognito => LucideIcon::HatGlasses,
        Glyph::Chat => LucideIcon::MessageCircle,
        Glyph::Adblock => LucideIcon::ShieldBan,
        Glyph::Vpn => if on { LucideIcon::ShieldCheck } else { LucideIcon::Shield },
        Glyph::History => LucideIcon::History,
    };
    let ink = if on { t.accent } else { t.text };
    // The glass' measure: 18 dp of the square's 28, which is 9/14 of it at any scale. The bound is the rasterizer's own
    // (`lucide::MAX_SIDE`), taken here too so that a box larger than it centres its mask rather than clipping it.
    let side = (r.w.min(r.h) * 9 / 14).clamp(1, crate::lucide::MAX_SIDE as i32);
    let (x0, y0) = (r.x + (r.w - side) / 2, r.y + (r.h - side) / 2);
    let mut put = move |ix: u32, iy: u32, a: u8| {
        ui.fill(Rect::new(x0 + ix as i32, y0 + iy as i32, 1, 1), ink.over(plate, a));
    };
    crate::lucide::draw_alpha(icon, side as u32, &mut put);
}

/// The bar's ink: its own colour, taken part of the way to black while the session keeps nothing. The tint is the badge
/// that is seen from across the desk, so it covers the whole row, not only the control that names it (`draw_row`,
/// `glass.rs`).
pub(crate) fn bar_ink(bar: Rgb, incognito: bool) -> Rgb {
    if incognito {
        mix(bar, Rgb::hex(0x000000), 0.45)
    } else {
        bar
    }
}

/// What the field's left end shows: `one-bar.md`'s lock or warning while nobody is editing, its search glass while
/// someone is or while the page is the start page. The glass chrome makes the same three-way choice on its own canvas
/// (`glass.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    /// The closed padlock: the address came over a scheme encrypted on the wire.
    Secure,
    /// The warning triangle: it did not.
    NotSecure,
    /// The search glass: the field holds what the person typed, or the page is the start page and the field is empty
    /// over a box meant for searching.
    Search,
}

impl Mark {
    /// The mark for the address the field is showing. `home` is the start page: it has no address to report, and the
    /// empty field over a search box is the glass rather than a warning about a page that never came over a wire.
    fn of(editing: bool, address: &str, home: bool) -> Mark {
        match (editing || home, security_of(address)) {
            (true, _) => Mark::Search,
            (false, Security::Secure) => Mark::Secure,
            (false, Security::NotSecure) => Mark::NotSecure,
        }
    }
}

/// The kit's `color::WARNING`, which the classic theme has no answer to: its `danger` is the red of a refused action, and
/// a page that arrived in the clear is neither. Both chromes mark it in this amber.
const WARN: Rgb = Rgb::hex(0xff9f0a);

/// The update card's face: `#16161b`, the ground `about:home` and `about:settings` paint, so a card over a page
/// that has not arrived meets it without a jump. Its words are `#f2f2f7`, the day ground of `icon.svg`.
const UPDATE_FACE: Rgb = Rgb::hex(0x16161b);
const UPDATE_INK: Rgb = Rgb::hex(0xf2f2f7);
/// What the pill says, and what the cross is: the card's only two answers, in its own corner.
const UPDATE_ACTION: &str = "Update";
const CROSS: &str = "\u{00d7}";

/// Where the card floats: the page's top-right corner, `side` in from both edges and under the bar, which the page
/// rectangle already leaves out. Cut to the page's width when the window is narrower than the card. Measured from the
/// theme and not the `Ui`, so that a test can ask the same question it answers with.
fn update_rect(t: &Theme, page: Rect) -> Rect {
    let side = t.px(12.0);
    let w = t.px(320.0).min((page.w - side * 2).max(0));
    Rect::new(page.right() - w - side, page.y + side, w, t.px(92.0))
}

/// The card's two marks: the pill, at its bottom-left, and the cross's square, at its top-right. Both the hit test
/// and the drawing read them from here, so a press lands on what the eye was shown.
fn update_parts(t: &Theme, card: Rect) -> (Rect, Rect) {
    let (pad, side) = (t.px(14.0), t.px(24.0));
    let cross = Rect::new(card.right() - pad - side, card.y + pad, side, side);
    let pill = Rect::new(card.x + pad, card.bottom() - pad - t.px(32.0), t.px(112.0).min(card.w - pad * 2), t.px(32.0));
    (pill, cross)
}

/// `a` towards `b` by `f` (0 to 1), per channel.
fn mix(a: Rgb, b: Rgb, f: f32) -> Rgb {
    let ch = |shift: u32| {
        let (x, y) = (((a.0 >> shift) & 0xff) as f32, ((b.0 >> shift) & 0xff) as f32);
        ((x + (y - x) * f.clamp(0.0, 1.0)).round() as u32) & 0xff
    };
    Rgb::hex((ch(16) << 16) | (ch(8) << 8) | ch(0))
}

/// The field's left-end mark, in fills: DejaVu has no padlock, no warning and no search glass, and the classic chrome has
/// no canvas to outline one on. `back` is what the mark sits on, so the shackle, the ring and the exclamation read as
/// holes. Measures are in `u`, a twelfth of the box: the mark is the glass chrome's 18-point icon's size, not the 28
/// points of the box it is placed in, and filling the box is what made it read as a blob rather than a lock.
fn field_mark(ui: &mut Ui, r: Rect, mark: Mark, ink: Rgb, back: Rgb) {
    let u = (r.h.min(r.w) / 12).max(2);
    let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
    match mark {
        Mark::Search => {
            // The glass: a 5u ring one u thick, its hole 3u across.
            let (d, hole) = (5 * u, 3 * u);
            ui.fill_round(Rect::new(cx - d / 2, cy - d / 2 - u, d, d), d / 2, ink);
            ui.fill_round(Rect::new(cx - hole / 2, cy - hole / 2 - u, hole, hole), hole / 2, back);
            // The handle steps down the ring's own diagonal, one u per step and overlapping the last by half: starting on
            // the ring's ink rather than beside it is what makes this a magnifier rather than a ring with a dot near it.
            for i in 0..3 {
                ui.fill(Rect::new(cx + 3 * u / 2 + i * u, cy + u / 2 + i * u, u + u / 2, u + u / 2), ink);
            }
        },
        Mark::Secure => {
            // Closed rather than hooked: the shackle is one 4u-wide pill whose bottom reaches the body's top edge, and the
            // hole cut inside it stops at that same edge - so both legs end on the body and the arch opens onto it. The
            // body is filled last, over the bottom of both, from `cy - u` down.
            ui.fill_round(Rect::new(cx - 2 * u, cy - 4 * u, 4 * u, 4 * u), 2 * u, ink);
            ui.fill_round(Rect::new(cx - u, cy - 3 * u, 2 * u, 3 * u), u, back);
            ui.fill_round(Rect::new(cx - 3 * u, cy - u, 6 * u, 5 * u), u, ink);
        },
        Mark::NotSecure => {
            // The triangle, stepped row by row because the toolkit fills rectangles and no polygon: 7u wide at its base,
            // 7u tall, its bottom edge on the lock's. The exclamation is cut out of it in `back`, its stem clear of both
            // sloped sides and a row of amber left under the dot.
            let (top, h, half) = (cy - 3 * u, 7 * u, 7 * u / 2);
            for row in 0..h {
                let w = (half * (row + 1) + h / 2) / h;
                ui.fill(Rect::new(cx - w, top + row, 2 * w, 1), WARN);
            }
            let stem = u.max(2);
            ui.fill(Rect::new(cx - stem / 2, top + 2 * u, stem, 2 * u), back);
            ui.fill(Rect::new(cx - stem / 2, top + 5 * u, stem, u), back);
        },
    }
}

/// A tab's label: its title, else its address, else that it is new. The pages that are not places — the start page
/// and the blank one — have no address worth reading, so a tab of theirs before its title arrives is a new tab.
fn tab_label(tab: &TabInfo) -> String {
    let name = if !tab.title.is_empty() {
        tab.title.as_str()
    } else if !address::field_text(&tab.url).is_empty() {
        tab.url.as_str()
    } else {
        "New tab"
    };
    if tab.loading { format!("\u{21bb} {name}") } else { name.to_owned() }
}

/// Whether the key the field is about to take is Return with Shift and no other modifier. The text field answers only
/// "submitted", so this reads the pending key before the field does.
fn shift_return(input: Option<Input>) -> bool {
    matches!(input, Some(Input::Key(press))
        if matches!(press.code, keys::KEY_ENTER | keys::KEY_KPENTER)
            && press.mods.shift && !press.mods.ctrl && !press.mods.alt && !press.mods.meta)
}

fn named(name: &str) -> Option<Key> {
    let key = match name {
        "enter" => NamedKey::Enter,
        "pagedown" => NamedKey::PageDown,
        "pageup" => NamedKey::PageUp,
        "down" => NamedKey::ArrowDown,
        "up" => NamedKey::ArrowUp,
        "tab" => NamedKey::Tab,
        _ => return None,
    };
    Some(Key::Named(key))
}

/// The page's clipboard chord as the window's own editing command: the `v`, `c` or `x` of a control key
/// with nothing else held with it, and no other press at all. `edits` is the host's answer
/// ([`Browser::page_edit_chords`], which only a Mac window sets): its Cmd arrives as `ctrl`
/// (`desktop.rs`), and the field the page has focused wants the command the Edit menu would send. On
/// Linux the same press stays the page's own key, which is what its engine binds to the clipboard today.
/// Pure, so one host tries both hosts' answer. `desktop.rs` drives it from the folded press, so that its
/// Cmd-to-`ctrl` mapping and this routing are tested as the one path a Mac's chord takes.
pub(crate) fn page_edit_chord(press: Press, edits: bool) -> Option<EditAction> {
    if !edits || !press.mods.ctrl || press.mods.alt || press.mods.shift || press.mods.meta {
        return None;
    }
    match press.code {
        keys::KEY_V => Some(EditAction::Paste),
        keys::KEY_C => Some(EditAction::Copy),
        keys::KEY_X => Some(EditAction::Cut),
        _ => None,
    }
}

/// Whether the paste trace follows this press: the `v` of a Ctrl or Cmd chord. On a Mac the window folds
/// Cmd into `ctrl` (`desktop.rs`), so that one bit covers both keys here; `meta` is what a non-Mac Cmd
/// and the toolkit's own chords carry. Every other key is silent.
fn is_paste_chord(press: Press) -> bool {
    press.code == keys::KEY_V && (press.mods.ctrl || press.mods.meta)
}

/// How far, in physical px, a press on the row's empty stretch has to travel before it is the window's to
/// move. Under it, the press is a click on the stretch and the toolkit keeps nothing; over it, the pointer
/// has left the place it was pressed, which is what a window drag is.
pub const DRAG_THRESHOLD: i32 = 4;

/// Whether a pointer at `(x, y)` has travelled far enough from the press at `(px, py)` to be a window drag:
/// the larger of the two distances, so a drag is measured in the px by which the pointer has left the place
/// it was pressed, straight across or diagonally alike. `desktop.rs` holds a press on the stretch until this
/// says yes, so a click there is still a click. Pure, so one host tests the Mac's arm (`to_key_for`,
/// `left_inset_for`).
pub fn exceeds_drag_threshold(x: i32, y: i32, px: i32, py: i32) -> bool {
    (x - px).abs().max((y - py).abs()) >= DRAG_THRESHOLD
}

/// The window became `width` x `height` device pixels, and [`Core::resize`] decides whether it
/// really did: 0x0 on either side - a window minimized or on its way out, which is how both report
/// themselves - or the size the frame already has leaves everything where it is and answers
/// `false`, so no pass runs and the engine is not told. Only a size the window really took swaps in
/// a fresh frame (LN-C184: `lucina-app` zeroes the new one's pixels and resets the tile grid, so
/// the pass that follows paints every tile of it, which is what a window that changed size needs
/// anyway), then this messages [`Msg::Resize`], and the pass works out the page's rectangle under
/// the row for it and tells the engine ([`Cmd::Resize`]).
///
/// The bar keeps the scale it was drawn at. `Core` builds its theme once, from the size the window opened at
/// (`Theme::new(w, h)`), and keeps it private after that, so the chrome grows with a window by keeping its
/// fixed dp and having more room around it, not by rescaling. The page, whose viewport is the engine's
/// business and not the theme's, does take the new size.
///
/// The answer is whether the window moved, for the host that asked: `desktop.rs` resizes its surface and
/// asks the desk for a paint only on a `true`.
pub fn resize(core: &mut Core<Browser>, width: u32, height: u32) -> bool {
    if core.resize(width, height) {
        core.message(Msg::Resize);
        true
    } else {
        false
    }
}

/// The press as the page sees it. `macos` is `cfg!(target_os = "macos")`, injected so both arms are tested on one
/// host (the shape of `desktop::left_inset_for`): the Mac window folds Cmd into `ctrl` because the browser's own
/// table is the Linux one (`desktop.rs`), and the fold is undone here, for the page alone.
fn to_key_for(press: Press, macos: bool) -> Option<(Key, Modifiers)> {
    let mut modifiers = Modifiers::empty();
    modifiers.set(Modifiers::SHIFT, press.mods.shift);
    // A Mac's folded Cmd is META for the page, and META alone: the engine's chords are one `CMD_OR_CONTROL` bit,
    // which on a macOS build is META, and CONTROL|META matches no chord it knows.
    modifiers.set(Modifiers::CONTROL, press.mods.ctrl && !macos);
    modifiers.set(Modifiers::ALT, press.mods.alt);
    modifiers.set(Modifiers::META, press.mods.meta || (macos && press.mods.ctrl));
    let key = match press.code {
        keys::KEY_ENTER | keys::KEY_KPENTER => NamedKey::Enter,
        keys::KEY_BACKSPACE => NamedKey::Backspace,
        keys::KEY_DELETE => NamedKey::Delete,
        keys::KEY_TAB => NamedKey::Tab,
        keys::KEY_ESC => NamedKey::Escape,
        keys::KEY_UP => NamedKey::ArrowUp,
        keys::KEY_DOWN => NamedKey::ArrowDown,
        keys::KEY_LEFT => NamedKey::ArrowLeft,
        keys::KEY_RIGHT => NamedKey::ArrowRight,
        keys::KEY_HOME => NamedKey::Home,
        keys::KEY_END => NamedKey::End,
        keys::KEY_PAGEUP => NamedKey::PageUp,
        keys::KEY_PAGEDOWN => NamedKey::PageDown,
        code => {
            let c = keys::char_for(code, press.mods)?;
            return Some((Key::Character(c.to_string()), modifiers));
        },
    };
    Some((Key::Named(key), modifiers))
}

/// This build's translation of a press for the page, through [`to_key_for`].
fn to_key(press: Press) -> Option<(Key, Modifiers)> {
    to_key_for(press, cfg!(target_os = "macos"))
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use lucina_app::Harness;

    const KEY_L: u16 = 38;

    use super::*;

    static SENT: Mutex<Vec<String>> = Mutex::new(Vec::new());
    /// The fake engine's log is one, so the tests that read it take turns.
    static SERIAL: Mutex<()> = Mutex::new(());

    struct Fake;

    impl Engine for Fake {
        fn send(&self, cmd: Cmd) {
            SENT.lock().unwrap().push(format!("{cmd:?}"));
        }
    }

    fn fake(starting: Starting) -> Box<dyn Engine> {
        let (w, h) = (starting.width, starting.height);
        let mut page = starting.page.lock().unwrap();
        page.w = w;
        page.h = h;
        page.px = vec![0x00ff_ffff; (w * h) as usize];
        Box::new(Fake)
    }

    fn sent() -> Vec<String> {
        std::mem::take(&mut *SENT.lock().unwrap())
    }

    /// the flag each engine was handed when it was started. A window's incognito state reaches an engine it
    /// has not made yet only through [`Starting`], and a test cannot ask a running engine what it was born with, so
    /// this records it where the fake would otherwise be returned.
    static STARTED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

    fn noted(starting: Starting) -> Box<dyn Engine> {
        STARTED.lock().unwrap().push(starting.incognito);
        fake(starting)
    }

    fn started() -> Vec<bool> {
        std::mem::take(&mut *STARTED.lock().unwrap())
    }

    /// One test, because the fake engine's log is one.
    #[test]
    fn the_window_gives_the_page_its_input_and_the_bar_its_own() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let first = Url::parse("https://example.com/").unwrap();
        let browser = Browser::with_news(Arc::new(|_| {}), first, fake);
        let mut h = Harness::new(browser, 1920, 1080);
        if let Ok(path) = std::env::var("LUCINANET_TEST_PPM") {
            std::fs::write(path, h.ppm()).unwrap();
        }
        sent();

        // A new window's keys go to the page.
        h.key(keys::KEY_PAGEDOWN);
        assert!(sent().iter().any(|c| c.contains("PageDown")));

        // The wheel and a click, in the page's own coordinates.
        let top = h.app().page_rect.y;
        h.wheel(-2);
        assert!(sent().iter().any(|c| c.starts_with("Wheel")));
        h.click(400, top + 100);
        let log = sent();
        assert!(log.iter().any(|c| *c == "Button { down: true, x: 400.0, y: 100.0 }"), "{log:?}");
        assert!(log.iter().any(|c| *c == "Button { down: false, x: 400.0, y: 100.0 }"), "{log:?}");

        // Ctrl+L, a host, Enter: the bar takes the typing and loads it; afterwards the keys are the page's again.
        h.press(KEY_L, keys::Mods { ctrl: true, ..keys::Mods::default() });
        h.type_str("wikipedia.org");
        assert!(!sent().iter().any(|c| c.starts_with("Key")));
        h.key(keys::KEY_ENTER);
        assert!(sent().iter().any(|c| c.starts_with("Load") && c.contains("wikipedia.org")));
        h.key(keys::KEY_DOWN);
        assert!(sent().iter().any(|c| c.contains("ArrowDown")));

        // Back is greyed out by having nowhere to go; with history it goes.
        let (bar_x, bar_y) = (top / 2, top / 2);
        h.click(bar_x, bar_y);
        assert!(!sent().iter().any(|c| c == "Back"));
        h.app().back = true;
        h.click(bar_x, bar_y);
        assert!(sent().iter().any(|c| c == "Back"));

        // A download puts a strip over the bottom of the page; its × cancels it, and a click
        // there does not reach the page.
        assert!(h.app().strip.is_none());
        h.app().message(Msg::News(News::Download {
            id: 7,
            name: "report.pdf".into(),
            received: 1 << 20,
            total: Some(4 << 20),
            state: DownloadState::Running,
        }));
        h.wheel(0);
        sent();
        let strip = h.app().strip.expect("a strip while a download runs");
        let page = h.app().page_rect;
        assert_eq!(strip.bottom(), page.bottom());
        let scale = h.app().scale;
        let px = |v: f32| (v * scale).round() as i32;
        let (gap, side) = (px(8.0), px(DOWNLOAD_ROW_PX) - px(8.0));
        h.click(strip.right() - gap * 2 - side / 2, strip.y + strip.h / 2);
        let log = sent();
        assert!(log.iter().any(|c| c == "CancelDownload(7)"), "{log:?}");
        assert!(!log.iter().any(|c| c.starts_with("Button")), "{log:?}");

        // Ended, it stays to say where the file went; the page still gets clicks above it.
        h.app().message(Msg::News(News::Download {
            id: 7,
            name: "report.pdf".into(),
            received: 4 << 20,
            total: Some(4 << 20),
            state: DownloadState::Done("/tmp/dl/report.pdf".into()),
        }));
        h.wheel(0);
        assert!(h.app().strip.is_some());
        assert_eq!(h.app().downloads[0].status(), "Saved to /tmp/dl/report.pdf");
        h.click(400, strip.y - 10);
        assert!(sent().iter().any(|c| c.starts_with("Button")));
    }

    fn ctrl(shift: bool) -> keys::Mods {
        keys::Mods { ctrl: true, shift, ..keys::Mods::default() }
    }

    fn window() -> Harness<Browser> {
        let first = Url::parse("https://example.com/").unwrap();
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        let mut h = Harness::new(Browser::with_chrome(Arc::new(|_| {}), first, fake, classic), 1920, 1080);
        h.press(KEY_L, ctrl(false));
        h.key(keys::KEY_ESC);
        tell(&mut h, News::Tabs { tabs: tabs(2), active: 1 });
        sent();
        h
    }

    fn tell(h: &mut Harness<Browser>, news: News) {
        h.core.message(Msg::News(news));
        h.core.paint();
    }

    fn tabs(n: u32) -> Vec<TabInfo> {
        (1..=n)
            .map(|id| TabInfo {
                id,
                title: format!("Page {id}"),
                url: format!("https://example.com/{id}"),
                registrable_domain: Some("example.com".into()),
                loading: false,
            })
            .collect()
    }

    #[test]
    fn tabs_answer_their_keys_and_the_strip() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.press(crate::tabs::KEY_TAB, ctrl(false));
        assert_eq!(sent(), ["SelectTab(2)"]);
        // Two tabs: the previous one wraps around to the second too.
        h.press(crate::tabs::KEY_TAB, ctrl(true));
        assert_eq!(sent(), ["SelectTab(2)"]);
        h.press(crate::tabs::KEY_W, ctrl(false));
        assert_eq!(sent(), ["CloseTab(1)"]);

        // The engine shows the second: its address, and the keys are its page's.
        tell(&mut h, News::Tabs { tabs: tabs(2), active: 2 });
        assert_eq!(h.app().address.text, "https://example.com/2");
        h.key(keys::KEY_DOWN);
        assert!(sent().iter().any(|c| c.contains("ArrowDown")));

        // A new tab takes the typing in its address field.
        h.press(crate::tabs::KEY_T, ctrl(false));
        assert_eq!(sent(), ["NewTab(None)"]);
        tell(&mut h, News::Tabs { tabs: tabs(3), active: 3 });
        tell(&mut h, News::Url("about:blank".into()));
        h.type_str("wiki.org");
        assert!(!sent().iter().any(|c| c.starts_with("Key")));
        h.key(keys::KEY_ENTER);
        assert!(sent().iter().any(|c| c.starts_with("Load") && c.contains("wiki.org")));

        // The row: a click in a tab's own space shows it, on its close mark closes it.
        let tab = placed(&mut h, Part::Tab(0));
        h.click(centre(&tab).0 - ui_px(12.0), centre(&tab).1);
        assert_eq!(sent(), ["SelectTab(1)"]);
        let (x, y) = close_centre(&tab);
        h.click(x, y);
        assert_eq!(sent(), ["CloseTab(1)"]);

        // Eight is all: the ninth is refused with a note, and nothing reaches the engine.
        tell(&mut h, News::Tabs { tabs: tabs(MAX_TABS as u32), active: 1 });
        h.press(crate::tabs::KEY_T, ctrl(false));
        assert!(sent().is_empty());
        assert!(h.app().note.as_ref().is_some_and(|(n, _)| n.contains("8")));
    }

    #[test]
    fn shortcuts_run_the_commands_the_window_has_and_take_the_ones_it_has_not() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let alt = keys::Mods { alt: true, ..keys::Mods::default() };

        // Zoom, in all the spellings of the keys, goes to the engine as steps.
        h.press(code::EQUAL, ctrl(false));
        assert_eq!(sent(), ["Zoom(In)"]);
        h.press(code::KP_PLUS, ctrl(false));
        assert_eq!(sent(), ["Zoom(In)"]);
        h.press(code::MINUS, ctrl(false));
        assert_eq!(sent(), ["Zoom(Out)"]);
        h.press(code::N0, ctrl(false));
        assert_eq!(sent(), ["Zoom(Reset)"]);

        // Reload, by Ctrl+R and by F5.
        h.press(code::R, ctrl(false));
        assert_eq!(sent(), ["Reload"]);
        h.key(code::F5);
        assert_eq!(sent(), ["Reload"]);

        // Alt+2 and Alt+9 pick tabs by position; the shown one is not asked for again.
        h.press(code::N2, alt);
        assert_eq!(sent(), ["SelectTab(2)"]);
        h.press(code::N9, alt);
        assert_eq!(sent(), ["SelectTab(2)"]);
        h.press(code::N1, alt);
        assert!(sent().is_empty());
        h.press(code::N7, alt);
        assert!(sent().is_empty());

        // Back and forward go only where the buttons would.
        h.press(code::LEFT, alt);
        assert!(sent().is_empty());
        h.app().back = true;
        h.press(code::LEFT, alt);
        assert_eq!(sent(), ["Back"]);
        h.app().forward = true;
        h.press(code::RIGHT, alt);
        assert_eq!(sent(), ["Forward"]);

        // Ctrl+K and Alt+D go to the address bar: typing then reaches the field, not the page.
        h.press(code::K, ctrl(false));
        h.type_str("x");
        assert!(!sent().iter().any(|c| c.starts_with("Key")));
        assert_eq!(h.app().address.text, "x");

        // A shortcut with no feature behind it is taken: the page never sees Ctrl+Shift+T or Alt+Home
        // (Ctrl+H moved to the wired ones with the history panel: LN-C128; Ctrl+Shift+O with the bookmarks panel: LN-C129).
        let mut h = window();
        h.press(code::T, ctrl(true));
        h.press(code::HOME, alt);
        assert!(sent().is_empty());
        // What is not a shortcut is the page's: Ctrl+C, and Esc (nothing is loading).
        h.press(code::C, ctrl(false));
        assert!(sent().iter().any(|c| c.starts_with("Key")));
        tell(&mut h, News::Loading(false));
        h.key(code::ESC);
        assert!(sent().iter().any(|c| c.contains("Escape")));
        // Esc while loading is the browser's Stop, which the engine cannot do yet: the page keeps it with no find
        // bar up.
        tell(&mut h, News::Loading(true));
        h.key(code::ESC);
        assert!(sent().iter().any(|c| c.contains("Escape")));
        // Ctrl+F is the browser's too, and opens the bar. The same Esc then belongs to the bar: taken, the page
        // never sees it, and the bar is down again.
        h.press(code::F, ctrl(false));
        assert!(!sent().iter().any(|c| c.starts_with("Key")), "the page never sees Ctrl+F (the bar asks the engine for the text: LN-C133)");
        assert!(h.app().find_open, "and it opened the bar");
        h.key(code::ESC);
        assert!(sent().is_empty(), "the open bar took Esc, not the page");
        assert!(!h.app().find_open, "and the key closed the bar");
    }

    /// Reference pixels on the test's 1920x1080 window.
    fn ui_px(v: f32) -> i32 {
        lucina_app::Theme::new(1920, 1080).px(v)
    }

    /// The frame's own pixel, which is what a state that shows itself has to be checked against: the widgets' colours
    /// are mixed from the theme and cannot be named here, but the same pixel before and after a switch can.
    fn shown(h: &Harness<Browser>, x: i32, y: i32) -> Option<Rgb> {
        h.core.frame.get(x, y)
    }

    fn dialog(id: u64, kind: DialogKind) -> News {
        News::Control(Some(Control::Dialog {
            id,
            origin: "https://example.com".into(),
            message: "Sure?".into(),
            kind,
        }))
    }

    #[test]
    fn a_dialog_takes_the_keys_and_answers_the_page() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, dialog(5, DialogKind::Confirm));
        // Nothing reaches the page while it asks.
        h.type_str("a");
        h.key(keys::KEY_PAGEDOWN);
        let top = h.app().page_rect.y;
        h.click(20, top + 600);
        h.wheel(-2);
        assert!(sent().is_empty());
        h.key(keys::KEY_ESC);
        assert_eq!(sent(), ["Answer(5, Cancel)"]);
        assert!(h.app().control.is_none());

        tell(&mut h, dialog(6, DialogKind::Alert));
        h.key(keys::KEY_ENTER);
        assert_eq!(sent(), ["Answer(6, Ok(None))"]);

        // A prompt starts with its text chosen, so typing replaces it.
        tell(&mut h, dialog(7, DialogKind::Prompt("old".into())));
        h.type_str("new");
        h.key(keys::KEY_ENTER);
        assert_eq!(sent(), ["Answer(7, Ok(Some(\"new\")))"]);

        // Another tab's question waits: the engine says the shown tab asks nothing, and the page has its keys.
        tell(&mut h, dialog(8, DialogKind::Confirm));
        tell(&mut h, News::Control(None));
        h.key(keys::KEY_DOWN);
        assert!(sent().iter().any(|c| c.contains("ArrowDown")));

        // Scripted, as the headless checks drive it.
        tell(&mut h, dialog(9, DialogKind::Prompt(String::new())));
        h.core.message(Msg::Script("dialog text hello".into()));
        h.core.message(Msg::Script("dialog ok".into()));
        assert_eq!(sent(), ["Answer(9, Ok(Some(\"hello\")))"]);
        tell(&mut h, dialog(10, DialogKind::Confirm));
        h.core.message(Msg::Script("dialog cancel".into()));
        assert_eq!(sent(), ["Answer(10, Cancel)"]);
    }

    /// `javascript:` in the bar is refused: nothing is loaded or sent, the bar says why, the field shakes.
    #[test]
    fn enter_on_javascript_is_refused_and_shakes_the_field() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        assert_eq!(h.app().shake_at(Instant::now()), (0.0, 0.0), "no shake before a refusal");
        h.press(KEY_L, ctrl(false));
        h.type_str("javascript:alert(1)");
        sent();
        h.key(keys::KEY_ENTER);
        let after = sent();
        assert!(!after.iter().any(|c| c.starts_with("LoadTyped") || c.starts_with("Load")), "{after:?}");
        let note = h.app().note.as_ref().map(|(text, _)| text.clone()).expect("the bar says why");
        assert!(note.contains("javascript:"), "{note}");
        // Pure in the time: full flash and no push at the instant, a push in the middle, nothing once it is over.
        let at = h.app().refused_at.expect("the refusal is remembered");
        let ms = Duration::from_millis;
        assert_eq!(h.app().shake_at(at), (0.0, 1.0));
        let mid = h.app().shake_at(at + ms(60));
        assert!(mid.0 != 0.0 && mid.1 > 0.0 && mid.1 < 1.0, "{mid:?}");
        assert!(h.app().shake_at(at + ms(60)) == mid);
        assert_eq!(h.app().shake_at(at + address::SHAKE_FOR), (0.0, 0.0));
        // An ordinary address does not shake.
        let mut h = window();
        h.press(KEY_L, ctrl(false));
        h.type_str("example.org");
        h.key(keys::KEY_ENTER);
        assert!(h.app().refused_at.is_none());
    }

    /// The centre of a placed part of the row, in screen pixels (`onebar.rs` gives them already scaled).
    fn centre(b: &Placed) -> (i32, i32) {
        (b.cx().round() as i32, b.cy().round() as i32)
    }

    /// Where the row laid a part out last pass.
    fn placed(h: &mut Harness<Browser>, part: Part) -> Placed {
        h.app().layout.placed(part).expect("the row has this part")
    }

    /// The close mark of a full slot: its own press, at the slot's right end (`bar` gives it the last 24 dp).
    fn close_centre(b: &Placed) -> (i32, i32) {
        ((b.right() - 12.0).round() as i32, b.cy().round() as i32)
    }

    /// what incognito means for the history, where the recording happens. The flag reaches an engine two ways,
    /// and only one of them is a command: an engine not started yet is told by being started, and one that is running
    /// is told without being started again.
    #[test]
    fn the_incognito_flag_reaches_the_engine_it_belongs_to() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        started();
        let mut private = Browser::with_chrome(Arc::new(|_| {}), Url::parse("https://example.com/").unwrap(), noted, classic);
        private.incognito = true;
        let mut h = Harness::new(private, 1920, 1080);
        assert_eq!(started(), [true], "an incognito window hands the flag to the engine it starts, before it can record a thing");
        sent();
        let band = placed(&mut h, Part::DragRegion);
        let (_, hat, _, _, _, _) = bar_icons(&band, h.app().scale, false);
        h.click(hat.x + hat.w / 2, hat.y + hat.h / 2);
        assert_eq!(sent(), ["SetIncognito(false)"], "and switching it off in the window switches it off in that engine");
        assert!(started().is_empty(), "which is not a reason to start a second one");
        drop(h);
        let mut plain = Browser::with_chrome(Arc::new(|_| {}), Url::parse("https://example.com/").unwrap(), noted, classic);
        plain.incognito = false;
        let h = Harness::new(plain, 1920, 1080);
        assert_eq!(started(), [false], "a plain window's engine starts free to record");
        let told = sent();
        assert!(told.iter().all(|c| !c.starts_with("SetIncognito")), "and is told nothing it was not born with: {told:?}");
        drop(h);
    }

    /// CO-C020 (CO-R083 §5, Test 1): the page's own translation of a Cmd press. `desktop.rs` folds a Mac's Cmd
    /// into `ctrl` and pins `meta` to false, which is right for the browser's Linux-shaped table and wrong for the
    /// page: the engine binds its clipboard chords to `CMD_OR_CONTROL`, META on a macOS build.
    /// Non-US keyboards (Danish/Italian Mac Option/AltGr `@`, `æ`, `ø`, `å`) deliver layout-composed text
    /// via `set_pending_key_text`: the page receives `Key::Character("@")` without `ALT` (so Servo inserts
    /// the character into email inputs), and the address bar inserts it instead of the US-QWERTY fallback.
    #[test]
    fn non_us_keyboard_text_reaches_page_and_address_bar() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let b = Browser::with_news(Arc::new(|_| {}), Url::parse("https://example.com/").unwrap(), fake);
        let mut h = Harness::new(b, 1280, 800);
        // Focus page and simulate Option/AltGr + physical key 39 (`;` / `ò`) producing `@`.
        let page = h.app().page_rect;
        h.click(page.x + 20, page.y + 20);
        let _ = sent();
        h.app().set_pending_key_text(Some("@".into()));
        h.press(39, keys::Mods { alt: true, ..keys::Mods::default() });
        let cmds = sent();
        assert!(
            cmds.iter().any(|c| c.contains("Character(\"@\")") && c.contains("Modifiers(0x0)")),
            "page should receive `@` with no Alt modifier, got: {cmds:?}"
        );
        // Focus address bar and insert `@` the same way.
        h.press(KEY_L, keys::Mods { ctrl: true, ..keys::Mods::default() });
        h.app().set_pending_key_text(Some("@".into()));
        h.press(39, keys::Mods { alt: true, ..keys::Mods::default() });
        assert!(h.app().address.text.contains('@'), "address bar should contain `@`, got {:?}", h.app().address.text);
    }

    #[test]
    fn a_command_v_gives_the_page_a_meta_key() {
        // The struct `desktop.rs:407-414` builds for Cmd+V on a Mac: ctrl set, meta clear, the v's own code.
        let cmd_v = Press { code: keys::KEY_V, mods: keys::Mods { ctrl: true, ..keys::Mods::default() } };
        let (key, mods) = to_key_for(cmd_v, true).expect("Cmd+V reaches the page at all");
        assert_eq!(key, Key::Character("v".into()), "the page must see the letter v");
        assert!(mods.contains(Modifiers::META), "Cmd on a Mac is META: the engine binds Paste to CMD_OR_CONTROL, which is META there");
        assert!(!mods.contains(Modifiers::CONTROL), "META and CONTROL together match no chord the engine knows");

        // The same press on a Linux or Juno build is still Ctrl+V: nothing outside a Mac moves.
        let (key, linux) = to_key_for(cmd_v, false).unwrap();
        assert_eq!(key, Key::Character("v".into()));
        assert!(linux.contains(Modifiers::CONTROL) && !linux.contains(Modifiers::META), "the Linux arm is unchanged");

        // A bare letter has no modifiers on either arm, and Shift and Alt keep their own bits.
        for macos in [false, true] {
            let (_, bare) = to_key_for(Press { code: keys::KEY_V, mods: keys::Mods::default() }, macos).unwrap();
            assert_eq!(bare, Modifiers::empty(), "a bare v carries no modifier on a Mac either");
            let (_, shift) = to_key_for(Press { code: keys::KEY_V, mods: keys::Mods { shift: true, ..keys::Mods::default() } }, macos)
                .unwrap();
            assert_eq!(shift, Modifiers::SHIFT, "and Shift stays Shift");
            let cmd_alt = Press {
                code: keys::KEY_V,
                mods: keys::Mods { ctrl: true, alt: true, ..keys::Mods::default() },
            };
            let (_, both) = to_key_for(cmd_alt, macos).unwrap();
            assert!(both.contains(Modifiers::ALT), "Alt keeps its own bit either way");
            assert_eq!(both.contains(Modifiers::META), macos, "Cmd is META on a Mac and CONTROL elsewhere");
        }
    }

    /// A window resized is the window that opened at the new size, as far as one scale lets it be. `Core`
    /// builds its theme from the size the window opened at and keeps it private after, so the row stays 44
    /// points at that scale while the frame changes: two windows of the same scale must then agree to the
    /// pixel, and both sizes below take their scale from their height (`Theme::new` is `min(w/1024, h/768)`,
    /// of which 900/768 is the smaller at each width), which is why that step is sideways. Whatever the scale,
    /// the page is the frame under the row, the engine is told exactly that, once, and only when it moved — and
    /// a 0x0, the way a minimized window and one being destroyed report themselves, leaves everything be.
    #[test]
    fn a_resized_window_is_the_window_that_opened_at_the_new_size() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = bare(1600, 900);
        let opened = h.app().page_rect;
        let page = bare(1280, 900).app().page_rect;
        assert_eq!((opened.w, page.w), (1600, 1280), "a window's page is as wide as its window");
        assert_ne!(opened, page, "two windows of two sizes with one page: the test would prove nothing");
        sent();

        resize(&mut h.core, 1280, 900);
        assert_eq!((h.core.frame.w, h.core.frame.h), (1280, 900), "the frame the chrome is drawn into is the window");
        assert_eq!(h.app().page_rect, page, "the row and the page under it stand where a 1280x900 window has them");
        assert_eq!(h.app().page_rect.h, 900 - opened.y, "the row kept its height: the scale came with the window, not the frame");
        // The engine's viewport is the page and not the window: the row belongs to the window, never to a page.
        let want = format!("Resize {{ width: {}, height: {} }}", page.w, page.h);
        let log = sent();
        assert!(log.iter().any(|c| c == &want), "the engine was not told the new page, or was told the wrong one: {log:?}");

        // A height as well, which is the shape of Fullscreen: the page is what the row leaves of the frame, at
        // the scale the window opened with.
        resize(&mut h.core, 1280, 1040);
        let grown = h.app().page_rect;
        assert_eq!((grown.w, grown.h), (1280, 1040 - opened.y), "the page grew with the frame and not with the row");
        let want = format!("Resize {{ width: {}, height: {} }}", grown.w, grown.h);
        let log = sent();
        assert!(log.iter().any(|c| c == &want), "and the engine was told that page too: {log:?}");

        // The same size again: nothing moved, so the engine is not asked to lay the page out a second time.
        resize(&mut h.core, 1280, 1040);
        let log = sent();
        assert!(log.iter().all(|c| !c.starts_with("Resize")), "a window that did not change is no engine's business: {log:?}");

        // 0x0, from either edge: no frame of no pixels to draw into, no page of no viewport to lay out.
        for (new_w, new_h) in [(0, 1040), (1280, 0)] {
            resize(&mut h.core, new_w, new_h);
            assert_eq!((h.core.frame.w, h.core.frame.h), (1280, 1040), "a {new_w}x{new_h} leaves the window where it was");
            assert_eq!(h.app().page_rect, grown, "and the page with it");
            assert!(sent().iter().all(|c| !c.starts_with("Resize")), "and reaches the engine as nothing");
        }

        // Back to where it opened, by the same door.
        resize(&mut h.core, 1600, 900);
        assert_eq!(h.app().page_rect, opened, "the row and the page come back to the window's own beginning");
        let want = format!("Resize {{ width: {}, height: {} }}", opened.w, opened.h);
        let log = sent();
        assert!(log.iter().any(|c| c == &want), "and the engine is told the page it had at first: {log:?}");
    }

    /// The whole frame, every pixel of it: what a resize has to leave exactly as it found it, or
    /// repaint exactly as the app would draw it fresh.
    fn whole_frame(h: &Harness<Browser>) -> Vec<Rgb> {
        let (w, hgt) = (h.core.frame.w as i32, h.core.frame.h as i32);
        (0..hgt).flat_map(|y| (0..w).map(move |x| shown(h, x, y).expect("the frame is on the screen"))).collect()
    }

    /// Everything above the page - the row, full width. This is where LN-C184's black band showed:
    /// a resize whose new frame's tiles the grid's diff could not see as changed (same columns,
    /// same rows) left the row's strip unpainted.
    fn top_band(h: &Harness<Browser>) -> Vec<Rgb> {
        let w = h.core.frame.w as i32;
        (0..h.core.app.page_rect.y).flat_map(|y| (0..w).map(move |x| shown(h, x, y).expect("the row is on the screen"))).collect()
    }

    /// The top band's story in both halves, from the window side. The identical size is not a resize
    /// at all: [`Core::resize`] says no, and the band above the page is the band it was the moment
    /// the call returns - read before any repaint, which would mask a frame the call zeroed. A height
    /// inside the same 64x32 tile grid is the shape the bug hid in: 600 and 596 are both 19 tiles
    /// tall and 800 is 13 wide either way, so a grid of that shape cannot see the change; the frame
    /// that takes it must repaint every tile, each of them carrying ink that is not black, and the
    /// band comes back pixel for pixel - same scale (the theme came with the window that opened),
    /// same width, same row. The window that moved and came back is the window it was.
    #[test]
    fn a_resize_never_leaves_the_top_band_black() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = bare(800, 600);
        h.core.paint();
        let whole = whole_frame(&h);
        let band = top_band(&h);
        assert!(!band.is_empty(), "the row is above the page");
        assert!(band.iter().any(|px| *px != Rgb::hex(0x000000)), "the band the window opened with is not black");

        // The identical size: not a resize. The band is read the moment the call returns, before a
        // repaint that could cover a frame it zeroed; then a forced full repaint of the whole frame
        // comes back to the window it was.
        assert!(!resize(&mut h.core, 800, 600), "a window that did not move says so");
        assert!(top_band(&h) == band, "the identical size leaves the band it had, before any repaint");
        h.core.invalidate();
        h.core.paint();
        assert!(whole_frame(&h) == whole, "a forced repaint of an unmoved window is the window it was");

        // The height inside the same tile grid: 596 is a new size, so the frame takes it. Every
        // 64x32 tile of the new frame carries ink that is not black - a tile a stale verdict left
        // unpainted is the frame's zeroed pixels - and the band comes back pixel for pixel.
        assert!(resize(&mut h.core, 800, 596), "596 is a size the frame does not have");
        h.core.paint();
        assert!(top_band(&h) == band, "the band a same-grid resize leaves is the band it had");
        let (fw, fh) = (h.core.frame.w as i32, h.core.frame.h as i32);
        for ty in (0..fh).step_by(32) {
            for tx in (0..fw).step_by(64) {
                let inked = (ty..(ty + 32).min(fh))
                    .any(|y| (tx..(tx + 64).min(fw)).any(|x| shown(&h, x, y).is_some_and(|px| px != Rgb::hex(0x000000))));
                assert!(inked, "the tile at x {tx}, y {ty} is black: the grid's diff left it unpainted");
            }
        }

        // Back to the size it opened at, by the same door: the whole frame comes back to what it was.
        assert!(resize(&mut h.core, 800, 600), "and back is a move too");
        h.core.paint();
        assert!(whole_frame(&h) == whole, "the window that moved and came back is the window it was");
    }

    /// A window of the classic chrome at `width` x `height`, with the fake engine behind it and no news
    /// through it: what the test above compares a resize against, since a resize's whole claim is that it
    /// ends where opening at that size would have.
    fn bare(width: u32, height: u32) -> Harness<Browser> {
        let first = Url::parse("https://example.com/").unwrap();
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        Harness::new(Browser::with_chrome(Arc::new(|_| {}), first, fake, classic), width, height)
    }
}


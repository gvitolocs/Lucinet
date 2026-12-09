//! The browser's window: a bar in the shell's style over the page. It draws what it knows and sends the
//! rest to the engine; nothing in `view` waits for a page.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lucina_app::app::Core;
use lucina_app::gfx::Frame;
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
/// The Lucina Chat popup's field (LN-C169). Its own id, so the keys it has are neither the address bar's nor the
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
/// following the press (LN-C018) — these two strings are the engine's vocabulary too, which is why they are
/// public: `vpn_label` is the only place they are chosen. Which route is in use is the panel's row and the
/// bar's note, since the shield says only that the tunnel is up (LN-C020, LN-C022).
pub const VPN: &str = "VPN";
pub const VPN_ON: &str = "VPN ON";
/// What the row's Lucina Chat button is named, which is the popup's own title as well (LN-C169): the bubble is the
/// assistant, so the row, the tree and the panel say the one word.
pub const CHAT: &str = "Lucina";
/// What the row's Adblock button is named, and the two other ways it can read (LN-C169): `Adblock off` while it blocks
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
    /// LN-C018: the tunnel, as the engine last said it ([`News::Vpn`]) - which way the shield is lit, and the word the
    /// row names it with. The window keeps no opinion of its own: a press only asks, and what comes back is what the
    /// icon shows, so a tunnel that refused to come up is shown as a tunnel that refused to come up.
    vpn_on: bool,
    vpn_label: String,
    /// LN-C020: the VPN panel, which the shield puts up. The press opens a menu rather than switching a route:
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
    /// LN-C018: what the vault answered for the page being shown, and which account the Fill key is on. Usernames
    /// only - a password never comes to the window, and the engine is the one that reads one out of the vault.
    passwords: Matches,
    /// LN-C169: whether the Adblock popup is up under the bar's shield.
    adblock_open: bool,
    /// LN-C169: the blocker, as the engine last said it ([`News::AdblockState`]). `adblock_on` starts on because that is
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
    /// LN-C169: the Lucina Chat popup, its field, and what has been said in it so far. The history is the window's -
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
    /// The page's text, held here and nowhere else (LN-C133): taken for the open bar, replaced on each request, dropped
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
    /// The Google export `--import-passwords` or `LUCINANET_IMPORT_PASSWORDS` named (LN-C018), kept until there is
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
}

/// The card's content, as the engine sent it: the three numbers of the tag and the release page. `url` is the only
/// address the card can open, and the engine kept it only because it begins with the releases path of the one
/// repository this browser is published from (`lucinanet-servo`'s `updater`).
struct UpdateBanner {
    version: String,
    url: String,
}

/// One line of the Lucina Chat popup (LN-C169): what was said, by whom, and what the browser did about it.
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
        }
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
            // LN-C169: the Adblock popup, which the shield puts up and nothing else. It changes no setting by itself:
            // the two pills inside it are the asks (`Cmd::SetAdblock`, `Cmd::ToggleAdblockSite`), and what the popup
            // says is the answer the engine gave before the press ([`News::AdblockState`]).
            Action::ShowAdblock => {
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
            // LN-C169: the Lucina Chat popup. The transcript is the window's, so opening it asks the engine for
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
                Part::Back | Part::Forward | Part::FieldReload | Part::NewTab | Part::OverflowChip | Part::Star | Part::Menu => {},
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

    /// LN-C169: where a popup of this size hangs - under the bar's bottom edge, at the window's right, inside the page.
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

    /// LN-C169: the Adblock popup's parts. `view` asks for the panel before the page is given the event and the drawer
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

    /// LN-C169: the chat popup's parts, and the same one source for the press and the drawing.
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

    /// LN-C169: a press on one of the two popups is the popup's, and its release goes with it - the toolkit hands an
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

    /// LN-C169: the question goes to the engine and what was typed goes into the popup at once - a bubble that waited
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

    /// LN-C169: the Adblock popup. What the blocker is doing here, which site that is about, how much it has stopped,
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

    /// LN-C169: the Lucina Chat popup - the transcript, the field and the ask. Compact by rule (`CHAT_W`, `CHAT_H`),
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
            // LN-C018: what the tunnel is, as the engine says it is. The window has no opinion of its own - a press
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
            // LN-C018: the vault holds accounts for this page, which is the only thing that puts a Fill key on the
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
            // LN-C169: the blocker's own report, which is the whole of what the shield says and the popup shows. The
            // window keeps no state of its own about it, so a press is an ask and this is the answer.
            Msg::News(News::AdblockState { enabled, site_paused, blocked_count, host }) => {
                self.adblock_on = enabled;
                self.adblock_paused = site_paused;
                self.adblock_blocked = blocked_count;
                self.adblock_host = host;
            },
            // LN-C169: Lucina's answer. Any other id answers a question this popup has moved on from, and is dropped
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
        let band = ui.cut_top(l.band_h.round() as i32);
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
        // LN-C169: the two popups' rectangles, said before anything reads the event: `page_input` is told them as it is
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
        let field = self.bar(ui, &l, band);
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
        let typed = ui.text_field_at(box_rect, FIELD, &mut self.address);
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
        if self.chrome.mode == Mode::Classic {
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
            // The logins `--import-passwords` named, asked of the engine that has just been started (LN-C018).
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
        if self.chrome.mode == Mode::Glass && ui.painting() {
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

/// Which way the Adblock shield is named (LN-C169): the same three readings the glass lights it by, said in words for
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
    /// LN-C169: the bubble, which is the chat popup's way in.
    Chat,
    /// LN-C169: the shield with the slash through it.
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

/// The window became `width` x `height` device pixels: the frame the chrome is drawn into takes the new
/// size, and the pass that follows works out the page's rectangle under the row for it and tells the engine
/// ([`Msg::Resize`], [`Cmd::Resize`]). A fresh [`Frame`] rather than the old one at its new dimensions
/// because `lucina-app` gives the toolkit no way to grow one: with its pixels zeroed and its clip whole, the
/// pass paints every tile of it, which is what a window that changed size needs anyway.
///
/// The bar keeps the scale it was drawn at. `Core` builds its theme once, from the size the window opened at
/// (`Theme::new(w, h)`), and keeps it private after that, so the chrome grows with a window by keeping its
/// fixed dp and having more room around it, not by rescaling. The page, whose viewport is the engine's
/// business and not the theme's, does take the new size.
///
/// 0x0 - a window minimized or on its way out, which is how both report themselves - leaves everything
/// where it is: there is no frame of no pixels to draw into, and the engine's viewport of zero would be a
/// page laid out for nothing.
pub fn resize(core: &mut Core<Browser>, width: u32, height: u32) {
    if width == 0 || height == 0 {
        return;
    }
    core.frame = Frame::new(width, height);
    core.message(Msg::Resize);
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

    /// LN-C014: the flag each engine was handed when it was started. A window's incognito state reaches an engine it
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

    /// The engine's log for a button, as its `Debug` shows it: so a test can name the point a release arrived at.
    fn button(down: bool, x: f32, y: f32) -> String {
        format!("Button {{ down: {down}, x: {x:?}, y: {y:?} }}")
    }

    /// The button commands the engine was handed since last, and nothing else: the rest of a pass — a hover
    /// `Move`, the row's own answer — is not what these three tests are about.
    fn buttons() -> Vec<String> {
        sent().into_iter().filter(|c| c.starts_with("Button")).collect()
    }

    /// B8, half one: a slider dragged past the page's edge has to be let go. The release belongs to the page
    /// whose press it answers, wherever the pointer has got to by then — into the bar, onto a panel row drawn
    /// over the page, off the window's corner. An engine handed a press and never a release holds its button
    /// down, and the next click the page sees is a drag: the dead slider.
    #[test]
    fn a_release_outside_the_page_goes_to_the_page_that_had_the_press() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let page = h.app().page_rect;
        let (x, y) = (page.x + 400, page.y + 300);
        sent();

        // The press is the page's, in the page's own pixels.
        h.core.input(Input::Move(x, y));
        h.core.input(Input::Down(x, y));
        assert_eq!(buttons(), [button(true, 400.0, 300.0)]);

        // Let go up in the bar: the release still goes, at the page's own top edge. The point the engine is
        // handed is the point it hit-tests, and the bar has no page under it.
        h.core.input(Input::Move(x, page.y - 20));
        h.core.input(Input::Up(x, page.y - 20));
        assert_eq!(buttons(), [button(false, 400.0, 0.0)]);

        // Pressed again and let go off the window's bottom-right corner: the same answer, at the page's far
        // corner. This is the drag that leaves a slider held.
        h.core.input(Input::Down(x, y));
        assert_eq!(buttons(), [button(true, 400.0, 300.0)]);
        let (out_x, out_y) = (page.right() + 500, page.bottom() + 500);
        h.core.input(Input::Move(out_x, out_y));
        h.core.input(Input::Up(out_x, out_y));
        assert_eq!(buttons(), [button(false, (page.w - 1) as f32, (page.h - 1) as f32)]);

        // A third press, released on a panel row over the page: the page is still the one let go, and at the
        // point it landed — a panel is inside the page, so nothing is clamped.
        h.app().message(Msg::News(News::Download {
            id: 7,
            name: "report.pdf".into(),
            received: 1 << 20,
            total: Some(4 << 20),
            state: DownloadState::Running,
        }));
        h.core.paint();
        let strip = h.app().strip.expect("a strip while a download runs");
        let (sx, sy) = (strip.x + 20, strip.y + strip.h / 2);
        h.core.input(Input::Down(x, y));
        assert_eq!(buttons(), [button(true, 400.0, 300.0)]);
        h.core.input(Input::Move(sx, sy));
        h.core.input(Input::Up(sx, sy));
        assert_eq!(buttons(), [button(false, (sx - page.x) as f32, (sy - page.y) as f32)]);
    }

    /// B8, half two: the release is owed only by a press the page had. A drag that starts in the chrome — on the
    /// address field, or on a panel row over the page — ends on the page without the page ever having been
    /// pressed, and the engine hears nothing of either.
    #[test]
    fn a_press_that_started_in_the_chrome_sends_the_page_nothing() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let page = h.app().page_rect;
        let (px, py) = (page.x + 400, page.y + 300);
        let (band_x, band_y) = (px, page.y - 20);
        sent();

        // Pressed in the bar, released on the page.
        h.core.input(Input::Move(band_x, band_y));
        h.core.input(Input::Down(band_x, band_y));
        assert_eq!(buttons(), Vec::<String>::new(), "the press is the row's, not the page's");
        h.core.input(Input::Move(px, py));
        h.core.input(Input::Up(px, py));
        assert_eq!(buttons(), Vec::<String>::new(), "and the release that ends it is nobody's: the page was never pressed");

        // Pressed on a panel row over the page, released below it on the page: the panel's press is the panel's.
        h.app().message(Msg::News(News::Download {
            id: 8,
            name: "video.mp4".into(),
            received: 1 << 20,
            total: Some(4 << 20),
            state: DownloadState::Running,
        }));
        h.core.paint();
        let strip = h.app().strip.expect("a strip while a download runs");
        let (sx, sy) = (strip.x + 20, strip.y + strip.h / 2);
        h.core.input(Input::Move(sx, sy));
        h.core.input(Input::Down(sx, sy));
        assert_eq!(buttons(), Vec::<String>::new(), "a panel row is chrome over the page, not the page");
        let (rx, ry) = (sx, strip.y - 30);
        h.core.input(Input::Move(rx, ry));
        h.core.input(Input::Up(rx, ry));
        assert_eq!(buttons(), Vec::<String>::new(), "its release is the panel's to ignore, and never the page's");
    }

    /// The click that was always fine, and has to stay so: press and release inside the page are the page's,
    /// once each, at the point they came. A bare release — no press of the page's behind it — is still nobody's.
    #[test]
    fn a_click_inside_the_page_is_one_press_and_one_release() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let page = h.app().page_rect;
        let (x, y) = (page.x + 400, page.y + 300);
        sent();
        h.click(x, y);
        assert_eq!(buttons(), [button(true, 400.0, 300.0), button(false, 400.0, 300.0)]);
        h.core.input(Input::Up(x, y));
        assert_eq!(buttons(), Vec::<String>::new(), "the button is already let go");
    }

    fn row(id: u64, ended: Option<Instant>) -> DownloadRow {
        DownloadRow {
            id,
            name: format!("{id}.zip"),
            received: 0,
            total: None,
            state: if ended.is_some() {
                DownloadState::Failed("Cancelled".into())
            } else {
                DownloadState::Running
            },
            ended,
        }
    }

    #[test]
    fn ended_downloads_go_after_ten_seconds_running_ones_stay() {
        let now = Instant::now();
        let mut rows = vec![
            row(1, None),
            row(2, Some(now - Duration::from_secs(11))),
            row(3, Some(now - Duration::from_secs(4))),
        ];
        let next = shown_downloads(&mut rows, now);
        assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(next, Some(now + Duration::from_secs(6)));
        assert_eq!(shown_downloads(&mut vec![row(1, None)], now), None);
    }

    #[test]
    fn download_sizes_read_as_people_say_them() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(3 << 10), "3 KB");
        assert_eq!(bytes(5 << 20 | 1 << 19), "5.5 MB");
        assert_eq!(bytes(2 << 30), "2.0 GB");
        let mut running = row(1, None);
        running.received = 1 << 20;
        assert_eq!(running.status(), "1.0 MB");
        running.total = Some(4 << 20);
        assert_eq!(running.status(), "1.0 MB of 4.0 MB");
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

    /// LN-C127: the downloads command opens the panel the chrome already draws from, and Esc is the panel's own key.
    /// Windowless, as the rest of them are: the keys go in through the harness, the panel is read from the state both
    /// chromes draw it from (`strip` over the page and the rows `shown_rows` picks for it), and the fake engine's log
    /// says nothing was asked of it - the panel reads what the chrome holds.
    #[test]
    fn the_downloads_command_opens_the_panel_and_esc_closes_it() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        assert!(h.app().strip.is_none(), "no download and no command yet, so nothing over the page");

        // The chrome holds a running download. With no load in flight, Esc is still the page's while the panel is
        // down: the command below is what makes the key the browser's.
        tell(&mut h, News::Download {
            id: 7,
            name: "report.pdf".into(),
            received: 1 << 20,
            total: Some(4 << 20),
            state: DownloadState::Running,
        });
        sent();
        h.key(code::ESC);
        assert!(sent().iter().any(|c| c.contains("Escape")), "the page keeps Esc while the panel is down");

        // Ctrl+Shift+Y, the downloads key of the profile the keymap follows, puts the panel up.
        h.press(code::Y, ctrl(true));
        assert!(h.app().downloads_open, "the command opened the panel");
        assert!(sent().is_empty(), "the panel asks the engine for nothing");
        let strip = h.app().strip.expect("and the panel is drawn over the page");
        assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "at the page's bottom edge, where the strip is");
        let rows = shown_rows(&h.app().downloads);
        assert_eq!(rows.len(), 1, "the one download the chrome holds");
        assert_eq!(rows[0].name, "report.pdf", "the row says which file");
        assert_eq!(rows[0].status(), "1.0 MB of 4.0 MB", "and how far it has come");

        // Esc is the panel's own close, taken with no load in flight: the page never sees it, and the panel is down.
        // The strip stays by its own rule, a download still running in it.
        h.key(code::ESC);
        assert!(sent().is_empty(), "the panel took the Esc the page had");
        assert!(!h.app().downloads_open, "Esc closed the panel");
        assert!(h.app().strip.is_some(), "the running download's strip is up on its own");

        // The key is a toggle: it opens the panel again and closes it once more.
        h.press(code::Y, ctrl(true));
        assert!(h.app().downloads_open, "the same key opens it again");
        h.press(code::Y, ctrl(true));
        assert!(!h.app().downloads_open, "and takes it down again");
    }

    /// The command shows the panel on demand, with nothing downloaded and nothing running: it says so in one plain
    /// line rather than drawing an empty band over the page.
    #[test]
    fn the_downloads_panel_says_so_when_there_is_nothing_to_show() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        assert!(h.app().downloads.is_empty(), "no download news at all");
        assert!(h.app().strip.is_none());

        h.press(code::Y, ctrl(true));
        assert!(h.app().downloads_open, "the panel is up with nothing in it");
        let strip = h.app().strip.expect("and it is drawn all the same");
        let k = h.app().scale;
        let px = |v: f32| (v * k).round() as i32;
        assert_eq!(strip.h, px(DOWNLOAD_ROW_PX) + px(8.0), "one row, not the three a full panel takes");
        assert_eq!(panel_note(&h.app().downloads), Some(NO_DOWNLOADS), "the line that one row says");
        assert_eq!(NO_DOWNLOADS, "No downloads", "in the words a person reads");
        assert!(shown_rows(&h.app().downloads).is_empty(), "and nothing to move over");
        h.key(keys::KEY_PAGEDOWN);
        assert!(sent().iter().any(|c| c.contains("PageDown")), "the panel is an overlay, not a new focus: the page has its keys");

        h.key(code::ESC);
        assert!(sent().is_empty(), "the page never sees the panel's Esc");
        assert!(!h.app().downloads_open, "and Esc takes the empty panel down again");
        assert!(h.app().strip.is_none(), "with no download of its own nothing is left over the page");
    }

    /// The quit reaches the end a window close ends by: `Core::quit_requested()` is what the desktop host reads and
    /// answers with the same `event_loop.exit()` a `WindowEvent::CloseRequested` gets, so the flag is the whole path
    /// from the window. The press is the browser's own: the engine is asked for nothing and the page sees no key.
    #[test]
    fn ctrl_q_requests_the_same_end_a_window_close_gives() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        assert!(!h.core.quit_requested());
        h.press(code::Q, ctrl(false));
        assert!(h.core.quit_requested());
        assert!(sent().is_empty());
    }

    #[test]
    fn a_zoomed_page_says_so_in_the_rows_own_space() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use lucinanet_shortcuts::code;
        let mut h = window();
        // The row has no zoom button of its own (`one-bar.md` gives it back, forward, the tabs, the field, +, the
        // star and the menu): a zoomed page says so in the row's empty stretch, and the key puts it back.
        let (x, y) = centre(&placed(&mut h, Part::DragRegion));
        h.click(x, y);
        assert!(sent().is_empty(), "the readout is not a button, at 100 % or at any other");
        tell(&mut h, News::Zoom(150));
        assert_eq!(h.app().zoom, 150);
        h.click(x, y);
        assert!(sent().is_empty(), "nor is it one while the page is zoomed");
        h.press(code::N0, ctrl(false));
        assert_eq!(sent(), ["Zoom(Reset)"]);
    }

    #[test]
    fn the_star_toggles_the_bookmark_and_is_filled_while_the_page_is_bookmarked() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let (x, y) = centre(&placed(&mut h, Part::Star));
        assert!(!h.app().bookmarked);
        h.click(x, y);
        assert_eq!(sent(), ["ToggleBookmark"]);
        // The window does not guess: it shows what the engine says.
        assert!(!h.app().bookmarked);
        tell(&mut h, News::Bookmarked(true));
        assert!(h.app().bookmarked);
        h.click(x, y);
        assert_eq!(sent(), ["ToggleBookmark"]);
        tell(&mut h, News::Bookmarked(false));
        assert!(!h.app().bookmarked);
    }

    /// The ⋮ button is the settings page, in both chromes, and so is the `,` chord: one `Action` behind both, so the
    /// mouse and the key cannot go different ways. What `about:settings` holds is the engine's, as `about:home` is,
    /// so the window sends a load and shows nothing of its own.
    #[test]
    fn the_menu_button_and_the_comma_chord_open_the_settings_page() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // The fake engine logs its commands as `{:?}`, and `Url`'s Debug is the struct form, so the one way to
        // name the load asked for is the command itself.
        let settings = format!("{:?}", Cmd::Load(address::settings_url()));
        let went_to_settings = |log: &[String]| log.iter().any(|c| *c == settings);
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            let (x, y) = centre(&placed(&mut h, Part::Menu));
            h.click(x, y);
            let log = sent();
            assert_eq!(log, [settings.as_str()], "chrome {glass}: the button asked for something besides the settings");
            assert!(went_to_settings(&log), "chrome {glass}: the button is not the settings: {log:?}");
            // The chord. On a Mac this is Cmd+,: `desktop::mods_for` folds the command key into `ctrl`, so the
            // same bits are the Mac's Cmd and every other host's Ctrl.
            h.press(code::COMMA, ctrl(false));
            let log = sent();
            assert!(went_to_settings(&log), "chrome {glass}: Ctrl+, (Cmd+, folded) opens nothing: {log:?}");
            // And what is not the chord opens nothing: the bare key belongs to the field or the page, and the
            // modifiers no browser gives the settings with make different keys.
            for mods in [keys::Mods::default(), ctrl(true), keys::Mods { alt: true, ..keys::Mods::default() }] {
                h.press(code::COMMA, mods);
                let log = sent();
                assert!(!went_to_settings(&log), "chrome {glass}: {mods:?}+comma opened the settings: {log:?}");
            }
        }
    }

    #[test]
    fn ctrl_d_is_the_star_even_while_typing_in_the_field() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.press(code::D, ctrl(false));
        assert_eq!(sent(), ["ToggleBookmark"]);
        // In the address field, too: the press is taken, and no letter is typed.
        h.press(code::L, ctrl(false));
        h.press(code::D, ctrl(false));
        assert_eq!(sent(), ["ToggleBookmark"]);
        assert!(!h.app().address.text.ends_with('d'));
        // The page never sees Ctrl+D.
        assert!(!sent().iter().any(|c| c.starts_with("Key")));
        // Ctrl+Shift+T, reopen-closed-tab, is still taken and still nothing (Ctrl+Shift+O became the bookmarks panel: LN-C129).
        h.press(code::T, ctrl(true));
        assert!(sent().is_empty());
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

    /// What the classic row shows in a whole rectangle, so that a control read before and after a switch is read the
    /// same way both times. One pixel of a glyph can land on a hole punched in it; none of them can miss the ink.
    fn painted(h: &Harness<Browser>, b: &Rect) -> Vec<Rgb> {
        (b.y..b.bottom())
            .flat_map(|y| (b.x..b.right()).map(move |x| shown(h, x, y).expect("the row is on the screen")))
            .collect()
    }

    /// The pointer off the row, and the frame redrawn for it: a control's plate warms under it (`draw_icon`), and a
    /// [`Harness::click`] leaves the pointer exactly where it pressed, so the resting row has to be went back to.
    fn rest(h: &mut Harness<Browser>) {
        h.core.input(Input::Move(-1, -1));
        h.core.paint();
    }

    /// The control's own plate, read at the bottom of its square where no glyph reaches (`draw_icon` centres a Lucide
    /// icon of 9/14 of the box inside it). A point the stroke misses is this colour, which is how a control says it is a
    /// drawing on a plate rather than a filled square.
    fn plate(h: &Harness<Browser>, r: &Rect) -> Rgb {
        shown(h, r.x + r.w / 2, r.bottom() - 2).expect("the control's square is on the screen")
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

    fn options() -> Vec<SelectItem> {
        let option = |id, label: &str, disabled| SelectItem::Option { id, label: label.into(), disabled };
        vec![
            option(0, "none", false),
            SelectItem::Group("Fruit".into()),
            option(1, "apple", false),
            option(2, "pear", true),
            option(3, "plum", false),
        ]
    }

    #[test]
    fn a_select_list_moves_over_what_can_be_chosen() {
        let mut menu = Menu::new(options(), &[1], (0, 0, 100, 20));
        assert_eq!(menu.chosen(), Some(1));
        // The disabled pear is passed over, and the end stays the end.
        assert_eq!(menu.key(keys::KEY_DOWN), None);
        assert_eq!(menu.chosen(), Some(3));
        menu.key(keys::KEY_DOWN);
        assert_eq!(menu.chosen(), Some(3));
        // Up passes the pear and the group's label.
        menu.key(keys::KEY_UP);
        menu.key(keys::KEY_UP);
        assert_eq!(menu.chosen(), Some(0));
        menu.key(keys::KEY_END);
        assert_eq!(menu.key(keys::KEY_ENTER), Some(Answer::Chose(3)));
        assert_eq!(menu.key(keys::KEY_ESC), Some(Answer::Cancel));
        // Nothing chosen yet: the first that can be.
        assert_eq!(Menu::new(options(), &[], (0, 0, 1, 1)).chosen(), Some(0));
    }

    #[test]
    fn a_select_list_answers_a_click_or_cancels_outside() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let select = |id| {
            News::Control(Some(Control::Select { id, at: (100, 50, 200, 30), items: options(), selected: vec![0] }))
        };
        tell(&mut h, select(3));
        let row = ui_px(28.0);
        let (x, y) = (h.app().page_rect.x + 150, h.app().page_rect.y + 80);
        // The fifth row is plum.
        h.click(x, y + row * 4 + row / 2);
        assert_eq!(sent(), ["Answer(3, Chose(3))"]);
        tell(&mut h, select(4));
        // The disabled row does nothing; a press elsewhere cancels and goes no further.
        h.click(x, y + row * 3 + row / 2);
        assert!(sent().is_empty());
        h.click(x + 900, y + 500);
        assert_eq!(sent(), ["Answer(4, Cancel)"]);
        tell(&mut h, select(5));
        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_ENTER);
        assert_eq!(sent(), ["Answer(5, Chose(1))"]);
        // Scripted: by the option's label; a disabled one cannot be.
        tell(&mut h, select(6));
        h.core.message(Msg::Script("dialog text pear".into()));
        h.core.message(Msg::Script("dialog text plum".into()));
        h.core.message(Msg::Script("dialog ok".into()));
        assert_eq!(sent(), ["Answer(6, Chose(3))"]);
    }

    /// The pixel path, both ways: the page is handed the device pixels as the window measured them, and what
    /// owns the pointer — a list, or the bar above the page — is left to the notch path it has always had.
    #[test]
    fn a_wheel_of_pixels_goes_to_the_page_and_a_list_keeps_its_rows() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let (px, py) = (h.app().page_rect.x + 400, h.app().page_rect.y + 300);
        // Both axes, unrounded, in the page's own pixels.
        assert!(h.app().wheel_pixels(-3.25, 61.0, (px as f32, py as f32)), "the page has the pointer");
        assert_eq!(sent(), ["Wheel { dx: -3.25, dy: 61.0, x: 400.0, y_at: 300.0 }"]);

        // Above the page is the bar's: the window is asked for notches, and the page is not spoken to.
        let over_bar = h.app().page_rect.y - 10;
        assert!(!h.app().wheel_pixels(0.0, -40.0, (px as f32, over_bar as f32)), "the bar has the pointer");
        assert!(sent().is_empty());

        // A `<select>`'s list, wherever the pointer is over it: it moves by rows, and the page keeps still.
        let many = |n: usize| -> Vec<SelectItem> {
            (0..n).map(|id| SelectItem::Option { id, label: format!("o{id}"), disabled: false }).collect()
        };
        let select = |id| {
            News::Control(Some(Control::Select { id, at: (100, 50, 200, 30), items: many(15), selected: vec![0] }))
        };
        tell(&mut h, select(7));
        let menu = h.app().control.as_ref().expect("the tab asks").menu.as_ref().expect("a list, not a dialog");
        let (lx, ly) = (menu.rect.x + menu.rect.w / 2, menu.rect.y + menu.rect.h / 2);
        assert!(!h.app().wheel_pixels(0.0, -120.0, (lx as f32, ly as f32)), "the list has the pointer");
        assert!(sent().is_empty(), "nothing reaches the page while the shown tab asks");
        // The fallback that answer asks for: three notches are three rows, and the page still hears nothing.
        h.core.input(Input::Move(lx, ly));
        h.core.paint();
        h.wheel(-3);
        assert_eq!(h.app().control.as_ref().unwrap().menu.as_ref().unwrap().top, 3);
        assert!(sent().is_empty());
    }

    #[test]
    fn dialog_keys() {
        assert_eq!(dialog_key(keys::KEY_ENTER), Some(true));
        assert_eq!(dialog_key(keys::KEY_KPENTER), Some(true));
        assert_eq!(dialog_key(keys::KEY_ESC), Some(false));
        assert_eq!(dialog_key(keys::KEY_DOWN), None);
    }

    #[test]
    fn script_lines_drive_the_tabs() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.core.message(Msg::Script("newtab example.org".into()));
        assert!(sent().iter().any(|c| c.starts_with("NewTab(Some") && c.contains("example.org")));
        h.core.message(Msg::Script("newtab".into()));
        assert_eq!(sent(), ["NewTab(None)"]);
        h.core.message(Msg::Script("tab 2".into()));
        assert_eq!(sent(), ["SelectTab(2)"]);
        h.core.message(Msg::Script("closetab".into()));
        assert_eq!(sent(), ["CloseTab(1)"]);
    }

    fn entry(url: &str, title: &str) -> lucinanet_omnibox::HistoryEntry {
        lucinanet_omnibox::HistoryEntry {
            url: url.into(),
            title: title.into(),
            visit_count: 10,
            typed_count: 5,
            last_visit_us: now_us(),
        }
    }

    /// The window with the address field focused and `text` typed into it.
    fn typing(text: &str) -> Harness<Browser> {
        let mut h = window();
        h.press(KEY_L, ctrl(false));
        h.type_str(text);
        h
    }

    fn marked(url: &str, title: &str) -> lucinanet_omnibox::BookmarkEntry {
        lucinanet_omnibox::BookmarkEntry { url: url.into(), title: title.into(), folder_path: "Other Bookmarks".into() }
    }

    #[test]
    fn the_bookmarks_the_engine_found_are_rows_of_the_dropdown() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("news");
        let id = h.app().omni.latest_query();
        tell(&mut h, News::BookmarkHits { id, entries: vec![marked("https://news.example.org/", "World News")] });
        let rows = h.app().omni.dropdown.as_ref().unwrap().rows().to_vec();
        assert!(rows.iter().any(|r| r.kind == lucinanet_omnibox::Kind::Bookmark && r.url.as_str() == "https://news.example.org/"), "{rows:?}");
        // An answer for text that has moved on is ignored.
        h.type_str("x");
        tell(&mut h, News::BookmarkHits { id, entries: vec![marked("https://old.example.org/", "Old")] });
        assert!(h.app().omni.dropdown.as_ref().unwrap().rows().iter().all(|r| r.url.as_str() != "https://old.example.org/"));
    }

    fn answer(h: &mut Harness<Browser>, entries: Vec<lucinanet_omnibox::HistoryEntry>) {
        let id = h.app().omni.latest_query();
        tell(h, News::HistoryHits { id, entries });
    }

    #[test]
    fn typing_in_the_bar_opens_the_dropdown_and_asks_the_engine_for_pages() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("rust");
        let asked = sent();
        assert!(asked.last().unwrap().starts_with("HistoryQuery") && asked.last().unwrap().contains("\"rust\""), "{asked:?}");
        // The search row is there before the history answers.
        let rows = h.app().omni.dropdown.as_ref().unwrap().rows().len();
        assert_eq!(rows, 1);
        answer(&mut h, vec![entry("https://rust-lang.org/", "Rust Programming Language")]);
        assert_eq!(h.app().omni.dropdown.as_ref().unwrap().rows().len(), 2);
        // Clearing the field closes it and asks nothing.
        h.press(keys::KEY_A, ctrl(false));
        h.key(keys::KEY_BACKSPACE);
        assert!(h.app().omni.dropdown.is_none());
    }

    #[test]
    fn the_arrows_choose_a_row_and_enter_opens_it_as_a_typed_address() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("rust");
        answer(&mut h, vec![entry("https://rust-lang.org/", "Rust Programming Language")]);
        sent();
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().address.text, "https://rust-lang.org/");
        h.key(keys::KEY_UP);
        assert_eq!(h.app().address.text, "rust");
        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_ENTER);
        let loaded = sent();
        assert_eq!(loaded.len(), 1, "{loaded:?}");
        assert!(loaded[0].starts_with("LoadTyped") && loaded[0].contains("rust-lang.org") && loaded[0].contains("search: false"), "{loaded:?}");
        assert!(h.app().omni.dropdown.is_none());
        assert_eq!(h.app().address.text, "https://rust-lang.org/");
    }

    /// A window on the blank page shows an empty field (and its placeholder), not "about:blank".
    #[test]
    fn a_window_on_the_blank_page_has_an_empty_address_field() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        let mut h = Harness::new(Browser::with_chrome(Arc::new(|_| {}), crate::address::blank_url(), fake, classic), 1920, 1080);
        assert!(h.app().address.text.is_empty(), "{:?}", h.app().address.text);
    }

    /// The start page is a place to type rather than an address: the field is empty, the mark at its end is the search
    /// glass and not the amber warning an empty address would otherwise earn, and the tab is still a new one until the
    /// page says its own name. The glass chrome is told the same, since it reads the row's state (`glass_state`).
    #[test]
    fn the_start_page_shows_an_empty_field_and_no_warning_mark() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        let first = crate::address::start_url(None);
        let mut h = Harness::new(Browser::with_chrome(Arc::new(|_| {}), first, fake, classic), 1920, 1080);
        let text = h.app().address.text.clone();
        let home = h.app().at_home();
        assert!(text.is_empty(), "the field holds the placeholder, not {text:?}");
        assert!(home, "a window with no tabs of the engine's is on the page it was opened on");
        assert_eq!(Mark::of(false, &text, home), Mark::Search, "the glass, not the warning");
        let blank = TabInfo { id: 7, title: String::new(), url: crate::address::HOME_URL.into(), registrable_domain: None, loading: false };
        assert_eq!(tab_label(&blank), "New tab", "a start page tab has no address to name itself with");
        // The engine's own address for it stays out of the field, and the glass chrome is told where it is.
        tell(&mut h, News::Url(crate::address::HOME_URL.into()));
        assert!(h.app().address.text.is_empty(), "{:?}", h.app().address.text);
        let named = TabInfo { id: 7, title: "LucinaNet".into(), url: crate::address::HOME_URL.into(), registrable_domain: None, loading: false };
        tell(&mut h, News::Tabs { tabs: vec![named], active: 7 });
        assert!(h.app().glass_state().home);
        assert_eq!(tab_label(&h.app().tabs[0]), "LucinaNet", "and the tab takes the page's title once it has one");
        // A plain page is the warning again: the start page's rule says nothing about it.
        assert_eq!(Mark::of(false, "http://example.com/", false), Mark::NotSecure);
        assert_eq!(Mark::of(false, "", false), Mark::NotSecure, "an empty field off the start page is what it always was");
    }

    /// With no search engine, Enter on text that is not an address loads nothing, sends nothing, and says why.
    #[test]
    fn enter_on_a_search_with_no_engine_sends_nothing_and_says_so() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.app().omni.engines = crate::address::Engines::none();
        h.press(KEY_L, ctrl(false));
        h.type_str("rust lang");
        sent();
        h.key(keys::KEY_ENTER);
        let after = sent();
        assert!(!after.iter().any(|c| c.starts_with("LoadTyped") || c.starts_with("Load")), "{after:?}");
        let note = h.app().note.as_ref().map(|(text, _)| text.clone()).expect("the bar says why");
        assert!(note.contains("No search engine"), "{note}");
        assert!(h.app().omni.dropdown.is_none());
    }

    /// LN-C119: `javascript:` in the bar is refused: nothing is loaded or sent, the bar says why, the field shakes.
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

    #[test]
    fn enter_on_the_first_row_reads_the_field_and_a_search_is_marked_as_one() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("lucina os");
        sent();
        h.key(keys::KEY_ENTER);
        let loaded = sent();
        assert!(loaded[0].starts_with("LoadTyped") && loaded[0].contains("lucina+os") && loaded[0].contains("search: true"), "{loaded:?}");
        let mut h = typing("example.com");
        sent();
        h.key(keys::KEY_ENTER);
        let loaded = sent();
        assert!(loaded[0].contains("example.com") && loaded[0].contains("search: false"), "{loaded:?}");
    }

    #[test]
    fn escape_puts_the_pages_address_back_and_closes_the_dropdown() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("rust");
        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_ESC);
        assert!(h.app().omni.dropdown.is_none());
        assert_eq!(h.app().address.text, "https://example.com/1");
        // With nothing open the key is not the dropdown's: it reaches no page either, as the field has the keyboard.
        sent();
        h.key(keys::KEY_ESC);
        assert!(sent().is_empty());
    }

    #[test]
    fn a_click_on_a_row_opens_it_and_a_click_elsewhere_closes_the_dropdown() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("rust");
        answer(&mut h, vec![entry("https://rust-lang.org/", "Rust Programming Language")]);
        let at = h.app().omni_at.expect("the dropdown is drawn");
        sent();
        // Two rows: the second is the history page.
        h.click(at.x + 20, at.y + at.h / 2 + at.h / 4);
        let loaded = sent();
        assert!(loaded.iter().any(|c| c.starts_with("LoadTyped") && c.contains("rust-lang.org")), "{loaded:?}");
        assert!(!loaded.iter().any(|c| c.starts_with("Button")), "the page gets no part of the click: {loaded:?}");
        let mut h = typing("rust");
        h.click(900, 700);
        assert!(h.app().omni.dropdown.is_none());
    }

    #[test]
    fn a_page_the_history_knows_completes_the_typed_text_until_the_person_types_on() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("exam");
        answer(&mut h, vec![entry("https://example.com/", "Example")]);
        assert_eq!(h.app().address.text, "example.com/");
        assert_eq!((h.app().address.anchor, h.app().address.cursor), (4, 12));
        // Typing the next letter replaces the selected tail.
        h.type_str("p");
        assert_eq!(h.app().address.text, "examp");
        // A late answer for text that has moved on completes nothing.
        let stale = h.app().omni.latest_query() - 1;
        tell(&mut h, News::HistoryHits { id: stale, entries: vec![entry("https://example.com/", "Example")] });
        assert_eq!(h.app().address.text, "examp");
        // Enter on a completion opens the completed address.
        let mut h = typing("exam");
        answer(&mut h, vec![entry("https://example.com/", "Example")]);
        sent();
        h.key(keys::KEY_ENTER);
        let loaded = sent();
        assert!(loaded[0].starts_with("LoadTyped") && loaded[0].contains("example.com"), "{loaded:?}");
    }

    /// What the fake engine logged for the `LoadTyped`, as `scheme://host/path?query search=<bool>` (its log is the Debug text).
    fn loaded_typed(log: &[String]) -> String {
        let line = log.iter().find(|c| c.starts_with("LoadTyped")).unwrap_or_else(|| panic!("nothing was loaded: {log:?}"));
        let between = |from: &str, to: &str| line.split_once(from).and_then(|(_, rest)| rest.split_once(to)).map_or(String::new(), |(x, _)| x.to_owned());
        let query = between("query: Some(\"", "\"");
        format!("{}://{}{}{} {}", between("scheme: \"", "\""), between("Domain(\"", "\""), between("path: \"", "\""), if query.is_empty() { String::new() } else { format!("?{query}") }, between("search: ", " "))
    }

    #[test]
    fn enter_on_one_letter_opens_the_most_visited_origin_over_the_scheme_the_history_has() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // One letter, a most-visited origin: the field shows the completion and Enter opens that origin, not a search.
        let mut h = typing("w");
        answer(&mut h, vec![entry("https://wikipedia.org/wiki/Rust", "Rust")]);
        assert_eq!(h.app().address.text, "wikipedia.org/");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        let load = loaded_typed(&log);
        assert_eq!(load, "https://wikipedia.org/ false");
        // The origin has only an http entry: it is opened as stored, never over a scheme the history does not have.
        let mut h = typing("o");
        answer(&mut h, vec![entry("http://old.example/page", "Old")]);
        assert_eq!(h.app().address.text, "old.example/");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        let load = loaded_typed(&log);
        assert_eq!(load, "http://old.example/ false");
    }

    #[test]
    fn enter_on_one_letter_with_no_history_searches_as_before() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("w");
        answer(&mut h, vec![]);
        assert_eq!(h.app().address.text, "w");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        let load = loaded_typed(&log);
        assert_eq!(load, "https://duckduckgo.com/html/?q=w true");
    }

    #[test]
    fn a_letter_that_is_a_keyword_is_not_completed_and_enter_keeps_the_keyword() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        // The shipped default engine has the keyword "ddg": history for an origin that starts with it does not take it over.
        let mut h = typing("ddg");
        answer(&mut h, vec![entry("https://ddgfan.example/", "Fan")]);
        assert_eq!(h.app().address.text, "ddg");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        let load = loaded_typed(&log);
        assert_eq!(load, "https://duckduckgo.com/html/?q=ddg true");
        // With text after the keyword the keyword searches, completion or not.
        let mut h = typing("ddg rust");
        answer(&mut h, vec![entry("https://ddgfan.example/", "Fan")]);
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        assert_eq!(loaded_typed(&log), "https://duckduckgo.com/html/?q=rust true", "{log:?}");
    }

    #[test]
    fn delete_on_a_completion_makes_enter_search_the_letter() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("w");
        answer(&mut h, vec![entry("https://wikipedia.org/", "Wikipedia")]);
        assert_eq!(h.app().address.text, "wikipedia.org/");
        // Delete removes the selected tail, as it does for any completion; the same answer again does not bring it back.
        h.key(keys::KEY_DELETE);
        answer(&mut h, vec![entry("https://wikipedia.org/", "Wikipedia")]);
        assert_eq!(h.app().address.text, "w");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        let load = loaded_typed(&log);
        assert_eq!(load, "https://duckduckgo.com/html/?q=w true");
    }

    #[test]
    fn two_letters_complete_and_open_the_same_way() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("wi");
        answer(&mut h, vec![entry("https://wikipedia.org/", "Wikipedia")]);
        assert_eq!(h.app().address.text, "wikipedia.org/");
        sent();
        h.key(keys::KEY_ENTER);
        let log = sent();
        assert_eq!(loaded_typed(&log), "https://wikipedia.org/ false", "{log:?}");
    }

    #[test]
    fn deleting_a_letter_completes_nothing() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("examx");
        h.key(keys::KEY_BACKSPACE);
        answer(&mut h, vec![entry("https://example.com/", "Example")]);
        assert_eq!(h.app().address.text, "exam");
    }

    fn glass_window(left_inset: f32) -> Harness<Browser> {
        let first = Url::parse("https://example.com/").unwrap();
        let chrome = chrome::Settings { mode: Mode::Glass, left_inset };
        let mut h = Harness::new(Browser::with_chrome(Arc::new(|_| {}), first, fake, chrome), 1366, 768);
        tell(&mut h, News::Tabs { tabs: tabs(3), active: 2 });
        tell(&mut h, News::History { back: true, forward: true });
        sent();
        h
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

    #[test]
    fn the_classic_chrome_draws_no_glass_and_the_default_is_the_platforms() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        assert_eq!(h.app().chrome.mode, Mode::Classic);
        assert_eq!(chrome::Settings::default().mode, chrome::default_mode(cfg!(target_os = "macos")));
        assert!(h.app().glass.is_none());
        assert_eq!(h.app().page_rect.y, ui_px(44.0), "one row, in the classic chrome too");
        assert!(h.app().glass_stats().is_none());
    }

    #[test]
    fn one_row_in_the_classic_chrome_too() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for (n, glass) in [(1, false), (3, false), (12, false), (3, true)] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            tell(&mut h, News::Tabs { tabs: tabs(n), active: 1 });
            let (y, k) = (h.app().page_rect.y, h.app().scale);
            assert_eq!(y, (44.0 * k).round() as i32, "{n} tabs, glass {glass}: still one row");
        }
    }

    #[test]
    fn glass_clicks_land_on_what_is_drawn_and_send_the_same_commands() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        let l = h.app().layout.clone();
        let k = h.app().scale;
        assert!((l.band_h * k) as i32 <= h.app().page_rect.y, "the page starts under the row");
        assert!(h.app().glass_stats().is_some_and(|(draws, ..)| draws >= 1), "and the row was drawn");
        // The tab capsules: a click on the slot selects it, on its close mark closes it.
        let t = l.placed(Part::Tab(0)).expect("the first tab");
        h.click(centre(&t).0 - ui_px(12.0), centre(&t).1);
        assert_eq!(sent(), ["SelectTab(1)"]);
        h.click(close_centre(&t).0, close_centre(&t).1);
        assert_eq!(sent(), ["CloseTab(1)"]);
        let t = l.placed(Part::Tab(2)).expect("the third tab");
        h.click(close_centre(&t).0, close_centre(&t).1);
        assert_eq!(sent(), ["CloseTab(3)"]);
        // + opens a tab, the arrows and the field's own reload go to the engine.
        h.click(centre(&l.placed(Part::NewTab).expect("+")).0, centre(&l.placed(Part::NewTab).expect("+")).1);
        assert_eq!(sent(), ["NewTab(None)"]);
        h.click(centre(&l.placed(Part::Back).expect("back")).0, centre(&l.placed(Part::Back).expect("back")).1);
        assert_eq!(sent(), ["Back"]);
        h.click(centre(&l.placed(Part::Forward).expect("forward")).0, centre(&l.placed(Part::Forward).expect("forward")).1);
        assert_eq!(sent(), ["Forward"]);
        h.click(centre(&l.placed(Part::FieldReload).expect("reload")).0, centre(&l.placed(Part::FieldReload).expect("reload")).1);
        assert_eq!(sent(), ["Reload"]);
        // The row's own empty stretch is nothing to the page and nothing to the engine.
        let d = l.placed(Part::DragRegion).expect("the drag region");
        h.click(centre(&d).0, centre(&d).1);
        assert!(sent().is_empty());
        assert!(h.app().drags_window(centre(&d).0, centre(&d).1), "and a window host may drag there");
    }

    /// The glass canvas's pixels of a rectangle, to compare what the row shows before and after.
    fn band_pixels(h: &mut Harness<Browser>, b: &Rect) -> Vec<u32> {
        let g = h.app().glass.as_ref().expect("a glass window draws the glass");
        let mut v = Vec::new();
        for y in b.y..b.bottom() {
            for x in b.x..b.right() {
                v.push(g.pixel(x as u32, y as u32));
            }
        }
        v
    }

    #[test]
    fn the_glass_star_is_the_same_press_as_ctrl_d_and_draws_what_the_engine_says() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        use lucinanet_shortcuts::code;
        let mut h = glass_window(0.0);
        let k = h.app().scale;
        let star = placed(&mut h, Part::Star);
        let (x, y) = centre(&star);
        let plain = band_pixels(&mut h, &rect(&star));
        h.click(x, y);
        assert_eq!(sent(), ["ToggleBookmark"], "the star goes to the engine, as in the classic row");
        assert!(!h.app().bookmarked, "and the window does not guess the outcome");
        tell(&mut h, News::Bookmarked(true));
        assert!(h.app().bookmarked);
        assert_ne!(band_pixels(&mut h, &rect(&star)), plain, "the glass shows the page's bookmark");
        h.click(x, y);
        assert_eq!(sent(), ["ToggleBookmark"]);
        tell(&mut h, News::Bookmarked(false));
        assert!(!h.app().bookmarked);
        // Ctrl+D is the very same press.
        h.press(code::D, ctrl(false));
        assert_eq!(sent(), ["ToggleBookmark"]);
        let _ = k;
    }

    #[test]
    fn glass_address_field_takes_the_keys_through_the_existing_editor() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [true, false] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            let field = placed(&mut h, Part::Field);
            let (x, y) = centre(&field);
            h.click(x, y);
            assert!(h.app().typing, "a click in the field's text area focuses it, glass {glass}");
            h.app().address.select_all();
            h.type_str("wiki.org");
            h.key(keys::KEY_ENTER);
            assert!(sent().iter().any(|c| c.starts_with("LoadTyped") && c.contains("wiki.org")), "glass {glass}: {:?}", sent());
        }
    }

    /// A press held in the field that already has the keys is the editor's, and must reach it: the row's
    /// own `hit` taking it is a caret that never moves and a selection that never opens, which is what a
    /// held click on the address is for (and, on a Mac, all that is left to select with once AppKit's
    /// titlebar band is off the row — `desktop.rs`'s `set_window_movable`). The press puts the caret
    /// where it landed; the drag then selects from there to where the pointer left it.
    #[test]
    fn a_press_held_in_the_editing_field_selects_the_address() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            h.press(KEY_L, ctrl(false));
            h.type_str("example.com/wiki/lucinanet/the/quick/brown/fox/jumps/over");
            let text = h.app().address.text.clone();
            assert_eq!((h.app().address.anchor, h.app().address.cursor), (text.len(), text.len()), "typing leaves a caret at the end, glass {glass}");
            // Two points a fraction of the field apart, both inside an address this long at either
            // scale: the field's own text strip starts 10 dp in and runs past the quarter.
            let field = placed(&mut h, Part::Field);
            let y = centre(&field).1;
            let at = |of: f32| (field.x + field.w * of).round() as i32;
            let (press, release) = (at(0.02), at(0.25));
            h.core.input(Input::Move(press, y));
            h.core.input(Input::Down(press, y));
            let (anchor, cursor) = (h.app().address.anchor, h.app().address.cursor);
            assert_eq!(anchor, cursor, "the press is a caret and not a selection, glass {glass}: {anchor}..{cursor}");
            assert!(cursor < text.len(), "the press moved the caret off the end, so the editor had it, glass {glass}: {cursor} of {}", text.len());
            h.core.input(Input::Move(release, y));
            let (anchor, cursor) = (h.app().address.anchor, h.app().address.cursor);
            assert!(anchor < cursor, "the held drag selected, glass {glass}: {anchor}..{cursor}");
            assert!(cursor < text.len(), "with the drag's own end, not the whole address, glass {glass}: {cursor} of {}", text.len());
            h.core.input(Input::Up(release, y));
            assert_eq!((h.app().address.anchor, h.app().address.cursor), (anchor, cursor), "the release leaves the selection, glass {glass}");
        }
    }

    #[test]
    fn every_control_the_glass_bar_draws_does_something() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        tell(&mut h, News::Zoom(150));
        sent();
        let parts: Vec<Placed> = h.app().layout.parts.clone();
        for b in &parts {
            // The row's empty stretch draws the zoom readout; it is not a control. The shown tab (id 2, index 1)
            // has nothing to do, as in the classic row.
            if matches!(b.part, Part::DragRegion | Part::Tab(1)) {
                continue;
            }
            // A fresh window for each, so one click's focus does not hide the next one's effect.
            let mut h = glass_window(0.0);
            tell(&mut h, News::Zoom(150));
            sent();
            let (x, y) = centre(b);
            h.click(x, y);
            // A click answers with a command, or with the field's keys, or with what the row has to say.
            let acted = !sent().is_empty() || h.app().typing || h.app().note.is_some();
            assert!(acted, "{:?} is drawn and does nothing", b.part);
        }
    }

    #[test]
    fn the_left_inset_moves_the_row_and_leaves_its_own_space_free() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut a = glass_window(0.0);
        let mut b = glass_window(76.0);
        let (la, lb) = (a.app().layout.clone(), b.app().layout.clone());
        let (ta, tb) = (la.placed(Part::Tab(0)).expect("a tab"), lb.placed(Part::Tab(0)).expect("a tab"));
        // The inset is the room the host's own window buttons take, padding included, so the tabs move by what is
        // left of it after the row's own side padding.
        assert_eq!((tb.x - ta.x) / b.app().scale, 76.0 - crate::onebar::PAD, "the row of tabs moves into the inset's room");
        assert_eq!(a.app().page_rect, b.app().page_rect, "the page does not move");
        // The inset's own middle is free of controls in the window that has it, and is the first tab in the one that has not.
        let x = ui_px(38.0) as f32;
        let y = ta.cy();
        assert!(matches!(la.part_at(x, y), Some(Part::Back | Part::Forward)), "without the inset that point is one of the arrows");
        assert_eq!(lb.part_at(x, y), None, "with the inset it is free");
        b.click(x as i32, y as i32);
        assert!(sent().is_empty(), "the inset is free of tabs");
        let (x, y) = centre(&tb);
        b.click(x, y);
        assert_eq!(sent(), ["SelectTab(1)"]);
    }

    #[test]
    fn the_glass_bar_is_not_drawn_again_when_nothing_changed() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        // A loading page is a change every frame (its line moves); this is about a row that shows the same thing.
        tell(&mut h, News::Loading(false));
        h.core.paint();
        let (draws, ..) = h.app().glass_stats().unwrap();
        let page = h.app().page_rect;
        for _ in 0..5 {
            // The toolkit skips the draw pass when nothing went dirty, so a bare second `paint` never reaches
            // the bars. A click in the page draws the window again and changes nothing the bar shows.
            h.click(page.x + 10, page.y + 10);
        }
        let (after, cached, ..) = h.app().glass_stats().unwrap();
        assert_eq!(after, draws, "five more passes, no new draw of the bars");
        assert!(cached >= 1, "and they were found unchanged");
        assert!(h.app().glass.as_ref().unwrap().backdrop.blurs <= 2, "the backdrop was not blurred again either");
    }

    #[test]
    fn page_clicks_are_not_shifted_in_either_chrome_and_the_engine_has_the_page_rectangle() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            let r = h.app().page_rect;
            let k = h.app().scale;
            assert!(r.y > 0 && r.w > 0 && r.h > 0);
            // The engine was started with exactly the page rectangle and the toolkit's scale; a window that changes
            // size afterwards says the page again, and again, through `Cmd::Resize`.
            let (w, hh) = h.app().page.lock().map(|p| (p.w as i32, p.h as i32)).unwrap();
            assert_eq!((w, hh), (r.w, r.h), "glass {glass}");
            assert!(k > 0.0);
            sent();
            // A press 10 px right of and 20 px below the page's corner reaches the engine at (10, 20), whatever the bars above.
            h.click(r.x + 10, r.y + 20);
            let cmds = sent();
            assert!(cmds.iter().any(|c| c == "Button { down: true, x: 10.0, y: 20.0 }"), "glass {glass}: {cmds:?}");
            // And one in the bars' band is the page's no more.
            h.click(r.x + 10, r.y - 3);
            assert!(!sent().iter().any(|c| c.starts_with("Button")), "glass {glass}");
        }
    }

    /// LN-C123: two engines, as a later settings wire-up will hand them over (the UI builds `Engines` from the shipped
    /// settings today, which hold one).
    fn two_engines() -> crate::address::Engines {
        let mut settings = lucinanet_settings::Settings::default();
        settings.search.engines.push(lucinanet_settings::Engine {
            id: "second".to_owned(),
            name: "Second".to_owned(),
            keyword: Some("sec".to_owned()),
            template: "https://second.test/?q={searchTerms}".to_owned(),
            suggest_url: None,
        });
        crate::address::Engines::from_settings(&settings)
    }

    fn shift() -> keys::Mods {
        keys::Mods { shift: true, ..keys::Mods::default() }
    }

    /// The bar with two engines, `text` typed in it.
    fn typing_with_two_engines(text: &str) -> Harness<Browser> {
        let mut h = window();
        h.app().omni.engines = two_engines();
        h.press(KEY_L, ctrl(false));
        h.type_str(text);
        h
    }

    #[test]
    fn shift_return_is_read_from_the_pending_key_and_nothing_else() {
        let enter = |mods| Some(Input::Key(Press { code: keys::KEY_ENTER, mods }));
        assert!(shift_return(enter(shift())));
        assert!(shift_return(Some(Input::Key(Press { code: keys::KEY_KPENTER, mods: shift() }))));
        assert!(!shift_return(enter(keys::Mods::default())));
        assert!(!shift_return(enter(keys::Mods { shift: true, ctrl: true, ..keys::Mods::default() })));
        assert!(!shift_return(Some(Input::Key(Press { code: keys::KEY_DOWN, mods: shift() }))));
        assert!(!shift_return(Some(Input::Move(1, 1))));
        assert!(!shift_return(None));
    }

    #[test]
    fn shift_enter_in_the_bar_searches_the_second_engine_with_the_typed_text() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing_with_two_engines("lucina os");
        sent();
        h.press(keys::KEY_ENTER, shift());
        let log = sent();
        assert_eq!(loaded_typed(&log), "https://second.test/?q=lucina+os true", "{log:?}");
        assert_eq!(log.iter().filter(|c| c.starts_with("Load")).count(), 1, "{log:?}");
        // Plain Enter on the same text still goes to the default engine.
        let mut h = typing_with_two_engines("lucina os");
        sent();
        h.key(keys::KEY_ENTER);
        assert_eq!(loaded_typed(&sent()), "https://duckduckgo.com/html/?q=lucina+os true");
    }

    #[test]
    fn typing_alone_sends_nothing_to_either_engine() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let _h = typing_with_two_engines("lucina os");
        let log = sent();
        assert!(!log.iter().any(|c| c.starts_with("Load")), "{log:?}");
    }

    #[test]
    fn shift_enter_with_one_engine_is_exactly_enter() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing("lucina os");
        sent();
        h.press(keys::KEY_ENTER, shift());
        assert_eq!(loaded_typed(&sent()), "https://duckduckgo.com/html/?q=lucina+os true");
    }

    #[test]
    fn shift_enter_on_an_address_opens_it_and_a_completion_or_row_is_not_used_for_a_search() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing_with_two_engines("example.com");
        sent();
        h.press(keys::KEY_ENTER, shift());
        assert_eq!(loaded_typed(&sent()), "https://example.com/ false");
        // An inline completion is left out of the search: the second engine gets "exam".
        let mut h = typing_with_two_engines("exam");
        answer(&mut h, vec![entry("https://example.com/", "Example")]);
        assert_eq!(h.app().address.text, "example.com/");
        sent();
        h.press(keys::KEY_ENTER, shift());
        assert_eq!(loaded_typed(&sent()), "https://second.test/?q=exam true");
    }

    #[test]
    fn shift_enter_of_javascript_is_refused_and_shakes_like_enter() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = typing_with_two_engines("javascript:alert(1)");
        sent();
        h.press(keys::KEY_ENTER, shift());
        let after = sent();
        assert!(!after.iter().any(|c| c.starts_with("Load")), "{after:?}");
        let note = h.app().note.as_ref().map(|(text, _)| text.clone()).expect("the bar says why");
        assert!(note.contains("javascript:"), "{note}");
        assert!(h.app().refused_at.is_some());
    }

    /// LN-C125, red first: the hint of an empty field is what the engines make it. Both chromes draw the `TextEdit`'s
    /// placeholder (classic through the toolkit, glass into its own frame), so this reads the one value the row shows
    /// after the omnibox's engines change.
    #[test]
    fn the_empty_field_hint_follows_the_engines_the_omnibox_holds() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            assert_eq!(h.app().address.placeholder, "Search or enter an address", "glass {glass}: the shipped engines search");
            h.app().omni.engines = crate::address::Engines::none();
            // A key, not `paint` on its own: the core only runs a pass when something has asked for one, and a bare
            // `paint` after a field the app cannot see change would draw the old frame. Esc with the field not focused
            // is the one input that takes the row to no action at all.
            h.key(keys::KEY_ESC);
            let hint = h.app().address.placeholder.clone();
            assert!(!hint.contains("Search"), "glass {glass}: no engine, yet the field promises a search: {hint}");
            assert_eq!(hint, "Enter an address", "glass {glass}");
        }
    }

    /// LN-C125, red first: an engine whose template cannot be filled is no engine for the sake of the hint.
    #[test]
    fn an_unusable_template_makes_the_hint_promise_no_search() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let mut settings = lucinanet_settings::Settings::default();
        settings.search.engines[0].template = "not a url".to_owned();
        h.app().omni.engines = crate::address::Engines::from_settings(&settings);
        h.key(keys::KEY_ESC);
        let hint = h.app().address.placeholder.clone();
        assert!(!hint.contains("Search"), "the template cannot be filled, yet the field promises a search: {hint}");
    }

    /// LN-C125: what each chrome shows is the helper's string for the engines the omnibox holds - the classic field the
    /// toolkit draws, and the glass frame the row is painted from - for every shape of engine, before and after a change.
    #[test]
    fn both_chromes_show_the_helpers_hint_for_the_same_engines() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut broken = lucinanet_settings::Settings::default();
        broken.search.engines[0].template = "not a url".to_owned();
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            for (name, engines) in [
                ("shipped", crate::address::Engines::default()),
                ("none", crate::address::Engines::none()),
                ("broken template", crate::address::Engines::from_settings(&broken)),
            ] {
                h.app().omni.engines = engines;
                h.key(keys::KEY_ESC);
                let want = crate::address::placeholder_for(&h.app().omni.engines).to_owned();
                let frame = h.app().glass_state();
                assert_eq!(frame.placeholder, want, "glass {glass}: the frame's hint, {name}");
                assert_eq!(h.app().address.placeholder, want, "glass {glass}: the field's hint, {name}");
                if name == "shipped" {
                    assert_eq!(want, "Search or enter an address", "{name}: the words are unchanged");
                } else {
                    assert!(!want.contains("Search"), "{name}: {want} promises a search");
                }
            }
        }
    }

    /// LN-C127: the downloads panel is one state that both chromes draw - `downloads_strip` runs from `strip` and
    /// `downloads` at the end of the pass whatever the row at the top of the window looks like - so a glass window
    /// opens, shows and closes the same panel a classic one does.
    #[test]
    fn both_chromes_show_the_same_downloads_panel() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            if glass {
                assert!(h.app().glass_stats().is_some_and(|(draws, ..)| draws >= 1), "the glass row was drawn");
            } else {
                assert!(h.app().glass.is_none(), "the classic row draws no glass");
            }
            tell(&mut h, News::Loading(false));
            tell(&mut h, News::Download {
                id: 11,
                name: "clip.mp4".into(),
                received: 1 << 20,
                total: Some(2 << 20),
                state: DownloadState::Running,
            });
            sent();

            h.press(code::Y, ctrl(true));
            assert!(h.app().downloads_open, "glass {glass}: the command opened the panel");
            let strip = h
                .app()
                .strip
                .unwrap_or_else(|| panic!("glass {glass}: the panel is over the page in both chromes"));
            assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "glass {glass}: at the page's bottom edge");
            let names: Vec<&str> = shown_rows(&h.app().downloads).iter().map(|row| row.name.as_str()).collect();
            assert_eq!(names, ["clip.mp4"], "glass {glass}: the same rows either chrome shows");

            h.key(code::ESC);
            assert!(sent().is_empty(), "glass {glass}: the page never sees the panel's Esc");
            assert!(!h.app().downloads_open, "glass {glass}: and Esc closes it in both");
        }
    }

    /// LN-C128: Ctrl+H puts the history panel up, asks the engine for the list (and only then), shows it newest first and
    /// moves over it with Up and Down; Enter opens the row in the shown tab the way an address-bar row does, Esc closes.
    #[test]
    fn the_history_command_lists_the_pages_and_enter_opens_one() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        assert!(!h.app().history_open && h.app().strip.is_none(), "nothing up before the command");

        h.press(code::H, ctrl(false));
        assert!(h.app().history_open, "Ctrl+H opened the panel");
        let asked = sent();
        assert_eq!(asked.len(), 1, "one request, to the engine: {asked:?}");
        assert!(asked[0].starts_with("ListHistory") && asked[0].contains("limit: 200"), "{asked:?}");
        assert!(h.app().strip.is_some(), "the panel is over the page while it waits for the list");
        let id = h.app().history_ask;

        // An answer to another request is an old one.
        tell(&mut h, News::HistoryList { id: id + 1, entries: vec![entry("https://old.example.org/", "Old")] });
        assert!(h.app().history.is_empty(), "a stale answer is dropped");

        let entries = vec![
            entry("https://c.example.com/page", "Third"),
            entry("https://b.example.org/", ""),
            entry("https://a.example.net/x", "First"),
        ];
        tell(&mut h, News::HistoryList { id, entries: entries.clone() });
        let urls: Vec<&str> = h.app().history.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, ["https://c.example.com/page", "https://b.example.org/", "https://a.example.net/x"], "in the order given");
        assert_eq!(h.app().history_sel, 0, "the first row is the one Enter would open");
        assert_eq!(history_note(&h.app().history), None, "a list says nothing");
        let strip = h.app().strip.expect("the panel is drawn");
        assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "at the page's bottom edge, as the downloads panel is");
        assert!(sent().is_empty(), "listing asks for nothing more");

        // Up and Down are the panel's, not the page's.
        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().history_sel, 2, "two Downs reached the third row");
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().history_sel, 2, "and the list does not wrap past its end");
        h.key(keys::KEY_UP);
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().history_sel, 2);
        assert!(sent().is_empty(), "the page never saw an arrow");

        h.key(keys::KEY_ENTER);
        let went = sent();
        assert_eq!(went.len(), 1, "{went:?}");
        assert!(went[0].starts_with("LoadTyped") && went[0].contains("a.example.net") && went[0].contains("path: \"/x\"") && went[0].contains("search: false"), "{went:?}");
        assert!(!h.app().history_open, "Enter closed the panel");
        assert!(h.app().strip.is_none(), "and nothing is left over the page");
    }

    /// Esc closes the panel and is not the page's; an empty store says so in one line; the key is a toggle.
    #[test]
    fn the_history_panel_closes_on_esc_and_says_so_when_empty() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.press(code::H, ctrl(false));
        sent();
        let id = h.app().history_ask;
        tell(&mut h, News::HistoryList { id, entries: Vec::new() });
        assert!(h.app().history_open);
        assert_eq!(history_note(&h.app().history), Some(NO_HISTORY), "an empty list says so");
        assert_eq!(NO_HISTORY, "No history", "in the words a person reads");
        let k = h.app().scale;
        let strip = h.app().strip.expect("drawn all the same");
        assert_eq!(strip.h, (DOWNLOAD_ROW_PX * k).round() as i32 + (8.0 * k).round() as i32, "one row, as the downloads note");
        h.key(keys::KEY_ENTER);
        assert!(sent().is_empty() && h.app().history_open, "Enter with nothing to open does nothing");

        h.key(code::ESC);
        assert!(sent().is_empty(), "the page never sees the panel's Esc");
        assert!(!h.app().history_open, "Esc closed it");
        assert!(h.app().strip.is_none());

        h.press(code::H, ctrl(false));
        assert!(h.app().history_open, "the key opens it again, and asks again");
        assert_eq!(sent().len(), 1);
        h.press(code::H, ctrl(false));
        assert!(!h.app().history_open, "and takes it down again");
        assert!(sent().is_empty(), "closing asks for nothing");
    }

    /// One panel at a time: each command takes the other one down.
    #[test]
    fn the_history_and_downloads_panels_are_never_up_together() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.press(code::Y, ctrl(true));
        assert!(h.app().downloads_open && !h.app().history_open);
        h.press(code::H, ctrl(false));
        assert!(h.app().history_open && !h.app().downloads_open, "history took the downloads panel down");
        h.press(code::Y, ctrl(true));
        assert!(h.app().downloads_open && !h.app().history_open, "and downloads took history down");
    }

    /// What the panel draws: which rows are in view, and what a row says.
    #[test]
    fn history_rows_are_windowed_and_read_title_then_host() {
        assert_eq!(history_window(3, 0, 8), 0..3, "a short list is all of it");
        assert_eq!(history_window(0, 0, 8), 0..0);
        assert_eq!(history_window(200, 0, 8), 0..8);
        assert_eq!(history_window(200, 7, 8), 0..8, "the last row in view does not scroll");
        assert_eq!(history_window(200, 8, 8), 1..9, "one past it scrolls by one");
        assert_eq!(history_window(200, 199, 8), 192..200, "the end of the list");
        assert_eq!(
            history_row(&entry("https://www.example.com/a/b?q=1", "A title")),
            ("A title".to_owned(), "www.example.com".to_owned())
        );
        assert_eq!(
            history_row(&entry("https://example.org/path", "")),
            ("https://example.org/path".to_owned(), "example.org".to_owned()),
            "no title: the address stands in for it"
        );
        assert_eq!(history_row(&entry("about:blank", "")).1, "", "no host, nothing dimmed");
    }

    /// Both chromes draw the one history state, as they do the downloads panel's.
    #[test]
    fn both_chromes_show_the_same_history_panel() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            tell(&mut h, News::Loading(false));
            sent();
            h.press(code::H, ctrl(false));
            assert!(h.app().history_open, "glass {glass}: the command opened the panel");
            let id = h.app().history_ask;
            tell(&mut h, News::HistoryList { id, entries: vec![entry("https://a.example.com/", "A"), entry("https://b.example.com/", "B")] });
            let strip = h.app().strip.unwrap_or_else(|| panic!("glass {glass}: over the page in both chromes"));
            assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "glass {glass}");
            assert_eq!(h.app().history.len(), 2, "glass {glass}");
            sent();
            h.key(keys::KEY_DOWN);
            h.key(keys::KEY_ENTER);
            let went = sent();
            assert!(went.len() == 1 && went[0].contains("b.example.com"), "glass {glass}: {went:?}");
            assert!(!h.app().history_open, "glass {glass}: Enter closes it in both");
        }
    }

    /// LN-C014: the row's state controls, in the stretch of nothing between the bar and the star. The incognito hat is
    /// a toggle and a badge in one place - the bar's own ink is what says which way it is, and a press on it is not
    /// a drag of the window - and the history clock is the panel's key made visible, since no keyboard has one.
    /// LN-C022 took the words off them: each is the star's own square now, and says its state in its own ink. LN-C029
    /// put Lucide's own paths in the squares, so what a state says is its ink and the plate under it and, for the
    /// tunnel, the check a plain shield does not have.
    #[test]
    fn the_incognito_hat_toggles_the_mode_and_shows_it_and_the_clock_opens_the_panel() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let band = placed(&mut h, Part::DragRegion);
        let (_, hat, _, _, _, history) = bar_icons(&band, h.app().scale, false);
        // The star's square and no wider: the four controls are icons of a size, not capsules of a word's length. The
        // row rounds each box to whole pixels, so the comparison is to the star's own rounding and a pixel either way.
        let star = rect(&placed(&mut h, Part::Star));
        for b in [&hat, &history] {
            assert!((b.w - star.w).abs() <= 1 && (b.h - star.h).abs() <= 1, "the star's square: {b:?} against {star:?}");
        }
        let (px, py) = (hat.x + hat.w / 2, hat.y + hat.h / 2);
        // A point of the stretch that is neither control nor text: left of the row's controls, which since LN-C018
        // begin with the hat. It is the bar's own ink, which is what the mode is drawn in.
        let plain = shown(&mut h, hat.x - ui_px(40.0), py).expect("the row is on the screen");
        let badge = painted(&h, &hat);
        let off_plate = plate(&h, &hat);
        // Above the crown, where neither state lays a stroke: the plate shows through, which is what says the control is
        // a Lucide drawing on a plate and not a filled square. A Lucide hat is a hat whether the mode is on or off, so
        // what the state changes is the ink and the plate under it - the counts of each are the same claim the glass
        // test makes with the accent's own hue.
        let (hx, hy) = (hat.x + hat.w / 2, hat.y + hat.h * 2 / 9);
        assert_eq!(shown(&h, hx, hy).expect("the hat is on the screen"), off_plate, "the plate shows through the hat");
        assert!(badge.iter().filter(|&&v| v != off_plate).count() > 8, "and the hat is inked over that plate");
        sent();
        h.click(px, py);
        assert_eq!(sent(), ["SetIncognito(true)"], "a press on the hat tells the engine, and nothing else");
        assert!(h.app().incognito, "and the window knows it");
        assert!(!h.app().drags_window(px, py), "so the hat is cut out of the stretch a host would drag");
        rest(&mut h);
        assert_ne!(shown(&mut h, hat.x - ui_px(40.0), py).expect("the row is on the screen"), plain, "and the bar goes dark");
        let lit = painted(&h, &hat);
        assert_ne!(lit, badge, "and the badge is lit where it was plain");
        let lit_plate = plate(&h, &hat);
        assert_ne!(lit_plate, off_plate, "which is to say the plate itself takes the accent");
        assert_eq!(shown(&h, hx, hy).expect("the hat is on the screen"), lit_plate, "and still shows through the hat");
        assert!(lit.iter().filter(|&&v| v != lit_plate).count() > 8, "with the hat inked over it");
        h.press(lucinanet_shortcuts::code::N, ctrl(true));
        assert_eq!(sent(), ["SetIncognito(false)"], "the same through the chord, on and off");
        assert!(!h.app().incognito, "off again");
        assert_eq!(shown(&mut h, hat.x - ui_px(40.0), py).expect("the row is on the screen"), plain, "and the bar is its plain ink again");
        assert_eq!(painted(&h, &hat), badge, "and the badge is off with it");
        assert_eq!(shown(&h, hx, hy).expect("the hat is on the screen"), plate(&h, &hat), "and the plate is its plain self again");
        sent();
        h.click(history.x + history.w / 2, history.y + history.h / 2);
        assert!(h.app().history_open, "the clock puts the panel up, as `Ctrl+H` does");
        let asked = sent();
        assert!(asked.len() == 1 && asked[0].starts_with("ListHistory") && asked[0].contains("limit: 200"), "{asked:?}");
        assert!(!h.app().drags_window(history.x + history.w / 2, history.y + history.h / 2), "and it is cut out of the drag too");
        rest(&mut h);
        let open = painted(&h, &history);
        h.key(lucinanet_shortcuts::code::ESC);
        assert!(!h.app().history_open, "which is the panel's own toggle, so the clock takes it down again");
        assert!(sent().is_empty(), "and closing asks for nothing");
        rest(&mut h);
        assert_ne!(painted(&h, &history), open, "and the dial said which way the panel was, both times");
    }

    /// LN-C014: the glass row, which draws the same controls on its own canvas and from its own state. The classic
    /// drawer and the glass are two pieces of code over one layout, so the mode has to reach both.
    #[test]
    fn the_glass_row_tints_itself_and_answers_the_same_hat() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        let band = placed(&mut h, Part::DragRegion);
        let (_, hat, _, _, _, history) = bar_icons(&band, h.app().scale, false);
        let plain = band_pixels(&mut h, &hat);
        sent();
        h.click(hat.x + hat.w / 2, hat.y + hat.h / 2);
        assert_eq!(sent(), ["SetIncognito(true)"], "the glass hat is the very same press as the classic one");
        assert_ne!(band_pixels(&mut h, &hat), plain, "and the glass shows the mode on its own canvas");
        assert!(!h.app().drags_window(hat.x + hat.w / 2, hat.y + hat.h / 2), "and drags nowhere near it");
        h.click(history.x + history.w / 2, history.y + history.h / 2);
        assert!(h.app().history_open, "the clock opens the panel in the glass too");
        let asked = sent();
        assert!(asked.len() == 1 && asked[0].starts_with("ListHistory"), "{asked:?}");
    }

    /// LN-C018, LN-C020: the VPN shield opens a menu of routes rather than switching one. A press asks the engine which
    /// exits there are ([`Cmd::ListVpnPeers`]); which way the traffic ends up going is `News::Vpn`'s to say, so a
    /// tailnet device that refused to carry it is shown as a device that refused it and not as an exit.
    #[test]
    fn the_vpn_icon_opens_the_menu_and_the_engine_answers() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let band = placed(&mut h, Part::DragRegion);
        let (_, incognito, _, _, vpn, history) = bar_icons(&band, h.app().scale, false);
        // The hat, then the tunnel, then the clock: the shield is between the two controls LN-C014 put there, and the
        // stretch still stops where the leftmost of them begins. Each of them the star's own square (LN-C022).
        assert!(incognito.right() <= vpn.x && vpn.right() <= history.x, "in order, and not on top of a neighbour");
        assert!((vpn.w - ui_px(BTN)).abs() <= 1 && (vpn.h - ui_px(BTN)).abs() <= 1, "a square of the star's own size: {vpn:?}");
        assert!(!h.app().vpn_on, "a window starts with the tunnel as it is: not up");
        assert_eq!(h.app().vpn_label, VPN, "and is named by the plain word");
        let (vx, vy) = (vpn.x + vpn.w / 2, vpn.y + vpn.h / 2);
        let quiet = painted(&h, &vpn);
        // The middle of the shield, which the plain one leaves to the plate and the check of a connected tunnel crosses.
        assert_eq!(shown(&h, vx, vy).expect("the shield is on the screen"), plate(&h, &vpn), "no tunnel up, so a rim about the plate");
        sent();
        h.click(vx, vy);
        assert_eq!(sent(), ["ListVpnPeers"], "a press asks which routes there are, and changes none of them");
        assert!(h.app().vpn_open, "and puts the menu up over the page");
        assert!(!h.app().vpn_ready, "which has no rows until the engine says what the tailnet holds");
        assert!(!h.app().vpn_on, "and is not itself an answer");
        rest(&mut h);
        assert_eq!(painted(&h, &vpn), quiet, "so the shield is as it was");
        assert!(!h.app().drags_window(vx, vy), "and the shield is cut out of the stretch a host would drag");
        assert!(!h.app().drags_window(vpn.x + 1, vy), "the whole of it, from its own edge in");
        tell(&mut h, News::VpnPeers(routes()));
        let app = h.app();
        assert!(app.vpn_ready, "the answer is the menu's rows, in the order the engine gave them");
        assert_eq!(
            app.vpn_peers.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["off", "lubmi", "ts:100.74.158.126:raffa", "ts:100.115.15.36:oracle-p2"]
        );
        assert_eq!(
            app.vpn_peers.iter().filter(|row| row.active).map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["ts:100.115.15.36:oracle-p2"],
            "and the row the engine marked is the row the menu shows, which of them that is being the tailnet's business"
        );
        // Choosing a device is the press that switches, and the menu goes down with it: the answer is not
        // immediate, so the row the person aimed at is the last thing this frame has to say about it.
        let strip = h.app().strip.expect("the menu is drawn over the page");
        sent();
        h.click(strip.x + ui_px(40.0), strip.y + ui_px(8.0) / 2 + 2 * ui_px(DOWNLOAD_ROW_PX) + ui_px(DOWNLOAD_ROW_PX) / 2);
        assert_eq!(sent(), ["SelectVpn(\"ts:100.74.158.126:raffa\")"], "the row's own id, and nothing else");
        assert!(!h.app().vpn_open, "and the menu is down again");
        tell(&mut h, News::Vpn { connected: true, label: "lubmipc".into() });
        assert!(h.app().vpn_on, "what the engine says is what the shield shows");
        assert_eq!(h.app().vpn_label, VPN_ON, "named by the row's own two words, whatever the engine called the exit");
        assert_ne!(painted(&h, &vpn), quiet, "and the shield says the tunnel is up where it said it was down");
        assert_ne!(shown(&h, vx, vy).expect("the shield is on the screen"), plate(&h, &vpn), "the accent reaching inside what was a rim");
        // A refusal says refused: the press did not bring the route up, and the shield goes back to saying so.
        tell(&mut h, News::Vpn { connected: false, label: "VPN".into() });
        assert!(!h.app().vpn_on);
        assert_eq!(painted(&h, &vpn), quiet, "and is quiet again");
        assert_eq!(shown(&h, vx, vy).expect("the shield is on the screen"), plate(&h, &vpn), "a rim about the plate once more");
    }

    /// LN-C020: the ways out of the menu. The shield again, Esc, a press anywhere else and Enter on the arrow-selected
    /// row — four, and none of them a route change except the last.
    #[test]
    fn the_vpn_menu_closes_on_the_icon_on_esc_and_on_a_press_elsewhere() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let vpn = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).4;
        let (vx, vy) = (vpn.x + vpn.w / 2, vpn.y + vpn.h / 2);
        h.click(vx, vy);
        assert!(h.app().vpn_open, "the shield opens it");
        sent();
        h.click(vx, vy);
        assert!(!h.app().vpn_open, "and the shield closes it");
        assert!(sent().is_empty(), "which asks the engine for nothing a second time");
        h.click(vx, vy);
        h.key(lucinanet_shortcuts::code::ESC);
        assert!(!h.app().vpn_open, "Esc is the menu's own key, as it is for the other panels");
        h.click(vx, vy);
        let page = h.app().page_rect;
        h.click(page.x + ui_px(80.0), page.y + ui_px(80.0));
        assert!(!h.app().vpn_open, "and so is a press anywhere else on the page");
        // The arrows move the selection, and Enter is the row's press: the keyboard gets the same switch the
        // mouse does, which is the point of the selection being drawn at all.
        h.click(vx, vy);
        tell(&mut h, News::VpnPeers(routes()));
        sent();
        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().vpn_sel, 2, "two rows down, on the first device");
        assert!(sent().is_empty(), "and moving the selection asks for nothing");
        h.key(keys::KEY_ENTER);
        assert_eq!(sent(), ["SelectVpn(\"ts:100.74.158.126:raffa\")"], "Enter chooses the row it is on");
        assert!(!h.app().vpn_open, "and closes the menu as a click does");
        sent();
        h.key(keys::KEY_DOWN);
        assert!(sent().iter().any(|c| c.starts_with("Key")), "with the menu down, the arrow is the page's again");
    }

    /// LN-C020: the panel's rows are the engine's, and the only words the window adds are the ones it has to say
    /// before an answer arrives. A tailnet with nothing on it is two rows, not a message.
    #[test]
    fn the_vpn_menu_asks_the_tailnet_and_then_says_what_it_found() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let vpn = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).4;
        h.click(vpn.x + vpn.w / 2, vpn.y + vpn.h / 2);
        let asking = h.app().strip.expect("the menu takes a row while it waits");
        assert_eq!(asking.h, ui_px(DOWNLOAD_ROW_PX) + ui_px(8.0), "one row, for the one line it has");
        // A tailnet with no other device, and no CLI at all: the answer is the two routes that do not need one.
        tell(&mut h, News::VpnPeers(vec![VpnPeerItem { id: "off".into(), label: "Off (Direct)".into(), detail: "the machine's own route".into(), active: true }]));
        assert!(h.app().vpn_ready, "an answer of one row is still an answer");
        assert_eq!(h.app().vpn_peers.len(), 1);
        // An answer that comes after the menu went down is a stale one: the next press asks again.
        h.key(lucinanet_shortcuts::code::ESC);
        tell(&mut h, News::VpnPeers(routes()));
        assert_eq!(h.app().vpn_peers.len(), 1, "and is not kept for it");
    }

    /// LN-C018, LN-C022: a word the engine brings that the row has not been sized for is still one of the row's own
    /// two. Nothing is written on the shield now, but the accessibility name is still chosen here, and a name the tree
    /// cannot say is worse than a short one.
    #[test]
    fn the_vpn_icon_is_named_by_the_two_words_the_row_has() {
        assert_eq!(vpn_label(VPN_ON, true), VPN_ON);
        assert_eq!(vpn_label(VPN, false), VPN);
        // An answer that names nothing, or names something the row was never built to hold, falls back on which way the
        // tunnel is: the control is never left without a name.
        assert_eq!(vpn_label("", true), VPN_ON);
        assert_eq!(vpn_label("", false), VPN);
        assert_eq!(vpn_label("tor", true), VPN_ON);
        // LN-C020: which is why the exit's name is the menu's row and the bar's note, and not the shield's.
        assert_eq!(vpn_label("raffa", true), VPN_ON);
    }

    /// LN-C018: the glass row draws the same shield from the same numbers, and its state carries the tunnel to the
    /// canvas the classic chrome never sees. LN-C022: the shield's state is all the glass is told - the route's name
    /// has nothing left to draw.
    #[test]
    fn the_glass_row_lights_the_same_vpn_icon() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        let band = placed(&mut h, Part::DragRegion);
        let (_, _, _, _, vpn, _) = bar_icons(&band, h.app().scale, false);
        let quiet = band_pixels(&mut h, &vpn);
        assert!(!h.app().glass_state().vpn_on, "the glass is told which way the traffic goes, and nothing else");
        sent();
        h.click(vpn.x + vpn.w / 2, vpn.y + vpn.h / 2);
        assert_eq!(sent(), ["ListVpnPeers"], "the glass shield is the very same press as the classic one");
        assert!(h.app().vpn_open, "and opens the same menu in both chromes");
        assert!(!h.app().drags_window(vpn.x + vpn.w / 2, vpn.y + vpn.h / 2), "and drags nowhere near it");
        tell(&mut h, News::Vpn { connected: true, label: "VPN ON".into() });
        assert!(h.app().glass_state().vpn_on, "which is what the news says now");
        assert_ne!(band_pixels(&mut h, &vpn), quiet, "and the glass lights it on its own canvas");
    }

    /// The routes an engine with a tailnet behind it would answer with: the two that need no device, and two
    /// peers of `tailscale status` with the second of them the exit the machine is using.
    fn routes() -> Vec<VpnPeerItem> {
        let mut rows = vec![
            VpnPeerItem { id: "off".into(), label: "Off (Direct)".into(), detail: "the machine's own route".into(), active: false },
            VpnPeerItem { id: "lubmi".into(), label: "Lubmi Mysterium".into(), detail: "residential".into(), active: false },
        ];
        rows.extend(
            [
                ("raffa", "100.74.158.126", "linux", false),
                ("oracle-p2", "100.115.15.36", "linux", true),
            ]
            .map(|(hostname, ip, os, active)| VpnPeerItem {
                id: format!("ts:{ip}:{hostname}"),
                label: hostname.to_owned(),
                detail: format!("{ip} ({os})"),
                active,
            }),
        );
        rows
    }

    /// LN-C169: the ban's name is which way the blocker is, and a site pause is a third thing — a tooltip that says
    /// "Adblock" while the popup is about to say "Paused" is the row contradicting itself.
    #[test]
    fn the_adblock_icon_is_named_by_which_way_the_blocker_is() {
        assert_eq!(adblock_label(true, false), ADBLOCK);
        assert_eq!(adblock_label(true, true), ADBLOCK_PAUSED);
        assert_eq!(adblock_label(false, true), ADBLOCK_OFF, "off is the louder word than paused");
        assert_eq!(adblock_label(false, false), ADBLOCK_OFF);
    }

    /// LN-C169: the two new controls' place on the row. The bubble and the ban are the hat's neighbours, in the square
    /// the hat and the shield use, and they are cut out of the stretch a host drags a window by. Both chromes, because
    /// `onebar` measures the row once and a disagreement between the two would be a button drawn where nothing is.
    #[test]
    fn the_chat_and_adblock_controls_take_their_place_next_to_the_hat() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            let band = placed(&mut h, Part::DragRegion);
            // The same read the bar makes, including whether the key is on the row: the layout's squares and the
            // press's squares have to be one answer, or a click lands beside the glyph it aimed at.
            let (l, scale, fill) = {
                let app = h.app();
                (app.layout.clone(), app.scale, app.passwords.shown(&app.page_url))
            };
            let (_, hat, bubble, ban, shield, clock) = bar_icons(&band, scale, fill);
            let said = |r: &Rect| format!("{r:?}");
            assert!(hat.right() <= bubble.x, "the bubble sits beside the hat, glass {glass}: {} {}", said(&hat), said(&bubble));
            assert!(bubble.right() <= ban.x, "and the ban beside the bubble: {} {}", said(&bubble), said(&ban));
            assert!(ban.right() <= shield.x && shield.right() <= clock.x, "with the shield and the clock still to their right");
            rest(&mut h);
            for (name, r) in [("the bubble", &bubble), ("the ban", &ban)] {
                assert!(
                    (r.w as f32 - (BTN * scale).round()).abs() <= 1.0
                        && (r.h as f32 - (BTN * scale).round()).abs() <= 1.0,
                    "{name} is a row icon's square, not a word that had to fit: {}",
                    said(r)
                );
                let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
                assert!(!h.app().drags_window(cx, cy), "{name} is a button, not a handle");
                assert_eq!(
                    h.app().popup_icon(&l, name == "the bubble"),
                    Some(*r),
                    "{name}: the press and the layout disagree about where it is"
                );
                // A glyph and not an empty box: something in it is inked, and the plate the row fills is what it is
                // inked onto. `draw_icon` centres the icon, so the box's own bottom edge stays the plate's colour.
                assert!(
                    painted(&h, r).iter().any(|px| *px != plate(&h, r)),
                    "{name} draws nothing where its square is, glass {glass}"
                );
            }
        }
    }

    /// LN-C169: the Adblock popup's two asks, and the panel's own ground under the press. Opening it sends nothing -
    /// the blocker's state is the engine's to report, on [`News::AdblockState`] - and what the pills send is the host
    /// rather than the address, which is what a per-site rule is keyed on.
    #[test]
    fn the_adblock_popup_pauses_the_site_and_switches_the_blocker() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        // A page with an address the popup can name: the engine says where it is, and the path on the end of it is
        // not what a per-site rule is keyed on.
        tell(&mut h, News::Url("https://news.example.org/story/42".into()));
        assert_eq!(h.app().shown_host(), "news.example.org");
        let ban = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).3;
        let k = h.app().scale;
        let (ax, ay) = (ban.x + ban.w / 2, ban.y + ban.h / 2);
        assert!(h.app().adblock_on, "a window blocks from its first frame, which is what the setting says by default");
        assert!(!h.app().adblock_open, "and says so on the ban rather than with a panel up");
        sent();
        h.click(ax, ay);
        assert!(h.app().adblock_open, "the ban puts the popup up");
        let up = h.app().adblock_rect;
        assert_eq!(up, Some(h.app().adblock_plate(k).all), "and knows where it is the pass it goes up");
        assert!(sent().is_empty(), "which asks the engine for nothing: reading a state is not changing one");
        let p = h.app().adblock_plate(k);
        let page = h.app().page_rect;
        assert!(
            page.contains(p.all.x, p.all.y) && p.all.right() <= page.right() && p.all.bottom() <= page.bottom(),
            "under the bar, at the window's right, inside the page: {p:?} in {page:?}"
        );
        assert_eq!(shown(&h, p.all.x + p.all.w / 2, p.all.y + ui_px(58.0)), Some(Rgb::hex(PANEL_GROUND)), "drawn where it was pressed");
        // The site pill, whose word is the opposite of this site's state and whose ask is the same either way: the
        // engine flips it, so the popup cannot get out of step with what it flipped.
        sent();
        h.click(p.site.x + p.site.w / 2, p.site.y + p.site.h / 2);
        assert_eq!(sent(), ["ToggleAdblockSite(\"news.example.org\")"], "the host, and nothing reaching the page under it");
        assert!(h.app().adblock_open, "and the panel stays up, because the same pill is the way back");
        // The global switch, which is an ask and not an answer: the pill keeps its word until the engine says otherwise.
        sent();
        h.click(p.global.x + p.global.w / 2, p.global.y + p.global.h / 2);
        assert_eq!(sent(), ["SetAdblock(false)"]);
        assert!(h.app().adblock_on, "the press did not switch the blocker by itself");
        tell(&mut h, News::AdblockState { enabled: false, site_paused: true, blocked_count: 3_210, host: "example.com".into() });
        let app = h.app();
        assert!(!app.adblock_on && app.adblock_paused, "what the engine says is what the popup says");
        assert_eq!((app.adblock_blocked, app.adblock_host.as_str()), (3_210, "example.com"));
        assert!(!app.glass_state().adblock_on, "and the classic row is lit by the same answer");
        sent();
        h.click(p.global.x + p.global.w / 2, p.global.y + p.global.h / 2);
        assert_eq!(sent(), ["SetAdblock(true)"], "with the blocker off, the pill's own word is the way back on");
        // A page with no host has no site to pause: the pill is not drawn, so the press lands on the panel's ground.
        tell(&mut h, News::AdblockState { enabled: true, site_paused: false, blocked_count: 0, host: String::new() });
        h.app().page_url = "about:blank".into();
        assert!(h.app().adblock_subject().is_empty(), "and nothing is what it would name");
        sent();
        h.click(p.site.x + p.site.w / 2, p.site.y + p.site.h / 2);
        assert!(sent().is_empty(), "an ask about no site is not sent");
        // The engine's host wins over the bar's: a pause is about where the requests were blocked, which is not
        // always the address in the field.
        tell(&mut h, News::AdblockState { enabled: true, site_paused: false, blocked_count: 1, host: "cdn.example.net".into() });
        assert_eq!(h.app().adblock_subject(), "cdn.example.net");
        sent();
        h.click(p.site.x + p.site.w / 2, p.site.y + p.site.h / 2);
        assert_eq!(sent(), ["ToggleAdblockSite(\"cdn.example.net\")"]);
    }

    /// LN-C169: the ways out of the two popups, and the rule that a window shows one panel. Four ways each, and a
    /// press on the page is the page's - the panel goes down, and only the release that belonged to it stays behind.
    #[test]
    fn the_new_popups_close_on_their_own_button_on_esc_and_on_a_press_elsewhere() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let band = placed(&mut h, Part::DragRegion);
        let (bubble, ban, clock) = {
            let (_, _, b, a, _, c) = bar_icons(&band, h.app().scale, false);
            (b, a, c)
        };
        let k = h.app().scale;
        let centre = |r: Rect| (r.x + r.w / 2, r.y + r.h / 2);
        let panels: [(&str, Rect, fn(&mut Harness<Browser>) -> bool); 2] = [
            ("the ban", ban, |h| h.app().adblock_open),
            ("the bubble", bubble, |h| h.app().chat_open),
        ];
        for (name, icon, open) in panels {
            h.click(centre(icon).0, centre(icon).1);
            assert!(open(&mut h), "{name} puts its panel up");
            h.click(centre(icon).0, centre(icon).1);
            assert!(!open(&mut h), "and {name} takes it down again");
            h.click(centre(icon).0, centre(icon).1);
            h.key(lucinanet_shortcuts::code::ESC);
            assert!(!open(&mut h), "Esc is the panel's own key, as it is for the other panels");
            h.click(centre(icon).0, centre(icon).1);
            // A press on the page: the panel goes down and the page has the whole click, which is what a link that
            // was there all along needs. Only a press the panel took keeps its release from the page.
            let all = if name == "the ban" { h.app().adblock_plate(k).all } else { h.app().chat_plate(k).all };
            sent();
            let (px, py) = (h.app().page_rect.x + ui_px(120.0), all.bottom() + ui_px(30.0));
            h.click(px, py);
            assert!(!open(&mut h), "a press anywhere else on the page takes {name}'s panel down");
            let log = sent();
            // The engine's own coordinates are the page's, so what is checked is that a whole click arrived.
            assert!(log.iter().any(|c| c.starts_with("Button { down: true")), "the panel is not a wall between a click and the page: {log:?}");
            assert!(log.iter().any(|c| c.starts_with("Button { down: false")), "and the click is complete: {log:?}");
            h.click(centre(icon).0, centre(icon).1);
            let all = if name == "the ban" { h.app().adblock_plate(k).all } else { h.app().chat_plate(k).all };
            h.click(all.x + all.w / 2, all.y + ui_px(14.0));
            assert!(open(&mut h), "a press inside the panel is not a way out, header or all");
            let close = if name == "the ban" { h.app().adblock_plate(k).close } else { h.app().chat_plate(k).close };
            h.click(close.x + close.w / 2, close.y + close.h / 2);
            assert!(!open(&mut h), "and its × is");
        }
        // One panel at a time, whichever way round: the clock's history list, the shield's menu and the two new ones
        // cannot be read as one screen each.
        h.click(centre(clock).0, centre(clock).1);
        assert!(h.app().history_open, "the clock's panel is up");
        h.click(centre(bubble).0, centre(bubble).1);
        assert!(h.app().chat_open && !h.app().history_open, "the bubble replaces it");
        h.click(centre(ban).0, centre(ban).1);
        assert!(h.app().adblock_open && !h.app().chat_open, "and the ban replaces the bubble");
        let vpn = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).4;
        h.click(centre(vpn).0, centre(vpn).1);
        assert!(h.app().vpn_open && !h.app().adblock_open, "as the shield replaces the ban");
        sent();
    }

    /// LN-C169: the chat popup's keys are its own field's. What is typed is not the address bar's and not the page's,
    /// Enter and the pill are the same ask, and the answer is drawn when it arrives - unless it is numbered for a
    /// question this popup is no longer waiting on.
    #[test]
    fn the_chat_popup_takes_the_question_and_the_answer() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        // The header names the page a question is about, so the window has to have been told where it is.
        tell(&mut h, News::Url("https://en.wikipedia.org/wiki/Rust".into()));
        assert_eq!(h.app().shown_host(), "en.wikipedia.org", "the host, not the path it hangs off");
        let bubble = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).2;
        let k = h.app().scale;
        let (bx, by) = (bubble.x + bubble.w / 2, bubble.y + bubble.h / 2);
        h.click(bx, by);
        assert!(h.app().chat_open, "the bubble puts the popup up");
        let p = h.app().chat_plate(k);
        assert!(p.log.h > 0 && p.field.w > 0, "and it is the size it draws itself at: {p:?}");
        let bar = h.app().address.text.clone();
        h.type_str("summarize this tab");
        assert_eq!(h.app().chat_input.text, "summarize this tab", "the field has the keys the moment the popup is up");
        assert_eq!(h.app().address.text, bar, "and the address bar kept what it was showing");
        sent();
        h.type_str(" ok");
        assert!(sent().is_empty(), "a typed letter is not the page's either");
        assert_eq!(h.app().chat_input.text, "summarize this tab ok");
        // The field is clickable too, which is what a person who clicked elsewhere has to do to get the keys back.
        h.click(p.field.x + ui_px(24.0), p.field.y + p.field.h / 2);
        assert!(h.app().chat_open, "a press inside the panel is not a way out");
        h.type_str("!");
        assert!(h.app().chat_input.text.ends_with('!'), "and the field answers to the pointer as well");
        // Enter is the ask: the question goes into the log at once, the field empties, and the popup waits.
        sent();
        h.key(keys::KEY_ENTER);
        assert_eq!(sent(), ["ChatPrompt { id: 1, prompt: \"summarize this tab ok!\", active_tab_id: 1 }"], "the ask carries the tab it is about");
        let app = h.app();
        assert_eq!(app.chat_messages.len(), 1, "and the question is in the log without waiting for the answer");
        assert!(app.chat_messages[0].user);
        assert!(app.chat_pending, "which says it is thinking while it waits");
        assert!(app.chat_input.text.is_empty(), "and the field is the ask's to empty");
        // An answer for a different question is not this one: the transcript would otherwise be a tab's summary read
        // as the answer to the question that is on the screen.
        tell(&mut h, News::ChatReply { id: 2, text: "too early".into(), action_note: None, error: false });
        assert_eq!(h.app().chat_messages.len(), 1, "a reply numbered ahead of the ask is dropped");
        assert!(h.app().chat_pending);
        tell(&mut h, News::ChatReply { id: 1, text: "tab one is the heaviest".into(), action_note: Some("closed tab 2".into()), error: false });
        let app = h.app();
        assert!(!app.chat_pending, "the answer the popup was waiting on ends the wait");
        assert_eq!(app.chat_messages.len(), 2);
        let last = &app.chat_messages[1];
        assert!(!last.user && !last.error, "and it is the engine's own words");
        assert_eq!((last.text.as_str(), last.action_note.as_deref()), ("tab one is the heaviest", Some("closed tab 2")));
        // Enter on an empty field asks nothing, so it cannot stack an empty bubble on the transcript.
        sent();
        h.key(keys::KEY_ENTER);
        assert!(sent().is_empty(), "and the popup is quiet about it");
        // The pill is the same ask as the key, for a person who would rather press than hit Enter.
        h.type_str("close the third tab");
        sent();
        h.click(p.send.x + p.send.w / 2, p.send.y + p.send.h / 2);
        assert_eq!(sent(), ["ChatPrompt { id: 2, prompt: \"close the third tab\", active_tab_id: 1 }"], "numbered, and nothing else");
        assert_eq!(h.app().chat_ask, 2);
        // A refusal is said as one, and the popup stays open to be read.
        tell(&mut h, News::ChatReply { id: 2, text: "I cannot close tabs here".into(), action_note: None, error: true });
        let last = h.app().chat_messages.last().expect("the refusal is in the log");
        assert!(last.error && last.action_note.is_none(), "a refusal, not an action that happened");
        assert!(h.app().chat_open, "and the popup is still up to say it");
        // The panel's ground over the page, above the header's own line: the popup is drawn where the press said it is.
        assert_eq!(shown(&h, p.all.x + p.all.w / 2, p.all.y + ui_px(4.0)), Some(Rgb::hex(PANEL_GROUND)));
    }

    /// LN-C169: the glass chrome answers the same two presses and is told the same two states. The popups are drawn by
    /// the classic path in both chromes, so what the glass carries is the row's ink and nothing else.
    #[test]
    fn the_glass_row_lights_the_same_two_buttons_and_opens_the_same_popups() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = glass_window(0.0);
        let band = placed(&mut h, Part::DragRegion);
        let (_, _, bubble, ban, _, _) = bar_icons(&band, h.app().scale, false);
        let (bx, by) = (bubble.x + bubble.w / 2, bubble.y + bubble.h / 2);
        let (ax, ay) = (ban.x + ban.w / 2, ban.y + ban.h / 2);
        assert!(h.app().glass_state().adblock_on, "the glass is told the blocker is on, as the classic row is");
        assert_eq!(h.app().glass_state().adblock_blocked, 0, "and the count it prints is the engine's");
        sent();
        h.click(ax, ay);
        assert!(h.app().adblock_open, "the ban opens the same popup the classic chrome draws");
        assert!(h.app().chat_rect.is_none(), "and the bubble's panel is not up with it");
        assert!(sent().is_empty(), "which asks the engine for nothing here either");
        rest(&mut h);
        let lit = band_pixels(&mut h, &ban);
        tell(&mut h, News::AdblockState { enabled: false, site_paused: false, blocked_count: 7, host: "example.com".into() });
        assert_eq!(h.app().glass_state().adblock_blocked, 7, "and an answer arrives as the band's own number");
        assert_ne!(band_pixels(&mut h, &ban), lit, "the ban's ink follows the blocker, not the panel being up");
        h.click(bx, by);
        assert!(h.app().chat_open && !h.app().adblock_open, "the bubble replaces it");
        assert!(h.app().glass_state().chat_open, "which the glass says by lighting the bubble");
        assert!(!h.app().drags_window(bx, by) && !h.app().drags_window(ax, ay), "and neither is a drag handle");
        h.key(lucinanet_shortcuts::code::ESC);
        assert!(!h.app().chat_open && !h.app().glass_state().chat_open, "Esc takes it down in this chrome too");
    }

    /// LN-C018: the Fill key, which is on the row only while the vault has an account for the page that is shown -
    /// and which asks for one account at a time, the press being the consent the vault wants. No username the person
    /// never typed is filled, and no password is ever in what the window holds.
    #[test]
    fn the_fill_key_is_there_for_a_page_the_vault_knows_and_asks_one_account_at_a_time() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let page = "https://chatgpt.com/";
        let band = placed(&mut h, Part::DragRegion);
        let app = h.app();
        let (empty, _, _, _, _, _) = bar_icons(&band, app.scale, app.passwords.shown(&app.page_url));
        assert_eq!(empty.w, 0, "a window that was told nothing has no key to press");
        // The square the key will sit in, and what the row shows there while the vault has not answered: the stretch,
        // and nothing else (LN-C022 - it is a glyph in the star's box, not a word that had to be measured).
        let (square, _, _, _, _, _) = bar_icons(&band, app.scale, true);
        let bare = painted(&h, &square);
        tell(&mut h, News::Url(page.into()));
        let app = h.app();
        assert!(!app.passwords.shown(&app.page_url), "and an account for another page is not this page's");
        tell(&mut h, News::PasswordMatch { url: page.into(), usernames: vec!["one".into(), "two".into()] });
        let band = placed(&mut h, Part::DragRegion);
        let (fill, incognito, _, _, _, _) = bar_icons(&band, h.app().scale, true);
        assert!(fill.w > 0, "the key is there once the vault names an account for the shown page");
        assert_eq!(fill, square, "and exactly where the layout had already put it");
        assert_ne!(painted(&h, &fill), bare, "so that it is drawn as well as pressable");
        assert!(fill.right() <= incognito.x, "at the left end of the row's controls, which is the first to go in a narrow one");
        assert!(!h.app().drags_window(fill.x + fill.w / 2, fill.y + fill.h / 2), "and it is cut out of the drag too");
        sent();
        h.click(fill.x + fill.w / 2, fill.y + fill.h / 2);
        let asked = sent();
        assert!(
            asked.len() == 1 && asked[0].starts_with("AutofillPassword") && asked[0].contains("one") && asked[0].contains(page),
            "{asked:?}"
        );
        assert_eq!(h.app().vpn_label, VPN, "filling a form says nothing about the tunnel");
        // The same key, the next account: two stored names and one control, so the press turns the list over.
        sent();
        h.click(fill.x + fill.w / 2, fill.y + fill.h / 2);
        let again = sent();
        assert!(again.len() == 1 && again[0].contains("two"), "{again:?}: the second press asks for the second account");
        tell(&mut h, News::Url("https://example.org/".into()));
        let app = h.app();
        assert!(!app.passwords.shown(&app.page_url), "and an account for the page left behind is not the new one's");
    }

    /// LN-C014: what incognito means for the history, where the recording happens. The flag reaches an engine two ways,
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

    /// LN-C014: the history panel's own button. The command empties the store; the window's copy goes with it rather
    /// than waiting for the engine to say so, because a list that is gone should not stay on the screen.
    #[test]
    fn the_history_panel_has_a_button_that_empties_it() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            tell(&mut h, News::Loading(false));
            sent();
            h.press(lucinanet_shortcuts::code::H, ctrl(false));
            let id = h.app().history_ask;
            tell(&mut h, News::HistoryList { id, entries: vec![entry("https://a.example.com/", "A"), entry("https://b.example.com/", "B")] });
            let k = h.app().scale;
            let px = |v: f32| (v * k).round() as i32;
            let strip = h.app().strip.expect("glass {glass}: the panel is drawn");
            assert_eq!(strip.h, 3 * px(DOWNLOAD_ROW_PX) + px(8.0), "glass {glass}: a row taller than its rows, for the button under them");
            // The button's own middle: the last row of the strip, held back from its right edge by the row's gap.
            let at = (strip.right() - px(12.0), strip.y + px(8.0) / 2 + 2 * px(DOWNLOAD_ROW_PX) + px(DOWNLOAD_ROW_PX) / 2);
            sent();
            h.click(at.0, at.1);
            assert_eq!(sent(), ["ClearHistory"], "glass {glass}: the button is the command, and nothing else");
            assert!(h.app().history.is_empty(), "glass {glass}: the window's copy goes with it");
            assert_eq!(history_note(&h.app().history), Some(NO_HISTORY), "glass {glass}: and the panel says what an empty store says");
            assert_eq!(h.app().history_sel, 0, "glass {glass}: back to the top of it");
            assert!(h.app().history_open, "glass {glass}: clearing leaves the panel where the person left it");
            assert_eq!(h.app().strip.expect("glass {glass}: still drawn").h, px(DOWNLOAD_ROW_PX) + px(8.0), "glass {glass}: down to its one line");
            assert_eq!(h.app().note.as_ref().map(|(text, _)| text.clone()).as_deref(), Some("History cleared"), "glass {glass}: and the bar says it happened");
        }
    }

    fn bentry(url: &str, title: &str) -> lucinanet_omnibox::BookmarkEntry {
        lucinanet_omnibox::BookmarkEntry { url: url.into(), title: title.into(), folder_path: "Other Bookmarks".into() }
    }

    /// LN-C129: Ctrl+Shift+O (and Ctrl+B) put the bookmarks panel up, ask the engine for the list (and only then), and move
    /// over it with Up and Down; Enter opens the row in the shown tab the way an address-bar row does, Esc closes.
    #[test]
    fn the_bookmarks_command_lists_the_bookmarks_and_enter_opens_one() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        assert!(!h.app().bookmarks_open && h.app().strip.is_none(), "nothing up before the command");

        h.press(code::O, ctrl(true));
        assert!(h.app().bookmarks_open, "Ctrl+Shift+O opened the panel");
        let asked = sent();
        assert_eq!(asked.len(), 1, "one request, to the engine: {asked:?}");
        assert!(asked[0].starts_with("ListBookmarks") && asked[0].contains("limit: 200"), "{asked:?}");
        assert!(h.app().strip.is_some(), "the panel is over the page while it waits for the list");
        let id = h.app().bookmarks_ask;

        // An answer to another request is an old one.
        tell(&mut h, News::BookmarkList { id: id + 1, entries: vec![bentry("https://old.example.org/", "Old")] });
        assert!(h.app().bookmarks.is_empty(), "a stale answer is dropped");

        let entries = vec![
            bentry("https://c.example.com/page", "Third"),
            bentry("https://b.example.org/", ""),
            bentry("https://a.example.net/x", "First"),
        ];
        tell(&mut h, News::BookmarkList { id, entries });
        let urls: Vec<&str> = h.app().bookmarks.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, ["https://c.example.com/page", "https://b.example.org/", "https://a.example.net/x"], "in the order given");
        assert_eq!(h.app().bookmarks_sel, 0, "the first row is the one Enter would open");
        assert_eq!(bookmark_note(&h.app().bookmarks), None, "a list says nothing");
        let strip = h.app().strip.expect("the panel is drawn");
        assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "at the page's bottom edge, as the other panels are");
        assert!(sent().is_empty(), "listing asks for nothing more");

        h.key(keys::KEY_DOWN);
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().bookmarks_sel, 2, "two Downs reached the third row");
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().bookmarks_sel, 2, "and the list does not wrap past its end");
        h.key(keys::KEY_UP);
        h.key(keys::KEY_DOWN);
        assert_eq!(h.app().bookmarks_sel, 2);
        assert!(sent().is_empty(), "the page never saw an arrow");

        h.key(keys::KEY_ENTER);
        let went = sent();
        assert_eq!(went.len(), 1, "{went:?}");
        assert!(went[0].starts_with("LoadTyped") && went[0].contains("a.example.net") && went[0].contains("path: \"/x\"") && went[0].contains("search: false"), "{went:?}");
        assert!(!h.app().bookmarks_open, "Enter closed the panel");
        assert!(h.app().strip.is_none(), "and nothing is left over the page");
    }

    /// Esc closes the panel and is not the page's; an empty store says so in one line; the key is a toggle; Ctrl+B is the same.
    #[test]
    fn the_bookmarks_panel_closes_on_esc_and_says_so_when_empty() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.press(code::B, ctrl(false));
        assert!(h.app().bookmarks_open, "Ctrl+B is the other key for it");
        sent();
        let id = h.app().bookmarks_ask;
        tell(&mut h, News::BookmarkList { id, entries: Vec::new() });
        assert!(h.app().bookmarks_open);
        assert_eq!(bookmark_note(&h.app().bookmarks), Some(NO_BOOKMARKS), "an empty list says so");
        assert_eq!(NO_BOOKMARKS, "No bookmarks", "in the words a person reads");
        let k = h.app().scale;
        let strip = h.app().strip.expect("drawn all the same");
        assert_eq!(strip.h, (DOWNLOAD_ROW_PX * k).round() as i32 + (8.0 * k).round() as i32, "one row, as the other notes");
        h.key(keys::KEY_ENTER);
        assert!(sent().is_empty() && h.app().bookmarks_open, "Enter with nothing to open does nothing");

        h.key(code::ESC);
        assert!(sent().is_empty(), "the page never sees the panel's Esc");
        assert!(!h.app().bookmarks_open, "Esc closed it");
        assert!(h.app().strip.is_none());

        h.press(code::O, ctrl(true));
        assert!(h.app().bookmarks_open, "the key opens it again, and asks again");
        assert_eq!(sent().len(), 1);
        h.press(code::O, ctrl(true));
        assert!(!h.app().bookmarks_open, "and takes it down again");
        assert!(sent().is_empty(), "closing asks for nothing");
    }

    /// One panel at a time: each of the commands takes the others down, and the history panel still works. LN-C020
    /// added a fourth, which no chord has a row for - the shield is its only way in - and the rule is the same for it.
    #[test]
    fn the_panels_are_never_up_together() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let up = |h: &mut Harness<Browser>| {
            let a = h.app();
            (a.downloads_open, a.history_open, a.bookmarks_open, a.vpn_open)
        };
        let vpn = bar_icons(&placed(&mut h, Part::DragRegion), h.app().scale, false).4;
        let press_vpn = |h: &mut Harness<Browser>| h.click(vpn.x + vpn.w / 2, vpn.y + vpn.h / 2);
        h.press(code::Y, ctrl(true));
        assert_eq!(up(&mut h), (true, false, false, false));
        h.press(code::O, ctrl(true));
        assert_eq!(up(&mut h), (false, false, true, false), "bookmarks took the downloads panel down");
        h.press(code::H, ctrl(false));
        assert_eq!(up(&mut h), (false, true, false, false), "history took the bookmarks panel down");
        h.press(code::O, ctrl(true));
        assert_eq!(up(&mut h), (false, false, true, false), "and bookmarks took history down");
        h.press(code::Y, ctrl(true));
        assert_eq!(up(&mut h), (true, false, false, false), "and downloads took bookmarks down");
        press_vpn(&mut h);
        assert_eq!(up(&mut h), (false, false, false, true), "and the VPN menu took downloads down");
        h.press(code::H, ctrl(false));
        assert_eq!(up(&mut h), (false, true, false, false), "and history took the VPN menu down");
        press_vpn(&mut h);
        assert_eq!(up(&mut h), (false, false, false, true), "which the shield puts back over the page");
        h.key(code::ESC);
        assert_eq!(up(&mut h), (false, false, false, false), "and Esc takes it down with the rest");

        // The history panel works as before after the others have come and gone.
        sent();
        h.press(code::H, ctrl(false));
        let asked = sent();
        assert!(asked.len() == 1 && asked[0].starts_with("ListHistory"), "{asked:?}");
        let id = h.app().history_ask;
        tell(&mut h, News::HistoryList { id, entries: vec![entry("https://h.example.com/", "H")] });
        h.key(keys::KEY_ENTER);
        let went = sent();
        assert!(went.len() == 1 && went[0].contains("h.example.com"), "{went:?}");

        // An answer for the bookmarks panel does nothing while it is not up, and a history answer is not a bookmarks one.
        h.press(code::O, ctrl(true));
        sent();
        let bid = h.app().bookmarks_ask;
        h.press(code::H, ctrl(false));
        sent();
        tell(&mut h, News::BookmarkList { id: bid, entries: vec![bentry("https://late.example.com/", "Late")] });
        assert!(h.app().bookmarks.is_empty(), "a bookmarks answer arriving after the panel went down is dropped");
    }

    /// What the panel says in a row: the title (the address when there is none) and the host, dimmed beside it.
    #[test]
    fn bookmark_rows_read_title_then_host() {
        assert_eq!(
            bookmark_row(&bentry("https://www.example.com/a/b?q=1", "A title")),
            ("A title".to_owned(), "www.example.com".to_owned())
        );
        assert_eq!(
            bookmark_row(&bentry("https://example.org/path", "")),
            ("https://example.org/path".to_owned(), "example.org".to_owned()),
            "no title: the address stands in for it"
        );
        assert_eq!(bookmark_row(&bentry("https://example.org/path", "  ")).0, "https://example.org/path", "a blank title is none");
        assert_eq!(bookmark_row(&bentry("about:blank", "")).1, "", "no host, nothing dimmed");
    }

    /// Both chromes draw the one bookmarks state, as they do the other panels'.
    #[test]
    fn both_chromes_show_the_same_bookmarks_panel() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = if glass { glass_window(0.0) } else { window() };
            tell(&mut h, News::Loading(false));
            sent();
            h.press(code::O, ctrl(true));
            assert!(h.app().bookmarks_open, "glass {glass}: the command opened the panel");
            let id = h.app().bookmarks_ask;
            tell(&mut h, News::BookmarkList { id, entries: vec![bentry("https://a.example.com/", "A"), bentry("https://b.example.com/", "B")] });
            let strip = h.app().strip.unwrap_or_else(|| panic!("glass {glass}: over the page in both chromes"));
            assert_eq!(strip.bottom(), h.app().page_rect.bottom(), "glass {glass}");
            assert_eq!(h.app().bookmarks.len(), 2, "glass {glass}");
            sent();
            h.key(keys::KEY_DOWN);
            h.key(keys::KEY_ENTER);
            let went = sent();
            assert!(went.len() == 1 && went[0].contains("b.example.com"), "glass {glass}: {went:?}");
            assert!(!h.app().bookmarks_open, "glass {glass}: Enter closes it in both");
        }
    }

    // ---- LN-C133: the find bar over the page's text ----

    fn tblock(texts: &[&str]) -> lucinanet_find::Block {
        lucinanet_find::Block {
            runs: texts.iter().enumerate().map(|(i, t)| lucinanet_find::Run { node: i as u64 + 1, text: (*t).to_string() }).collect(),
        }
    }

    /// Answer the text request that is out, the way the engine does.
    fn answer_text(h: &mut Harness<Browser>, blocks: Vec<lucinanet_find::Block>, partial: bool) {
        let id = h.app().find_ask;
        tell(h, News::PageText { id, blocks, partial });
    }

    fn shift_mods() -> keys::Mods {
        keys::Mods { shift: true, ..keys::Mods::default() }
    }

    /// An open bar over a page that says "alpha beta alpha" and a typed "alpha".
    fn find_window(glass: bool) -> Harness<Browser> {
        use lucinanet_shortcuts::code;
        let mut h = if glass { glass_window(0.0) } else { window() };
        tell(&mut h, News::Loading(false));
        tell(&mut h, News::Url("https://example.com/1".into()));
        sent();
        h.press(code::F, ctrl(false));
        answer_text(&mut h, vec![tblock(&["alpha beta alpha"])], false);
        h.type_str("alpha");
        sent();
        h
    }

    /// Ctrl+F puts the bar up and asks the engine for the page's text, once per press; the page never sees the key, and the
    /// find keys with no bar up do nothing at all.
    #[test]
    fn ctrl_f_opens_the_bar_and_asks_for_the_page_text() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        sent();
        h.press(code::F3, keys::Mods::default());
        h.press(code::F3, shift_mods());
        assert!(sent().is_empty(), "F3 with no bar up asks for nothing and the page does not see it");
        assert!(!h.app().find_open);

        h.press(code::F, ctrl(false));
        assert!(h.app().find_open);
        let first = h.app().find_ask;
        assert_eq!(sent(), vec![format!("PageText {{ id: {first} }}")], "one request, no key to the page");
        h.press(code::F, ctrl(false));
        let second = h.app().find_ask;
        assert_ne!(first, second, "Ctrl+F again asks again, with a new id");
        assert_eq!(sent(), vec![format!("PageText {{ id: {second} }}")]);
    }

    /// Typing runs the search over the blocks, Enter and F3 go to the next match, Shift+Enter and Shift+F3 to the previous
    /// one, and the counter says "n of m" in Firefox's words, the wrap after it. None of it reaches the page.
    #[test]
    fn typing_searches_the_text_and_enter_and_f3_step_through_the_matches() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        sent();
        h.press(code::F, ctrl(false));
        // Typed before the text came: nothing to show yet, and the answer runs the search by itself.
        h.type_str("alpha");
        assert_eq!(h.app().find_counter(), "", "no text yet, nothing said");
        answer_text(&mut h, vec![tblock(&["alpha beta alpha"]), tblock(&["gamma"])], false);
        assert_eq!(h.app().find_counter(), "1 of 2 matches");
        h.key(keys::KEY_ENTER);
        assert_eq!(h.app().find_counter(), "2 of 2 matches");
        h.key(keys::KEY_ENTER);
        assert_eq!(h.app().find_counter(), "1 of 2 matches Reached end of page, continued from top");
        h.press(keys::KEY_ENTER, shift_mods());
        assert_eq!(h.app().find_counter(), "2 of 2 matches Reached top of page, continued from bottom");
        h.press(code::F3, shift_mods());
        assert_eq!(h.app().find_counter(), "1 of 2 matches");
        h.press(code::F3, keys::Mods::default());
        assert_eq!(h.app().find_counter(), "2 of 2 matches");
        // Backspace re-runs it: "alph" still matches twice, "alphax" none.
        h.key(keys::KEY_BACKSPACE);
        assert_eq!(h.app().find_counter().split(' ').nth(2), Some("2"), "{}", h.app().find_counter());
        h.type_str("ax");
        assert_eq!(h.app().find_counter(), "Phrase not found");
        assert!(!sent().iter().any(|c| c.starts_with("Key")), "the page saw none of it");
    }

    /// The engine's limit is said in the counter.
    #[test]
    fn a_partial_text_says_so_in_the_counter() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        h.press(lucinanet_shortcuts::code::F, ctrl(false));
        h.type_str("alpha");
        answer_text(&mut h, vec![tblock(&["alpha beta alpha"])], true);
        assert_eq!(h.app().find_counter(), "1 of 2 matches (partial)");
        h.type_str("zz");
        assert_eq!(h.app().find_counter(), "Phrase not found (partial)", "a miss in a cut text may be a miss of the cut");
    }

    /// An answer to another request is an old one, and so is one that comes after the bar went down.
    #[test]
    fn an_old_answer_is_dropped() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        h.press(lucinanet_shortcuts::code::F, ctrl(false));
        let id = h.app().find_ask;
        tell(&mut h, News::PageText { id: id + 1, blocks: vec![tblock(&["alpha"])], partial: false });
        assert!(h.app().find_blocks.is_empty(), "another request's answer is dropped");
        h.key(keys::KEY_ESC);
        tell(&mut h, News::PageText { id, blocks: vec![tblock(&["alpha"])], partial: false });
        assert!(h.app().find_blocks.is_empty(), "an answer after the bar closed is dropped, not kept for later");
    }

    /// Esc (the bar's own key, with the page's text held) closes the bar and drops every block and match; the page never
    /// sees the key; opening again asks again and shows the new text only.
    #[test]
    fn closing_the_bar_drops_the_text() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = find_window(false);
        assert_eq!(h.app().find_counter(), "1 of 2 matches");
        assert!(!h.app().find_blocks.is_empty());
        h.key(keys::KEY_ESC);
        assert!(!sent().iter().any(|c| c.starts_with("Key")), "Esc was the bar's");
        assert!(!h.app().find_open, "the bar is down");
        assert!(h.app().find_blocks.is_empty(), "the blocks are gone with it");
        assert_eq!(h.app().find_counter(), "", "and so are the matches");
        assert!(h.app().finder.matches().is_empty());
        // Up again: the text is asked for afresh, and what comes is what is searched.
        h.press(lucinanet_shortcuts::code::F, ctrl(false));
        assert_eq!(h.app().find_counter(), "", "nothing from the last time");
        answer_text(&mut h, vec![tblock(&["alpha"])], false);
        assert_eq!(h.app().find_counter(), "1 of 1 match", "the query stayed in the field, the text is the new one");
    }

    /// A page that changes under an open bar leaves it with no stale result: another address, a new load, another tab and a
    /// crash each drop the blocks, and an answer to the request made before is dropped. Typing then asks again.
    #[test]
    fn navigation_a_new_load_a_tab_change_and_a_crash_drop_the_text() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let events: [(&str, News); 4] = [
            ("another address", News::Url("https://example.com/elsewhere".into())),
            ("a load starting", News::Loading(true)),
            ("another tab", News::Tabs { tabs: tabs(2), active: 2 }),
            ("a crash", News::Crashed("boom".into())),
        ];
        for (what, news) in events {
            let mut h = find_window(false);
            // The same address again is the same page.
            let old = h.app().find_ask;
            tell(&mut h, News::Url("https://example.com/1".into()));
            assert!(!h.app().find_blocks.is_empty(), "{what}: the same address keeps the text");
            tell(&mut h, news);
            assert!(h.app().find_blocks.is_empty(), "{what}: the blocks are dropped");
            assert_eq!(h.app().find_counter(), "", "{what}: no stale result");
            assert!(h.app().finder.matches().is_empty(), "{what}: no stale matches");
            tell(&mut h, News::PageText { id: old, blocks: vec![tblock(&["alpha alpha alpha"])], partial: false });
            assert!(h.app().find_blocks.is_empty(), "{what}: the old request's answer is dropped");
        }
        // A bar still up asks again when typing resumes.
        let mut h = find_window(false);
        tell(&mut h, News::Url("https://example.com/other".into()));
        sent();
        h.type_str("a");
        let asked = sent();
        assert!(asked.iter().any(|c| c.starts_with("PageText")), "typing on a bar with no text asks for it: {asked:?}");
        // The field still holds "alpha", and the typed "a" made it "alphaa".
        answer_text(&mut h, vec![tblock(&["alphaa b alphaa"])], false);
        assert_eq!(h.app().find_counter(), "1 of 2 matches");
        // Another tab closes the bar: it was the other page's.
        tell(&mut h, News::Tabs { tabs: tabs(2), active: 2 });
        assert!(!h.app().find_open, "the tab change took the bar down");
    }

    /// Both chromes hold the one find state.
    #[test]
    fn both_chromes_hold_the_same_find_state() {
        use lucinanet_shortcuts::code;
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        for glass in [false, true] {
            let mut h = find_window(glass);
            assert!(h.app().find_open, "glass {glass}");
            assert_eq!(h.app().find_counter(), "1 of 2 matches", "glass {glass}");
            h.press(code::F3, keys::Mods::default());
            assert_eq!(h.app().find_counter(), "2 of 2 matches", "glass {glass}");
            let bar = h.app().find_rect.unwrap_or_else(|| panic!("glass {glass}: the strip is drawn over the page"));
            assert!(h.app().page_rect.contains(bar.x, bar.y), "glass {glass}: over the page");
            h.key(keys::KEY_ESC);
            assert!(!h.app().find_open && h.app().find_blocks.is_empty() && h.app().find_rect.is_none(), "glass {glass}");
        }
    }

    /// A page with no text, or none yet: the finder's own words, and nothing breaks on an empty block.
    #[test]
    fn a_page_without_text_says_what_the_finder_says() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, News::Loading(false));
        h.press(lucinanet_shortcuts::code::F, ctrl(false));
        assert_eq!(h.app().find_counter(), "", "no query, no counter");
        h.type_str("x");
        answer_text(&mut h, Vec::new(), false);
        assert_eq!(h.app().find_counter(), "Phrase not found");
        h.key(keys::KEY_ENTER);
        h.press(lucinanet_shortcuts::code::F3, shift_mods());
        assert_eq!(h.app().find_counter(), "Phrase not found", "stepping over nothing changes nothing");
        h.press(lucinanet_shortcuts::code::F, ctrl(false));
        answer_text(&mut h, vec![lucinanet_find::Block { runs: Vec::new() }, tblock(&[""])], false);
        assert_eq!(h.app().find_counter(), "Phrase not found");
    }

    /// CO-C020 (CO-R083 §5, Test 1): the page's own translation of a Cmd press. `desktop.rs` folds a Mac's Cmd
    /// into `ctrl` and pins `meta` to false, which is right for the browser's Linux-shaped table and wrong for the
    /// page: the engine binds its clipboard chords to `CMD_OR_CONTROL`, META on a macOS build.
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

    /// CO-C023 (REPORT-APP.md §1b, the open question): does the letter lookup drop a `v` whose Ctrl bit is
    /// the Mac's folded Cmd? It does not - `char_for` reads only `shift` and `caps` (`lucina-app`'s `keys.rs`,
    /// `PLAIN[47] == b'v'`), so a Ctrl or Meta chord still gives the lowercase letter and `to_key` is never
    /// reached with `None`. The press therefore survives the translation; only the modifier identity was ever
    /// lost, which is what `a_command_v_gives_the_page_a_meta_key` covers.
    #[test]
    fn the_letter_lookup_does_not_drop_a_controlled_v() {
        let held = |mods: keys::Mods| keys::char_for(keys::KEY_V, mods);
        for name in ["ctrl", "meta"] {
            let mods = if name == "ctrl" { keys::Mods { ctrl: true, ..keys::Mods::default() } } else { keys::Mods { meta: true, ..keys::Mods::default() } };
            assert_eq!(held(mods), Some('v'), "{name}+v must still be the letter v, not a control character");
        }
        // The folded Cmd+V of `desktop.rs` reaches `to_key` on both arms of the platform flag.
        let cmd_v = Press { code: keys::KEY_V, mods: keys::Mods { ctrl: true, ..keys::Mods::default() } };
        for macos in [false, true] {
            let (key, _) = to_key_for(cmd_v, macos).expect("the chord is not dropped by the letter lookup");
            assert_eq!(key, Key::Character("v".into()), "the page sees the letter v on a {} build", if macos { "Mac" } else { "Linux" });
            assert_ne!(key, Key::Character("\u{16}".into()), "Ctrl+V is not delivered as the SYNCHRONOUS-IDLE control character");
        }
        // Shift is the one modifier the lookup does read, and it is the letter's case that moves - which is
        // what the engine's own `'V'` chord in `editing.rs` is written against.
        assert_eq!(held(keys::Mods { ctrl: true, shift: true, ..keys::Mods::default() }), Some('V'));
    }

    /// CO-C020: the routing, end to end through the window's own key handling - the fold is undone for the page
    /// and the browser keeps its own chords. `to_key` reads this build's platform, so what the page is handed here
    /// is META on a Mac and CONTROL on this host; the two arms themselves are `to_key_for` above.
    ///
    /// The vehicle is `a`, not the `v` the bug report names: on a Mac the `v` chord is the window's own
    /// `Edit(Paste)` (`mac_edit_chords_route_the_pages_clipboard_keys_below`), so it never reaches this
    /// translation. `a` is a plain Ctrl chord the browser table leaves to the page, which is the case the
    /// fold is about.
    #[test]
    fn the_page_is_given_the_command_key_as_the_page_expects_it() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        // `window()` leaves the page holding the keys: Ctrl+L took them, Esc gave them back.
        h.press(keys::KEY_A, keys::Mods { ctrl: true, ..keys::Mods::default() });
        let (want, without) = if cfg!(target_os = "macos") { ("META", "CONTROL") } else { ("CONTROL", "META") };
        let log = sent();
        assert!(
            log.iter().any(|c| c.starts_with("Key") && c.contains("Character(\"a\")") && c.contains(want) && !c.contains(without)),
            "Cmd+A never reached the page as {want}: {log:?}"
        );
    }

    /// CO-C020: the seam a menu item would stand behind. No shortcut row and no key is involved: this is how an
    /// Edit menu, the ⋯ button or a context-menu Paste reaches the page's focused field.
    #[test]
    fn the_window_can_ask_the_page_for_the_clipboard() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        for (action, want) in [(EditAction::Paste, "Edit(Paste)"), (EditAction::Copy, "Edit(Copy)"), (EditAction::Cut, "Edit(Cut)")] {
            h.app().edit(action);
            assert_eq!(sent(), [want.to_string()], "{action:?}");
        }
    }

    /// The pure half of the Mac paste fix: which press is a clipboard chord, and whose it is.
    #[test]
    fn a_hosts_clipboard_chords_are_the_three_letters_and_nothing_else() {
        let ctrl = |code: u16| Press { code, mods: keys::Mods { ctrl: true, ..keys::Mods::default() } };
        // The Mac window's answer: the three letters, and no other key.
        for (press, want) in [
            (ctrl(keys::KEY_V), Some(EditAction::Paste)),
            (ctrl(keys::KEY_C), Some(EditAction::Copy)),
            (ctrl(keys::KEY_X), Some(EditAction::Cut)),
        ] {
            assert_eq!(page_edit_chord(press, true), want, "{press:?}");
        }
        assert_eq!(page_edit_chord(ctrl(keys::KEY_A), true), None, "the rest of the alphabet is the page's");
        // A bare letter is typing, and a chord with a second modifier is somebody else's.
        for code in [keys::KEY_V, keys::KEY_C, keys::KEY_X] {
            assert_eq!(page_edit_chord(Press { code, mods: keys::Mods::default() }, true), None, "a bare {code}");
            for name in ["shift", "alt", "meta"] {
                let mods = match name {
                    "shift" => keys::Mods { ctrl: true, shift: true, ..keys::Mods::default() },
                    "alt" => keys::Mods { ctrl: true, alt: true, ..keys::Mods::default() },
                    _ => keys::Mods { ctrl: true, meta: true, ..keys::Mods::default() },
                };
                assert_eq!(page_edit_chord(Press { code, mods }, true), None, "ctrl+{name}+{code} is not the window's chord");
            }
        }
        // Linux's answer, and the Juno one: no press is the window's, whatever it holds.
        for code in [keys::KEY_V, keys::KEY_C, keys::KEY_X, keys::KEY_A] {
            assert_eq!(page_edit_chord(ctrl(code), false), None, "{code} stays the page's key without the host");
        }
    }

    /// The routing this fixes: on a Mac the page's field wants the Edit menu's command, so `ctrl` + the
    /// letter becomes `Cmd::Edit` rather than a keydown the page has to know the chord for. Without the
    /// host's flag - which is every Linux and Juno build - the same press is still the page's own key.
    #[test]
    fn the_clipboard_chords_reach_the_page_as_editing_commands() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        h.app().set_page_edit_chords(true);
        for (code, want) in [
            (keys::KEY_V, "Edit(Paste)"),
            (keys::KEY_C, "Edit(Copy)"),
            (keys::KEY_X, "Edit(Cut)"),
        ] {
            h.press(code, keys::Mods { ctrl: true, ..keys::Mods::default() });
            assert_eq!(sent(), [want.to_string()], "{code} as a chord");
        }
        // A letter the host does not claim still goes to the page, folded as `to_key` folds it.
        h.press(keys::KEY_A, keys::Mods { ctrl: true, ..keys::Mods::default() });
        let log = sent();
        assert!(log.iter().any(|c| c.starts_with("Key") && c.contains("Character(\"a\")")), "Ctrl+A left the page: {log:?}");
        assert!(!log.iter().any(|c| c.starts_with("Edit")), "Ctrl+A is not an editing command: {log:?}");
        // Shift+C and the rest are not the chord either; the page keeps them.
        h.press(keys::KEY_C, keys::Mods { ctrl: true, shift: true, ..keys::Mods::default() });
        let log = sent();
        assert!(!log.iter().any(|c| c.starts_with("Edit")), "Ctrl+Shift+C is Copy's opposite, not Copy: {log:?}");
    }

    /// The Mac window's rule for the row's empty stretch, in both of its halves: which press it may hold
    /// at all, and how far that press has to travel before the window moves with it. `desktop.rs` holds a
    /// press on the stretch until the second says yes, which is what a held click over the page needs to
    /// stay a selection.
    #[test]
    fn mac_drag_holds_a_press_until_it_travels() {
        let from = (100, 60);
        // The press itself, and a tremor of the hand: a click, and the toolkit is told nothing.
        assert!(!exceeds_drag_threshold(from.0, from.1, from.0, from.1), "the press where it began");
        for (x, y) in [(103, 60), (97, 60), (100, 63), (100, 57), (103, 63), (97, 57)] {
            assert!(!exceeds_drag_threshold(x, y, from.0, from.1), "({x}, {y}) is {from:?} with one axis under {DRAG_THRESHOLD}");
        }
        // At the threshold and past it, on either axis and in either direction: the window's to move.
        for (x, y) in [(104, 60), (96, 60), (100, 64), (100, 56), (103, 64), (120, 900)] {
            assert!(exceeds_drag_threshold(x, y, from.0, from.1), "({x}, {y}) has left {from:?} by {DRAG_THRESHOLD} or more");
        }
        // Only a press on the stretch is ever held: `desktop.rs` starts a window drag for no other, so a
        // held click on the page, on a tab or on the field goes to the toolkit as a press and a release.
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let d = placed(&mut h, Part::DragRegion);
        let field = placed(&mut h, Part::Field);
        let page = h.app().page_rect;
        assert!(h.app().drags_window(centre(&d).0, centre(&d).1), "the stretch is the window's, and its alone");
        for (name, at) in [
            ("the page", (page.x + 40, page.y + 40)),
            ("a row below the stretch", (centre(&d).0, d.bottom().round() as i32 + 2)),
            ("past the stretch's right end", (d.right().round() as i32 + 4, centre(&d).1)),
            ("the field", centre(&field)),
        ] {
            assert!(!h.app().drags_window(at.0, at.1), "{name} is not the window's to move: {at:?}");
        }
        h.click(page.x + 40, page.y + 40);
        let log = sent();
        assert!(
            log.iter().any(|c| c.starts_with("Button") && c.contains("down: true"))
                && log.iter().any(|c| c.starts_with("Button") && c.contains("down: false")),
            "a press and a release on the page must reach the page, or nothing selects there: {log:?}"
        );
    }

    #[test]
    fn without_a_mac_host_the_clipboard_chords_stay_the_pages_keys() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        for code in [keys::KEY_V, keys::KEY_C, keys::KEY_X] {
            h.press(code, keys::Mods { ctrl: true, ..keys::Mods::default() });
            let log = sent();
            assert!(
                log.iter().any(|c| c.starts_with("Key")),
                "{code} on a host that asks for no chords must still be a key: {log:?}"
            );
            assert!(!log.iter().any(|c| c.starts_with("Edit")), "{code} became an editing command unasked: {log:?}");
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

    /// A window of the classic chrome at `width` x `height`, with the fake engine behind it and no news
    /// through it: what the test above compares a resize against, since a resize's whole claim is that it
    /// ends where opening at that size would have.
    fn bare(width: u32, height: u32) -> Harness<Browser> {
        let first = Url::parse("https://example.com/").unwrap();
        let classic = chrome::Settings { mode: Mode::Classic, left_inset: 0.0 };
        Harness::new(Browser::with_chrome(Arc::new(|_| {}), first, fake, classic), width, height)
    }

    /// The release page an answer names. Where it points is the engine's business - it kept it only because it
    /// begins with this browser's own releases - and the window's is to open exactly what it was given.
    const RELEASE: &str = "https://releases.example/tag/v9.9.9";

    fn update_news() -> News {
        News::UpdateAvailable { version: "9.9.9".to_owned(), url: RELEASE.to_owned() }
    }

    /// The card: up on the engine's answer, its own presses and nothing else's, down on either of its two marks,
    /// and standing down while the page asks something.
    #[test]
    fn the_update_card_takes_its_own_presses() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        let t = lucina_app::Theme::new(1920, 1080);
        // Nothing is on the page before the one answer comes.
        assert!(h.app().update_banner.is_none() && h.app().update_at.is_none(), "no card before the answer");
        tell(&mut h, update_news());
        let card = h.app().update_at.expect("the answer puts the card up");
        let (pill, cross) = update_parts(&t, card);
        let page = h.app().page_rect;
        assert!(card.x >= page.x && card.y >= page.y && card.right() <= page.right(), "the card floats inside the page");
        assert_eq!(shown(&h, card.x + card.w / 2, card.y + t.px(40.0)), Some(UPDATE_FACE), "and paints its own face over it");
        // A press beside it is the page's, as it was.
        h.click(card.x, card.bottom() + t.px(60.0));
        assert!(sent().iter().any(|c| c.starts_with("Button")), "a press beside the card reaches the page");
        // The pill: the release in a tab of its own, and the card down with it.
        h.click(pill.x + pill.w / 2, pill.y + pill.h / 2);
        let want = format!("{:?}", Cmd::NewTab(Some(Url::parse(RELEASE).unwrap())));
        let log = sent();
        assert!(log.iter().any(|c| *c == want), "the pill opens the release: {log:?}");
        assert!(h.app().update_banner.is_none() && h.app().update_at.is_none(), "and the card is down: {log:?}");
        // The cross, on a card that came back: nothing is opened, and it goes down the same.
        tell(&mut h, update_news());
        h.click(card.x + t.px(4.0), card.y + t.px(4.0));
        assert!(sent().is_empty(), "a press on the card's face is nothing at all");
        assert!(h.app().update_banner.is_some(), "and the card stays up for it");
        h.click(cross.x + cross.w / 2, cross.y + cross.h / 2);
        assert!(sent().is_empty(), "the cross opens no page");
        assert!(h.app().update_banner.is_none() && h.app().update_at.is_none(), "and puts the card down");
    }

    /// A page that asks something of the person is the louder of the two: the card is neither drawn nor pressed
    /// while the dialog holds the window, and comes back when it lets go.
    #[test]
    fn a_dialog_outweighs_the_update_card() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let mut h = window();
        tell(&mut h, update_news());
        let card = h.app().update_at.expect("the card is up");
        tell(&mut h, dialog(7, DialogKind::Confirm));
        assert!(h.app().update_at.is_none(), "and stands down while the page asks");
        // The pixels it used to hold are not the card's any more: nothing opens from behind a dialog.
        h.click(card.x + card.w / 2, card.y + card.h / 2);
        assert!(sent().iter().all(|c| !c.starts_with("NewTab")), "no release opens from behind a dialog");
        tell(&mut h, News::Control(None));
        assert_eq!(h.app().update_at, Some(card), "and the card the dialog covered comes back where it was");
    }
}


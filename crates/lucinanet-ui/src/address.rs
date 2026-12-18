//! What the address bar decides, apart from drawing it: what Enter does with the text (`lucinanet-omnibox`'s
//! `classify`), which rows the dropdown shows and how the arrow keys move over them, and what the field shows of an address
//! while nobody is typing in it. All of it is plain data in and out, so it is tested without a window
//! (docs/specs/wiring-omnibox-history.md).

use lucinanet_omnibox::{
    Action, BookmarkEntry, Context, HistoryEntry, Kind, MAX_SUGGESTIONS, NoEngineReason, RankInput, Refusal, SearchEngine, Suggestion, classify, inline_origin, suggest,
};
use lucinanet_settings::Settings;
use url::Url;

use crate::Cmd;

/// The engines the bar searches with, read from the settings (`search.default_engine` and `search.engines`): this file
/// names no engine of its own. The shipped settings hold one engine as the initial preference, and a person can change
/// it. No engine (an empty list) means a typed search goes nowhere ([`refusal_for`]).
pub struct Engines {
    default_engine: Option<SearchEngine>,
    keywords: Vec<SearchEngine>,
    /// The engine Shift-Return searches with: the first engine on the list that is not the default one. `None` when the
    /// list holds only the default (then Shift-Return is Return).
    second: Option<SearchEngine>,
    suggest_remote: bool,
}

impl Default for Engines {
    /// The engines of the shipped settings, until a profile's settings are loaded.
    fn default() -> Engines {
        Engines::from_settings(&Settings::default())
    }
}

impl Engines {
    /// The engines `settings` names. The default engine is the one `search.default_engine` names, or the first one on
    /// the list; an empty list leaves none.
    pub fn from_settings(settings: &Settings) -> Engines {
        let engines = &settings.search.engines;
        let as_engine = |engine: &lucinanet_settings::Engine| SearchEngine {
            name: engine.name.clone(),
            keyword: engine.keyword.clone(),
            template: engine.template.clone(),
        };
        let default_engine = if engines.is_empty() { None } else { Some(as_engine(settings.default_engine())) };
        let keywords = engines.iter().filter(|engine| engine.keyword.is_some()).map(as_engine).collect();
        let default_id = &settings.default_engine().id;
        let second = engines.iter().find(|engine| engine.id != *default_id).filter(|_| default_engine.is_some()).map(as_engine);
        Engines { default_engine, keywords, second, suggest_remote: settings.search.suggest_remote }
    }

    /// The engine Shift-Return sends a search to, if there is one besides the default.
    pub fn second(&self) -> Option<&SearchEngine> {
        self.second.as_ref()
    }

    /// No engine: typed text that is not an address is refused.
    pub fn none() -> Engines {
        Engines { default_engine: None, keywords: Vec::new(), second: None, suggest_remote: false }
    }

    pub fn context(&self) -> Context<'_> {
        Context { default_engine: self.default_engine.as_ref(), keywords: &self.keywords, allow_single_label_hosts: false }
    }
}

/// What the bar says when Enter on `typed` has nothing it may do: a search with no engine to send it to, or text the bar
/// refuses outright (`javascript:`); `None` when Enter has something to do (or nothing to do).
pub fn refusal_for(typed: &str, engines: &Engines) -> Option<&'static str> {
    match classify(typed, &engines.context()) {
        Action::NoEngine { reason: NoEngineReason::Missing, .. } => Some("No search engine is set: choose one in settings, or type an address"),
        Action::NoEngine { reason: NoEngineReason::Unusable, .. } => {
            Some("The search engine's template is not usable: fix it in settings, or type an address")
        }
        Action::Refused { reason: Refusal::Javascript } => Some("javascript: addresses are not opened from the bar"),
        _ => None,
    }
}

/// The hint of an empty field while Enter on a term has an engine to send it to. The words the bar has always shown: with
/// a usable engine the hint says nothing different, so it changes nothing seen today.
pub const PLACEHOLDER_SEARCH: &str = "Search or enter an address";
/// The hint of an empty field when Enter on a term would be refused for want of an engine ([`refusal_for`]'s `NoEngine`,
/// LN-C103): an address is still something the bar can do, a search is not, and the hint must not promise one.
pub const PLACEHOLDER_ADDRESS_ONLY: &str = "Enter an address";

/// The hint an empty address field shows, from the engines the omnibox holds. Both chromes read this (the classic field's
/// `TextEdit` and the glass frame's [`crate::glass::State`]), so the one string is the one rule and a field never says
/// more than the bar can do.
///
/// A default engine whose template cannot be filled counts as none, exactly as [`refusal_for`] counts it: `"a b"` is the
/// shortest text Enter makes a search of, and an engine that cannot turn it into an address cannot search at all.
pub fn placeholder_for(engines: &Engines) -> &'static str {
    let can_search = engines.context().default_engine.is_some_and(|engine| engine.url_for("a b").is_some());
    if can_search { PLACEHOLDER_SEARCH } else { PLACEHOLDER_ADDRESS_ONLY }
}

/// How long a refusal's shake and red flash last. A fixed short time: there is no reduce-motion switch in the tree yet.
pub const SHAKE_FOR: std::time::Duration = std::time::Duration::from_millis(420);
/// The widest the field moves sideways in a shake, in points.
pub const SHAKE_AMPLITUDE: f32 = 6.0;
/// How many back-and-forth swings fit in [`SHAKE_FOR`].
const SHAKE_SWINGS: f32 = 3.0;

/// How far, in points, the field is pushed sideways `elapsed` after a refusal: a decaying swing, zero at the start and
/// from [`SHAKE_FOR`] on, never wider than [`SHAKE_AMPLITUDE`]. A pure function of the time, so it needs no window.
pub fn shake_offset(elapsed: std::time::Duration) -> f32 {
    if elapsed >= SHAKE_FOR {
        return 0.0;
    }
    let t = elapsed.as_secs_f32() / SHAKE_FOR.as_secs_f32();
    SHAKE_AMPLITUDE * (1.0 - t) * (t * SHAKE_SWINGS * std::f32::consts::TAU).sin()
}

/// How red the field's edge is `elapsed` after a refusal, 1.0 at the start fading to 0.0 at [`SHAKE_FOR`] and after.
pub fn shake_flash(elapsed: std::time::Duration) -> f32 {
    if elapsed >= SHAKE_FOR {
        return 0.0;
    }
    (1.0 - elapsed.as_secs_f32() / SHAKE_FOR.as_secs_f32()).clamp(0.0, 1.0)
}

/// The page a window starts on when no address is given, and the page a new tab opens on: `about:home`, which the
/// engine writes out of the bookmark store and nobody is asked for (`home.rs` there). A fresh profile still
/// makes no request until the person acts.
pub fn start_url(first: Option<&str>) -> Url {
    first.and_then(to_url).unwrap_or_else(home_url)
}

/// `about:blank`.
pub fn blank_url() -> Url {
    Url::parse("about:blank").expect("a valid URL")
}

/// The start page's address. The engine serves it (`lucinanet-servo`'s `home.rs`), and the bar and the tab
/// strip keep the one spelling of it from here.
pub const HOME_URL: &str = "about:home";

/// `about:home`.
pub fn home_url() -> Url {
    Url::parse(HOME_URL).expect("a valid URL")
}

/// The settings page's address. The ⋮ button and the `,` chord both go here; what the page shows, and whether the
/// engine serves it at all, is the engine's (`lucinanet-servo`'s `home.rs` is the twin this one waits for).
pub const SETTINGS_URL: &str = "about:settings";

/// `about:settings`.
pub fn settings_url() -> Url {
    Url::parse(SETTINGS_URL).expect("a valid URL")
}

/// What the field shows of an address: nothing for the pages that are not places, which take the empty field and its
/// placeholder instead. `about:blank` is nowhere, and the start page is where a new tab already is — neither is worth
/// the person's reading, and neither is something they could copy out and hand to somebody else.
pub fn field_text(url: &str) -> &str {
    if url == "about:blank" || url == HOME_URL { "" } else { url }
}

/// Where Enter goes: the address, and whether the text became a search (a typed visit from the search source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Go {
    pub url: Url,
    pub search: bool,
}

impl Go {
    /// The command that loads it as a typed address.
    pub fn command(self) -> Cmd {
        Cmd::LoadTyped { url: self.url, search: self.search }
    }
}

/// What Enter does with `typed`; None for blank text.
pub fn go_for(typed: &str, engines: &Engines) -> Option<Go> {
    match classify(typed, &engines.context()) {
        Action::Empty | Action::NoEngine { .. } | Action::Refused { .. } => None,
        Action::Navigate { url, .. } => Some(Go { url, search: false }),
        Action::Search { url, .. } | Action::Keyword { url, .. } => Some(Go { url, search: true }),
    }
}

/// What Shift-Return does with `typed`, the exact text the person typed. A refusal (`javascript:`, no usable engine) is the
/// same as Return's, and an address is opened as Return opens it. Only text that Return would search for (or send to a
/// keyword) goes, verbatim, to the second engine: no row, no completion, no keyword rewrite. With no second engine this
/// is exactly [`go_for`].
pub fn go_shift_for(typed: &str, engines: &Engines) -> Option<Go> {
    let Some(second) = engines.second() else { return go_for(typed, engines) };
    match classify(typed, &engines.context()) {
        Action::Search { .. } | Action::Keyword { .. } => second.url_for(typed.trim()).map(|url| Go { url, search: true }),
        _ => go_for(typed, engines),
    }
}

/// What the bar says when Shift-Return on `typed` has nothing it may do: Return's refusal, or the second engine's template
/// not being usable.
pub fn refusal_shift_for(typed: &str, engines: &Engines) -> Option<&'static str> {
    if let Some(why) = refusal_for(typed, engines) {
        return Some(why);
    }
    let second = engines.second()?;
    let search = matches!(classify(typed, &engines.context()), Action::Search { .. } | Action::Keyword { .. });
    (search && second.url_for(typed.trim()).is_none()).then_some("The second search engine's template is not usable: fix it in settings")
}

/// An address, as the bar reads it: a URL, a bare host, or a search with the default engine.
pub fn to_url(typed: &str) -> Option<Url> {
    go_for(typed, &Engines::default()).map(|go| go.url)
}

/// The most characters a field is ever measured for: a ceiling for a caller whose box is wider than any address, and for
/// the search below an upper bound. `lucinanet-omnibox` counts scalars, so this is characters and not bytes.
pub const FIELD_MAX_CHARS: usize = 4096;

/// What a field of `width` points shows of `address`, with `domain` (the engine's registrable domain,
/// [`crate::TabInfo::registrable_domain`]) emphasised inside it: `lucinanet-omnibox`'s display, shortened by its own rules
/// until the caller's `measure` says it fits.
///
/// The field's text is not the address, and neither is the host: `https://` and a `www.` go, the tail that does not fit
/// becomes `…`, and what is left is what the person reads to know where he is (`docs/specs/wiring-omnibox-history.md`,
/// "Unfocused address display"). The width is searched over rather than computed because a glyph run is not a fixed number
/// of points: `measure` is the caller's own text measurement, so a glass canvas with its `Font` and a classic `Ui` with its
/// face each get the fit of their own glyphs, and both chromes still share the one rule about *what* is cut.
pub fn field_display(address: &str, domain: Option<&str>, width: f32, mut measure: impl FnMut(&str) -> f32) -> lucinanet_omnibox::display::Display {
    use lucinanet_omnibox::display::unfocused_display;

    // A display never grows with `max_chars` past the whole address, so the answer is a character count in this range and
    // every step of the search is a display that either fits or does not.
    let whole = address.chars().count().clamp(1, FIELD_MAX_CHARS);
    let widest = unfocused_display(address, domain, whole);
    if measure(&widest.text) <= width {
        return widest;
    }
    let (mut lo, mut hi) = (1, whole);
    while lo < hi {
        // Rounded up, so that `lo` is a width that has to be proved (see the step below) and the loop cannot stall.
        let mid = lo + (hi - lo + 1) / 2;
        if measure(&unfocused_display(address, domain, mid).text) <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    // Dropping a character can hand back more than one fewer (a `…` taking the place of a longer tail), so the search's
    // answer is verified downwards rather than trusted.
    let mut display = unfocused_display(address, domain, lo);
    while lo > 1 && measure(&display.text) > width {
        lo -= 1;
        display = unfocused_display(address, domain, lo);
    }
    display
}

/// [`field_display`]'s text in the three runs a field draws: the part before the emphasised one, that part, and the rest.
/// Either end can be empty; all three are when there is nothing to emphasise, which is the whole text drawn in one ink.
///
/// The range is the display's own, so it is a byte range of `display.text` on a char boundary — unless a caller paired a
/// display with another's range, in which case the text is drawn with nothing emphasised rather than panicking on a slice.
pub fn field_pieces(display: &lucinanet_omnibox::display::Display) -> (&str, &str, &str) {
    let text = display.text.as_str();
    let Some(range) = &display.domain else { return (text, "", "") };
    match (text.get(..range.start), text.get(range.clone())) {
        (Some(before), Some(strong)) => (before, strong, &text[range.end..]),
        _ => (text, "", ""),
    }
}

/// The dropdown's rows for `typed`: the omnibox crate's ranking over the history and bookmarks it was handed (remote
/// suggestions are not wired yet), plus a "search for" row under a host-like text that Enter would open as an address.
pub fn rows(typed: &str, history: &[HistoryEntry], bookmarks: &[BookmarkEntry], now_us: i64, cursor_at_end: bool, deleting: bool, engines: &Engines) -> Vec<Suggestion> {
    rows_with_remote(typed, history, bookmarks, &[], now_us, cursor_at_end, deleting, engines)
}

/// [`rows`] with the suggestions a remote source answered. They are used only when `search.suggest_remote` is on, and
/// there is no remote-suggestion request in this build: [`rows`] hands in none, so nothing asks a search engine while the
/// person types.
#[allow(clippy::too_many_arguments)]
pub fn rows_with_remote(typed: &str, history: &[HistoryEntry], bookmarks: &[BookmarkEntry], remote: &[String], now_us: i64, cursor_at_end: bool, deleting: bool, engines: &Engines) -> Vec<Suggestion> {
    let cx = engines.context();
    let remote = if engines.suggest_remote { remote } else { &[] };
    let mut rows = suggest(&RankInput { typed, cursor_at_end, deleting, now_us, history, bookmarks, remote, cx: &cx });
    if matches!(classify(typed, &cx), Action::Navigate { typed_scheme: false, .. }) && !rows.is_empty() {
        let terms = typed.trim().to_owned();
        // The search row goes to the default engine; with none there is no such row.
        let Some(url) = cx.default_engine.and_then(|engine| engine.url_for(&terms)) else { return rows };
        let row = Suggestion {
            kind: Kind::KeywordSearch,
            title: format!("{terms} \u{2014} search"),
            text: terms,
            url,
            score: 0,
            inline_completion: None,
            bookmarked: false,
        };
        rows.truncate(MAX_SUGGESTIONS - 1);
        rows.push(row);
    }
    rows
}

/// A key the dropdown takes while the address field has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Down,
    Up,
    Escape,
}

/// What a key did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The field now holds this text (the highlighted row's, or what was typed).
    Text(String),
    /// The dropdown closes and the field goes back to the page's address.
    Revert,
}

/// The open dropdown: the rows, the highlighted one, and whether the person moved off the first.
#[derive(Debug)]
pub struct Dropdown {
    typed: String,
    rows: Vec<Suggestion>,
    selected: usize,
}

impl Dropdown {
    fn new(typed: &str, rows: Vec<Suggestion>) -> Option<Dropdown> {
        (!rows.is_empty()).then(|| Dropdown { typed: typed.to_owned(), rows, selected: 0 })
    }

    pub fn rows(&self) -> &[Suggestion] {
        &self.rows
    }

    /// The highlighted row; the first is Enter's own choice until an arrow key moves.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The text the person typed, without a completion or a row's text.
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// Down and Up move over the rows and stop at the ends; the field shows the row's text (the typed text on the first
    /// row). Escape closes.
    pub fn key(&mut self, key: Key) -> Step {
        match key {
            Key::Escape => return Step::Revert,
            Key::Down => self.selected = (self.selected + 1).min(self.rows.len() - 1),
            Key::Up => self.selected = self.selected.saturating_sub(1),
        }
        Step::Text(if self.selected == 0 { self.typed.clone() } else { self.rows[self.selected].text.clone() })
    }

    /// What Enter opens when the person moved to another row; None on the first row (Enter then reads the field).
    pub fn chosen(&self) -> Option<Go> {
        self.pick(self.selected).filter(|_| self.selected != 0)
    }

    /// What a click on row `i` opens.
    pub fn pick(&self, i: usize) -> Option<Go> {
        let row = self.rows.get(i)?;
        Some(Go { url: row.url.clone(), search: matches!(row.kind, Kind::RemoteSearch | Kind::KeywordSearch) })
    }

    /// The tail to put after the typed text, selected, once the history is in; only while the first row is highlighted.
    pub fn completion(&self) -> Option<&str> {
        if self.selected != 0 {
            return None;
        }
        self.rows.first().and_then(|row| row.inline_completion.as_deref()).filter(|tail| !tail.is_empty())
    }
}

/// The omnibox: the engines, the history the engine last answered, and the dropdown over them.
pub struct Omnibox {
    pub engines: Engines,
    pub dropdown: Option<Dropdown>,
    /// The id of the query the engine is to answer; an older answer is ignored.
    query: u64,
    history: Vec<HistoryEntry>,
    bookmarks: Vec<BookmarkEntry>,
    cursor_at_end: bool,
    deleting: bool,
}

impl Default for Omnibox {
    fn default() -> Omnibox {
        Omnibox { engines: Engines::default(), dropdown: None, query: 0, history: Vec::new(), bookmarks: Vec::new(), cursor_at_end: true, deleting: false }
    }
}

impl Omnibox {
    /// The person changed the text. Rows from the search and address rules show at once; the history comes with the
    /// engine's answer to the returned query. Blank text closes the dropdown.
    pub fn typed(&mut self, text: &str, deleting: bool, cursor_at_end: bool, now_us: i64) -> Option<Cmd> {
        self.history.clear();
        self.bookmarks.clear();
        self.cursor_at_end = cursor_at_end;
        self.deleting = deleting;
        self.dropdown = Dropdown::new(text, rows(text, &[], &[], now_us, cursor_at_end, deleting, &self.engines));
        if text.trim().is_empty() {
            self.dropdown = None;
            return None;
        }
        self.query += 1;
        Some(Cmd::HistoryQuery { id: self.query, text: text.to_owned() })
    }

    /// The engine answered a query. Rows are made again over the pages; the person's place among them is kept if they
    /// moved, and goes back to the first row if not.
    pub fn answered(&mut self, id: u64, entries: Vec<HistoryEntry>, now_us: i64) {
        if id != self.query {
            return;
        }
        self.history = entries;
        self.rerank(now_us);
    }

    /// The engine's other answer to the same query: the bookmarks that match. Same rules as [`Omnibox::answered`].
    pub fn bookmarks_answered(&mut self, id: u64, entries: Vec<BookmarkEntry>, now_us: i64) {
        if id != self.query {
            return;
        }
        self.bookmarks = entries;
        self.rerank(now_us);
    }

    fn rerank(&mut self, now_us: i64) {
        let Some(open) = &self.dropdown else { return };
        let selected = open.selected;
        let typed = open.typed.clone();
        let rows = rows(&typed, &self.history, &self.bookmarks, now_us, self.cursor_at_end, self.deleting, &self.engines);
        self.dropdown = Dropdown::new(&typed, rows).map(|mut d| {
            d.selected = if selected == 0 { 0 } else { selected.min(d.rows.len() - 1) };
            d
        });
    }

    /// What Enter opens when `field` is the typed text with its inline completion after it, the completion being the first
    /// row's (the dropdown is on its first row): the completed origin as the history or bookmarks stored it, over the scheme
    /// they used. `None` when the field is anything else (a search, a keyword, a completion the person deleted, text typed on
    /// since), when nothing is stored for it, or when the first row is not the highlighted one; Enter then reads the field.
    pub fn completed_go(&self, field: &str, now_us: i64) -> Option<Go> {
        let dropdown = self.dropdown.as_ref().filter(|d| d.selected == 0)?;
        let tail = dropdown.completion()?;
        let cx = self.engines.context();
        let target = inline_origin(&RankInput {
            typed: &dropdown.typed,
            cursor_at_end: self.cursor_at_end,
            deleting: self.deleting,
            now_us,
            history: &self.history,
            bookmarks: &self.bookmarks,
            remote: &[],
            cx: &cx,
        })?;
        if target.tail != tail || format!("{}{}", dropdown.typed, target.tail) != field {
            return None;
        }
        Some(Go { url: Url::parse(&target.url).ok()?, search: false })
    }

    /// The text Shift-Return searches for when the field holds `field`: what the person typed, without an inline completion
    /// and without the text of a row the arrows moved to (the dropdown keeps the typed text apart from both).
    pub fn literal<'a>(&'a self, field: &'a str) -> &'a str {
        self.dropdown.as_ref().map_or(field, Dropdown::typed)
    }

    /// The id of the query the engine is to answer now.
    pub fn latest_query(&self) -> u64 {
        self.query
    }

    pub fn close(&mut self) {
        self.dropdown = None;
        // An answer on its way is for text that is gone.
        self.query += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engines() -> Engines {
        Engines::default()
    }

    #[test]
    fn the_address_bar_reads_urls_hosts_and_searches() {
        let url = |s| to_url(s).unwrap().to_string();
        assert_eq!(url("https://example.com/a"), "https://example.com/a");
        assert_eq!(url("example.com"), "https://example.com/");
        assert_eq!(url("lucina os"), "https://duckduckgo.com/?q=lucina+os&kae=d");
        assert!(to_url("   ").is_none());
        // What the old reader did with the rest of its inputs.
        assert_eq!(url("about:blank"), "about:blank");
        assert_eq!(url("  https://example.com/x y  "), "https://example.com/x%20y");
        assert_eq!(url("rust"), "https://duckduckgo.com/?q=rust&kae=d");
        assert_eq!(url("a&b c"), "https://duckduckgo.com/?q=a%26b+c&kae=d");
    }

    #[test]
    fn enter_says_whether_the_text_became_a_search() {
        let go = |s| go_for(s, &engines()).unwrap();
        assert!(!go("example.com").search);
        assert!(!go("https://example.com/").search);
        assert!(go("lucina os").search);
        assert!(go("? example.com").search);
        assert!(go_for("", &engines()).is_none());
        let Cmd::LoadTyped { url, search } = go("lucina os").command() else { panic!() };
        assert_eq!((url.as_str(), search), ("https://duckduckgo.com/?q=lucina+os&kae=d", true));
    }

    /// A field whose glyphs are `a_char` wide each, so a box of `n` units shows `n / a_char` characters and the tests can
    /// say what fits in it in characters instead of in points.
    fn measure_each(a_char: f32) -> impl Fn(&str) -> f32 {
        move |s: &str| s.chars().count() as f32 * a_char
    }

    /// `https://news.bbc.co.uk/world/2026/08` displayed: the site 14 characters, the whole display 28 (`https://` dropped).
    const BBC: &str = "https://news.bbc.co.uk/world/2026/08";

    #[test]
    fn the_field_splits_the_display_at_the_emphasised_part() {
        for (address, domain, want) in [
            (BBC, Some("bbc.co.uk"), ("news.", "bbc.co.uk", "/world/2026/08")),
            // A `https://` is dropped, an `http://` is kept as the mark of an insecure page, and the port is not part of the
            // site: it is the rest's ink, glued to the path.
            ("https://accounts.google.com/v3/signin", Some("google.com"), ("accounts.", "google.com", "/v3/signin")),
            ("http://accounts.google.com:8080/v3/signin", Some("google.com"), ("http://accounts.", "google.com", ":8080/v3/signin")),
            // Nothing to emphasise inside the host: the whole host is the strong part, `www.` and all.
            ("https://me.github.io/path", Some("me.github.io"), ("", "me.github.io", "/path")),
            ("http://127.0.0.1:8080/", None, ("http://", "127.0.0.1", ":8080")),
            // No host at all, so the address is shown whole and nothing is emphasised.
            ("about:blank", None, ("about:blank", "", "")),
        ] {
            let display = field_display(address, domain, 4096.0, measure_each(1.0));
            assert_eq!(field_pieces(&display), want, "{address} with {domain:?}");
            assert!(!display.elided, "{address}: a box that wide elides nothing");
        }
    }
}

/// No request leaves the machine that the person did not cause: text that would run in the page is refused
/// before it can become one.
#[cfg(test)]
mod no_unprompted_requests {
    use super::*;

    #[test]
    fn javascript_in_the_bar_is_refused_with_a_note_and_goes_nowhere() {
        for engines in [Engines::default(), Engines::none()] {
            for typed in ["javascript:alert(1)", "  JAVASCRIPT:void(0)", "view-source:javascript:x"] {
                assert!(go_for(typed, &engines).is_none(), "{typed}");
                let why = refusal_for(typed, &engines).unwrap_or_else(|| panic!("{typed} is refused"));
                assert!(why.contains("javascript:") && why.contains("not opened"), "{why}");
                assert_eq!(to_url(typed), None, "{typed}");
            }
        }
        // The no-engine note is still its own.
        assert!(!refusal_for("a b", &Engines::none()).unwrap().contains("javascript"));
        // Ordinary words are still a search with the shipped engine, not a refusal.
        assert!(refusal_for("javascript tutorial", &Engines::default()).is_none());
        assert!(go_for("javascript tutorial", &Engines::default()).is_some_and(|go| go.search));
    }
}

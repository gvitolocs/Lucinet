//! `about:settings`: the profile's `prefs.json` as a page, and the only door to it.
//!
//! It is the third document this engine serves itself, after `about:errors` (`errlog_glue.rs`) and `about:home`
//! (`home.rs`), and it is answered in the same place — `Delegate::load_web_resource`, behind the same
//! `the_person_asked` test, so an iframe on a web page can neither read the profile's settings nor press its buttons.
//!
//! [`SettingsStore`] is the run's settings, the file they live in, and the number every link on the page carries.
//! `lucinanet-settings` owns the parsing, the ranges and the version chain; this module only moves a dotted name and a
//! word into a field and then asks [`Settings::validate`] what had to be fixed. It never reads or writes JSON itself,
//! so a setting's name and its limit live in exactly one crate.
//!
//! # The page is HTML and nothing else
//!
//! No script, no stylesheet, no font, no picture: every control is a link (`about:settings/set?token=…&key=…&val=…`)
//! or a `method="get"` form whose hidden fields carry the token and the dotted name. It works on an engine that runs
//! no script on an `about:` document, and there is no script for another page to reach.
//!
//! # What changes the moment you press
//!
//! A mutating route returns an [`Apply`]: the theme goes to every open tab and to this page, the default zoom to the
//! tabs that follow the setting rather than a level of their own, and the error log stops recording mid-session. The
//! rest is stored and read when the thing it describes next happens — a new window, a new tab, the end of a session.
//! Where this binary has no wiring for a setting yet, the row says so: a setting that appears to do nothing and is not
//! admitted is worse than one marked as stored.

use std::fmt::Write;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lucinanet_settings::{BookmarksBar, CookiePolicy, NewTabPage, Settings, SettingsError, Startup, Theme, Warning};
use url::Url;

use crate::zoom::write_atomic;

/// The page. `about:/settings` reaches it too.
pub const ABOUT_SETTINGS: &str = "about:settings";
/// One change: `?token=<this run's>&key=<dotted name>&val=<value>`.
pub const SET: &str = "about:settings/set";
/// Back to what the build ships with: `?token=<this run's>`.
pub const RESET: &str = "about:settings/reset";

/// The file's name in the profile directory, beside `errors.jsonl` and `zoom.json`. The settings crate keeps its own
/// copy of the name to itself, so this is the place the engine learns it from.
const PREFS_FILE: &str = "prefs.json";

/// The name the file holds, the word a person reads, and the value — in the order the page shows them.
/// `lucinanet-settings` keeps its tables private, so these are copies that have to agree with them, and
/// `the_names_this_page_offers_are_the_names_the_file_holds` checks each one by writing a settings file and reading
/// the word back out of its text.
type Table<T> = &'static [(&'static str, &'static str, T)];

/// Night Mode leads because it is what this browser is for, and `auto` is drawn as Night Mode is (`night_mode`).
const THEMES: Table<Theme> =
    &[("dark", "Night Mode", Theme::Dark), ("auto", "As the build ships", Theme::Auto), ("light", "Light", Theme::Light)];

const BOOKMARKS_BARS: Table<BookmarksBar> = &[
    ("always", "Always", BookmarksBar::Always),
    ("new_tab_only", "New tabs only", BookmarksBar::NewTabOnly),
    ("never", "Never", BookmarksBar::Never),
];

const STARTUPS: Table<Startup> = &[
    ("home_page", "Home page", Startup::HomePage),
    ("restore_session", "Last session", Startup::RestoreSession),
    ("blank", "Nothing", Startup::Blank),
];

const NEW_TAB_PAGES: Table<NewTabPage> =
    &[("blank", "Empty", NewTabPage::Blank), ("home_page", "Home page", NewTabPage::HomePage)];

/// The two third-party policies are spelled in full one after the short one, in the order of what they refuse, so the
/// four chips read as a ladder rather than as one name cut short.
const COOKIE_POLICIES: Table<CookiePolicy> = &[
    ("allow_all", "Allow all", CookiePolicy::AllowAll),
    ("block_third_party_trackers", "Trackers only", CookiePolicy::BlockThirdPartyTrackers),
    ("block_third_party", "Third-party", CookiePolicy::BlockThirdParty),
    ("block_all", "Block all", CookiePolicy::BlockAll),
];

/// The chips for a number: the levels worth one press. A value out of range is not refused here but clamped by
/// [`Settings::validate`] and said on the page, so the limit stays in the one crate that knows it.
const ZOOM_PRESETS: &[u64] = &[50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200];
const FONT_PRESETS: &[u64] = &[0, 10, 12, 14, 16, 18, 24];
const SESSION_PRESETS: &[u64] = &[1, 5, 20, 50, 100];
const MEGABYTE_PRESETS: &[u64] = &[10, 50, 100, 500];

/// What a form or a link may send for a yes, and for a no. The empty string is no because that is what a field cleared
/// to empty sends, and an empty field means the setting is off.
const YES: &[&str] = &["on", "true", "1", "yes"];
const NO: &[&str] = &["off", "false", "0", "no", ""];

/// Whether this run's pages are drawn dark. `Auto` falls on the dark side because Night Mode is the browser's own
/// default and this engine has no system theme to follow, so "as the build ships" *is* dark. `engine.rs` asks the same
/// function for the `servo::Theme` it gives every web view, so this page's palette and the pages beside it cannot
/// disagree.
pub fn night_mode(theme: Theme) -> bool {
    theme != Theme::Light
}

/// One of our addresses. Anything else under `about:` is not ours and routes to `None`, which leaves it to Servo and,
/// for `about:errors`, to `errlog_glue::route`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// `about:settings`, `about:/settings`.
    Page,
    /// `about:settings/set?token=<t>&key=<dotted path>&val=<value>`.
    Set {
        token: u64,
        key: String,
        val: String,
    },
    /// `about:settings/reset?token=<t>`.
    Reset {
        token: u64,
    },
}

pub fn route(url: &str) -> Option<Route> {
    let parsed = Url::parse(url).ok()?;
    if parsed.scheme() != "about" {
        return None;
    }
    match parsed.path().trim_start_matches('/') {
        "settings" => Some(Route::Page),
        "settings/set" => Some(Route::Set {
            token: param(&parsed, "token")?.parse().ok()?,
            key: param(&parsed, "key")?,
            val: param(&parsed, "val")?,
        }),
        "settings/reset" => Some(Route::Reset { token: param(&parsed, "token")?.parse().ok()? }),
        _ => None,
    }
}

fn param(url: &Url, name: &str) -> Option<String> {
    url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned())
}

/// One change, as an `href`: percent-encoded on the way out (see [`encode`]) with the query's `&`s escaped for the
/// attribute, so the string goes straight into the document.
pub fn href_set(token: u64, key: &str, value: &str) -> String {
    format!("{SET}?token={token}&key={}&val={}", encode(key), encode(value)).replace('&', "&amp;")
}

/// The address that puts everything back.
pub fn href_reset(token: u64) -> String {
    format!("{RESET}?token={token}")
}

/// Escape everything outside RFC 3986's unreserved set. A literal `+` has to go through this: in a query it decodes as
/// a space, and a home page typed as `C++` would arrive as `C  `.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            let mut bytes = [0u8; 4];
            for byte in ch.encode_utf8(&mut bytes).as_bytes() {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// What a route asks of the engine beyond answering it, so that a change is live on the pages already open rather than
/// only after a restart.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apply {
    /// The scheme every open tab, and every tab after it, is drawn in.
    pub theme: Option<Theme>,
    /// The level for the tabs that follow the setting. `lucinanet_zoom` cuts it to what this profile can reach.
    pub default_zoom: Option<u16>,
    /// Whether the error log records. The file has it either way; this is the half that takes effect now.
    pub error_log: Option<bool>,
}

impl Apply {
    /// Only what actually moved. The same chip pressed twice notifies no tab and writes no file.
    fn between(before: &Settings, after: &Settings) -> Apply {
        Apply {
            theme: (before.appearance.theme != after.appearance.theme).then_some(after.appearance.theme),
            default_zoom: (before.appearance.default_zoom_percent != after.appearance.default_zoom_percent)
                .then_some(after.appearance.default_zoom_percent),
            error_log: (before.privacy.error_log != after.privacy.error_log).then_some(after.privacy.error_log),
        }
    }
}

/// The document, and what serving it asked of the engine.
pub struct Response {
    pub html: String,
    pub apply: Apply,
}

/// The settings this run obeys, the file they came from, and the token that proves a request came from this page.
pub struct SettingsStore {
    /// `<profile>/prefs.json`. `None` for a run with no profile or for an incognito window, and then the run keeps its
    /// changes to itself.
    file: Option<PathBuf>,
    settings: Settings,
    /// Why the file will not be written: it is from a newer build, or is not a settings file at all. The settings
    /// crate's rule for a file it could not read is that the file stays as it is; this is that rule kept.
    refuse: Option<String>,
    /// What the file had to be fixed of, and what the last change cost. Shown until something newer replaces it.
    warnings: Vec<Warning>,
    /// The line about the last thing that happened here.
    notice: Option<String>,
    token: u64,
}

impl SettingsStore {
    /// The profile's settings, or the ones the build ships with. A file that cannot be read is no reason not to open a
    /// browser: it is a line on the page, and a file from a newer build is left exactly where it is.
    pub fn open(profile: Option<&Path>, incognito: bool) -> SettingsStore {
        let file = match profile {
            Some(dir) if !incognito => Some(dir.join(PREFS_FILE)),
            _ => None,
        };
        let mut store = SettingsStore {
            file,
            settings: Settings::default(),
            refuse: None,
            warnings: Vec::new(),
            notice: None,
            token: session_token(),
        };
        store.reload();
        store
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn theme(&self) -> Theme {
        self.settings.appearance.theme
    }

    /// Read the file into what this run holds, and keep the warnings it came with.
    fn reload(&mut self) {
        let Some(path) = self.file.clone() else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                self.notice =
                    Some(format!("{} could not be read: {error}. This run uses the settings it ships with.", path.display()));
                return;
            },
        };
        match Settings::from_json(&text) {
            Ok((settings, warnings)) => {
                self.settings = settings;
                self.warnings = warnings;
            },
            Err(SettingsError::TooNew { found, supported }) => {
                self.refuse = Some(format!(
                    "{} is written by a newer LucinaNet (version {found}; this build reads up to {supported}). It stays \
                     exactly as it is and this run uses its own defaults: change the settings in the newer build.",
                    path.display()
                ));
            },
            Err(error) => {
                self.refuse = Some(format!(
                    "{} is not a settings file ({error:?}). This run uses its own defaults and will not write over it; \
                     move or repair the file to make changes stick.",
                    path.display()
                ));
            },
        }
    }

    /// Answer one of the addresses this page owns, and say what the engine has to do about it.
    pub fn serve(&mut self, request: &Route) -> Response {
        let apply = match request {
            Route::Page => Apply::default(),
            Route::Set { token, key, val } => self.set(*token, key, val),
            Route::Reset { token } => self.reset(*token),
        };
        Response { html: self.render(), apply }
    }

    fn set(&mut self, token: u64, key: &str, value: &str) -> Apply {
        if token != self.token {
            self.notice = Some(stale());
            return Apply::default();
        }
        let before = self.settings.clone();
        if let Err(reason) = self.assign(key, value) {
            self.notice = Some(format!("Nothing changed: {reason}"));
            return Apply::default();
        }
        // What the loader would have fixed on the way in: a number outside its range, a default engine that names no
        // engine. The page shows the value in force and the line about it, never the number that was typed.
        self.warnings = self.settings.validate();
        let outcome = self.outcome(key);
        self.notice = Some(match self.stored_elsewhere() {
            Some(why) => format!("{outcome}, for this session only: {why}"),
            None => match self.save() {
                Ok(()) => format!("Saved. {outcome}."),
                Err(error) => format!("{outcome} for this session, and nothing was written: {error}"),
            },
        });
        Apply::between(&before, &self.settings)
    }

    fn reset(&mut self, token: u64) -> Apply {
        if token != self.token {
            self.notice = Some(stale());
            return Apply::default();
        }
        let before = self.settings.clone();
        self.settings = Settings::default();
        self.warnings = Vec::new();
        self.notice = Some(match self.stored_elsewhere() {
            Some(why) => format!("Back to what this build ships with, for this session only: {why}"),
            None => match self.save() {
                Ok(()) => "Everything is back to what this build ships with.".to_string(),
                Err(error) => {
                    format!("This session uses the defaults, and nothing was written: {error}")
                },
            },
        });
        Apply::between(&before, &self.settings)
    }

    /// What the notice line says a change cost: the dotted name and the value now in force. A key with no value to
    /// read back is an action rather than a field, and says what it did.
    fn outcome(&self, key: &str) -> String {
        match self.value_of(key) {
            Some(value) => format!("{key} is now {value}"),
            None if key.ends_with(".remove") => format!("{key} took that engine away"),
            None => format!("{key} is as you asked"),
        }
    }

    /// Why a change will not reach the disk, in the words the page shows. `None` means the file is ours to write.
    fn stored_elsewhere(&self) -> Option<&str> {
        if let Some(reason) = &self.refuse {
            return Some(reason);
        }
        if self.file.is_none() {
            return Some("this run keeps no profile");
        }
        None
    }

    fn save(&self) -> std::io::Result<()> {
        match &self.file {
            Some(path) if self.refuse.is_none() => write_atomic(path, self.settings.to_json().as_bytes()),
            _ => Ok(()),
        }
    }

    /// Move one dotted field, from the words the page's links carry. `Err` says why a value cannot be taken, and
    /// nothing is changed then; a value that fits the field but not its range is `validate`'s business, and the page
    /// shows it as a clamped line.
    fn assign(&mut self, key: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        let settings = &mut self.settings;
        if let Some((index, field)) = engine_key(key) {
            return assign_engine(settings, index, field, value);
        }
        match key {
            "appearance.theme" => settings.appearance.theme = choice(THEMES, value, "theme")?,
            "appearance.default_zoom_percent" => {
                settings.appearance.default_zoom_percent = fits(whole(value, "the default zoom")?, 0, u16::MAX) as u16
            },
            "appearance.minimum_font_size" => {
                settings.appearance.minimum_font_size = fits(whole(value, "the minimum font size")?, 0, u8::MAX) as u8
            },
            "appearance.show_bookmarks_bar" => settings.appearance.show_bookmarks_bar = choice(BOOKMARKS_BARS, value, "bookmarks bar")?,
            "general.startup" => settings.general.startup = choice(STARTUPS, value, "start-up")?,
            "general.home_page" => settings.general.home_page = value.to_string(),
            "general.accept_languages" => {
                settings.general.accept_languages =
                    value.split(',').map(str::trim).filter(|tag| !tag.is_empty()).map(str::to_string).collect()
            },
            "general.log_keep_sessions" => settings.general.log_keep_sessions = fits(whole(value, "the sessions kept")?, 0, u32::MAX) as u32,
            "general.log_keep_mb" => settings.general.log_keep_mb = fits(whole(value, "the log's size")?, 0, u32::MAX) as u32,
            "search.default_engine" => {
                if settings.engine(value).is_none() {
                    return Err(format!("there is no engine called {value:?} to search with"));
                }
                settings.search.default_engine = value.to_string();
            },
            "search.suggest_remote" => settings.search.suggest_remote = yes_no(value, "remote suggestions")?,
            "search.suggest_history" => settings.search.suggest_history = yes_no(value, "suggesting from history")?,
            "search.suggest_bookmarks" => settings.search.suggest_bookmarks = yes_no(value, "suggesting from bookmarks")?,
            "privacy.do_not_track" => settings.privacy.do_not_track = yes_no(value, "Do Not Track")?,
            "privacy.cookies" => settings.privacy.cookies = choice(COOKIE_POLICIES, value, "cookie policy")?,
            "privacy.content_blocking" => settings.privacy.content_blocking = yes_no(value, "content blocking")?,
            "privacy.error_log" => settings.privacy.error_log = yes_no(value, "the error log")?,
            "privacy.clear_on_exit.history" => settings.privacy.clear_on_exit.history = yes_no(value, "clearing the history")?,
            "privacy.clear_on_exit.cookies" => settings.privacy.clear_on_exit.cookies = yes_no(value, "clearing the cookies")?,
            "privacy.clear_on_exit.cache" => settings.privacy.clear_on_exit.cache = yes_no(value, "clearing the cache")?,
            "privacy.clear_on_exit.downloads_list" => {
                settings.privacy.clear_on_exit.downloads_list = yes_no(value, "clearing the downloads list")?
            },
            "downloads.directory" => settings.downloads.directory = (!value.is_empty()).then(|| value.to_string()),
            "downloads.ask_where" => settings.downloads.ask_where = yes_no(value, "asking where")?,
            "tabs.open_links_in_new_tab" => settings.tabs.open_links_in_new_tab = yes_no(value, "opening links in a tab")?,
            "tabs.confirm_close_multiple" => settings.tabs.confirm_close_multiple = yes_no(value, "asking before closing")?,
            "tabs.new_tab_page" => settings.tabs.new_tab_page = choice(NEW_TAB_PAGES, value, "new tab")?,
            _ => return Err(format!("{key:?} is not a setting this build has")),
        }
        Ok(())
    }

    /// One dotted field as the page and the file spell it. The reading half of the same table: a key the page offers
    /// that cannot be read back would be a key whose change cannot be shown, which is what the tests walk.
    fn value_of(&self, key: &str) -> Option<String> {
        let settings = &self.settings;
        if let Some((index, field)) = engine_key(key) {
            let engine = settings.search.engines.get(index)?;
            return Some(match field {
                "name" => engine.name.clone(),
                "keyword" => engine.keyword.clone().unwrap_or_default(),
                "template" => engine.template.clone(),
                "suggest_url" => engine.suggest_url.clone().unwrap_or_default(),
                _ => return None,
            });
        }
        let word = |on: bool| (if on { "on" } else { "off" }).to_string();
        Some(match key {
            "appearance.theme" => name_for(THEMES, &settings.appearance.theme).to_string(),
            "appearance.default_zoom_percent" => settings.appearance.default_zoom_percent.to_string(),
            "appearance.minimum_font_size" => settings.appearance.minimum_font_size.to_string(),
            "appearance.show_bookmarks_bar" => name_for(BOOKMARKS_BARS, &settings.appearance.show_bookmarks_bar).to_string(),
            "general.startup" => name_for(STARTUPS, &settings.general.startup).to_string(),
            "general.home_page" => settings.general.home_page.clone(),
            "general.accept_languages" => settings.general.accept_languages.join(", "),
            "general.log_keep_sessions" => settings.general.log_keep_sessions.to_string(),
            "general.log_keep_mb" => settings.general.log_keep_mb.to_string(),
            "search.default_engine" => settings.search.default_engine.clone(),
            "search.suggest_remote" => word(settings.search.suggest_remote),
            "search.suggest_history" => word(settings.search.suggest_history),
            "search.suggest_bookmarks" => word(settings.search.suggest_bookmarks),
            "privacy.do_not_track" => word(settings.privacy.do_not_track),
            "privacy.cookies" => name_for(COOKIE_POLICIES, &settings.privacy.cookies).to_string(),
            "privacy.content_blocking" => word(settings.privacy.content_blocking),
            "privacy.error_log" => word(settings.privacy.error_log),
            "privacy.clear_on_exit.history" => word(settings.privacy.clear_on_exit.history),
            "privacy.clear_on_exit.cookies" => word(settings.privacy.clear_on_exit.cookies),
            "privacy.clear_on_exit.cache" => word(settings.privacy.clear_on_exit.cache),
            "privacy.clear_on_exit.downloads_list" => word(settings.privacy.clear_on_exit.downloads_list),
            "downloads.directory" => settings.downloads.directory.clone().unwrap_or_default(),
            "downloads.ask_where" => word(settings.downloads.ask_where),
            "tabs.open_links_in_new_tab" => word(settings.tabs.open_links_in_new_tab),
            "tabs.confirm_close_multiple" => word(settings.tabs.confirm_close_multiple),
            "tabs.new_tab_page" => name_for(NEW_TAB_PAGES, &settings.tabs.new_tab_page).to_string(),
            _ => return None,
        })
    }

    // ---- the document ----

    /// Written from the settings as they stand, so the press that changed one is answered by a page showing it.
    fn render(&self) -> String {
        let mut out = String::with_capacity(16 << 10);
        out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
        out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>Settings</title>\n<style>\n");
        out.push_str(BASE);
        out.push_str(if night_mode(self.settings.appearance.theme) { NIGHT } else { DAY });
        out.push_str("\n</style>\n</head>\n<body>\n<div class=\"wrap\">\n");
        self.head_into(&mut out);
        self.banners_into(&mut out);
        self.appearance_into(&mut out);
        self.general_into(&mut out);
        self.tabs_into(&mut out);
        self.search_into(&mut out);
        self.privacy_into(&mut out);
        self.downloads_into(&mut out);
        self.foot_into(&mut out);
        out.push_str("</div>\n</body>\n</html>\n");
        out
    }

    fn head_into(&self, out: &mut String) {
        out.push_str("<header><h1>Settings</h1><p class=\"sub\">");
        out.push_str(if night_mode(self.settings.appearance.theme) { "Night Mode" } else { "Light" });
        let _ = write!(
            out,
            " &middot; settings version {} &middot; <a href=\"about:home\">Home</a> &middot; <a href=\"about:errors\">Error log</a>",
            lucinanet_settings::CURRENT_VERSION
        );
        out.push_str("</p></header>\n");
    }

    /// The last thing that happened, then what the file had to be fixed of and why it may not be written. What the
    /// person pressed goes first, because that is what they are looking for.
    fn banners_into(&self, out: &mut String) {
        if let Some(notice) = &self.notice {
            let kind = if notice.starts_with("Saved") || notice.starts_with("Everything is back") { "ok" } else { "note" };
            out.push_str("<div class=\"banner ");
            out.push_str(kind);
            out.push_str("\">");
            escape(out, notice);
            out.push_str("</div>\n");
        }
        let mut warnings = self.warnings.iter().map(describe).collect::<Vec<_>>();
        warnings.extend(self.refuse.clone());
        if warnings.is_empty() {
            return;
        }
        out.push_str("<div class=\"banner warn\">");
        if warnings.len() == 1 {
            escape(out, &warnings[0]);
        } else {
            out.push_str("<ul>");
            for line in &warnings {
                out.push_str("<li>");
                escape(out, line);
                out.push_str("</li>");
            }
            out.push_str("</ul>");
        }
        out.push_str("</div>\n");
    }

    fn appearance_into(&self, out: &mut String) {
        let a = &self.settings.appearance;
        self.section_into(out, "Appearance", "How a page is drawn, and how big its text is.");
        self.choose_into(
            out,
            "appearance.theme",
            "Theme",
            THEMES,
            &a.theme,
            "Night Mode draws every page dark — this one included. As the build ships means the same as Night Mode here, because this browser has no system theme to follow.",
        );
        self.number_into(out, "appearance.default_zoom_percent", "Default zoom", u64::from(a.default_zoom_percent), ZOOM_PRESETS, "%", "The level a page opens at. A page you zoomed yourself keeps its own level instead.");
        self.number_into(out, "appearance.minimum_font_size", "Minimum font size", u64::from(a.minimum_font_size), FONT_PRESETS, "px", "The smallest text a page may ask for; 0 leaves the choice to the page. Stored: this build passes no floor to the layout.");
        self.choose_into(out, "appearance.show_bookmarks_bar", "Bookmarks bar", BOOKMARKS_BARS, &a.show_bookmarks_bar, "When the row of bookmarks is drawn under the address field.");
        self.end_into(out);
    }

    fn general_into(&self, out: &mut String) {
        let g = &self.settings.general;
        self.section_into(out, "General", "What opening the browser shows, and what a page is told about us.");
        self.choose_into(out, "general.startup", "On start-up", STARTUPS, &g.startup, "Read when a window opens, so the next window is where you see it. The last session is the one that asks the history for the tabs that were open.");
        self.field_into(out, "general.home_page", "Home page", &g.home_page, "The address the home button, a start-up set to it and a new tab set to it all go to. about:home is the page this build draws for itself, with no network at all.");
        self.field_into(out, "general.accept_languages", "Languages", &g.accept_languages.join(", "), "Comma separated, most wanted first: the offer a page is sent. Stored: this build sends its own default offer.");
        self.number_into(out, "general.log_keep_sessions", "Sessions in the error log", u64::from(g.log_keep_sessions), SESSION_PRESETS, "", "How many starts' worth of errors the log keeps before the oldest goes. Read when a session opens.");
        self.number_into(out, "general.log_keep_mb", "Log size limit", u64::from(g.log_keep_mb), MEGABYTE_PRESETS, " MB", "How big the log may grow before the oldest session goes. Read when a session opens.");
        self.end_into(out);
    }

    fn tabs_into(&self, out: &mut String) {
        let t = &self.settings.tabs;
        self.section_into(out, "Tabs", "How a page that asks for somewhere new to go is answered.");
        self.switch_into(out, "tabs.open_links_in_new_tab", "Links in a new tab", t.open_links_in_new_tab, "A link that asks for a new window opens a tab beside this one instead of replacing the page.");
        self.switch_into(out, "tabs.confirm_close_multiple", "Ask before closing a window", t.confirm_close_multiple, "Only when the window holds more than one tab.");
        self.choose_into(out, "tabs.new_tab_page", "A new tab shows", NEW_TAB_PAGES, &t.new_tab_page, "Empty costs a new tab nothing. Home page shows the box and the tiles.");
        self.end_into(out);
    }

    fn search_into(&self, out: &mut String) {
        let s = &self.settings.search;
        self.section_into(out, "Search", "Where a query goes, and what the address field offers while typing.");
        self.row_into(out, "Search engine", "The engine on the marked chip is the one the address field and the home page send a query to.");
        out.push_str("<span class=\"chips\">");
        for engine in &s.engines {
            let _ = write!(
                out,
                "<a class=\"chip{}\" href=\"{}\">",
                if engine.id == s.default_engine { " on" } else { "" },
                href_set(self.token, "search.default_engine", &engine.id)
            );
            escape(out, &engine.name);
            out.push_str("</a>");
        }
        out.push_str("</span>");
        self.row_close(out);
        self.switch_into(out, "search.suggest_remote", "Suggestions from the engine", s.suggest_remote, "Asks the engine what else people searched, once per word typed. Off means nothing goes out while you type.");
        self.switch_into(out, "search.suggest_history", "Suggestions from history", s.suggest_history, "Offers the pages you have visited, out of the store on this disk.");
        self.switch_into(out, "search.suggest_bookmarks", "Suggestions from bookmarks", s.suggest_bookmarks, "Offers the pages you saved.");
        out.push_str("<h3>Engines</h3>\n");
        for (index, engine) in s.engines.iter().enumerate() {
            out.push_str("<div class=\"engine\"><div class=\"enginehead\"><b>");
            escape(out, &engine.name);
            out.push_str("</b><code>");
            escape(out, &engine.id);
            let _ = write!(out, "</code><a class=\"chip small\" href=\"{}\">Remove</a></div>\n", href_set(self.token, &format!("search.engines[{index}].remove"), "yes"));
            self.field_row(out, &format!("search.engines[{index}].name"), "Name", &engine.name);
            self.field_row(out, &format!("search.engines[{index}].keyword"), "Keyword", engine.keyword.as_deref().unwrap_or(""));
            self.field_row(out, &format!("search.engines[{index}].template"), "Template", &engine.template);
            self.field_row(out, &format!("search.engines[{index}].suggest_url"), "Suggestion address", engine.suggest_url.as_deref().unwrap_or(""));
            out.push_str("</div>\n");
        }
        out.push_str("<p class=\"note\">A template is the address a query goes to: a http(s) address holding <code>{searchTerms}</code> where the words go. A keyword is what you type before the words in the address field to search with that engine — one lower-case word. A suggestion address is asked while typing and may be left empty. Adding an engine is not on this page: <code>search.engines</code> is a list in the file, and a new one is written there by hand, where the same rules check it.</p>\n");
        self.end_into(out);
    }

    fn privacy_into(&self, out: &mut String) {
        let p = &self.settings.privacy;
        self.section_into(out, "Privacy", "What leaves the machine, what is kept, and what is thrown away at the end.");
        self.switch_into(out, "privacy.do_not_track", "Ask pages not to track (DNT)", p.do_not_track, "Sends the header. A page may ignore it; blocking is the setting that acts. Stored: this build sends its own default header.");
        self.choose_into(out, "privacy.cookies", "Cookies", COOKIE_POLICIES, &p.cookies, "What a page may keep about you. Trackers only is the middle ground: a site's own cookies stay, the ones that follow you from site to site go. Stored: this build keeps what a site sets.");
        self.switch_into(out, "privacy.content_blocking", "Block trackers and adverts", p.content_blocking, "The engine's own list decides what is refused. Stored: this build asks for everything a page names.");
        self.switch_into(out, "privacy.error_log", "Keep an error log", p.error_log, "What a page fails at, so about:errors can show it. Off stops the recording at once, mid-session, and the log stops growing; what is already in it stays. On takes effect at once too, except in a session that began with it off — that one has no log open and starts writing with the next. LUCINANET_ERRLOG still wins over the file when it is set.");
        out.push_str("<h3>When the last window closes</h3>\n");
        self.switch_into(out, "privacy.clear_on_exit.history", "Forget visited pages", p.clear_on_exit.history, "");
        self.switch_into(out, "privacy.clear_on_exit.cookies", "Forget cookies", p.clear_on_exit.cookies, "");
        self.switch_into(out, "privacy.clear_on_exit.cache", "Forget cached files", p.clear_on_exit.cache, "");
        self.switch_into(out, "privacy.clear_on_exit.downloads_list", "Forget the downloads list", p.clear_on_exit.downloads_list, "The files themselves stay where they were saved.");
        out.push_str("<p class=\"note\">Read when a session ends.</p>\n");
        self.end_into(out);
    }

    fn downloads_into(&self, out: &mut String) {
        let d = &self.settings.downloads;
        self.section_into(out, "Downloads", "Where a saved file goes.");
        self.field_into(out, "downloads.directory", "Folder", d.directory.as_deref().unwrap_or(""), "Left empty, the browser takes LUCINANET_DOWNLOADS and then the system's own Downloads folder. Neither this nor the one below is read yet by the wiring that saves a file.");
        self.switch_into(out, "downloads.ask_where", "Ask where each file goes", d.ask_where, "Off takes the folder above without asking.");
        self.end_into(out);
    }

    fn foot_into(&self, out: &mut String) {
        let _ = write!(out, "<footer><a class=\"chip danger\" href=\"{}\">Reset to what this build ships with</a>", href_reset(self.token));
        out.push_str("<p class=\"note\">Settings are written as they change, and one write replaces the file whole, so a crash leaves the settings you had rather than half of one. What takes effect the moment you press it is the theme, the default zoom and the error log. Everything else is read when the thing it describes next happens — a new window, a new tab, the end of a session — and the rows above say so where this build has no wiring for it yet.</p>");
        match &self.file {
            Some(path) => {
                out.push_str("<p class=\"note\">File: <code>");
                escape(out, &path.display().to_string());
                out.push_str("</code></p>");
            },
            None => out.push_str("<p class=\"note\">This run keeps no profile, so nothing here is written to disk.</p>"),
        }
        if !self.settings.unknown.is_empty() {
            out.push_str("<p class=\"note\">Keys this build has no field for are kept and written back as they were:");
            for key in self.settings.unknown.keys() {
                out.push_str(" <code>");
                escape(out, key);
                out.push_str("</code>");
            }
            out.push_str(".</p>");
        }
        out.push_str("</footer>\n");
    }

    // ---- the pieces every section is built out of ----

    fn section_into(&self, out: &mut String, title: &str, note: &str) {
        out.push_str("<section><h2>");
        escape(out, title);
        out.push_str("</h2><p class=\"note\">");
        escape(out, note);
        out.push_str("</p><div class=\"rows\">\n");
    }

    fn end_into(&self, out: &mut String) {
        out.push_str("</div></section>\n");
    }

    /// A row's left half: the name, and why it exists. The control goes in the right half, and [`SettingsStore::row_close`] ends it.
    fn row_into(&self, out: &mut String, label: &str, help: &str) {
        out.push_str("<div class=\"row\"><div class=\"what\"><div class=\"name\">");
        escape(out, label);
        out.push_str("</div>");
        if !help.is_empty() {
            out.push_str("<p class=\"help\">");
            escape(out, help);
            out.push_str("</p>");
        }
        out.push_str("</div><div class=\"pick\">");
    }

    fn row_close(&self, out: &mut String) {
        out.push_str("</div></div>\n");
    }

    /// One choice, one link apiece.
    fn choose_into<T: PartialEq>(&self, out: &mut String, key: &str, label: &str, table: Table<T>, current: &T, help: &str) {
        let now = name_for(table, current);
        self.row_into(out, label, help);
        out.push_str("<span class=\"chips\">");
        for (name, word, _) in table {
            let _ = write!(out, "<a class=\"chip{}\" href=\"{}\">", if *name == now { " on" } else { "" }, href_set(self.token, key, name));
            escape(out, word);
            out.push_str("</a>");
        }
        out.push_str("</span>");
        self.row_close(out);
    }

    /// A boolean, as two links.
    fn switch_into(&self, out: &mut String, key: &str, label: &str, current: bool, help: &str) {
        self.row_into(out, label, help);
        out.push_str("<span class=\"chips\">");
        for (name, word) in [("on", "On"), ("off", "Off")] {
            let _ = write!(out, "<a class=\"chip{}\" href=\"{}\">{word}</a>", if (name == "on") == current { " on" } else { "" }, href_set(self.token, key, name));
        }
        out.push_str("</span>");
        self.row_close(out);
    }

    /// A number: the levels worth a press, and a field for any other value.
    fn number_into(&self, out: &mut String, key: &str, label: &str, current: u64, presets: &[u64], unit: &str, help: &str) {
        self.row_into(out, label, help);
        out.push_str("<span class=\"chips\">");
        for preset in presets {
            let _ = write!(out, "<a class=\"chip{}\" href=\"{}\">{preset}{unit}</a>", if preset == &current { " on" } else { "" }, href_set(self.token, key, &preset.to_string()));
        }
        out.push_str("</span>");
        self.form_into(out, key, &current.to_string(), true);
        self.row_close(out);
    }

    fn field_into(&self, out: &mut String, key: &str, label: &str, value: &str, help: &str) {
        self.row_into(out, label, help);
        self.form_into(out, key, value, false);
        self.row_close(out);
    }

    fn field_row(&self, out: &mut String, key: &str, label: &str, value: &str) {
        self.field_into(out, key, label, value, "");
    }

    /// A value typed by hand. A form rather than a link, because the words have to reach the query as they were typed
    /// and `method="get"` does that with no script to build an address. `numeric` marks a field that holds a number,
    /// which is drawn the width of one rather than the width of an address so the chips beside it keep their row.
    fn form_into(&self, out: &mut String, key: &str, value: &str, numeric: bool) {
        let cls = if numeric { "field num" } else { "field" };
        let _ = write!(out, "<form class=\"{cls}\" method=\"get\" action=\"{SET}\">");
        self.hidden_into(out, "token", &self.token.to_string());
        self.hidden_into(out, "key", key);
        out.push_str("<input type=\"text\" name=\"val\" spellcheck=\"false\" value=\"");
        escape(out, value);
        out.push_str("\"><button type=\"submit\">Set</button></form>");
    }

    fn hidden_into(&self, out: &mut String, name: &str, value: &str) {
        let _ = write!(out, "<input type=\"hidden\" name=\"{name}\" value=\"");
        escape(out, value);
        out.push_str("\">");
    }
}

/// `search.engines[3].template` as `(3, "template")`. An index the list does not have is refused by the caller that
/// uses it, so a link left over from an older page cannot quietly rewrite another engine.
fn engine_key(key: &str) -> Option<(usize, &str)> {
    let rest = key.strip_prefix("search.engines[")?;
    let (index, field) = rest.split_once(']')?;
    Some((index.parse().ok()?, field))
}

fn assign_engine(settings: &mut Settings, index: usize, field: &str, value: &str) -> Result<(), String> {
    if field == "remove" {
        if index >= settings.search.engines.len() {
            return Err(format!("there is no engine number {index} to remove"));
        }
        settings.search.engines.remove(index);
        return Ok(());
    }
    // A field of an engine that is wrong costs the whole engine when the settings are checked, so the shapes that are
    // cheap to test are refused here rather than passed on as a loss: the placeholder a query has nowhere to go into,
    // and a keyword no name field could ever match.
    const PLACEHOLDER: &str = "{searchTerms}";
    match (field, value.is_empty()) {
        ("template", false) if !value.contains(PLACEHOLDER) => {
            return Err(format!("a template has to hold {PLACEHOLDER} where the searched words go"))
        },
        ("suggest_url", false) if !value.contains(PLACEHOLDER) => {
            return Err(format!("a suggestion address has to hold {PLACEHOLDER} where the typed words go, or be empty"))
        },
        ("keyword", false) if value != value.to_ascii_lowercase() => return Err("a keyword is lower-case".to_string()),
        ("keyword", false) if value.chars().any(char::is_whitespace) => {
            return Err("a keyword is one word, with no space in it".to_string())
        },
        _ => {},
    }
    let engine = settings.search.engines.get_mut(index).ok_or_else(|| format!("there is no engine number {index}"))?;
    let optional = (!value.is_empty()).then(|| value.to_string());
    match field {
        "name" => engine.name = value.to_string(),
        "keyword" => engine.keyword = optional,
        "template" => engine.template = value.to_string(),
        "suggest_url" => engine.suggest_url = optional,
        other => return Err(format!("{other:?} is not a field of a search engine")),
    }
    Ok(())
}

fn name_for<T: PartialEq>(table: Table<T>, value: &T) -> &'static str {
    table.iter().find(|(_, _, known)| known == value).map(|(name, _, _)| *name).unwrap_or("")
}

fn choice<T: Copy>(table: Table<T>, value: &str, what: &str) -> Result<T, String> {
    table.iter().find(|(name, _, _)| *name == value).map(|(_, _, known)| *known).ok_or_else(|| {
        format!("{value:?} is not a {what} this build has: {}", table.iter().map(|(name, _, _)| *name).collect::<Vec<_>>().join(", "))
    })
}

fn yes_no(value: &str, what: &str) -> Result<bool, String> {
    let lower = value.to_ascii_lowercase();
    if YES.contains(&lower.as_str()) {
        Ok(true)
    } else if NO.contains(&lower.as_str()) {
        Ok(false)
    } else {
        Err(format!("{value:?} is neither a yes nor a no, which {what} has to be"))
    }
}

/// Parse a whole number. Refusing what is not a number at all is this page's job; what a number is allowed to *be*
/// belongs to the settings crate, so a value past a field's range is kept and `validate` brings it back and says so.
fn whole(value: &str, what: &str) -> Result<i128, String> {
    value.parse().map_err(|_| format!("{value:?} is not a whole number, which {what} has to be"))
}

/// Into what the field can hold: past either end, the nearest value it can. A number too big for the type has no
/// honest value to store, and `validate` pulls the clamped one into the setting's own range on the way past.
fn fits(number: i128, low: impl Into<i128>, high: impl Into<i128>) -> i128 {
    number.clamp(low.into(), high.into())
}

/// One thing the loader or `validate` had to change, as a sentence.
fn describe(warning: &Warning) -> String {
    match warning {
        Warning::Dropped { path, reason } => format!("{path} went back to what this build ships with: {reason}"),
        Warning::Clamped { path, from, to } => format!("{path} was {from}, which the browser cannot do: it is {to}"),
        Warning::Migrated { from, to } => format!("the file was written for version {from} and brought up to {to}"),
        Warning::UnknownKeyKept(key) => format!("{key} is not a setting this build has; it is kept as it was"),
    }
}

/// What a link from a page this run did not write is answered with.
fn stale() -> String {
    format!("That address came from another run of the browser, so its number is not this one's and nothing was changed. Open {} again.", ABOUT_SETTINGS)
}

/// A number no page outside this run can guess: minted once per process from a fresh hasher, the process id, the clock
/// and a counter, so two runs started in the same second differ and no constant a saved page could copy is ever
/// sent. The same construction as the tokens in `errlog_glue.rs`.
fn session_token() -> u64 {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|since| since.as_nanos()).unwrap_or_default();
    std::hash::RandomState::new().hash_one((std::process::id(), nanos, SEQUENCE.fetch_add(1, Ordering::Relaxed)))
}

/// Into the document, what came out of a file or a form. The rule `home.rs` states for its own page: a setting's text
/// is a person's words, and a page is a poor place to find out that they were markup.
fn escape(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch if ch.is_control() => out.push(' '),
            ch => out.push(ch),
        }
    }
}

/// The shape of the page, shared by both palettes. No nesting, no custom properties, no external anything: what a
/// browser that runs no script on this document has to draw from one style block.
const BASE: &str = r#"
*{box-sizing:border-box}
body{margin:0;padding:0 0 90px;font:15px/1.55 "DejaVu Sans","Segoe UI",Roboto,"Helvetica Neue",sans-serif}
.wrap{max-width:880px;margin:0 auto;padding:0 24px}
header{padding:42px 0 14px}
h1{margin:0;font-size:30px;font-weight:600;letter-spacing:-0.5px}
.sub{margin:7px 0 0;font-size:13px}
.sub a{text-decoration:none}
section{margin:0 0 22px;padding:18px 22px 14px;border-radius:16px;border:1px solid}
h2{margin:0 0 3px;font-size:18px;font-weight:600;letter-spacing:-0.2px}
h3{margin:22px 0 6px;font-size:12px;font-weight:700;letter-spacing:1.1px;text-transform:uppercase}
.note{margin:0 0 8px;font-size:13px;line-height:1.5}
.row{display:flex;flex-wrap:wrap;align-items:flex-start;justify-content:space-between;gap:12px 24px;padding:14px 0;border-top:1px solid}
.rows>.row:first-child{border-top:0;padding-top:4px}
.what{flex:1 1 240px;min-width:220px}
.name{font-weight:600}
.help{margin:3px 0 0;font-size:12.5px;line-height:1.5}
.pick{flex:1 1 320px;min-width:0;max-width:100%;display:flex;flex-wrap:wrap;gap:8px;justify-content:flex-end;align-items:center}
.chips{display:flex;flex-wrap:wrap;gap:8px;justify-content:flex-end;min-width:0;max-width:100%}
.chip{display:inline-block;padding:6px 13px;border-radius:999px;border:1px solid;font-size:13.5px;text-decoration:none;white-space:nowrap}
.chip.small{padding:3px 10px;font-size:12.5px}
.chip.on{font-weight:600}
.field{display:flex;gap:8px;flex-wrap:wrap;justify-content:flex-end;align-items:center;flex:1 1 auto;min-width:0;max-width:100%}
input{padding:7px 11px;border-radius:10px;border:1px solid;font:inherit;box-sizing:border-box;min-width:0;max-width:100%;flex:1 1 220px}
.field.num input{width:96px;flex:0 1 96px}
input[type=hidden]{display:none}
button{padding:7px 15px;border-radius:10px;border:1px solid;font:inherit}
.banner{padding:13px 18px;border-radius:14px;border:1px solid;margin:0 0 20px;font-size:14px;line-height:1.5}
.banner ul{margin:0;padding-left:20px}
.engine{padding:12px 0;border-top:1px solid}
.enginehead{display:flex;align-items:center;gap:11px;margin-bottom:4px}
code{font-family:"DejaVu Sans Mono",monospace;font-size:12.5px;padding:1px 5px;border-radius:5px}
footer{padding:22px 0 0}
footer .chip{display:inline-block;margin-bottom:14px}
@media (max-width:640px){.pick,.chips,.field{justify-content:flex-start}}
"#;

/// Night Mode. The palette comes from the setting and is not asked of the system, so the page agrees with the theme
/// the engine is notifying its web views of at the same moment. The colors are the ones `IconSources` ships with: the
/// `dark.svg` ground, the `icon.svg` periwinkle for anything the person can press.
const NIGHT: &str = r#"
:root{color-scheme:dark}
body{background:#16161b;color:#e8e8ee}
a{color:#95a3e8}
.sub,.note,.help{color:#a2a2ae}
h2{color:#f3f3f7}
h3{color:#8b8b98}
section{background:#1e1e26;border-color:#2d2e3a}
.row,.engine{border-color:#282832}
.chip{background:#26262f;border-color:rgba(127,143,224,0.22);color:#cbcbd6}
.chip:hover{border-color:#95a3e8;color:#f5f5f9}
.chip.on{background:#7f8fe0;border-color:#7f8fe0;color:#16161b}
.chip.danger{color:#e08fa4;border-color:#402a33}
input{background:#26262f;border-color:#2d2e3a;color:#e8e8ee}
input:focus{border-color:#7f8fe0;outline:none}
button{background:#26262f;border-color:#2d2e3a;color:#e8e8ee}
button:hover{border-color:#7f8fe0;color:#fff}
.banner.ok{background:#132a1d;border-color:#215032;color:#8fe2ab}
.banner.warn{background:#2b2214;border-color:#4f3c1d;color:#e9c487}
.banner.note{background:#23232c;border-color:#2d2e3a;color:#bcbcc9}
code{background:#26262f;color:#cbcbd6}
"#;

/// Light Mode, on the `#f2f2f7` ground of `icon.svg`. The accent is that periwinkle darkened until it holds its own
/// against white, so a pressed pill reads the same way here as it does in Night Mode.
const DAY: &str = r#"
:root{color-scheme:light}
body{background:#f2f2f7;color:#1b1b20}
a{color:#5c6ec8}
.sub,.note,.help{color:#61616c}
h2{color:#14141a}
h3{color:#6d6d78}
section{background:#fff;border-color:rgba(92,110,200,0.22)}
.row,.engine{border-color:#e4e4ee}
.chip{background:#eef0fa;border-color:rgba(92,110,200,0.22);color:#3c3c46}
.chip:hover{border-color:#5c6ec8;color:#14141a}
.chip.on{background:#5c6ec8;border-color:#5c6ec8;color:#fff}
.chip.danger{color:#a83a5c;border-color:#d8c3ca}
input{background:#fff;border-color:rgba(92,110,200,0.22);color:#1b1b20}
input:focus{border-color:#4b5db8;outline:none;background:#fff}
button{background:#eef0fa;border-color:rgba(92,110,200,0.22);color:#1b1b20}
button:hover{border-color:#4b5db8;color:#4b5db8}
.banner.ok{background:#eaf7ee;border-color:#c2e6cc;color:#1d6b38}
.banner.warn{background:#fdf3e3;border-color:#ecd9b4;color:#8a5c14}
.banner.note{background:#eef0f6;border-color:#d9dce6;color:#4c4c58}
code{background:#eef0fa;color:#3c3c46}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// A store with no file, so a test moves settings without a disk.
    fn store() -> SettingsStore {
        SettingsStore::open(None, false)
    }

    /// Press one control the way the page's link does it, and keep what the engine was told to do.
    fn press(store: &mut SettingsStore, key: &str, value: &str) -> Apply {
        let token = store.token;
        store.serve(&Route::Set { token, key: key.to_string(), val: value.to_string() }).apply
    }

    /// A directory of its own, so no two tests write the same `prefs.json`.
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ln-settings-{tag}-{}", session_token()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sweep(dir: &Path) {
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_addresses_of_this_page_route_and_the_rest_are_not_ours() {
        assert_eq!(route("about:settings"), Some(Route::Page));
        assert_eq!(route("about:/settings"), Some(Route::Page));
        assert_eq!(
            route("about:settings/set?token=7&key=general.home_page&val=about%3Ahome"),
            Some(Route::Set { token: 7, key: "general.home_page".to_string(), val: "about:home".to_string() })
        );
        assert_eq!(route("about:settings/reset?token=7"), Some(Route::Reset { token: 7 }));
        assert_eq!(route("about:settings/set?key=x&val=y"), None, "a change with no number is not a change");
        assert_eq!(route("about:settings/remove?token=7"), None, "nor is a door this page does not have");
        assert_eq!(route("about:settings/settled?token=7"), None);
        assert_eq!(route("about:home"), None);
        assert_eq!(route("https://example.com/about:settings"), None);
    }

    /// What the page writes into an `href` is what the engine is asked, unchanged: the encoding and the parsing are
    /// one round trip, and a home page full of punctuation is the case that breaks it.
    #[test]
    fn a_links_address_comes_back_as_the_change_it_named() {
        let token = 4_242;
        for (key, value) in [
            ("general.home_page", "https://example.com/?a=b+c&d=e"),
            ("general.home_page", "C++ is my home page"),
            ("search.engines[0].template", "https://en.wikipedia.org/w/index.php?search={searchTerms}&ns0=1"),
            ("appearance.theme", "dark"),
        ] {
            let href = href_set(token, key, value).replace("&amp;", "&");
            match route(&href) {
                Some(Route::Set { token: got, key: got_key, val: got_val }) => {
                    assert_eq!((got, got_key.as_str(), got_val.as_str()), (token, key, value), "{href}");
                },
                other => panic!("{href} routed to {other:?}"),
            }
        }
    }

    /// Every dotted name the page offers, pressed through the door a link uses, read back as the file spells it, and
    /// read again by a second run that opens the file the first wrote. The whole of `Settings`, section by section, is
    /// what this list has to cover.
    #[test]
    fn every_setting_the_page_offers_can_be_set_and_read_back() {
        let cases: &[(&str, &str, &str)] = &[
            ("appearance.theme", "dark", "dark"),
            ("appearance.theme", "light", "light"),
            ("appearance.theme", "auto", "auto"),
            ("appearance.default_zoom_percent", "125", "125"),
            ("appearance.minimum_font_size", "16", "16"),
            ("appearance.minimum_font_size", "0", "0"),
            ("appearance.show_bookmarks_bar", "always", "always"),
            ("appearance.show_bookmarks_bar", "never", "never"),
            ("appearance.show_bookmarks_bar", "new_tab_only", "new_tab_only"),
            ("general.startup", "restore_session", "restore_session"),
            ("general.startup", "blank", "blank"),
            ("general.startup", "home_page", "home_page"),
            ("general.home_page", "https://example.org/start?from=settings", "https://example.org/start?from=settings"),
            ("general.accept_languages", "de-DE, fr ", "de-DE, fr"),
            ("general.log_keep_sessions", "40", "40"),
            ("general.log_keep_mb", "250", "250"),
            ("search.default_engine", "duckduckgo", "duckduckgo"),
            ("search.suggest_remote", "on", "on"),
            ("search.suggest_history", "off", "off"),
            ("search.suggest_bookmarks", "on", "on"),
            ("privacy.do_not_track", "on", "on"),
            ("privacy.cookies", "block_third_party_trackers", "block_third_party_trackers"),
            ("privacy.cookies", "block_third_party", "block_third_party"),
            ("privacy.cookies", "block_all", "block_all"),
            ("privacy.cookies", "allow_all", "allow_all"),
            ("privacy.content_blocking", "on", "on"),
            ("privacy.error_log", "off", "off"),
            ("privacy.error_log", "on", "on"),
            ("privacy.clear_on_exit.history", "on", "on"),
            ("privacy.clear_on_exit.cookies", "1", "on"),
            ("privacy.clear_on_exit.cache", "true", "on"),
            ("privacy.clear_on_exit.downloads_list", "no", "off"),
            ("downloads.directory", "/var/downloads/incoming", "/var/downloads/incoming"),
            ("downloads.ask_where", "yes", "on"),
            ("tabs.open_links_in_new_tab", "off", "off"),
            ("tabs.confirm_close_multiple", "on", "on"),
            ("tabs.new_tab_page", "home_page", "home_page"),
            ("tabs.new_tab_page", "blank", "blank"),
        ];
        let dir = scratch("every-setting");
        let mut store = SettingsStore::open(Some(&dir), false);
        for (key, given, expected) in cases {
            press(&mut store, key, given);
            assert_eq!(store.value_of(key).as_deref(), Some(*expected), "{key} = {given}");
            assert!(store.notice.as_deref().is_some_and(|line| line.starts_with("Saved")), "{key}: {:?}", store.notice);
        }
        // And a second run, opening the file the first wrote, is in the same place: the names the page offers are the
        // names the file holds, and nothing was quietly dropped on the way out.
        let again = SettingsStore::open(Some(&dir), false);
        for (key, _, expected) in cases {
            assert_eq!(again.value_of(key).as_deref(), Some(*expected), "{key} did not survive the file");
        }
        sweep(&dir);
    }

    #[test]
    fn a_number_outside_the_settings_range_is_clamped_and_said() {
        let mut store = store();
        press(&mut store, "appearance.default_zoom_percent", "900");
        assert_eq!(store.settings().appearance.default_zoom_percent, 500, "the ceiling, not the typed 900");
        assert!(
            store.warnings.iter().any(|w| matches!(w, Warning::Clamped { path, .. } if path == "appearance.default_zoom_percent")),
            "{:?}",
            store.warnings
        );
        let page = store.render();
        assert!(page.contains("which the browser cannot do"), "and the page says so: {page}");
        assert!(page.contains("is now 500"), "the notice names the value in force, not the one typed");
        press(&mut store, "general.log_keep_sessions", "0");
        assert_eq!(store.settings().general.log_keep_sessions, 1);
    }

    #[test]
    fn a_value_that_is_not_one_of_this_builds_choices_changes_nothing() {
        let mut store = store();
        let before = store.settings().clone();
        let apply = press(&mut store, "appearance.theme", "neon");
        assert_eq!(store.settings(), &before, "not even a guess is stored");
        assert_eq!(apply, Apply::default(), "and the engine is asked to do nothing");
        assert!(store.notice.as_deref().is_some_and(|line| line.starts_with("Nothing changed")));
        assert!(store.render().contains("Nothing changed"), "the page says why");
        press(&mut store, "tabs.new_tab_page", "somewhere");
        assert!(store.notice.as_deref().unwrap().contains("blank, home_page"), "and names what it could have been");
        press(&mut store, "appearance.them", "dark");
        assert!(store.notice.as_deref().unwrap().contains("not a setting this build has"), "a typo in a name is said");
    }

    #[test]
    fn a_press_that_moves_a_setting_says_what_the_engine_has_to_do() {
        let mut store = store();
        assert_eq!(press(&mut store, "appearance.theme", "dark").theme, Some(Theme::Dark));
        assert_eq!(press(&mut store, "appearance.theme", "dark").theme, None, "the same chip twice moves nothing");
        assert_eq!(press(&mut store, "appearance.default_zoom_percent", "150").default_zoom, Some(150));
        assert_eq!(press(&mut store, "privacy.error_log", "off").error_log, Some(false));
        assert_eq!(press(&mut store, "privacy.error_log", "off"), Apply::default(), "nor the same switch twice");
        assert_eq!(press(&mut store, "general.home_page", "about:home"), Apply::default(), "a page is not the engine's business");
    }

    #[test]
    fn a_number_from_another_run_opens_neither_door() {
        let mut store = store();
        let token = store.token;
        let response = store.serve(&Route::Set { token: token + 1, key: "appearance.theme".to_string(), val: "light".to_string() });
        assert_eq!(store.theme(), Theme::Auto, "the settings are as they were");
        assert_eq!(response.apply, Apply::default(), "and no tab is told anything");
        assert!(response.html.contains("another run"), "{}", response.html);
        press(&mut store, "appearance.theme", "dark");
        store.serve(&Route::Reset { token: 0 });
        assert_eq!(store.theme(), Theme::Dark, "the reset door is guarded the same way");
    }

    #[test]
    fn the_write_lands_whole_and_a_second_run_reads_it() {
        let dir = scratch("round-trip");
        press(&mut SettingsStore::open(Some(&dir), false), "appearance.theme", "light");
        let mut first = SettingsStore::open(Some(&dir), false);
        press(&mut first, "general.home_page", "https://example.net/start");
        press(&mut first, "appearance.default_zoom_percent", "110");
        let text = std::fs::read_to_string(dir.join(PREFS_FILE)).unwrap();
        assert!(text.contains("\"theme\": \"light\""), "{text}");
        assert!(text.contains("\"default_zoom_percent\": 110"), "{text}");
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().starts_with('.')),
            "no temporary of ours is left in the profile"
        );
        let again = SettingsStore::open(Some(&dir), false);
        assert_eq!(again.settings().general.home_page, "https://example.net/start");
        assert_eq!(again.settings().appearance.default_zoom_percent, 110);
        sweep(&dir);
    }

    #[test]
    fn a_file_from_a_newer_build_is_left_exactly_as_it_is() {
        let dir = scratch("too-new");
        let file = dir.join(PREFS_FILE);
        std::fs::write(&file, "{\"version\": 999,\n \"appearance\": {\n  \"theme\": \"light\"\n }\n}\n").unwrap();
        let before = std::fs::read(&file).unwrap();
        let mut store = SettingsStore::open(Some(&dir), false);
        assert_eq!(store.theme(), Theme::Auto, "what this build ships with, not what the newer file says");
        let apply = press(&mut store, "appearance.theme", "dark");
        assert_eq!(apply.theme, Some(Theme::Dark), "the change is live in this run all the same");
        assert_eq!(std::fs::read(&file).unwrap(), before, "and the newer file was never written over");
        assert!(store.render().contains("newer LucinaNet"), "{}", store.render());
        sweep(&dir);
    }

    #[test]
    fn a_file_that_is_not_settings_is_left_alone_and_said() {
        let dir = scratch("not-json");
        let file = dir.join(PREFS_FILE);
        std::fs::write(&file, "not json at all\n").unwrap();
        let mut store = SettingsStore::open(Some(&dir), false);
        press(&mut store, "appearance.theme", "dark");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json at all\n", "it is somebody else's file until proven ours");
        assert!(store.render().contains("is not a settings file"), "{}", store.render());
        sweep(&dir);
    }

    #[test]
    fn a_key_this_build_has_no_field_for_survives_a_change() {
        let dir = scratch("unknown-key");
        let file = dir.join(PREFS_FILE);
        std::fs::write(&file, "{\n \"version\": 1,\n \"appearance\": {\n  \"theme\": \"light\",\n  \"default_zoom_percent\": 100,\n  \"minimum_font_size\": 0,\n  \"show_bookmarks_bar\": \"new_tab_only\"\n },\n \"engine\": {\n  \"multiprocess\": true\n }\n}\n")
            .unwrap();
        let mut store = SettingsStore::open(Some(&dir), false);
        assert!(store.warnings.iter().any(|w| matches!(w, Warning::UnknownKeyKept(key) if key == "engine")), "{:?}", store.warnings);
        press(&mut store, "appearance.theme", "dark");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\"multiprocess\": true"), "the other build's key is still there: {text}");
        assert!(text.contains("\"theme\": \"dark\""), "{text}");
        assert!(store.render().contains("<code>engine</code>"), "and the page names it");
        sweep(&dir);
    }

    #[test]
    fn a_run_that_keeps_no_profile_says_so_instead_of_writing() {
        for (profile, incognito) in [(None::<&Path>, false), (None, true)] {
            let mut store = SettingsStore::open(profile, incognito);
            let apply = press(&mut store, "appearance.theme", "dark");
            assert_eq!(apply.theme, Some(Theme::Dark), "the change still reaches the tabs");
            assert!(store.notice.as_deref().unwrap().contains("for this session only"), "{:?}", store.notice);
            assert!(store.render().contains("keeps no profile"), "{}", store.render());
        }
        let dir = scratch("incognito");
        let store = SettingsStore::open(Some(&dir), true);
        assert!(store.file.is_none(), "an incognito window is handed no file at all");
        sweep(&dir);
    }

    #[test]
    fn an_engine_is_named_re_keyed_and_removed_through_the_page() {
        let mut store = store();
        let name = "search.engines[0].name";
        press(&mut store, name, "DuckDuckGo, private");
        assert_eq!(store.value_of(name).as_deref(), Some("DuckDuckGo, private"));
        assert_eq!(store.settings().search.default_engine, "duckduckgo", "an id survives a rename of its own");
        press(&mut store, "search.engines[0].keyword", "ddg");
        assert_eq!(store.settings().search.engines[0].keyword.as_deref(), Some("ddg"));
        press(&mut store, "search.engines[0].keyword", "DD G");
        assert_eq!(store.settings().search.engines[0].keyword.as_deref(), Some("ddg"), "and a bad one is refused, not taken");
        // Two shapes that would cost the whole engine when the settings are checked next.
        press(&mut store, "search.engines[0].template", "https://example.com/search?q=words");
        assert!(store.notice.as_deref().unwrap().contains("Nothing changed"), "{:?}", store.notice);
        assert!(store.settings().search.engines[0].template.contains("{searchTerms}"));
        press(&mut store, "search.engines[0].suggest_url", "https://example.com/suggest");
        assert!(store.notice.as_deref().unwrap().contains("{searchTerms}"), "{:?}", store.notice);
        press(&mut store, "search.engines[0].suggest_url", "");
        assert_eq!(store.settings().search.engines[0].suggest_url, None, "empty is the way to clear one");
        press(&mut store, "search.engines[0].remove", "yes");
        assert_eq!(store.settings().search.engines.len(), 1, "the built-in engine comes back rather than no engine");
        assert!(store.warnings.iter().any(|w| matches!(w, Warning::Dropped { path, .. } if path == "search.engines")));
        press(&mut store, "search.engines[9].name", "nothing");
        assert!(store.notice.as_deref().unwrap().contains("no engine number 9"), "{:?}", store.notice);
    }

    #[test]
    fn the_page_is_html_alone_carries_this_runs_number_and_names_every_setting() {
        let mut store = store();
        let token = store.token;
        press(&mut store, "general.home_page", "https://example.com/");
        let page = store.render();
        for tag in ["<script", "<img", "<link", "<iframe", "src="] {
            assert!(!page.contains(tag), "{tag} would be a thing the page fetches or runs");
        }
        assert!(page.contains(&format!("name=\"token\" value=\"{token}\"")), "the forms carry it");
        assert!(page.matches(&format!("token={token}&amp;key=")).count() > 20, "and so does every link");
        assert!(!page.contains("token=0&amp;"), "no link was left without one");
        assert!(page.contains(&href_reset(token)), "the reset door too");
        assert!(page.contains("about:errors"), "and the way to what the log holds");
        assert!(page.contains("about:home"), "and the way back to the start page");
        for key in [
            "appearance.theme",
            "appearance.default_zoom_percent",
            "appearance.show_bookmarks_bar",
            "general.startup",
            "general.home_page",
            "general.accept_languages",
            "general.log_keep_sessions",
            "tabs.new_tab_page",
            "search.default_engine",
            "search.engines[0].template",
            "privacy.do_not_track",
            "privacy.cookies",
            "privacy.error_log",
            "privacy.clear_on_exit.downloads_list",
            "downloads.directory",
            "downloads.ask_where",
        ] {
            // A name reaches the server in a link percent-encoded, and in a form as a plain field value: both are the
            // same setting, and a row that carried neither would be a setting the person could not change.
            let link = format!("key={}&amp;", encode(key));
            let field = format!("name=\"key\" value=\"{key}\"");
            assert!(page.contains(&link) || page.contains(&field), "{key} is on the page");
        }
        assert!(page.contains("Reset to what this build ships with"));
        assert!(page.contains("duckduckgo"), "the engine it ships with is named");
    }

    #[test]
    fn night_mode_is_the_default_palette_and_light_follows_the_setting() {
        let mut store = store();
        assert!(night_mode(store.theme()), "as the build ships is dark, which is what engine.rs notifies");
        let page = store.render();
        assert!(page.contains("color-scheme:dark"), "{page}");
        assert!(page.contains(">Night Mode</a>"), "the chip says what is in force");
        press(&mut store, "appearance.theme", "light");
        let page = store.render();
        assert!(page.contains("color-scheme:light"));
        assert!(!page.contains("color-scheme:dark"), "one palette per page, not both");
        assert!(!page.contains("#16161b"), "the night ground is not on a day page");
        assert!(!night_mode(store.theme()));
    }

    /// The tables are copies of names `lucinanet-settings` keeps to itself. A setting written with the page's word for
    /// a value has to be read back by a later build, so the file's own text is what is checked.
    #[test]
    fn the_names_this_page_offers_are_the_names_the_file_holds() {
        let mut settings = Settings::default();
        for (name, _, value) in THEMES {
            settings.appearance.theme = *value;
            assert!(settings.to_json().contains(&format!("\"theme\": \"{name}\"")), "{name}");
        }
        for (name, _, value) in BOOKMARKS_BARS {
            settings.appearance.show_bookmarks_bar = *value;
            assert!(settings.to_json().contains(&format!("\"show_bookmarks_bar\": \"{name}\"")), "{name}");
        }
        for (name, _, value) in STARTUPS {
            settings.general.startup = *value;
            assert!(settings.to_json().contains(&format!("\"startup\": \"{name}\"")), "{name}");
        }
        for (name, _, value) in NEW_TAB_PAGES {
            settings.tabs.new_tab_page = *value;
            assert!(settings.to_json().contains(&format!("\"new_tab_page\": \"{name}\"")), "{name}");
        }
        for (name, _, value) in COOKIE_POLICIES {
            settings.privacy.cookies = *value;
            assert!(settings.to_json().contains(&format!("\"cookies\": \"{name}\"")), "{name}");
        }
    }

    #[test]
    fn reset_goes_back_to_what_the_build_ships_with_and_says_it() {
        let dir = scratch("reset");
        let mut store = SettingsStore::open(Some(&dir), false);
        press(&mut store, "appearance.theme", "dark");
        press(&mut store, "privacy.do_not_track", "on");
        let token = store.token;
        let response = store.serve(&Route::Reset { token });
        assert_eq!(response.apply.theme, Some(Theme::Auto), "the tabs go back to the default scheme");
        assert_eq!(store.settings(), &Settings::default());
        assert!(response.html.contains("Everything is back"), "{}", response.html);
        let text = std::fs::read_to_string(dir.join(PREFS_FILE)).unwrap();
        assert!(text.contains("\"do_not_track\": false"), "{text}");
        sweep(&dir);
    }

    /// A setting's text is a person's words: a home page with markup in it is drawn as those words and not as a tag,
    /// and an engine's name is somebody else's idea of a name.
    #[test]
    fn what_a_file_holds_is_escaped_on_the_way_in() {
        let dir = scratch("escaping");
        let hostile = r#"" onmouseover="alert(1)<b>"#;
        let quoted = hostile.replace('"', "\\\"");
        std::fs::write(
            dir.join(PREFS_FILE),
            format!(
                "{{\n \"version\": 1,\n \"general\": {{\n  \"startup\": \"home_page\",\n  \"home_page\": \"{quoted}\",\n  \
                 \"accept_languages\": [\n   \"en\"\n  ],\n  \"log_keep_sessions\": 20,\n  \"log_keep_mb\": 100\n \
                 }},\n \"search\": {{\n  \"default_engine\": \"evil\",\n  \"engines\": [\n   {{\n    \"id\": \"evil\",\n    \
                 \"name\": \"&amp;<i>x</i>\",\n    \"keyword\": null,\n    \"template\": \"https://example.com/?q={{searchTerms}}\",\n    \
                 \"suggest_url\": null\n   }}\n  ],\n  \"suggest_remote\": false,\n  \"suggest_history\": true,\n  \
                 \"suggest_bookmarks\": true\n }}\n}}\n"
            ),
        )
        .unwrap();
        let store = SettingsStore::open(Some(&dir), false);
        assert_eq!(store.settings().general.home_page, hostile, "the value itself is kept as it was typed");
        assert_eq!(store.settings().search.engines.len(), 1, "and the engine is a usable one");
        let page = store.render();
        assert!(!page.contains(hostile), "the words never reach the document raw");
        assert!(!page.contains("<i>x</i>"), "{page}");
        assert!(page.contains("&quot; onmouseover=&quot;alert(1)&lt;b&gt;"), "escaped, in the field and in the text");
        assert!(page.contains("&amp;amp;&lt;i&gt;x&lt;/i&gt;"), "an entity in a name stays one, and its tags do not open");
        sweep(&dir);
    }

    #[test]
    fn a_run_mints_a_number_no_other_run_can_copy() {
        assert_ne!(store().token, store().token, "two stores, two numbers");
        assert_ne!(session_token(), session_token());
    }
}

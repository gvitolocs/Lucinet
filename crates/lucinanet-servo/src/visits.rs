//! The visited-page history the engine keeps: `lucinanet-historydb`'s store over the profile's `history.json`
//! (docs/specs/wiring-omnibox-history.md). Nothing here touches Servo, so the glue is tested on its own; the engine
//! tells [`Visits`] what the tabs do (an address committed, a title arrived, a load completed) and asks it for the
//! pages the address bar may suggest.

use std::collections::HashMap;
use std::hash::Hash;
use std::path::Path;

use lucinanet_historydb::{HistoryDb, MatchBehavior, NewVisit, Query, Source, Transition};
use lucinanet_omnibox::HistoryEntry;
use url::Url;

use lucinanet_ui::title::{MAX_TITLE, title_for};

use crate::persist::{SAVE_EVERY_US, Saver};
use crate::zoom::write_atomic;

/// The file's name in the profile directory.
const FILE: &str = "history.json";

/// The most pages kept. Firefox sizes the limit from a 75 MiB database budget, falling back to 100000 pages
/// (`PlacesExpiration.sys.mjs` `getPagesLimit` @33abb90); a file of 20000 pages is a few MB and is rewritten whole.
pub const MAX_PAGES: usize = 20_000;

/// Where an over-full history is cut back to, so the next few hundred visits do not each trigger another cut.
pub const TRIM_TO: usize = 18_000;

/// The largest `history.json` read. A full history is a few MB; a bigger file is not ours.
pub const MAX_FILE: u64 = 32 << 20;

/// How many pages one address-bar query hands to the ranker.
pub const CANDIDATES: usize = 200;

/// The titles of the pages Servo makes for a failed load (`resources/neterror.html`, `badcert.html` in the pinned
/// fork). The error page keeps the address that failed, so the title is the only mark the embedder sees.
const ERROR_TITLES: [&str; 2] = ["Error loading page", "Certificate error"];

/// How the navigation that is under way began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// From the address bar; `search` when the text became a search.
    Typed { search: bool },
    /// Anything else: a link, a script, a pop-up, the first page.
    Link,
    /// Back or Forward: Firefox does not add a visit for these (`ShouldUpdateGlobalHistory`).
    Traversal,
}

struct Pending {
    url: Url,
    how: How,
    at_us: i64,
}

#[derive(Default)]
struct Tab {
    /// Set by a command, taken by the next committed address.
    intent: Option<How>,
    /// Committed, not yet complete.
    pending: Option<Pending>,
    /// The title the tab last reported.
    title: String,
    /// The address recorded last, for a title that arrives after the load completed.
    recorded: Option<String>,
    /// The address committed last.
    last: Option<String>,
}

/// The history and what the tabs are doing to it.
pub struct Visits<K> {
    db: HistoryDb,
    tabs: HashMap<K, Tab>,
    /// Whether a tab's navigation becomes a visit at all: false in an incognito session (`engine.rs`). What
    /// the store already holds is kept and listed as usual; nothing new joins it, and no title of it is amended.
    recording: bool,
    /// `<profile>/history.json`; no file with `LUCINANET_PROFILE_DIR=none`, and then nothing is ever written.
    saver: Saver<HistoryDb>,
}

fn write_file(path: &Path, db: &HistoryDb) -> std::io::Result<()> {
    write_atomic(path, db.to_json().as_bytes())
}

/// Whether a committed page is a visit. Firefox keeps out what `BaseHistory::CanStore` refuses (the store does that:
/// `about:`, `data:`, `blob:`, long and user-info URLs) and error pages (`ShouldUpdateGlobalHistory`); Chromium keeps
/// out error navigations too (`ShouldUpdateHistory`). Only web and file pages are visits here.
pub fn worth_recording(url: &Url, title: &str) -> bool {
    matches!(url.scheme(), "http" | "https" | "ftp" | "file") && !is_error_title(title)
}

/// The title of an error page Servo made.
pub fn is_error_title(title: &str) -> bool {
    ERROR_TITLES.contains(&title.trim())
}

/// The visit type and source a navigation is stored as. A search typed in the bar is a typed visit from the search
/// source, which keeps result pages out of the typed boost of the frecency (`SQLFunctions.cpp`, historydb PORTING.md).
pub fn stored_as(how: How) -> (Transition, Source) {
    match how {
        How::Typed { search: false } => (Transition::Typed, Source::Organic),
        How::Typed { search: true } => (Transition::Typed, Source::Search),
        How::Link | How::Traversal => (Transition::Link, Source::Organic),
    }
}

/// Cut `db` back to `keep` pages when it holds more than `max`: the pages visited longest ago go (Firefox's expiration
/// takes the oldest visits first, `QUERY_FIND_VISITS_TO_EXPIRE`). Firefox spares the last 7 days to protect bookmarks;
/// there are none here yet and the bound matters more on a small device, so nothing is spared. Returns the pages removed.
pub fn trim(db: &mut HistoryDb, max: usize, keep: usize) -> usize {
    if db.len() <= max {
        return 0;
    }
    let doomed: Vec<String> = db.recent(usize::MAX, true).iter().skip(keep).map(|p| p.url.clone()).collect();
    for url in &doomed {
        db.remove_url(url);
    }
    doomed.len()
}

impl<K: Hash + Eq + Copy> Visits<K> {
    /// The history of the profile in `dir`, or an empty one if there is no profile or no usable file. A file that cannot
    /// be read is left where it is and replaced by the next write; a file with more than [`MAX_PAGES`] pages is cut back.
    pub fn load(dir: Option<&Path>) -> Visits<K> {
        let file = dir.map(|dir| dir.join(FILE));
        let mut db = file.as_deref().and_then(read).unwrap_or_default();
        trim(&mut db, MAX_PAGES, TRIM_TO);
        Visits { db, tabs: HashMap::new(), recording: true, saver: Saver::new(file, "history", SAVE_EVERY_US, std::sync::Arc::new(write_file)) }
    }

    /// Incognito mode, as far as the history is concerned: off, and from this moment no navigation of any tab
    /// is a visit and no late title changes a page that is in the store. The list itself is untouched - a session that
    /// keeps nothing adds nothing to it, and forgets nothing of what was kept before.
    pub fn set_recording(&mut self, recording: bool) {
        self.recording = recording;
    }

    /// The whole history, forgotten: the store emptied and the file marked for the write that says so, at once rather
    /// than at the next tick. The bookmarks are not history and are none of this business.
    pub fn clear(&mut self, now_us: i64) {
        self.db.clear();
        for tab in self.tabs.values_mut() {
            // A title that arrives later looks its page up in the store; there is no page to look up now.
            tab.recorded = None;
        }
        self.saver.changed(now_us);
    }

    /// A history that keeps nothing on disk, for tests.
    #[cfg(test)]
    pub fn in_memory() -> Visits<K> {
        Visits::load(None)
    }

    /// The tab's next committed address began like this (a command: the address bar, Back, Forward).
    pub fn intend(&mut self, tab: K, how: How) {
        self.tabs.entry(tab).or_default().intent = Some(how);
    }

    /// An address committed in `tab`. It becomes a visit when the load completes, unless it was a Back or Forward or
    /// the same address again (a reload, `pushState`).
    pub fn committed(&mut self, tab: K, url: &Url, now_us: i64) {
        let t = self.tabs.entry(tab).or_default();
        let how = t.intent.take().unwrap_or(How::Link);
        let same = t.last.as_deref() == Some(url.as_str());
        t.last = Some(url.to_string());
        t.title.clear();
        t.pending = (self.recording && how != How::Traversal && !same).then(|| Pending { url: url.clone(), how, at_us: now_us });
    }

    /// The tab's title changed. A page already recorded takes it; an error page's title never does.
    pub fn titled(&mut self, tab: K, title: &str, now_us: i64) {
        let title: String = title.chars().take(MAX_TITLE).collect();
        let t = self.tabs.entry(tab).or_default();
        t.title = title.clone();
        if !self.recording || is_error_title(&title) {
            return;
        }
        if t.pending.is_none()
            && let Some(url) = t.recorded.as_deref().filter(|url| t.last.as_deref() == Some(*url))
            && let shown = title_for(Some(&title), url)
            && self.db.page(url).is_some_and(|p| p.title.as_deref() != Some(shown.as_str()))
        {
            self.db.set_title(url, &shown);
            self.saver.changed(now_us);
        }
    }

    /// The tab's load completed, with the title the engine reports for the document that finished loading. Returns whether
    /// a visit was recorded.
    pub fn completed(&mut self, tab: K, title_now: Option<&str>, now_us: i64) -> bool {
        let Some(t) = self.tabs.get_mut(&tab) else { return false };
        let Some(pending) = t.pending.take() else { return false };
        // The current document's title, else its host: never the previous page's (`t.title` is cleared at the commit).
        let title = title_for(Some(title_now.filter(|s| !s.trim().is_empty()).unwrap_or(&t.title)), pending.url.as_str());
        if !worth_recording(&pending.url, &title) {
            return false;
        }
        let (transition, source) = stored_as(pending.how);
        let recorded = self.db.record_visit(NewVisit {
            url: pending.url.as_str(),
            title: Some(&title),
            time_us: pending.at_us,
            transition,
            source,
            interesting: false,
            from: None,
        });
        if recorded.is_none() {
            return false;
        }
        t.recorded = Some(pending.url.to_string());
        trim(&mut self.db, MAX_PAGES, TRIM_TO);
        self.saver.changed(now_us);
        true
    }

    /// The tab is gone.
    pub fn forget(&mut self, tab: K) {
        self.tabs.remove(&tab);
    }

    /// Pages the address bar may suggest for `text`, best frecency first: every typed word is somewhere in the address or
    /// the title (`MatchBehavior::Anywhere`, the widest the ranker narrows from).
    pub fn candidates(&self, text: &str) -> Vec<HistoryEntry> {
        let query = Query { text, behavior: MatchBehavior::Anywhere, limit: CANDIDATES, include_hidden: false, since_us: None };
        self.db
            .search(&query)
            .into_iter()
            .map(|p| HistoryEntry {
                url: p.url.clone(),
                title: p.title.clone().unwrap_or_default(),
                visit_count: p.visit_count,
                typed_count: p.typed_count,
                last_visit_us: p.last_visit_us,
            })
            .collect()
    }

    /// The pages last visited, newest first, for the history panel: at most `limit` and never more than
    /// [`lucinanet_ui::HISTORY_LIST_MAX`]; hidden pages stay out, as they do from the address bar's suggestions.
    pub fn recent(&self, limit: usize) -> Vec<HistoryEntry> {
        self.db
            .recent(limit.min(lucinanet_ui::HISTORY_LIST_MAX), false)
            .into_iter()
            .map(|p| HistoryEntry {
                url: p.url.clone(),
                title: p.title.clone().unwrap_or_default(),
                visit_count: p.visit_count,
                typed_count: p.typed_count,
                last_visit_us: p.last_visit_us,
            })
            .collect()
    }

    /// The loop's clock; see [`Saver::tick`]: a snapshot of the history goes to a short-lived worker thread when the file is due.
    pub fn tick(&mut self, now_us: i64) {
        self.saver.tick(now_us, &self.db);
    }

    /// Write what is left and wait for it (exit, and the command channel closing); see [`Saver::flush`].
    pub fn flush(&mut self, now_us: i64) {
        self.saver.flush(now_us, &self.db);
    }

    /// The store, for tests.
    #[cfg(test)]
    fn db(&self) -> &HistoryDb {
        &self.db
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.db.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.db.is_empty()
    }
}

/// The store from `path`, or None when there is no file, it is too big, or it is not a history file.
fn read(path: &Path) -> Option<HistoryDb> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        eprintln!("lucinanet: {} ignored: not a file of at most {MAX_FILE} bytes", path.display());
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    match HistoryDb::from_json(&text) {
        Ok(db) => Some(db),
        Err(error) => {
            eprintln!("lucinanet: {} ignored: {error:?}", path.display());
            None
        },
    }
}

/// Microseconds since the Unix epoch.
pub fn now_us() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// A page committed and completed in tab 1.
    fn visit(v: &mut Visits<u32>, s: &str, title: &str, at: i64) -> bool {
        v.committed(1, &url(s), at);
        v.completed(1, Some(title), at + 1)
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lucinanet-visits-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn error_pages_and_pages_the_store_refuses_are_no_visit() {
        let mut v = Visits::<u32>::in_memory();
        assert!(!visit(&mut v, "https://down.example/", "Error loading page", 1));
        assert!(!visit(&mut v, "https://bad.example/", "Certificate error", 2));
        assert!(!visit(&mut v, "about:blank", "", 3));
        assert!(!visit(&mut v, "data:text/html,hi", "hi", 4));
        assert!(!visit(&mut v, "https://user:pw@example.com/", "x", 5));
        assert!(!visit(&mut v, &format!("https://example.com/{}", "a".repeat(2100)), "long", 6));
        // The start page is the window's own, the same as the blank one: opening a tab is not visiting somewhere.
        assert!(!visit(&mut v, "about:home", "LucinaNet", 7));
        assert!(v.is_empty());
        assert!(worth_recording(&url("file:///tmp/a.html"), "t"));
        assert!(!worth_recording(&url("blob:https://example.com/1"), "t"));
    }

    #[test]
    fn a_saved_history_comes_back() {
        let dir = temp("roundtrip");
        let mut v = Visits::<u32>::load(Some(&dir));
        v.intend(1, How::Typed { search: false });
        assert!(visit(&mut v, "https://example.com/a", "A", 1_000));
        assert!(visit(&mut v, "https://example.org/", "Org", 2_000));
        v.flush(3_000);
        let back = Visits::<u32>::load(Some(&dir));
        assert_eq!(back.len(), 2);
        let p = back.db().page("https://example.com/a").unwrap();
        assert_eq!((p.title.as_deref(), p.typed_count, p.visit_count), (Some("A"), 1, 1));
        assert_eq!(back.candidates("org")[0].url, "https://example.org/");
        // No temp file is left behind.
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "{names:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_history_is_bounded_and_the_oldest_pages_go() {
        let mut db = HistoryDb::new();
        for i in 0..50i64 {
            db.record_visit(NewVisit {
                url: &format!("https://example.com/{i}"),
                title: None,
                time_us: 1_000 + i,
                transition: Transition::Link,
                source: Source::Organic,
                interesting: false,
                from: None,
            });
        }
        assert_eq!(trim(&mut db, 50, 40), 0, "at the limit is not over it");
        assert_eq!(trim(&mut db, 49, 40), 10);
        assert_eq!(db.len(), 40);
        assert!(db.page("https://example.com/9").is_none());
        assert!(db.page("https://example.com/10").is_some());
        // All at one instant: still cut to the number asked for.
        let mut same = HistoryDb::new();
        for i in 0..30 {
            same.record_visit(NewVisit {
                url: &format!("https://example.com/{i}"),
                title: None,
                time_us: 7,
                transition: Transition::Link,
                source: Source::Organic,
                interesting: false,
                from: None,
            });
        }
        assert_eq!(trim(&mut same, 20, 10), 20);
        assert_eq!(same.len(), 10);

        // The same bound one level up: recording past the limit cuts back, and the newest pages stay.
        let mut v = Visits::<u32>::in_memory();
        for i in 0..(MAX_PAGES as i64 + 3) {
            assert!(visit(&mut v, &format!("https://example.com/{i}"), "t", 10 * i));
        }
        assert_eq!(v.len(), TRIM_TO + 2);
        assert!(v.db().page(&format!("https://example.com/{}", MAX_PAGES + 2)).is_some());
        assert!(v.db().page("https://example.com/0").is_none());

        // And a file that came back over the limit is cut on load, so the bound holds across runs.
        let dir = temp("over");
        let mut db = HistoryDb::new();
        for i in 0..(MAX_PAGES as i64 + 5) {
            db.record_visit(NewVisit {
                url: &format!("https://example.com/{i}"),
                title: None,
                time_us: i,
                transition: Transition::Link,
                source: Source::Organic,
                interesting: false,
                from: None,
            });
        }
        std::fs::write(dir.join("history.json"), db.to_json()).unwrap();
        assert_eq!(Visits::<u32>::load(Some(&dir)).len(), TRIM_TO);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// an incognito session records nothing - not the address, not the title - and turns back on cleanly.
    #[test]
    fn not_recording_adds_nothing_and_changes_nothing() {
        let mut v = Visits::<u32>::in_memory();
        assert!(visit(&mut v, "https://example.com/a", "A", 1_000), "the session began keeping");
        v.set_recording(false);
        v.intend(1, How::Typed { search: false });
        assert!(!visit(&mut v, "https://example.com/b", "B", 2_000), "a typed address is no visit now");
        v.committed(1, &url("https://example.com/c"), 3_000);
        v.titled(1, "C", 3_001);
        assert!(!v.completed(1, Some("C"), 3_002));
        assert_eq!(v.len(), 1, "only what was kept before the switch is there");
        assert!(v.db().page("https://example.com/b").is_none());
        assert!(v.db().page("https://example.com/c").is_none());
        // A late title for the page that is in the store changes nothing either.
        v.titled(1, "A renamed", 4_000);
        assert_eq!(v.db().page("https://example.com/a").unwrap().title.as_deref(), Some("A"));
        v.set_recording(true);
        assert!(visit(&mut v, "https://example.com/d", "D", 5_000), "and it keeps again");
    }

    #[test]
    fn history_json_holds_no_credential_from_an_oauth_redirect() {
        let dir = temp("redact");
        let mut v = Visits::<u32>::load(Some(&dir));
        assert!(visit(&mut v, "https://app.example/cb?code=SECRETCODE1&x=1&state=st#frag", "Signed in", 10));
        // A second login to the same place is the same page.
        assert!(visit(&mut v, "https://app.example/cb?code=SECRETCODE2&state=other", "Signed in", 20));
        assert!(visit(&mut v, "https://spa.example/cb#access_token=SECRETTOKEN&token_type=bearer&x=1", "SPA", 30));
        assert!(visit(&mut v, "https://spa.example/route#/settings", "Settings", 40));
        // A title arriving late reaches the redacted page.
        v.titled(1, "Settings late", 41);
        let places: Vec<String> = v.candidates("example").into_iter().map(|e| e.url).collect();
        assert_eq!(v.len(), 3, "{places:?}");
        assert!(places.contains(&"https://app.example/cb".to_string()), "{places:?}");
        assert!(places.contains(&"https://spa.example/cb".to_string()), "{places:?}");
        assert!(places.contains(&"https://spa.example/route#/settings".to_string()), "{places:?}");
        assert_eq!(v.db().page("https://app.example/cb").unwrap().visit_count, 2);
        v.flush(100);
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        for s in ["SECRET", "code=", "access_token", "state=", "frag"] {
            assert!(!text.contains(s), "{s} in {text}");
        }
        assert!(text.contains("https://app.example/cb"));
        // Loading it back gives the same places.
        let back = Visits::<u32>::load(Some(&dir));
        assert_eq!(back.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

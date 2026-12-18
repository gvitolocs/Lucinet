/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The state of an open find: which match is current, what Next and Previous do at the ends of the list, and
//! what the bar says about it.
//!
//! [`Finder`] holds the matches [`crate::search`] found for one query and walks them. The walking is the part
//! with browser behaviour in it: whether a step that wraps is *also* a move, what happens when the page changes
//! under an open bar, and which English words the counter shows. Firefox is the source for all three, with
//! Chromium's counter kept alongside because the two read differently (Firefox *3 of 12 matches*, Chromium
//! *3/12*).
//!
//! Nothing here touches the page beyond the blocks it is given, and nothing decides where a highlight is drawn:
//! [`Match`] ranges go out, the engine side draws them.

use crate::search::{Block, Match, Options, Pos, find_all};

/// The highest match count Firefox's find bar will report, and the number the "More than" wording uses.
/// Firefox `accessibility.typeaheadfind.matchesCountLimit`, default 1000 (`modules/libpref/init/all.js`:491),
/// read by `Finder.sys.mjs`:187-194 and passed to the iterator as its limit (`:646`).
pub const MATCH_LIMIT: usize = 1000;

/// A step that ran off the end of the page and continued at the other one, which is what the findbar puts on
/// screen instead of saying nothing (`findbar.js`:1077-1083).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrapped {
    /// Next ran past the last match and went on from the top of the page.
    ToTop,
    /// Previous ran past the first match and went on from the bottom of the page.
    ToBottom,
}

/// Which browser's counter wording to produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterStyle {
    /// Firefox's findbar, from `findbar.ftl`.
    Firefox,
    /// Chromium's find bubble, `*ordinal*/*total*`.
    Chromium,
}

/// What the bar knows about one search: which match is selected out of how many, and whether the last step
/// wrapped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// Which search this is the answer of, from [`Finder::epoch`]. It rises with every [`Finder::search`] and
    /// [`Finder::refresh`], so the bar can tell a state of its own current find from one a search it has run
    /// since then left behind -- see [`Finder::is_current`].
    pub epoch: u64,
    /// Index into the match list, so `None` with `total > 0` means nothing is selected yet. The counter shows
    /// this one-based, as both browsers do.
    pub current: Option<usize>,
    /// Matches found, which is `MATCH_LIMIT` when the count was stopped ([`State::truncated`]).
    pub total: usize,
    /// The count stopped at [`MATCH_LIMIT`], so there may be more matches than `total`.
    pub truncated: bool,
    /// Set by the step that wrapped, cleared by the next step.
    pub wrapped: Option<Wrapped>,
}

/// The `findbar-not-found` string (`toolkit/locales/en-US/toolkit/main-window/findbar.ftl`:38 @33abb90).
const NOT_FOUND: &str = "Phrase not found";
/// `findbar-wrapped-to-top` (`findbar.ftl`:40).
const WRAPPED_TO_TOP: &str = "Reached end of page, continued from top";
/// `findbar-wrapped-to-bottom` (`findbar.ftl`:41).
const WRAPPED_TO_BOTTOM: &str = "Reached top of page, continued from bottom";

/// Find in page state: the matches of one query and the current one among them.
///
/// The finder keeps the query and options it was last given so [`Finder::refresh`] can re-run the same search
/// when the page changes underneath the bar.
#[derive(Clone, Debug, Default)]
pub struct Finder {
    matches: Vec<Match>,
    query: String,
    options: Options,
    current: Option<usize>,
    truncated: bool,
    wrapped: Option<Wrapped>,
    /// Counted up by [`Finder::search`] and [`Finder::refresh`], and stamped on the [`State`] each returns.
    /// A counter the finder owns, not a clock: nothing here reads the time.
    epoch: u64,
}

impl Finder {
    /// Nothing found, nothing selected.
    pub fn new() -> Finder {
        Finder::default()
    }

    /// A new search. The current match is the first one at or after `from` (a block index and a position in it;
    /// `None` = top of the page); if there is none after `from` it is the first match and `wrapped` is
    /// `ToTop`. Empty `query` clears everything.
    ///
    /// `from` is how incremental typing is kept from jumping: pass the start of the match that is current, and
    /// a query that grows one letter while that match still starts where it did stays put (rule 8). Firefox does
    /// the same thing from the other side -- the engine searches from the existing selection
    /// (`Finder.sys.mjs`:211-216, `fastFind` always uses `FIND_INITIAL`) -- but it does not restart the count,
    /// so a retype can move the selection; here the caller says where it was.
    ///
    /// Every call, the clearing blank one included, stamps its answer with a new epoch ([`Finder::epoch`]).
    pub fn search(&mut self, blocks: &[Block], query: &str, options: Options, from: Option<(usize, Pos)>) -> State {
        self.epoch += 1;
        self.query = query.to_string();
        self.options = options;
        if query.trim().is_empty() {
            self.clear();
            return self.state();
        }
        let found = find_all(blocks, query, options, MATCH_LIMIT);
        self.matches = found.matches;
        self.truncated = found.truncated;
        self.wrapped = None;
        self.current = self.pick_from(from);
        self.state()
    }

    /// One match further down the page; past the last one, from the top, reporting it.
    // The name is the find bar's *Find Next*, not an iterator step: a `Finder` also moves backwards,
    // wraps at both ends and carries the counter, so `Iterator` would be the wrong contract.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> State {
        self.step(true)
    }

    /// One match further up the page; before the first one, from the bottom, reporting it.
    pub fn previous(&mut self) -> State {
        self.step(false)
    }

    /// The current state, without changing it.
    pub fn state(&self) -> State {
        State {
            epoch: self.epoch,
            current: self.current,
            total: self.matches.len(),
            truncated: self.truncated,
            wrapped: self.wrapped,
        }
    }

    /// The epoch of the last search: stamp a request to the page with it, and drop the answer if it has moved
    /// on by the time the answer lands ([`Finder::is_current`]). `next` and `previous` never move it; only
    /// [`Finder::search`] and [`Finder::refresh`] do, and each of them by one.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Whether `state` is the answer of the search the finder is on now, which is the question the bar asks
    /// before it paints. A state from an earlier epoch came from before a later `search` or `refresh` -- the
    /// query changed, or the page changed underneath the bar -- so its match ranges point at text the finder no
    /// longer holds and applying it would highlight where nothing matches.
    pub fn is_current(&self, state: &State) -> bool {
        state.epoch == self.epoch
    }

    /// The range to select and scroll to, or `None` when nothing is current.
    pub fn current_match(&self) -> Option<Match> {
        self.matches.get(self.current?).copied()
    }

    /// Every match, for "highlight all" (`findbar.js`'s Highlight All checkbox, `findbar.ftl`:15-21).
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// The page changed under an open find bar: search again and keep the current match as close to where it
    /// was as possible.
    ///
    /// The new current match is the first one starting at or after the old current match's `(block, start)`, and
    /// if none does, the last match; with no matches left at all nothing is current. `wrapped` is cleared: this
    /// is not a step. Firefox has no equivalent -- it re-runs the search and lets the engine's selection fall
    /// where it falls (`Finder.sys.mjs`:254-263, `findAgain` searches on from the current selection) -- so rule
    /// 9 is ours, see PORTING.md.
    ///
    /// Every call stamps its answer with a new epoch, blank query included, so [`Finder::is_current`] rejects
    /// what the search or refresh before it returned.
    pub fn refresh(&mut self, blocks: &[Block]) -> State {
        self.epoch += 1;
        let from = self.current_match().map(|m| (m.block, m.start));
        if self.query.trim().is_empty() {
            self.clear();
            return self.state();
        }
        let found = find_all(blocks, &self.query, self.options, MATCH_LIMIT);
        self.matches = found.matches;
        self.truncated = found.truncated;
        self.wrapped = None;
        self.current = match self.matches.len() {
            0 => None,
            n => Some(self.first_at_or_after(from).unwrap_or(n - 1)),
        };
        self.state()
    }

    /// The counter for the current state, in `style`'s wording. See [`counter_text`].
    pub fn counter_text(&self, style: CounterStyle) -> String {
        counter_text(&self.state(), self.query.trim().is_empty(), style)
    }

    /// Forget everything: an empty query means the bar holds no search (rule 5).
    fn clear(&mut self) {
        self.matches = Vec::new();
        self.truncated = false;
        self.wrapped = None;
        self.current = None;
    }

    /// The first match at or after `from`, or `None` when the page runs out before one does.
    fn first_at_or_after(&self, from: Option<(usize, Pos)>) -> Option<usize> {
        let (block, pos) = from?;
        self.matches.iter().position(|m| (m.block, m.start) >= (block, pos))
    }

    /// `search`'s rule, used by both browsers' "start from here": the first match at or after `from`, else the
    /// first match with the wrap reported. `None` when there is nothing to point at.
    fn pick_from(&mut self, from: Option<(usize, Pos)>) -> Option<usize> {
        if self.matches.is_empty() {
            return None;
        }
        if let Some(i) = self.first_at_or_after(from) {
            return Some(i);
        }
        // Only a search that started partway down the page can run off the bottom and come back to the top;
        // a fresh one picks the first match without having wrapped anywhere.
        self.wrapped = from.is_some().then_some(Wrapped::ToTop);
        Some(0)
    }

    /// Move the current match one way or the other, wrapping at the ends.
    ///
    /// With nothing found, a step changes nothing at all -- not even the wrap flag (rule 7; Firefox leaves the
    /// bar reporting *Phrase not found* and disables the buttons, `findbar.js`:1084-1090, :1116). With one
    /// match, the step stays on it and still reports the wrap, which is what the engine does: it answers
    /// `FIND_WRAPPED` because it searched the whole document again, not because it moved
    /// (`Finder.sys.mjs`:278-279 plays the wrap sound, and `findbar.js`:1080-1082 picks the message by
    /// direction alone).
    fn step(&mut self, forward: bool) -> State {
        if self.matches.is_empty() {
            return self.state();
        }
        let last = self.matches.len() - 1;
        let (at, wrapped) = match self.current {
            // Nothing selected yet: a step forward starts at the top of the page, back at the bottom, and
            // neither has run off an end.
            None => (if forward { 0 } else { last }, None),
            Some(i) if forward => {
                if i < last {
                    (i + 1, None)
                } else {
                    (0, Some(Wrapped::ToTop))
                }
            }
            Some(i) => {
                if i > 0 {
                    (i - 1, None)
                } else {
                    (last, Some(Wrapped::ToBottom))
                }
            }
        };
        self.current = Some(at);
        self.wrapped = wrapped;
        self.state()
    }
}

/// What the bar shows for `state`, in `style`'s wording, or the wrap message in Firefox's case.
///
/// Firefox (`findbar.ftl` @33abb90, the strings copied there):
///
/// - empty query: nothing at all -- the counter is hidden (`findbar.js`:1325-1328).
/// - `total` 0 with a query: *Phrase not found* (`:1089`, `findbar.ftl`:38).
/// - truncated: *More than 1000 matches* (`findbar.ftl`:69-74, with `limit` from the pref; the `total == limit`
///   case is what sets it, `Finder.sys.mjs`:598-600).
/// - otherwise *3 of 12 matches*, and *1 of 1 match* when there is one match: the plural is chosen by the
///   `total`, not by the current index (`findbar.ftl`:60-65). The index is shown one-based, as Firefox counts
///   it (`Finder.sys.mjs`:674-691, `++result.current` over the matches up to the selected one).
/// - a step that wrapped adds its message after the counter, separated by one space. The brief said "instead
///   of", but the findbar has two elements for this and shows both at once: the message goes in
///   `find-status` (`findbar.js`:59, set at :1105-1106) and the counter stays in `found-matches` (:57, set at
///   :1338-1339), and only *Phrase not found* hides the counter (:1088). `find-status` follows `found-matches`
///   in the markup, so that is the order used here. See PORTING.md.
///
/// Chromium (`find_bar_view.cc`:131-144, `IDS_FIND_IN_PAGE_COUNT` with `active_match_ordinal` and
/// `number_of_matches`): *3/12*, and *0/0* for an empty query or no matches -- the ordinal is
/// `active_match_index_ + 1`, so nothing selected reads 0 (`text_finder.cc`:427, `:793`). The count limit is
/// not shown: Chromium has no limit on the total it reports, only throttling while it paints
/// (`text_finder.cc`:1061-1065).
pub fn counter_text(state: &State, query_empty: bool, style: CounterStyle) -> String {
    match style {
        CounterStyle::Firefox => firefox_counter(state, query_empty),
        CounterStyle::Chromium => chromium_counter(state, query_empty),
    }
}

/// Firefox's wording, with the wrap message after the counter when the last step wrapped.
fn firefox_counter(state: &State, query_empty: bool) -> String {
    if query_empty {
        return String::new();
    }
    let counter = if state.total == 0 {
        NOT_FOUND.to_string()
    } else if state.truncated {
        format!("More than {} {}", MATCH_LIMIT, matches_word(MATCH_LIMIT))
    } else {
        // The current index is 0-based here and 1-based on screen.
        let current = state.current.map_or(0, |i| i + 1);
        format!("{} of {} {}", current, state.total, matches_word(state.total))
    };
    match state.wrapped {
        Some(Wrapped::ToTop) => format!("{counter} {WRAPPED_TO_TOP}"),
        Some(Wrapped::ToBottom) => format!("{counter} {WRAPPED_TO_BOTTOM}"),
        None => counter,
    }
}

/// Chromium's wording: `ordinal/total`, `0/0` when there is nothing to show.
fn chromium_counter(state: &State, query_empty: bool) -> String {
    if query_empty || state.total == 0 {
        return "0/0".to_string();
    }
    format!("{}/{}", state.current.map_or(0, |i| i + 1), state.total)
}

/// English's one/other for `n`, the way `findbar.ftl` picks `[one]` against `*[other]`.
fn matches_word(n: usize) -> &'static str {
    if n == 1 { "match" } else { "matches" }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_OPTIONS: Options = Options { match_case: false, whole_word: false, match_diacritics: false };

    fn block(runs: &[&str]) -> Block {
        Block {
            runs: runs
                .iter()
                .enumerate()
                .map(|(i, text)| crate::search::Run { node: i as u64, text: (*text).to_string() })
                .collect(),
        }
    }

    fn at(offset: usize) -> Option<(usize, Pos)> {
        Some((0, Pos { run: 0, offset }))
    }

    /// A finder over "cat cat cat": matches at 0..3, 4..7, 8..11.
    fn three() -> Finder {
        let mut f = Finder::new();
        f.search(&[block(&["cat cat cat"])], "cat", NO_OPTIONS, None);
        f
    }

    /// Next and Previous walk the list and wrap at both ends, reporting the wrap; a step with nothing found is
    /// a no-op, not even the wrap flag (rule 7).
    #[test]
    fn stepping_wraps_at_both_ends_and_reports_it() {
        let mut f = three();
        assert_eq!(f.state().current, Some(0));
        assert_eq!(f.next().current, Some(1));
        assert_eq!(f.state().wrapped, None);
        assert_eq!(f.next().current, Some(2));
        // Past the last match: back to the first, and the step says so; the next plain step clears it.
        let wrapped = f.next();
        assert_eq!((wrapped.current, wrapped.wrapped), (Some(0), Some(Wrapped::ToTop)));
        assert_eq!(f.next().wrapped, None);
        assert_eq!(f.state().current, Some(1));

        let mut f = three();
        let wrapped = f.previous();
        assert_eq!((wrapped.current, wrapped.wrapped), (Some(2), Some(Wrapped::ToBottom)));
        assert_eq!(f.previous().current, Some(1));
        assert_eq!(f.state().wrapped, None);

        // One match: the step stays on it and still reports the wrap, because the engine searched the whole
        // document again rather than moving (`Finder.sys.mjs`:278-279).
        let mut f = Finder::new();
        f.search(&[block(&["cat dog"])], "cat", NO_OPTIONS, None);
        let state = f.next();
        assert_eq!((state.current, state.total, state.wrapped), (Some(0), 1, Some(Wrapped::ToTop)));
        assert_eq!(f.current_match().map(|m| m.end.offset), Some(3));
        assert_eq!(f.counter_text(CounterStyle::Firefox), "1 of 1 match Reached end of page, continued from top");
        assert_eq!(f.previous().wrapped, Some(Wrapped::ToBottom));

        // Nothing found: the bar keeps reporting *Phrase not found* and the buttons stay disabled.
        let mut f = Finder::new();
        f.search(&[block(&["cat"])], "dog", NO_OPTIONS, None);
        let before = f.state();
        assert_eq!(before, State { epoch: 1, current: None, total: 0, truncated: false, wrapped: None });
        assert_eq!(f.next(), before);
        assert_eq!(f.previous(), before);
        assert!(f.matches().is_empty());
        assert_eq!(f.counter_text(CounterStyle::Firefox), NOT_FOUND);
        assert_eq!(f.counter_text(CounterStyle::Chromium), "0/0");
    }

    /// Rule 8: the caller passes the start of the current match as `from`, so a query that grows one letter
    /// while that match still starts where it did stays put. Rule 9: a refresh keeps the nearest match.
    #[test]
    fn search_from_and_refresh_keep_the_current_match() {
        let blocks = [block(&["catalog cat"])];
        let mut f = Finder::new();
        // "ca" from offset 5: matches at 0..2 and 8..10, so the second is current.
        f.search(&blocks, "ca", NO_OPTIONS, at(5));
        assert_eq!(f.current_match().map(|m| m.start), Some(Pos { run: 0, offset: 8 }));
        // Typing `t` gives "cat": from the current match's start, 8, the same match stays current.
        let from = f.current_match().map(|m| (m.block, m.start));
        f.search(&blocks, "cat", NO_OPTIONS, from);
        assert_eq!(f.state().current, Some(1));
        assert_eq!(f.current_match().map(|m| m.start), Some(Pos { run: 0, offset: 8 }));
        assert_eq!(f.state().wrapped, None);
        // One more letter and the match is gone: nothing is current.
        let from = f.current_match().map(|m| (m.block, m.start));
        f.search(&blocks, "catx", NO_OPTIONS, from);
        assert_eq!(f.state().current, None);

        // A search that starts partway down and runs off the bottom comes back to the first, reporting it.
        let mut f = Finder::new();
        f.search(&[block(&["cat cat cat"])], "cat", NO_OPTIONS, at(11));
        assert_eq!(f.state().current, Some(0));
        assert_eq!(f.state().wrapped, Some(Wrapped::ToTop));
        // A `from` in a block past the last one is the same case.
        f.search(&[block(&["cat"])], "cat", NO_OPTIONS, Some((7, Pos { run: 0, offset: 0 })));
        assert_eq!((f.state().current, f.state().wrapped), (Some(0), Some(Wrapped::ToTop)));

        // Rule 9: the text before the current match is reflowed away, so the nearest one takes its place.
        let mut f = three();
        f.next();
        assert_eq!(f.current_match().map(|m| m.start), Some(Pos { run: 0, offset: 4 }));
        f.refresh(&[block(&["xxx cat cat"])]);
        assert_eq!((f.state().current, f.state().total), (Some(0), 2));
        assert_eq!(f.current_match().map(|m| m.start), Some(Pos { run: 0, offset: 4 }));
        // Now the match at 4 goes too, and then nothing starts at or after it: the last match is the fallback.
        f.refresh(&[block(&["xxxxxxx cat"])]);
        assert_eq!(f.current_match().map(|m| m.start), Some(Pos { run: 0, offset: 8 }));
        assert_eq!(f.state().wrapped, None);
        f.refresh(&[block(&["cat xxxxxxx"])]);
        assert_eq!((f.state().current, f.state().total), (Some(0), 1));
        // And the query gone from the page clears the search altogether.
        let refreshed = f.refresh(&[block(&["dogs dogs dogs"])]);
        assert_eq!((refreshed.current, refreshed.total, refreshed.wrapped), (None, 0, None));
        assert_eq!(f.counter_text(CounterStyle::Firefox), NOT_FOUND);
    }

    /// Both browsers' wording, and the pref's match limit.
    #[test]
    fn counter_text_words_and_the_match_limit() {
        let state = |current: Option<usize>, total: usize, truncated: bool, wrapped: Option<Wrapped>| {
            State { epoch: 0, current, total, truncated, wrapped }
        };
        let firefox = |s: State, empty: bool| counter_text(&s, empty, CounterStyle::Firefox);

        assert_eq!(firefox(state(Some(2), 12, false, None), false), "3 of 12 matches");
        assert_eq!(firefox(state(Some(0), 5, false, None), false), "1 of 5 matches");
        // The plural is chosen by the `total`, not by the current index (`findbar.ftl`:60-65).
        assert_eq!(firefox(state(Some(0), 1, false, None), false), "1 of 1 match");
        assert_eq!(firefox(state(Some(999), MATCH_LIMIT, true, None), false), "More than 1000 matches");
        assert_eq!(firefox(state(None, 0, false, None), false), "Phrase not found");
        // An empty query hides the counter; the wrap message comes *with* the counter, not instead of it.
        assert_eq!(firefox(state(Some(0), 5, false, None), true), "");
        assert_eq!(
            firefox(state(Some(0), 5, false, Some(Wrapped::ToTop)), false),
            "1 of 5 matches Reached end of page, continued from top"
        );
        assert_eq!(
            firefox(state(Some(4), 5, false, Some(Wrapped::ToBottom)), false),
            "5 of 5 matches Reached top of page, continued from bottom"
        );

        // Chromium: `ordinal/total`, the limit never shown, no wrap message, ordinal 0 when nothing is selected.
        assert_eq!(counter_text(&state(Some(2), 12, false, None), false, CounterStyle::Chromium), "3/12");
        assert_eq!(counter_text(&state(Some(999), MATCH_LIMIT, true, None), false, CounterStyle::Chromium), "1000/1000");
        assert_eq!(counter_text(&state(None, 5, false, None), false, CounterStyle::Chromium), "0/5");
        assert_eq!(counter_text(&state(None, 0, false, None), true, CounterStyle::Chromium), "0/0");
        // The stamp is for the caller, not for the bar's wording.
        let plain = state(Some(2), 12, false, None);
        let stamped = State { epoch: 9_999, current: Some(2), total: 12, truncated: false, wrapped: None };
        assert_eq!(counter_text(&plain, false, CounterStyle::Firefox), counter_text(&stamped, false, CounterStyle::Firefox));

        // The real limit, from the pref: 1001 matches on the page, 1000 in the list, and navigation stays inside it.
        let text = format!("{}cat", "cat ".repeat(MATCH_LIMIT));
        let mut f = Finder::new();
        let found = f.search(&[block(&[text.as_str()])], "cat", NO_OPTIONS, None);
        assert!(found.truncated);
        assert_eq!(found.total, MATCH_LIMIT);
        assert_eq!(f.matches().len(), MATCH_LIMIT);
        assert_eq!(f.counter_text(CounterStyle::Firefox), "More than 1000 matches");
        for _ in 0..MATCH_LIMIT - 1 {
            f.next();
        }
        assert_eq!(f.state().current, Some(MATCH_LIMIT - 1));
        assert_eq!(f.state().wrapped, None);
        assert_eq!(f.next().wrapped, Some(Wrapped::ToTop));
    }

    /// Every search stamps its answer with a higher epoch than the one before it, and only a search does: a step
    /// moves inside the list a search produced, so it keeps that search's epoch. A state from an old epoch is
    /// stale and must not be painted.
    #[test]
    fn epoch_stamps_answers_and_rejects_stale_ones() {
        let blocks = [block(&["cat cat cat"])];
        let mut f = Finder::new();
        assert_eq!(f.epoch(), 0, "a finder that has never searched");
        let first = f.search(&blocks, "cat", NO_OPTIONS, None);
        assert_eq!(first.epoch, 1);
        assert_eq!(f.state().epoch, first.epoch);
        // Steps are not searches.
        assert_eq!(f.next().epoch, first.epoch);
        assert_eq!(f.previous().epoch, first.epoch);
        // The same query over the same page is still a search, and the epoch rises even though nothing changed.
        let again = f.search(&blocks, "cat", NO_OPTIONS, None);
        assert_eq!(again.epoch, first.epoch + 1);
        let refreshed = f.refresh(&blocks);
        assert_eq!(refreshed.epoch, again.epoch + 1);
        assert!(f.is_current(&refreshed));
        // A blank query clears the search, and that answer is stamped too.
        let cleared = f.search(&blocks, "  ", NO_OPTIONS, None);
        assert_eq!(cleared.epoch, refreshed.epoch + 1);
        assert_eq!((cleared.total, cleared.current), (0, None));
        assert!(f.matches().is_empty());
        assert_eq!(f.counter_text(CounterStyle::Firefox), "");

        // The consumer's question, asked of the finder: is this answer about the find the bar is on now?
        let mut f = three();
        let held = f.state();
        assert!(f.is_current(&held), "the answer of the search that is still current");
        let after_refresh = f.refresh(&[block(&["cat dog cat"])]);
        assert!(!f.is_current(&held), "a state from before the refresh");
        assert!(f.is_current(&after_refresh));
        let before_search = f.state();
        let after_search = f.search(&[block(&["cat cat"])], "cat", NO_OPTIONS, None);
        assert!(!f.is_current(&before_search));
        assert!(f.is_current(&after_search));
        // A step reports the current search's state, so it is never stale by itself.
        let next = f.next();
        assert!(f.is_current(&next));
    }
}

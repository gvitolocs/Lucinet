/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Which of the page's text a query matches, and where those matches sit.
//!
//! The page arrives as blocks of runs ([`Block`] of [`Run`]), which is what the engine side will hand us once
//! Servo has a text API: a run is one text node, a block is one block-level box. That is the whole contract,
//! and it is the shape [`find_all`] needs, because a match may continue from one run to the next (`foo<b>bar</b>`
//! holds `foobar`) but never from one block to the next. Firefox gets the same rule out of the tree walk: the
//! search stops at a forced break between blocks (`nsFind.cpp`:906-914) and keeps going across inline elements
//! (:540-548, "for abc should match a\<b\>b\</b\>c"). Chromium builds one flat string per block and stops at the
//! block boundary (`find_buffer.cc`:548-550) -- same rule, different machinery.
//!
//! Offsets are UTF-16 code units (`Pos`), because that is what a DOM Range offset counts, and a match has to be
//! handed back as a range the engine can draw. Characters outside the BMP (`😀`) are two units, which is how
//! Firefox reads them too (`DecodeChar`, `nsFind.cpp`:550-564).
//!
//! A match is found by walking the block's characters, not by building an index: a page is searched once per
//! keystroke, and the walk is the algorithm both browsers use.

use crate::fold;

/// One piece of text inside a block-level element (a text node). `node` is the caller's id for it (opaque here;
/// 64 bits, because that is what the engine numbers its text nodes with).
#[derive(Clone, PartialEq, Eq)]
pub struct Run {
    pub node: u64,
    pub text: String,
}

/// The page's text must not reach a log by accident (a `{:?}` of the news that carries it, of a block, of a test's failed
/// assertion on a real page): `Debug` says the node and how many bytes the text is, and nothing else.
impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Run {{ node: {}, bytes: {} }}", self.node, self.text.len())
    }
}

/// The runs of one block (paragraph, list item, table cell...) in document order. A match may continue across
/// runs of one block (`foo<b>bar</b>` matches `foobar`) but never across blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub runs: Vec<Run>,
}

/// A position: run index in the block and an offset in UTF-16 code units inside that run's text (what DOM Range
/// offsets use). Ordering is document order: runs first, then the offset in the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub run: usize,
    pub offset: usize,
}

/// One found occurrence of the query. `end` is exclusive: `[start, end)` is the range to highlight, and it
/// covers everything between the two characters that matched, including a whitespace run and any character
/// the folding skipped over (`nsFind.cpp`:1161-1177 builds the range from the anchor to the last character
/// compared).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub block: usize,
    pub start: Pos,
    pub end: Pos,
}

/// How literal the comparison is. All three are off by default, which is what Firefox's find bar starts with:
/// `findbar.entireword` false and `findbar.matchdiacritics` 0 (`modules/libpref/init/all.js`:493, :499) and case
/// sensitivity 0 = never (`all.js`:476, `accessibility.typeaheadfind.casesensitive`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Options {
    pub match_case: bool,
    pub whole_word: bool,
    pub match_diacritics: bool,
}

/// Every match, in document order, at most `limit`. `truncated` is true when the count stopped at `limit`, so
/// more may exist -- see [`find_all`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub matches: Vec<Match>,
    pub truncated: bool,
}

/// What one token of the page asks for: one folded character, or a run of whitespace of that many characters.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Ch(char),
    Ws(usize),
}

/// One character of a block's text as the matcher sees it, with the UTF-16 range it stands for.
///
/// Two consecutive whitespace characters are one `Ws` token because one space in the query matches a run of
/// them (`nsFind.cpp`:1031-1032, :1196-1204), and the run is the unit the highlight covers.
#[derive(Clone, Copy, Debug)]
struct Tok {
    kind: Kind,
    /// Whether this token continues a word, for the whole-word test. A whitespace run does not.
    word: bool,
    start: Pos,
    end: Pos,
}

/// One character of the query, whitespace runs collapsed the same way, with how many spaces they ask for.
#[derive(Clone, Copy, Debug)]
enum Qtok {
    Ch(char),
    Ws(usize),
}

/// Every match, in document order, at most `limit`. `truncated` is true when more existed.
///
/// Matching per block: case and diacritics folded by [`crate::fold`], whitespace runs collapsed against one
/// space in the query, and each match starting where the previous one ended, so `aa` in `aaaa` gives two
/// matches and never two overlapping ones (`FinderIterator.sys.mjs`:759-761 restarts at the end of the range it
/// just yielded; Chromium restarts the search at the end of the match, `text_finder.cc`:469-472).
///
/// `limit` is a stop, not a filter: as soon as `limit` matches are in hand the scan ends and `truncated` is set,
/// whether or not the page holds more. That is Firefox's counting exactly -- it stops at the limit and reports
/// `total == limit` as "more than" (`Finder.sys.mjs`:598-600), which is why the counter says *More than 1000
/// matches* for a page with precisely 1000. `limit` of 0 finds nothing and is not truncated: with
/// `matchesCountLimit` 0 Firefox does not count at all (`Finder.sys.mjs`:617-622).
pub fn find_all(blocks: &[Block], query: &str, options: Options, limit: usize) -> Found {
    let mut matches: Vec<Match> = Vec::new();
    // A query of nothing, or of nothing but whitespace, is an empty find bar: clear rather than search (spec
    // rule 5; Firefox would match the whitespace run, `nsFind.cpp`:1031 -- see PORTING.md).
    if query.trim().is_empty() || limit == 0 {
        return Found { matches, truncated: false };
    }
    let Some(q) = query_tokens(query, options) else {
        return Found { matches, truncated: false };
    };

    for (block, toks) in blocks.iter().enumerate().map(|(b, blk)| (b, view(blk, options))) {
        let mut at = 0;
        while at < toks.len() {
            match match_from(&toks, &q, at, options.whole_word) {
                // The next attempt starts where this match ended, so matches never overlap.
                Some((next, start, end)) => {
                    matches.push(Match { block, start, end });
                    if matches.len() >= limit {
                        return Found { matches, truncated: true };
                    }
                    at = next;
                }
                None => at += 1,
            }
        }
    }
    Found { matches, truncated: false }
}

/// The block's text as the matcher reads it: folded, invisible characters gone, whitespace runs collapsed.
///
/// Dropped, in Firefox's order: the soft hyphen always (`nsFind.cpp`:1003-1006) and combining diacritical marks
/// when the accents are not matched (:998-1001). Both leave the run they were in but take no token, so a match
/// spanning them still highlights them, which is what the range from anchor to last character does in Firefox.
fn view(block: &Block, options: Options) -> Vec<Tok> {
    let mut toks: Vec<Tok> = Vec::new();
    // The whitespace run being collected, if any: where it started, where it has reached, how many characters.
    let mut ws: Option<(Pos, Pos, usize)> = None;

    for (run, node) in block.runs.iter().enumerate() {
        let mut offset = 0;
        for c in node.text.chars() {
            let start = Pos { run, offset };
            offset += u16_units(c);
            let end = Pos { run, offset };
            if c == fold::SOFT_HYPHEN || (!options.match_diacritics && fold::is_combining_diacritic(c)) {
                continue;
            }
            if is_space(c) {
                ws = match ws {
                    // Still the same run of whitespace: extend it, its start stays where it was.
                    Some((from, _, count)) => Some((from, end, count + 1)),
                    None => Some((start, end, 1)),
                };
                continue;
            }
            if let Some((from, to, count)) = ws.take() {
                toks.push(Tok { kind: Kind::Ws(count), word: false, start: from, end: to });
            }
            toks.push(Tok {
                kind: Kind::Ch(fold::normalize(c, options)),
                word: is_word_char(c),
                start,
                end,
            });
        }
    }
    if let Some((from, to, count)) = ws.take() {
        toks.push(Tok { kind: Kind::Ws(count), word: false, start: from, end: to });
    }
    toks
}

/// The query as tokens, or `None` when nothing is left of it after the folding (a query of one combining mark,
/// with the marks dropped, is no query at all -- Firefox early-exits on the empty pattern, `nsFind.cpp`:811-815).
fn query_tokens(query: &str, options: Options) -> Option<Vec<Qtok>> {
    let mut q: Vec<Qtok> = Vec::new();
    for c in query.chars() {
        if c == fold::SOFT_HYPHEN || (!options.match_diacritics && fold::is_combining_diacritic(c)) {
            continue;
        }
        if is_space(c) {
            // Consecutive spaces in the query ask for that many whitespace characters, and the last one takes
            // whatever is left of the page's run (`nsFind.cpp`:1199-1204 advances over a space when the next
            // query character is a space too).
            match q.last_mut() {
                Some(Qtok::Ws(count)) => *count += 1,
                _ => q.push(Qtok::Ws(1)),
            }
            continue;
        }
        q.push(Qtok::Ch(fold::normalize(c, options)));
    }
    if q.is_empty() { None } else { Some(q) }
}

/// Whether the query matches at token `at`: the token index one past the match and the UTF-16 span of what it
/// used, or `None`.
///
/// With `whole_word`, the characters on both sides of the match must not be word characters, and the edge of a
/// block counts as one (`nsFind.cpp`:1071-1076 for the start, :1147-1152 for the end; a `0` from `PeekNextChar`
/// means the block ran out, and the match is kept).
fn match_from(toks: &[Tok], q: &[Qtok], at: usize, whole_word: bool) -> Option<(usize, Pos, Pos)> {
    if whole_word && !boundary_before(toks, at) {
        return None;
    }
    let mut i = at;
    for qt in q {
        let tok = toks.get(i)?;
        match (qt, tok.kind) {
            (Qtok::Ch(c), Kind::Ch(t)) if t == *c => {}
            (Qtok::Ws(count), Kind::Ws(have)) if have >= *count => {}
            _ => return None,
        }
        i += 1;
    }
    if whole_word && !boundary_after(toks, i) {
        return None;
    }
    // `q` is never empty (see `query_tokens`), so `i` is at least `at` + 1 and both tokens exist.
    Some((i, toks.get(at)?.start, toks.get(i - 1)?.end))
}

/// A word boundary before token `at`: the token before it is not a word character, or there is none.
fn boundary_before(toks: &[Tok], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|j| toks.get(j));
    !before.is_some_and(|tok| tok.word)
}

/// A word boundary after the match: the token at `after` is not a word character, or the block ended.
fn boundary_after(toks: &[Tok], after: usize) -> bool {
    !toks.get(after).is_some_and(|tok| tok.word)
}

/// Whitespace as Firefox's matcher counts it: the four ASCII whitespace characters (`nsCRTGlue.h`:115-117, via
/// `nsCRT::IsAsciiSpace`, `nsCRT.h`:109-111) plus NBSP (`nsFind.cpp`:718-727). Vertical tab and form feed are
/// *not* in that set, and characters above U+FFFF are never whitespace (`nsFind.cpp`:725-727).
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\r' | '\n' | '\t' | '\u{a0}')
}

/// Whether `c` continues a word, for `whole_word`. Firefox asks its ICU word segmenter (`BreakInBetween`,
/// `nsFind.cpp`:634-642); UAX #29 puts no break between a letter and a letter, a letter and a digit, or either
/// and `_` (ExtendNumLet), which is what this says in one line. `char::is_alphanumeric` is Alphabetic + Nd +
/// Nl + No, so accented and non-Latin letters count as word characters too.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// UTF-16 code units `c` occupies: two above the BMP, one otherwise (`nsFind.cpp`:550-564 reads a surrogate
/// pair as one character whose offsets take two units).
fn u16_units(c: char) -> usize {
    usize::from(c as u32 > 0xFFFF) + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_OPTIONS: Options = Options { match_case: false, whole_word: false, match_diacritics: false };
    const CASE: Options = Options { match_case: true, whole_word: false, match_diacritics: false };
    const WORD: Options = Options { match_case: false, whole_word: true, match_diacritics: false };
    const DIA: Options = Options { match_case: false, whole_word: false, match_diacritics: true };

    /// One block, one run per string, `node` = the index in the list.
    fn block(runs: &[&str]) -> Block {
        Block {
            runs: runs
                .iter()
                .enumerate()
                .map(|(i, text)| Run { node: i as u64, text: (*text).to_string() })
                .collect(),
        }
    }

    /// One block per string.
    fn page(blocks: &[&[&str]]) -> Vec<Block> {
        blocks.iter().map(|runs| block(runs)).collect()
    }

    /// One block of one run, no limit.
    fn find(run: &str, query: &str) -> Found {
        find_all(&[block(&[run])], query, NO_OPTIONS, usize::MAX)
    }

    fn m(block: usize, start: usize, end: usize) -> Match {
        Match {
            block,
            start: Pos { run: 0, offset: start },
            end: Pos { run: 0, offset: end },
        }
    }

    /// The contract of the walk: matches in document order, never overlapping, and never across a block
    /// boundary — though a match does continue across the runs of one block (`foo<b>bar</b>` holds `foobar`).
    #[test]
    fn finds_plain_word_in_order_and_never_spans_a_block() {
        // "cat and cat": c0 a1 t2 sp3 a4 n5 d6 sp7 c8 a9 t10 -> 0..3 and 8..11.
        let found = find_all(&page(&[&["cat and cat"], &["another cat"]]), "cat", NO_OPTIONS, usize::MAX);
        assert_eq!(found.matches, vec![m(0, 0, 3), m(0, 8, 11), m(1, 8, 11)]);
        assert!(!found.truncated);

        // The next search starts after the end of the previous match: `aa` in `aaaa` gives 2, not 3
        // (spec rule 1; `FinderIterator.sys.mjs`:759-761).
        assert_eq!(find("aaaa", "aa").matches, vec![m(0, 0, 2), m(0, 2, 4)]);
        assert_eq!(find("aaaaa", "aaa").matches, vec![m(0, 0, 3)]);

        assert_eq!(
            find_all(&[block(&["foo", "bar"])], "foobar", NO_OPTIONS, usize::MAX).matches,
            vec![Match { block: 0, start: Pos { run: 0, offset: 0 }, end: Pos { run: 1, offset: 3 } }]
        );
        let blocks = page(&[&["foo"], &["bar"]]);
        assert!(find_all(&blocks, "foobar", NO_OPTIONS, usize::MAX).matches.is_empty());
        assert_eq!(find_all(&blocks, "bar", NO_OPTIONS, usize::MAX).matches, vec![m(1, 0, 3)]);

        // An empty or whitespace-only query is an empty find bar, not a search for whitespace (rule 5).
        for query in ["", " ", "\u{a0}", "\t\n"] {
            assert!(find("a cat sat", query).matches.is_empty(), "{query:?} found something");
        }
        // A query that is nothing but a combining mark disappears when the marks are folded away.
        assert!(find_all(&[block(&["e\u{301}"])], "\u{301}", NO_OPTIONS, usize::MAX).matches.is_empty());
    }

    #[test]
    fn options_case_whole_word_diacritics_and_limit() {
        // Case is folded by default, and respected when asked.
        assert_eq!(find("Cat CAT cat", "cat").matches, vec![m(0, 0, 3), m(0, 4, 7), m(0, 8, 11)]);
        assert_eq!(find_all(&[block(&["Cat CAT cat"])], "cat", CASE, usize::MAX).matches, vec![m(0, 8, 11)]);

        // Whole word: `cat` inside `category` starts at a boundary but does not end at one.
        assert_eq!(find_all(&[block(&["category cat"])], "cat", WORD, usize::MAX).matches, vec![m(0, 9, 12)]);
        // Punctuation neighbours are not word characters; `_` and digits are.
        assert_eq!(
            find_all(&[block(&["cat, cat. (cat)"])], "cat", WORD, usize::MAX).matches,
            vec![m(0, 0, 3), m(0, 5, 8), m(0, 11, 14)]
        );
        assert_eq!(find_all(&[block(&["cat_ cat1 1cat cat"])], "cat", WORD, usize::MAX).matches, vec![m(0, 15, 18)]);

        // Diacritics are ignored by default, in both directions, and matched when asked.
        assert_eq!(find("résumé", "resume").matches, vec![m(0, 0, 6)]);
        assert_eq!(find("resume", "résumé").matches, vec![m(0, 0, 6)]);
        assert!(find_all(&[block(&["résumé"])], "resume", DIA, usize::MAX).matches.is_empty());
        assert_eq!(find_all(&[block(&["résumé"])], "résumé", DIA, usize::MAX).matches, vec![m(0, 0, 6)]);
        // Folding is Unicode, not ASCII-only: `É` finds `é` with case off and diacritics on.
        assert_eq!(find_all(&[block(&["é"])], "É", DIA, usize::MAX).matches, vec![m(0, 0, 1)]);

        // The limit is a stop, not a filter: exactly `limit` matches is truncated too.
        let found = find_all(&[block(&["cat cat cat cat"])], "cat", NO_OPTIONS, 2);
        assert_eq!(found.matches, vec![m(0, 0, 3), m(0, 4, 7)]);
        assert!(found.truncated);
        assert!(find_all(&[block(&["cat cat"])], "cat", NO_OPTIONS, 2).truncated);
        assert!(!find_all(&[block(&["cat cat"])], "cat", NO_OPTIONS, 3).truncated);
        // A limit of 0 does not count, and is not reported as truncated.
        assert_eq!(find_all(&[block(&["cat"])], "cat", NO_OPTIONS, 0), Found { matches: vec![], truncated: false });
    }

    /// One space in the query matches a whole run of whitespace in the page (spec rule 4), and offsets are
    /// UTF-16 code units because that is what a DOM Range counts.
    #[test]
    fn offsets_are_utf16_units_and_whitespace_runs_match_one_space() {
        // "a   b": a0 sp1 sp2 sp3 b4 -> one match over the whole run, 0..5.
        assert_eq!(find("a   b", "a b").matches, vec![m(0, 0, 5)]);
        // NBSP, tab and newline are whitespace too.
        assert_eq!(find("a\u{a0}b", "a b").matches, vec![m(0, 0, 3)]);
        assert_eq!(find("a\t\nb", "a b").matches, vec![m(0, 0, 4)]);
        assert!(find("ab", "a b").matches.is_empty());
        // Two spaces in the query ask for two whitespace characters (`nsFind.cpp`:1199-1204).
        assert!(find("a b", "a  b").matches.is_empty());
        assert_eq!(find("a   b", "a  b").matches, vec![m(0, 0, 5)]);

        // "😀cat": the emoji is one character and two UTF-16 units, so `cat` starts at 2, not 4 or 1.
        assert_eq!(find("\u{1f600}cat", "cat").matches, vec![m(0, 2, 5)]);
        assert_eq!(find("a\u{1f600}", "\u{1f600}").matches, vec![m(0, 1, 3)]);
        // Offsets are per run, and a whitespace run may cross an inline element boundary.
        assert_eq!(
            find_all(&[block(&["\u{1f600}", "cat"])], "cat", NO_OPTIONS, usize::MAX).matches,
            vec![Match { block: 0, start: Pos { run: 1, offset: 0 }, end: Pos { run: 1, offset: 3 } }]
        );
        assert_eq!(
            find_all(&[block(&["a ", " b"])], "a b", NO_OPTIONS, usize::MAX).matches,
            vec![Match { block: 0, start: Pos { run: 0, offset: 0 }, end: Pos { run: 1, offset: 2 } }]
        );
    }

    /// A run is the page's text and a log line must never carry it: `Debug` says how long the text is and nothing else
    /// (the fork's `TextRun` does the same), and a node id wider than 32 bits is kept whole.
    #[test]
    fn a_run_debug_prints_no_text_and_the_node_id_is_64_bits() {
        let run = Run { node: u64::from(u32::MAX) + 7, text: "marker-secret-text".to_string() };
        assert_eq!(run.node, 4_294_967_302);
        let shown = format!("{run:?} {:?}", Block { runs: vec![run.clone()] });
        assert!(!shown.contains("marker-secret-text"), "page text reached a Debug line: {shown}");
        assert!(shown.contains("18"), "the byte length is there instead: {shown}");
    }
}

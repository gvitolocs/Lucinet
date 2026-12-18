//! `about:home`: the page a window opens on and a new tab shows, written here rather than fetched.
//!
//! It is the second document this engine serves itself, after `about:errors` (`errlog_glue.rs`), and it is answered
//! in the same place — `Delegate::load_web_resource`, where Servo asks the embedder before it dispatches on the
//! scheme. Nothing on it comes over the network: no stylesheet, no font, no picture, no script. The one address it
//! holds is the search form's `action`, which is asked only when the person submits it, and the tiles are links, so
//! the page a fresh profile opens on keeps the promise `lucinanet-ui`'s `no_unprompted_requests` tests make about the
//! first page of a session — no request the person did not cause.
//!
//! The module is named for the page and not for an engine, and it names no engine either: the address the box submits
//! to, the name its field submits under and the word the placeholder shows are all cut out of the engine template
//! `lucinanet-settings` ships ([`Bar::of`]). That crate is the one place an engine is named, and a host written here
//! would be a second copy of that choice — which is the thing `lucinanet-ui`'s `no_unprompted_requests` scan reads
//! these crates for. The engine asked is the settings' own default, the one a fresh profile searches with: this crate
//! reads nothing of the profile's `prefs.json` but the field `errlog_glue.rs` asks, so a person who chose another
//! engine is searched by the shipped one here while the bar obeys them.
//!
//! What it shows of the bookmarks is what the store already holds (`marks.rs`), newest first, and only the web among
//! them: `file:` and `ftp:` have no business on a page that is a set of links to click, and an address that is not a
//! URL at all is not a link. Everything the store wrote goes through [`escape`] on its way into the document, since a
//! bookmark's title is a web page's title and a page's title is not somebody else's markup.

use std::fmt::Write;

use lucinanet_omnibox::BookmarkEntry;
use lucinanet_settings::{Engine, Settings};
use url::Url;

/// The address, spelled once in the window's crate so that the bar, the tab strip and this page all answer to one
/// name (`lucinanet_ui::address::HOME_URL`).
pub const ABOUT_HOME: &str = lucinanet_ui::address::HOME_URL;

/// How many bookmarks the grid fills: 112 points wide with its margins, five to the 640-point row, five rows. The
/// panel and the manager are where a long list belongs; a start page is where the next page is chosen.
pub const TILES: usize = 25;

/// How many disc colours the sheet styles: `.d0` to `.d7`, one pair of rules apiece for the light theme and the dark
/// one. The hues are in the sheet; only their number is here, because this module's job is to pick one for a host and
/// keep that pick from run to run.
const TONES: usize = 8;

/// Is this address ours? A string comparison rather than a parse: the engine asks on every request a page makes, and
/// all but one of them are somebody else's.
pub fn is_home(url: &str) -> bool {
    url == ABOUT_HOME
}

/// The document: the search bar and the tiles, or the line that says there are no tiles.
///
/// `bookmarks` is in the store's own order, newest first; the first [`TILES`] web pages of it are drawn, and the rest
/// are the panel's business.
pub fn render(bookmarks: &[BookmarkEntry]) -> String {
    let settings = Settings::default();
    let bar = Bar::of(settings.default_engine());
    let tiles: Vec<Tile> = bookmarks.iter().filter_map(tile).take(TILES).collect();
    let mut out = String::with_capacity(HEAD.len() + TAIL.len() + tiles.len() * 128);
    out.push_str(HEAD);
    bar_into(&mut out, &bar);
    if tiles.is_empty() {
        out.push_str(HINT);
    } else {
        out.push_str(GRID);
        for tile in &tiles {
            tile_into(&mut out, tile);
        }
        out.push_str(TILES_CLOSE);
    }
    // which build is showing the page. Every build of the week says `0.1.0` (`LOG-ISSUES.md`,
    // "Installed build"), so the commit is the half of the answer that was missing, and it is the same stamp
    // the first line of the session log carries.
    build_into(&mut out);
    out.push_str(TAIL);
    out
}

/// The line at the page's foot, in the same muted style as the hint above it. Both halves are escaped: the
/// stamp is a build's own text, and a page is not the place to find out that it was wrong.
fn build_into(out: &mut String) {
    out.push_str("<p class=\"hint\">Lucinet ");
    escape(out, lucinanet_ui::session::VERSION);
    out.push_str(" — commit ");
    escape(out, lucinanet_ui::session::SOURCE_STAMP);
    out.push_str("</p>\n");
}

/// Where the typed words go in an engine's template, and the only reason this module has to know the shape of one.
/// The settings crate keeps a template honest about it: an engine whose template lacks this is dropped when the
/// profile's settings are read, and the one it ships holds it.
const PLACEHOLDER: &str = "{searchTerms}";

/// The box, as an engine template can be read: the address a submit goes to, the name the words go under, and the
/// word the engine calls itself. Owned, because the page is written once and the template it came out of is gone by
/// the time it is served.
struct Bar {
    action: String,
    /// The `<input>`'s `name`, which is what the engine reads the words under.
    field: String,
    name: String,
}

impl Bar {
    /// The box an engine gets: the address a submit goes to, the name the words go under, and the engine's own name
    /// for the placeholder line. The terms parameter is the one the placeholder stands in for, so the address is
    /// everything in front of that parameter's delimiter — which is what a plain GET form sends.
    fn of(engine: &Engine) -> Bar {
        let (head, _) = engine.template.split_once(PLACEHOLDER).unwrap_or((engine.template.as_str(), ""));
        let cut = head.rfind(['?', '&']).unwrap_or(head.len());
        let parameter = head[cut..].trim_start_matches(['?', '&']);
        Bar {
            action: head[..cut].to_owned(),
            field: parameter.split('=').next().unwrap_or(parameter).to_owned(),
            name: engine.name.clone(),
        }
    }
}

/// One box: the form, its field and its button. The address, the field name and the engine's name all arrive from a
/// template, and every one of them goes through [`escape`] like anything else this page did not write. The `…` is
/// written as it is: the document is UTF-8, and the response says so.
fn bar_into(out: &mut String, bar: &Bar) {
    out.push_str("<form class=\"search\" action=\"");
    escape(out, &bar.action);
    out.push_str("\" method=\"get\">\n<input type=\"search\" name=\"");
    escape(out, &bar.field);
    out.push_str("\" placeholder=\"Search with ");
    escape(out, &bar.name);
    out.push_str("…\" autofocus autocomplete=\"off\">\n<button type=\"submit\">Search</button>\n</form>\n");
}

/// One bookmark the grid can show. Owned, because the name and the letter come out of the parsed address and the
/// address is what the tile links to.
struct Tile {
    url: String,
    /// Under the disc: the bookmark's title, or its host when it has none.
    name: String,
    tone: usize,
    letter: char,
}

/// A bookmark as a tile. `None` for an address that is not a web page — a `file:`, an `ftp:`, a hand-edited store's
/// `javascript:`, a string that is not an address at all — which is not a link and is not drawn.
fn tile(entry: &BookmarkEntry) -> Option<Tile> {
    let url = match Url::parse(&entry.url) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => url,
        _ => return None,
    };
    let host = url.host_str().unwrap_or(url.as_str()).to_owned();
    let title = entry.title.trim();
    let name = if title.is_empty() { host.clone() } else { title.to_owned() };
    let letter = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().next().unwrap_or(c)).unwrap_or('?');
    Some(Tile { url: url.into_string(), name, tone: tone(&host), letter })
}

/// One tile: the link, the disc with its letter and the name below it.
fn tile_into(out: &mut String, tile: &Tile) {
    out.push_str("<a class=\"tile\" href=\"");
    escape(out, &tile.url);
    out.push_str("\"><span class=\"disc d");
    let _ = write!(out, "{}", tile.tone);
    out.push_str("\">");
    out.push(tile.letter);
    out.push_str("</span><span class=\"name\">");
    escape(out, &tile.name);
    out.push_str("</span></a>\n");
}

/// The disc's colour, out of the host and nothing else. FNV-1a: a few multiply-xors, no dependency, and hosts that
/// differ by a letter land apart. Case is folded because a store edited by hand can hold `Example.COM` and `example.com`.
fn tone(host: &str) -> usize {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in host.bytes().map(|byte| byte.to_ascii_lowercase()) {
        hash = (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    }
    (hash as usize) % TONES
}

/// Text and addresses from the store, safe to put in a page. The same five characters that end an attribute or open
/// a tag, and a control byte — which is a newline in the middle of a `title` — becomes a space.
fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
}

/// The head, the styles, and the body down to the wordmark. What comes after it is `bar_into`, because the box is
/// written from the settings and not from a string.
const HEAD: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Lucinet</title>
<style>
:root{color-scheme:light dark}
body{margin:0;padding:96px 24px 56px;background:#f7f7f8;color:#1c1c1e;text-align:center;font-family:"DejaVu Sans","Segoe UI",Roboto,"Helvetica Neue",sans-serif;font-size:15px;line-height:1.45}
.brand{margin:0 0 28px;font-size:30px;font-weight:600}
.search{display:flex;align-items:center;max-width:520px;margin:0 auto;background:#fff;border:1px solid #d3d3d8;border-radius:999px;padding:0 6px 0 20px}
.search input{flex:1;min-width:0;margin:0;padding:14px 0;border:0;background:transparent;color:inherit;font:inherit;font-size:16px}
.search:focus-within{border-color:#5c6ec8}
.search input:focus{outline:none}
.search button{margin:0;padding:11px 20px;border:0;border-radius:999px;background:#5c6ec8;color:#fff;font:inherit;font-size:15px;font-weight:600}
.search button:hover{background:#4b5db8}
.grid{max-width:640px;margin:56px auto 0}
.caption{margin:0 0 10px;font-size:12px;font-weight:600;letter-spacing:1.2px;text-transform:uppercase;color:#6e6e76}
.tile{display:inline-block;width:112px;margin:8px;text-decoration:none;color:inherit;vertical-align:top}
.disc{display:block;width:48px;height:48px;margin:0 auto 10px;border-radius:50%;font-size:19px;font-weight:700;line-height:48px;text-align:center;color:#1c1c1e}
.name{display:block;font-size:13px;color:#3b3b42;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.hint{max-width:440px;margin:56px auto 0;font-size:14px;color:#6e6e76}
.d0{background:hsl(4,60%,88%)}
.d1{background:hsl(30,62%,86%)}
.d2{background:hsl(50,70%,84%)}
.d3{background:hsl(140,45%,86%)}
.d4{background:hsl(180,45%,84%)}
.d5{background:hsl(215,60%,88%)}
.d6{background:hsl(265,50%,89%)}
.d7{background:hsl(320,55%,88%)}
@media (prefers-color-scheme:dark){
body{background:#16161b;color:#ececef}
.search{background:#232329;border-color:#3a3a42}
.search:focus-within{border-color:#7f8fe0}
.search button{background:#7f8fe0;color:#16161b}
.search button:hover{background:#95a3e8;color:#16161b}
.caption,.hint{color:#98989f}
.name{color:#c8c8cf}
.disc{color:#f2f2f4}
.d0{background:hsl(4,32%,34%)}
.d1{background:hsl(30,32%,32%)}
.d2{background:hsl(50,32%,28%)}
.d3{background:hsl(140,26%,28%)}
.d4{background:hsl(180,26%,28%)}
.d5{background:hsl(215,34%,36%)}
.d6{background:hsl(265,28%,36%)}
.d7{background:hsl(320,30%,34%)}
}
</style>
</head>
<body>
<h1 class="brand">Lucinet</h1>
"#;

const GRID: &str = "<main class=\"grid\"><h2 class=\"caption\">Bookmarked Sites</h2><div class=\"tiles\">\n";

const TILES_CLOSE: &str = "</div></main>\n";

const HINT: &str = "<p class=\"hint\">No bookmarks yet — click the star icon on any page to pin it here.</p>\n";

const TAIL: &str = "</body>\n</html>\n";

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(url: &str, title: &str) -> BookmarkEntry {
        BookmarkEntry { url: url.to_owned(), title: title.to_owned(), folder_path: "Other Bookmarks".to_owned() }
    }

    /// The whole of the page is in the one string: no script, no stylesheet, no picture and no font is fetched, and
    /// the only address it names is the one a press of its own button asks. Only web addresses reach it at all — a
    /// hand-edited store's `javascript:`, `data:` or `file:` row is neither a link nor a word on the page — and the
    /// grid is bounded at `TILES`, the newest of the store and no more.
    #[test]
    fn the_document_fetches_and_runs_nothing() {
        assert!(is_home("about:home"));
        assert!(!is_home("about:homepage"), "ours is the whole address, not a prefix of one");
        assert!(!is_home("https://example.com/about:home"), "and not a path inside somebody else's page");

        let page = render(&[]);
        assert!(page.starts_with("<!doctype html>"), "{page}");
        for absent in ["<script", "<link", "url(", "@import", "javascript:", "<iframe"] {
            assert!(!page.contains(absent), "the page contains {absent}:\n{page}");
        }
        assert!(page.contains("prefers-color-scheme:dark"), "and it adapts to the theme");
        assert!(page.contains("method=\"get\""), "the box is a form, not a script: {page}");
        // the page names the build that drew it, with the stamp the session log's first line carries.
        assert!(
            page.contains(&format!("commit {}", lucinanet_ui::session::SOURCE_STAMP)),
            "and the commit this build was stamped with: {page}"
        );

        let page = render(&[
            mark("file:///srv/notes.html", "Notes"),
            mark("ftp://files.example/pub", "Files"),
            mark("data:text/html,<script>alert(1)</script>", "Data"),
            mark("javascript:alert(1)", "Script"),
            mark("blob:https://example.com/1f4", "Blob"),
            mark("not an address", "Junk"),
            mark("https://good.example/keep", "Good"),
        ]);
        assert_eq!(page.matches("<a class=\"tile\"").count(), 1, "one web page of the seven:\n{page}");
        assert!(page.contains("href=\"https://good.example/keep\""), "{page}");
        for gone in ["file://", "ftp://", "alert", "blob:", "not an address", "Notes", "Data", "Script"] {
            assert!(!page.contains(gone), "the page says nothing about {gone}:\n{page}");
        }

        let many: Vec<BookmarkEntry> = (0..TILES + 9).map(|i| mark(&format!("https://site{i}.example/"), "")).collect();
        assert_eq!(render(&many).matches("<a class=\"tile\"").count(), TILES, "the newest {TILES} and no more");
        // Every tile filtered out is the page of a store that holds nothing.
        let page = render(&[mark("file:///srv/notes.html", "Notes")]);
        assert!(page.contains("No bookmarks yet"), "no heading over an empty grid: {page}");
        assert!(!page.contains("Bookmarked Sites"), "{page}");
    }

    /// A bookmark's title is a web page's title and its address is the store's text, so both go through the escape on
    /// the way in: neither may end the attribute it is written into, open a tag, or break a tile out of its element.
    /// A control byte — a newline in the middle of a title — is a space.
    #[test]
    fn a_title_and_an_address_are_escaped_both() {
        let page = render(&[mark("https://example.com/a?x=1&y=2#z", "Tom <b>& \"q\" 's'")]);
        assert!(page.contains("Tom &lt;b&gt;&amp; &quot;q&quot; &#39;s&#39;"), "{page}");
        assert!(page.contains("href=\"https://example.com/a?x=1&amp;y=2#z\""), "{page}");
        assert!(!page.contains("<b>"), "the title did not become markup");
        assert!(!page.contains("?x=1&y=2"), "the ampersand is an entity in the attribute");

        let page = render(&[mark("https://example.com/", "one\ntwo\"</span></a><script>")]);
        assert_eq!(page.matches("<a class=\"tile\"").count(), 1, "the tile is one link");
        assert!(!page.contains("<script"), "{page}");
        assert!(page.contains("one two&quot;&lt;/span&gt;&lt;/a&gt;&lt;script&gt;"), "{page}");

        // A bookmark with no title of its own is named by its host, in the store's own order, and the disc carries
        // the name's first letter.
        let page = render(&[mark("https://rust-lang.org/", "  "), mark("https://example.com/", "Second")]);
        assert!(page.contains(">rust-lang.org</span>"), "the host names the tile: {page}");
        assert!(page.find(">rust-lang.org<").unwrap() < page.find(">Second<").unwrap(), "{page}");
        assert!(page.contains(">R</span><span"), "{page}");
    }
}
/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The critical contracts only: how the tree grows, shrinks and refuses to be broken; what a move may
//! land on; what the omnibox may answer; that the JSON store comes back out of itself and refuses a
//! file it cannot trust; and that a Firefox Netscape or places.json file imports and round-trips.

use crate::*;

const T0: i64 = 1_730_000_000_000_000;

fn titles(bm: &Bookmarks, folder: Id) -> Vec<String> {
    bm.children(folder)
        .unwrap()
        .iter()
        .map(|c| bm.get(*c).unwrap().title.clone())
        .collect()
}

type Shape = (usize, String, String, Vec<String>, Option<String>, i64, i64);

/// Everything below `folder` as (depth, kind, title-or-url, tags, keyword, added, modified), ids left out.
fn shape(bm: &Bookmarks, folder: Id) -> Vec<Shape> {
    fn go(bm: &Bookmarks, folder: Id, depth: usize, out: &mut Vec<Shape>) {
        for c in bm.children(folder).unwrap() {
            let n = bm.get(*c).unwrap();
            let kind = match &n.kind {
                Kind::Bookmark { url } => format!("b:{url}"),
                Kind::Folder => "f".to_string(),
                Kind::Separator => "s".to_string(),
            };
            out.push((depth, kind, n.title.clone(), n.tags.clone(), n.keyword.clone(), n.added_us, n.modified_us));
            if matches!(n.kind, Kind::Folder) {
                go(bm, *c, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    go(bm, folder, 0, &mut out);
    out
}

fn add(bm: &mut Bookmarks, parent: Id, title: &str, url: &str) -> Id {
    bm.add_bookmark(parent, None, title, url, T0).unwrap()
}

fn rich() -> Bookmarks {
    let mut bm = Bookmarks::new();
    let b = bm.add_bookmark(TOOLBAR, None, "Ex \"ample\" é", "https://example.org/?a=1&b=2", T0).unwrap();
    bm.set_tags(b, &["a", "B"], T0 + 1).unwrap();
    bm.set_keyword(b, Some("ex"), T0 + 2).unwrap();
    let f = bm.add_folder(MENU, None, "Folder <1>", T0 + 3).unwrap();
    bm.add_separator(f, None, T0 + 4).unwrap();
    bm.add_bookmark(f, None, "", "https://empty-title.example/", T0 + 5).unwrap();
    bm.add_bookmark(OTHER, None, "bm", "javascript:void(0)", T0 + 6).unwrap();
    bm
}

fn doc(version: u32, next_id: u64, toolbar: &str, menu: &str) -> String {
    format!(
        r#"{{"version":{version},"next_id":{next_id},"nodes":[
{{"id":1,"title":"t","type":"folder","children":[{toolbar}]}},
{{"id":2,"title":"m","type":"folder","children":[{menu}]}},
{{"id":3,"title":"o","type":"folder","children":[]}}]}}"#
    )
}

fn jb(id: u64, url: &str) -> String {
    format!(r#"{{"id":{id},"type":"bookmark","title":"b{id}","url":"{url}"}}"#)
}

const NETSCAPE: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<!-- This is an automatically generated file. -->
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks Menu</H1>

<DL><p>
    <DT><H3 ADD_DATE="1700000000" LAST_MODIFIED="1700000100" PERSONAL_TOOLBAR_FOLDER="true">Toolbar Stuff</H3>
    <DL><p>
        <DT><A HREF="https://example.org/a" ADD_DATE="1700000001">Alpha</A>
        <HR>
        <DT><A HREF="https://example.org/b">Beta</A>
    </DL><p>
    <DT><A HREF="https://example.net/">Gamma</A>
    <DD>a description that is ignored
</DL>
"#;

const PLACES: &str = r#"{"guid":"root________","title":"","index":0,"dateAdded":1700000000000000,"lastModified":1700000000000000,"typeCode":2,"type":"text/x-moz-place-container","root":"placesRoot","children":[
 {"guid":"menu________","title":"menu","index":0,"typeCode":2,"type":"text/x-moz-place-container","root":"bookmarksMenuFolder","children":[
   {"guid":"aaaaaaaaaaaa","title":"Second","index":1,"dateAdded":1700000002000000,"lastModified":1700000003000000,"typeCode":1,"type":"text/x-moz-place","uri":"https://example.org/two","tags":"Foo, bar ,,FOO","keyword":"two"},
   {"guid":"bbbbbbbbbbbb","title":"First","index":0,"dateAdded":1700000001000000,"lastModified":1700000001000000,"typeCode":1,"type":"text/x-moz-place","uri":"https://example.org/one"},
   {"guid":"cccccccccccc","title":"","index":2,"typeCode":3,"type":"text/x-moz-place-separator"}]},
 {"guid":"toolbar_____","title":"toolbar","index":1,"typeCode":2,"type":"text/x-moz-place-container","root":"toolbarFolder","children":[
   {"guid":"dddddddddddd","title":"Dir","index":0,"typeCode":2,"type":"text/x-moz-place-container","children":[
      {"title":"Deep","index":0,"typeCode":1,"type":"text/x-moz-place","uri":"https://example.net/deep"}]}]},
 {"guid":"unfiled_____","title":"unfiled","index":2,"typeCode":2,"type":"text/x-moz-place-container","root":"unfiledBookmarksFolder","children":[]},
 {"guid":"mobile______","title":"mobile","index":3,"typeCode":2,"type":"text/x-moz-place-container","root":"mobileFolder","children":[
   {"title":"Phone","index":0,"typeCode":1,"type":"text/x-moz-place","uri":"https://m.example.org/"}]},
 {"guid":"tags________","title":"","index":4,"typeCode":2,"type":"text/x-moz-place-container","root":"tagsFolder","children":[
   {"title":"foo","index":0,"typeCode":2,"type":"text/x-moz-place-container","children":[]}]}]}"#;

#[test]
fn the_tree_grows_shrinks_and_protects_its_builtins() {
    // A new store is the four built-in folders, and an id that is not there is simply not there.
    let mut bm = Bookmarks::new();
    assert_eq!(bm.get(ROOT).unwrap().parent, None);
    assert_eq!(bm.get(TOOLBAR).unwrap().title, "Bookmarks Toolbar");
    assert_eq!(bm.get(MENU).unwrap().title, "Bookmarks Menu");
    assert_eq!(bm.get(OTHER).unwrap().title, "Other Bookmarks");
    for id in [TOOLBAR, MENU, OTHER] {
        assert_eq!(bm.get(id).unwrap().parent, Some(ROOT));
        assert_eq!(bm.get(id).unwrap().kind, Kind::Folder);
    }
    assert_eq!(bm.children(ROOT).unwrap(), &[TOOLBAR, MENU, OTHER]);
    assert_eq!(bm.len_bookmarks(), 0);
    assert_eq!(bm.add_folder(MENU, None, "f", T0).unwrap(), 4);
    assert!(bm.get(99).is_none());

    // Adding normalises the URL, records where and when, and refuses what is not an address.
    let a = bm.add_bookmark(TOOLBAR, None, "A", "  https://Example.org  ", T0).unwrap();
    assert_eq!(bm.get(a).unwrap().kind, Kind::Bookmark { url: "https://example.org/".into() });
    assert_eq!((bm.get(a).unwrap().parent, bm.get(a).unwrap().added_us), (Some(TOOLBAR), T0));
    assert_eq!(bm.add_bookmark(MENU, None, "x", "", T0), Err(Error::EmptyUrl));
    assert_eq!(bm.add_bookmark(MENU, None, "x", "   ", T0), Err(Error::EmptyUrl));
    assert_eq!(bm.add_bookmark(MENU, None, "x", "not a url", T0), Err(Error::InvalidUrl("not a url".into())));
    assert!(bm.add_bookmark(MENU, None, "x", "no-scheme.example/path", T0).is_err());
    assert_eq!(bm.add_bookmark(99, None, "x", "https://a.example/", T0), Err(Error::NoSuchNode(99)));
    for ok in ["about:blank", "file:///tmp/x.html", "javascript:void(0)", "data:text/html,hi"] {
        assert!(bm.add_bookmark(MENU, None, "x", ok, T0).is_ok(), "{ok}");
    }
    // An index outside the children is refused, not clamped.
    assert_eq!(bm.add_bookmark(MENU, Some(6), "x", "https://x.example/", T0), Err(Error::IndexOutOfRange));
    assert_eq!(bm.add_separator(MENU, Some(6), T0), Err(Error::IndexOutOfRange));

    // A rename keeps the added time and moves the modified one; an empty URL costs the write, not the node.
    bm.rename(a, "new", 20).unwrap();
    assert_eq!((bm.get(a).unwrap().title.as_str(), bm.get(a).unwrap().added_us, bm.get(a).unwrap().modified_us), ("new", T0, 20));
    bm.set_url(a, "HTTPS://B.example", 30).unwrap();
    assert_eq!(bm.get(a).unwrap().kind, Kind::Bookmark { url: "https://b.example/".into() });
    assert_eq!(bm.set_url(a, "", 40), Err(Error::EmptyUrl));
    assert_eq!(bm.get(a).unwrap().modified_us, 30);
    // A long title is cut on a character boundary, never through a multi-byte one.
    bm.rename(a, &"é".repeat(3000), 70).unwrap();
    assert_eq!(bm.get(a).unwrap().title.len(), 4096);
    bm.rename(a, &format!("a{}", "é".repeat(3000)), 70).unwrap();
    assert_eq!(bm.get(a).unwrap().title.len(), 4095);

    // A separator is a node, not a place to put things.
    let s = bm.add_separator(MENU, None, T0).unwrap();
    assert_eq!(bm.add_bookmark(s, None, "x", "https://x.example/", T0), Err(Error::NotAFolder(s)));
    assert_eq!(bm.add_folder(s, None, "x", T0), Err(Error::NotAFolder(s)));
    assert_eq!(bm.children(s), Err(Error::NotAFolder(s)));
    assert_eq!(bm.rename(s, "name", T0), Err(Error::Format("separators have no title".into())));

    // Removing a folder takes its whole subtree and says how many nodes went; ids are never reused.
    let f = bm.add_folder(MENU, None, "sub", T0).unwrap();
    let inner = bm.add_folder(f, None, "inner", T0).unwrap();
    let b1 = add(&mut bm, inner, "b1", "https://1.example/");
    add(&mut bm, f, "b2", "https://2.example/");
    bm.add_separator(f, None, T0).unwrap();
    let keep = add(&mut bm, MENU, "keep", "https://k.example/");
    assert_eq!(bm.remove(f), Ok(5));
    assert!(bm.get(f).is_none() && bm.get(inner).is_none() && bm.get(b1).is_none());
    assert_eq!(bm.remove(f), Err(Error::NoSuchNode(f)));
    assert_eq!(bm.len_bookmarks(), 6);
    assert!(bm.add_folder(MENU, None, "again", T0).unwrap() > keep);

    // The built-in folders cannot be removed, renamed, moved, written into, or imported under.
    for id in [ROOT, TOOLBAR, MENU, OTHER] {
        assert_eq!(bm.remove(id), Err(Error::ProtectedNode(id)));
        assert_eq!(bm.rename(id, "x", T0), Err(Error::ProtectedNode(id)));
        assert_eq!(bm.move_to(id, OTHER, None, T0), Err(Error::ProtectedNode(id)));
    }
    assert_eq!(bm.add_folder(ROOT, None, "x", T0), Err(Error::ProtectedNode(ROOT)));
    assert_eq!(bm.move_to(keep, ROOT, None, T0), Err(Error::ProtectedNode(ROOT)));
    assert_eq!(bm.import_netscape_html(NETSCAPE, ROOT, ImportOptions::default(), T0), Err(Error::ProtectedNode(ROOT)));
    assert_eq!(bm.import_netscape_html(NETSCAPE, 99, ImportOptions::default(), T0), Err(Error::NoSuchNode(99)));
    assert_eq!(bm.import_netscape_html(NETSCAPE, keep, ImportOptions::default(), T0), Err(Error::NotAFolder(keep)));
}

#[test]
fn moves_land_where_the_model_says_and_never_make_a_cycle() {
    let mut bm = Bookmarks::new();
    let f1 = bm.add_folder(MENU, None, "f1", T0).unwrap();
    let f2 = bm.add_folder(f1, None, "f2", T0).unwrap();
    let f3 = bm.add_folder(f2, None, "f3", T0).unwrap();
    // A folder cannot be moved into anything below itself, and a refused move leaves the tree alone.
    assert_eq!(bm.move_to(f1, f3, None, T0), Err(Error::Cycle));
    assert_eq!(bm.move_to(f1, f2, None, T0), Err(Error::Cycle));
    assert_eq!(bm.move_to(f1, f1, None, T0), Err(Error::Cycle));
    assert_eq!(bm.get(f1).unwrap().parent, Some(MENU));
    assert_eq!(bm.children(MENU).unwrap(), &[f1]);
    assert_eq!(bm.move_to(77, OTHER, None, T0), Err(Error::NoSuchNode(77)));
    let b = add(&mut bm, MENU, "b", "https://b.example/");
    assert_eq!(bm.move_to(f3, b, None, T0), Err(Error::NotAFolder(b)));
    bm.move_to(f3, f1, None, T0).unwrap();
    assert_eq!(bm.children(f1).unwrap(), &[f2, f3]);

    // Chromium BookmarkModel::Move: `index` is a slot in the list as it is before the node leaves it. A
    // slot equal to the node's own index or the one after it is a no-op; a later slot is one lower once
    // the node is out. So in [a,b,c,d], moving `a` to slot 2 ("before c") gives [b,a,c,d].
    let mut bm = Bookmarks::new();
    let ids: Vec<Id> = ["a", "b", "c", "d"]
        .iter()
        .map(|t| add(&mut bm, MENU, t, &format!("https://{t}.example/")))
        .collect();
    let order = |bm: &Bookmarks| titles(bm, MENU).join("");
    bm.move_to(ids[0], MENU, Some(2), T0 + 1).unwrap();
    assert_eq!(order(&bm), "bacd");
    assert_eq!(bm.get(ids[0]).unwrap().parent, Some(MENU));
    // `a` is at 1 now: slots 1 and 2 are no-ops, and leave modified alone.
    bm.move_to(ids[0], MENU, Some(1), T0 + 2).unwrap();
    bm.move_to(ids[0], MENU, Some(2), T0 + 2).unwrap();
    assert_eq!(order(&bm), "bacd");
    assert_eq!(bm.get(ids[0]).unwrap().modified_us, T0 + 1);
    bm.move_to(ids[3], MENU, Some(0), T0).unwrap();
    assert_eq!(order(&bm), "dbac");
    // End slot is len, and one past it is out of range.
    bm.move_to(ids[3], MENU, None, T0).unwrap();
    assert_eq!(order(&bm), "bacd");
    bm.move_to(ids[3], MENU, Some(4), T0).unwrap();
    assert_eq!(order(&bm), "bacd");
    assert_eq!(bm.move_to(ids[3], MENU, Some(5), T0), Err(Error::IndexOutOfRange));
}

#[test]
fn lookup_search_and_dedupe_answer_the_omnibox() {
    let mut bm = Bookmarks::new();
    // A URL lookup is on the normalised URL and only ever answers with bookmarks, never a folder.
    let a = add(&mut bm, TOOLBAR, "a", "https://example.org/");
    let b = add(&mut bm, MENU, "b", "https://EXAMPLE.org");
    add(&mut bm, MENU, "c", "https://example.org/other");
    assert_eq!(bm.find_by_url("https://Example.org"), vec![a, b]);
    assert_eq!(bm.find_by_url("  https://example.org/  "), vec![a, b]);
    assert!(bm.is_bookmarked("https://example.org"));
    assert!(!bm.is_bookmarked("https://example.com/"));
    assert!(bm.find_by_url("not a url").is_empty());
    assert!(bm.find_by_url("").is_empty());
    let named = bm.add_folder(MENU, None, "https://example.org/", T0).unwrap();
    bm.add_separator(MENU, None, T0).unwrap();
    assert!(!bm.find_by_url("https://example.org/").contains(&named));

    // A search is an AND over words, caseless, across title, URL, tags and keyword; a title word ranks
    // above a URL word, and an empty query answers nothing at all.
    let book = add(&mut bm, MENU, "Rust Book", "https://doc.rust-lang.org/book/");
    let forum = add(&mut bm, MENU, "Rust forum", "https://users.rust-lang.org/");
    add(&mut bm, MENU, "Cooking", "https://cook.example/");
    assert_eq!(bm.search("rust book", 10), vec![book]);
    assert_eq!(bm.search("BOOK RUST", 10), vec![book]);
    assert_eq!(bm.search("rust", 10), vec![book, forum]);
    assert_eq!(bm.search("rust cooking", 10), Vec::<Id>::new());
    assert_eq!(bm.search("forum users", 10), vec![forum]);
    bm.set_tags(forum, &["Community"], T0).unwrap();
    bm.set_keyword(forum, Some("rf"), T0).unwrap();
    assert_eq!(bm.search("community", 10), vec![forum]);
    assert_eq!(bm.search("rf", 10), vec![forum]);
    assert_eq!(bm.search("rust", 1), vec![book]);
    assert!(bm.search("rust", 0).is_empty());
    assert!(bm.search("", 10).is_empty());
    assert!(bm.search("   \t ", 10).is_empty());
    // Tags and keywords are kept in the one shape the store writes.
    bm.set_tags(book, &["Zed", " alpha ", "ALPHA", "", "Mid"], T0 + 1).unwrap();
    assert_eq!(bm.get(book).unwrap().tags, ["alpha", "mid", "zed"]);
    bm.set_keyword(book, Some("  Kw "), T0 + 2).unwrap();
    assert_eq!(bm.get(book).unwrap().keyword.as_deref(), Some("Kw"));
    bm.set_keyword(book, Some("  "), T0 + 3).unwrap();
    assert_eq!(bm.get(book).unwrap().keyword, None);
    assert!(matches!(bm.set_tags(named, &["x"], T0), Err(Error::Format(_))));
    assert!(matches!(bm.set_keyword(named, Some("x"), T0), Err(Error::Format(_))));

    // Deduping is per folder, keeps the first of a URL, ignores folders it was not asked about, and only
    // descends when told to.
    let mut bm = Bookmarks::new();
    let first = add(&mut bm, MENU, "a", "https://x.example");
    let second = add(&mut bm, MENU, "b", "https://y.example/");
    add(&mut bm, MENU, "c", "https://X.example/");
    let s = bm.add_separator(MENU, None, T0).unwrap();
    add(&mut bm, MENU, "d", "https://x.example/");
    let s2 = bm.add_separator(MENU, None, T0).unwrap();
    let elsewhere = add(&mut bm, TOOLBAR, "e", "https://x.example/");
    assert_eq!(bm.dedupe(MENU, false), 2);
    assert_eq!(bm.children(MENU).unwrap(), &[first, second, s, s2]);
    assert_eq!(bm.dedupe(TOOLBAR, true), 0, "the same address in another folder is not a duplicate");
    assert!(bm.get(elsewhere).is_some());
    assert_eq!(bm.dedupe(MENU, false), 0);
    assert_eq!(bm.dedupe(99, true), 0);
    let f = bm.add_folder(TOOLBAR, None, "f", T0).unwrap();
    add(&mut bm, f, "b1", "https://b.example/");
    add(&mut bm, f, "b2", "https://b.example/");
    assert_eq!(bm.dedupe(TOOLBAR, false), 0);
    assert_eq!(bm.dedupe(TOOLBAR, true), 1);
    assert_eq!(titles(&bm, f), ["b1"]);
}

#[test]
fn the_json_store_comes_back_out_of_itself_and_refuses_what_it_cannot_trust() {
    let mut bm = rich();
    let gone = bm.add_folder(MENU, None, "gone", T0).unwrap();
    bm.remove(gone).unwrap();
    let text = bm.to_json();
    let back = Bookmarks::from_json(&text).unwrap();
    assert_eq!(back.walk(), bm.walk());
    assert_eq!(back.to_json(), text);
    // next_id survives, so a removed id is not handed out again.
    let mut back = back;
    assert!(back.add_folder(MENU, None, "n", T0).unwrap() > gone);

    // A file that cannot be a store is refused whole, not half-read: ids must be unique and below
    // next_id, the built-in folders must be there in order, a bookmark must have a URL, and the version
    // must be one this build knows.
    assert!(Bookmarks::from_json(&doc(1, 10, &jb(4, "https://a.example/"), &jb(5, "https://b.example/"))).is_ok());
    for bad in [
        doc(1, 10, &jb(4, "https://a.example/"), &jb(4, "https://b.example/")),
        doc(1, 10, &jb(2, "https://a.example/"), ""),
        doc(1, 10, &jb(0, "https://a.example/"), ""),
        doc(1, 5, &jb(5, "https://a.example/"), ""),
        doc(1, 10, r#"{"id":4,"type":"bookmark","title":"x"}"#, ""),
        doc(1, 10, &jb(4, ""), ""),
        doc(2, 10, "", ""),
        doc(0, 10, "", ""),
        r#"{"version":1,"next_id":4,"nodes":[
{"id":1,"title":"t","type":"folder"},{"id":2,"title":"m","type":"folder"}]}"#
            .to_string(),
        "not json".to_string(),
        "".to_string(),
    ] {
        assert!(matches!(Bookmarks::from_json(&bad), Err(Error::Format(_))), "{bad}");
    }
    // next_id equal to the highest id plus one is the exact fit, and an unknown field is ignored.
    assert!(Bookmarks::from_json(&doc(1, 6, &jb(5, "https://a.example/"), "")).is_ok());
    let text = r#"{"version":1,"next_id":6,"future":{"a":1},"nodes":[
{"id":1,"title":"t","type":"folder","color":"red","children":[
  {"id":4,"type":"bookmark","title":"x","url":"https://a.example/","favicon":"data:","tags":["B","a"],"extra":[1,2]},
  {"id":5,"type":"separator","note":"hi"}]},
{"id":2,"title":"m","type":"folder"},{"id":3,"title":"o","type":"folder"}]}"#;
    let bm = Bookmarks::from_json(text).unwrap();
    assert_eq!(bm.children(TOOLBAR).unwrap(), &[4, 5]);
    assert_eq!(bm.get(4).unwrap().tags, ["a", "b"]);
    assert_eq!(bm.len_bookmarks(), 1);
}

#[test]
fn a_firefox_file_imports_and_comes_back_out() {
    // The Netscape file: folders, links and a separator land in the asked-for folder, reported whole, and
    // the toolbar flag is read but does not write into the toolbar.
    let mut bm = Bookmarks::new();
    let r = bm.import_netscape_html(NETSCAPE, MENU, ImportOptions::default(), T0).unwrap();
    assert_eq!(r, ImportReport { bookmarks: 3, folders: 1, separators: 1, skipped_duplicates: 0, skipped_invalid: 0 });
    assert_eq!(titles(&bm, MENU), ["Toolbar Stuff", "Gamma"]);
    assert_eq!(titles(&bm, bm.children(MENU).unwrap()[0]), ["Alpha", "", "Beta"]);
    assert!(bm.children(TOOLBAR).unwrap().is_empty());
    // Duplicates are skipped only when asked and only in the folder they would land in.
    let mut bm = Bookmarks::new();
    add(&mut bm, MENU, "existing", "https://dup.example/");
    let html = r#"<DL><DT><A HREF="https://dup.example">a</A><DT><A HREF="https://dup.example/">a2</A>
<DT><A HREF="https://new.example/">n</A><DT><A HREF="javascript:">bad? no, valid</A><DT><A HREF="nonsense">bad</A><DT><A NAME="anchor">x</A></DL>"#;
    let r = bm.import_netscape_html(html, MENU, ImportOptions { skip_duplicates: true }, T0).unwrap();
    assert_eq!(r, ImportReport { bookmarks: 2, folders: 0, separators: 0, skipped_duplicates: 2, skipped_invalid: 1 });
    assert_eq!(titles(&bm, MENU), ["existing", "n", "bad? no, valid"]);

    // Out and back through the export: nothing thrown away and nothing invented.
    let mut bm = rich();
    let f = bm.children(MENU).unwrap()[0];
    let inner = bm.add_folder(f, None, "in & out", T0 + 9).unwrap();
    let deep = bm.add_bookmark(inner, None, "deep 'q'", "https://deep.example/a?b=\"c\"", T0 + 10).unwrap();
    bm.set_tags(deep, &["x"], T0 + 10).unwrap();
    let mut back = Bookmarks::new();
    let r = back.import_netscape_html(&bm.export_netscape_html(), MENU, ImportOptions::default(), 7).unwrap();
    assert_eq!(r.skipped_invalid, 0);
    // Seconds only: compare times floored to the second.
    let secs = |v: Vec<Shape>| -> Vec<Shape> {
        v.into_iter()
            // Separators carry no dates in the file (Firefox never reads them for separators either).
            .map(|(d, k, t, g, w, a, m)| match k.as_str() {
                "s" => (d, k, t, g, w, 0, 0),
                _ => (d, k, t, g, w, a.div_euclid(1_000_000), m.div_euclid(1_000_000)),
            })
            .collect()
    };
    let menu_before = secs(shape(&bm, MENU));
    let imported = secs(shape(&back, MENU));
    // Menu children come first, unchanged; Toolbar and Other follow as ordinary folders.
    assert_eq!(&imported[..menu_before.len()], &menu_before[..]);
    let rest = &imported[menu_before.len()..];
    assert_eq!(rest[0].2, "Bookmarks Toolbar");
    assert_eq!(rest[1].1, "b:https://example.org/?a=1&b=2");
    assert_eq!((rest[1].3.clone(), rest[1].4.clone()), (vec!["a".to_string(), "b".to_string()], Some("ex".into())));
    assert_eq!(rest[2].2, "Other Bookmarks");
    assert_eq!(rest[3].1, "b:javascript:void(0)");
    assert_eq!(back.len_bookmarks(), bm.len_bookmarks());

    // places.json: the Firefox roots land where they belong, children come in `index` order, and the
    // wrapper and the tags root are not imported as folders.
    let mut bm = Bookmarks::new();
    let r = bm.import_places_json(PLACES, ImportOptions::default(), T0).unwrap();
    assert_eq!(r, ImportReport { bookmarks: 4, folders: 2, separators: 1, skipped_duplicates: 0, skipped_invalid: 0 });
    assert_eq!(titles(&bm, MENU), ["First", "Second", ""]);
    assert_eq!(titles(&bm, TOOLBAR), ["Dir"]);
    assert_eq!(titles(&bm, OTHER), ["Mobile Bookmarks"]);
    assert_eq!(bm.children(ROOT).unwrap(), &[TOOLBAR, MENU, OTHER]);
    let second = bm.children(MENU).unwrap()[1];
    assert_eq!(bm.get(second).unwrap().tags, ["bar", "foo"], "tags are split, lower-cased and sorted");
    assert_eq!(bm.get(second).unwrap().keyword.as_deref(), Some("two"));
    // A place query, a bogus type or a junk URL is skipped, not imported and not an error.
    let json = r#"{"root":"placesRoot","children":[{"root":"unfiledBookmarksFolder","children":[
 {"type":"text/x-moz-place","title":"q","uri":"place:sort=8&maxResults=10"},
 {"type":"text/x-moz-place-bogus","title":"?"},
 {"type":"text/x-moz-place","title":"junk","uri":"not a url"},
 {"type":"text/x-moz-place","title":"no uri"},
 {"title":"no type"},
 7,
 {"type":"text/x-moz-place","title":"bookmarklet","uri":"javascript:alert(1)"}]}]}"#;
    let mut bm = Bookmarks::new();
    let r = bm.import_places_json(json, ImportOptions::default(), T0).unwrap();
    assert_eq!((r.bookmarks, r.skipped_invalid), (1, 6));
    assert_eq!(titles(&bm, OTHER), ["bookmarklet"]);
    assert!(matches!(bm.import_places_json("[]", ImportOptions::default(), T0), Err(Error::Format(_))));
    assert!(matches!(bm.import_places_json("{", ImportOptions::default(), T0), Err(Error::Format(_))));

    // And out and back through the export, the whole tree of it.
    let mut bm = rich();
    bm.add_bookmark(OTHER, None, "\u{1F600} uni", "https://uni.example/\u{e9}", T0 + 11).unwrap();
    let json = bm.export_places_json();
    assert!(json.contains("\"root\":\"placesRoot\"") && json.contains("\"root\":\"toolbarFolder\""));
    assert_eq!(json, bm.export_places_json());
    let mut back = Bookmarks::new();
    let r = back.import_places_json(&json, ImportOptions::default(), 5).unwrap();
    assert_eq!(r.skipped_invalid, 0);
    assert_eq!((r.bookmarks, r.separators), (bm.len_bookmarks(), 1));
    for root in [TOOLBAR, MENU, OTHER] {
        assert_eq!(shape(&back, root), shape(&bm, root), "root {root}");
    }

    // Half a file, a hostile file or a thousand nested folders: the reader is never allowed to panic, and
    // deep nesting is flattened rather than turned into a deep tree.
    for s in [
        "", "<", "<a", "<a href", "<a href=", "<a href=\"", "<!--", "<!-- x", "<!", "</", "</>", "<<<>>>", "&", "&#", "&#x;",
        "&#99999999999;", "é<a href='é'>é</a>é", "<dl><dl><dl></dl></dl></dl></dl></dl>", "<h3>x", "<script>", "<style>x</style>",
        "<a href=\"https://a.example/\">\u{1F600}\u{1F600}",
    ] {
        let mut bm = Bookmarks::new();
        let _ = bm.import_netscape_html(s, MENU, ImportOptions::default(), 0);
    }
    let deep = "<dl><dt><h3>f</h3>".repeat(500) + "<dt><a href='https://a.example/'>a</a>";
    let mut bm = Bookmarks::new();
    bm.import_netscape_html(&deep, MENU, ImportOptions::default(), 0).unwrap();
    assert_eq!(bm.len_bookmarks(), 1);
    assert!(Bookmarks::from_json(&bm.to_json()).is_ok());
}

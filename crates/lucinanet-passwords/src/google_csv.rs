/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Google Password Manager's CSV, both directions.

use std::collections::{HashMap, HashSet};

use crate::csv;
use crate::credential::Credential;
use crate::origin;
use crate::{Error, ImportReport};

/// The header Google writes, and the header [`format_google_csv`] writes, so a file this crate exports
/// is a file it can read back and a file Google can read back.
pub const GOOGLE_CSV_HEADER: &str = "name,url,username,password,note";

/// A column name as Google writes it. Their newer exports namespace every header
/// (`http://g.co/passmanager:password`), and takeout has been seen quoting them, so the last `:`-segment
/// of the trimmed, unquoted text is the name.
fn header_key(field: &str) -> String {
    let f = field.trim().trim_matches('"');
    let f = match f.rsplit_once(':') {
        Some((_, name)) => name,
        None => f,
    };
    f.trim().to_lowercase()
}

/// Reads a Google export.
///
/// Columns are found by header name, so the order does not matter and the columns we do not keep -
/// `totp`, `create_time`, `security_level` - are ignored. A row is skipped, and counted in
/// [`ImportReport::skipped_invalid`], when its address is not one a browser can load or when it has
/// neither a username nor a password; a row that repeats an earlier row's site and account is counted as
/// a duplicate and the first one wins, since that is the one the file had in place of the other.
///
/// `imported` and `updated` stay empty here - nothing has been written anywhere.
/// [`crate::InfisicalStore::import_google_csv`] fills them.
pub fn parse_google_csv(text: &str) -> Result<(Vec<Credential>, ImportReport), Error> {
    let records = csv::parse(text).map_err(|e| Error::Csv(e.to_string()))?;
    let mut report = ImportReport::default();
    let mut rows = records.into_iter();
    let Some(header) = rows.next() else {
        return Ok((Vec::new(), report));
    };
    let mut columns: HashMap<String, usize> = HashMap::new();
    for (i, field) in header.iter().enumerate() {
        columns.entry(header_key(field)).or_insert(i);
    }
    // Without an address to match on and a secret to fill, an import cannot say anything about a row.
    for want in ["url", "password"] {
        if !columns.contains_key(want) {
            return Err(Error::MissingColumn(want.to_string()));
        }
    }

    let mut out: Vec<Credential> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for row in rows {
        report.total_rows += 1;
        // Owned, so this borrows nothing: the row moves on and the values it gave are still readable.
        let field = |name: &str| -> String {
            columns.get(name).and_then(|i| row.get(*i)).cloned().unwrap_or_default()
        };
        let Some(url) = origin::normalized_url(&field("url")) else {
            report.skipped_invalid += 1;
            continue;
        };
        let credential = Credential {
            name: field("name").trim().to_string(),
            url,
            username: field("username").trim().to_string(),
            // Never trimmed: a password that ends in a space arrived that way in the file.
            password: field("password"),
            note: field("note").trim().to_string(),
        };
        if !credential.is_usable() {
            report.skipped_invalid += 1;
            continue;
        }
        // Two rows for one account on one site are one login, whatever the file says twice. The host is
        // what makes them the same site, so a row without one is not a login at all.
        let Some(host) = credential.host_key() else {
            report.skipped_invalid += 1;
            continue;
        };
        let id = format!("{host}\u{0}{}", credential.username.to_lowercase());
        if !seen.insert(id) {
            report.skipped_duplicates += 1;
            continue;
        }
        out.push(credential);
    }
    Ok((out, report))
}

/// Writes a Google export: the header, then one row per credential in the order given.
///
/// Rows come out in the order they are handed over, so a caller that wants a stable file sorts first,
/// which is what [`crate::InfisicalStore::export_google_csv`] does.
pub fn format_google_csv(rows: &[Credential]) -> String {
    let header: Vec<String> = GOOGLE_CSV_HEADER.split(',').map(str::to_owned).collect();
    let mut records: Vec<Vec<String>> = Vec::with_capacity(rows.len() + 1);
    records.push(header);
    for c in rows {
        records.push(vec![
            c.name.clone(),
            c.url.clone(),
            c.username.clone(),
            c.password.clone(),
            c.note.clone(),
        ]);
    }
    csv::write(&records)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file as Google Takeout writes it: a name, a bare host, an account, a secret full of the
    /// characters a CSV has to be careful with - so it is quoted, as theirs is - and a note held across two
    /// lines by its quotes, with the CRLF inside them kept, because inside a quoted field that pair is
    /// data, not a record ending.
    const TAKEOUT: &str = concat!(
        "name,url,username,password,note\r\n",
        "GitHub,github.com,octocat,\"hu,nter2\",\"work\r",
        "\nlaptop\"\r\n",
        "Banking,https://bank.example/\"quoted\"/s,\"a,b\",\"p\"\"w\",\r\n",
        "Empty,example.org,,,,\r\n",
    );

    fn rows(text: &str) -> Vec<Credential> {
        parse_google_csv(text).unwrap().0
    }

    /// The Takeout file read column by name rather than by position: the header names them, a newer export
    /// namespaces them and reads the same, a byte order mark does not hide the first column, commas quotes and
    /// a newlined note stay inside their own field, and a row with nothing usable in it is skipped and counted
    /// rather than stored.
    #[test]
    fn the_takeout_file_is_read_by_column_name() {
        let (out, report) = parse_google_csv(TAKEOUT).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(report.total_rows, 3);
        assert_eq!(report.imported, 0);
        assert_eq!(report.skipped_invalid, 1);
        assert_eq!(out[0].name, "GitHub");
        assert_eq!(out[1].name, "Banking");

        let out = rows(TAKEOUT);
        assert_eq!(out[0].password, "hu,nter2");
        // Inside the quotes the CRLF is data, so it survives; only the field's own ends are trimmed.
        assert_eq!(out[0].note, "work\r\nlaptop");
        assert_eq!(out[0].url, "https://github.com/");
        assert_eq!(out[1].username, "a,b");
        assert_eq!(out[1].password, "p\"w");
        assert_eq!(out[1].url, "https://bank.example/%22quoted%22/s");
        assert_eq!(out[1].note, "");

        let text = format!("\u{feff}{TAKEOUT}");
        let (out, report) = parse_google_csv(&text).unwrap();
        assert_eq!(out.len(), 2, "{report:?}");
        assert_eq!(out[0].name, "GitHub");

        let out = rows("password,note,username,url\r\nsekret,hi,alice,example.org\r\n");
        assert_eq!(out[0].password, "sekret");
        assert_eq!(out[0].username, "alice");

        let text = concat!(
            "http://g.co/passmanager:name,http://g.co/passmanager:url,",
            "http://g.co/passmanager:username,http://g.co/passmanager:password,",
            "http://g.co/passmanager:note,http://g.co/passmanager:totp\r\n",
            "Mastodon,mastodon.social,alice@social,sekret,,TOTP123\r\n",
        );
        let (out, report) = parse_google_csv(text).unwrap();
        assert_eq!(report.total_rows, 1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].username, "alice@social");
        assert_eq!(out[0].password, "sekret");
        assert_eq!(out[0].url, "https://mastodon.social/");

        // A short row is skipped, not padded into a login.
        let (out, report) = parse_google_csv("name,url,username,password,note\nGitHub,github.com\n").unwrap();
        assert!(out.is_empty());
        assert_eq!(report.skipped_invalid, 1);
    }

    /// A file that is not an export at all is refused by name, and a file with only a header, or with nothing in
    /// it, imports nothing and says so rather than failing.
    #[test]
    fn a_file_that_is_not_an_export_is_refused_by_name() {
        assert_eq!(
            parse_google_csv("name,url,username,note\nGitHub,github.com,alice,hi\n").unwrap_err(),
            Error::MissingColumn("password".into())
        );
        assert_eq!(
            parse_google_csv("name,username\r\nGitHub,alice\r\n").unwrap_err(),
            Error::MissingColumn("url".into())
        );

        let (out, report) = parse_google_csv(GOOGLE_CSV_HEADER).unwrap();
        assert!(out.is_empty());
        assert_eq!(report, ImportReport::default());

        let (out, report) = parse_google_csv("").unwrap();
        assert!(out.is_empty());
        assert_eq!(report.total_rows, 0);
    }

    /// What counts as one login: the same account on the same site, however the host is written and however the
    /// account is cased, is one entry and the rest are duplicates. A password keeps the spaces it was given and a
    /// username loses its own. A row with no usable address is skipped, and a row with a username but no
    /// password is still a login.
    #[test]
    fn the_same_account_on_one_site_is_one_login() {
        let text = concat!(
            "name,url,username,password,note\r\n",
            "GitHub,https://github.com,alice,first,\r\n",
            "GitHub,www.github.com,alice,second,\r\n",
            "GitHub,https://github.com,ALICE,third,\r\n",
            "GitHub,https://github.com,bob,fourth,\r\n",
        );
        let (out, report) = parse_google_csv(text).unwrap();
        assert_eq!(
            out.iter().map(|c| (c.host_key(), c.username.clone())).collect::<Vec<_>>(),
            vec![(Some("github.com".into()), "alice".into()), (Some("github.com".into()), "bob".into())]
        );
        assert_eq!(out[0].password, "first");
        assert_eq!(report.skipped_duplicates, 2);
        assert_eq!(report.total_rows, 4);
        // bob is a second account on the same site, so he is kept rather than counted as a duplicate.
        assert_eq!(report.skipped_invalid, 0);
        assert_eq!(out.len(), 2);

        let out = rows("name,url,username,password,note\r\nSite,example.org,  alice  ,\"  sekret \"  ,\r\n");
        assert_eq!(out[0].username, "alice");
        assert_eq!(out[0].password, "  sekret   ");

        let text = concat!(
            "name,url,username,password,note\r\n",
            "NoUrl,,alice,sekret,\r\n",
            "Blank,about:blank,alice,sekret,\r\n",
            "App,android://com.example/alice,alice,sekret,\r\n",
            "Ftp,ftp://example.org,alice,sekret,\r\n",
        );
        let (out, report) = parse_google_csv(text).unwrap();
        assert!(out.is_empty());
        assert_eq!(report.skipped_invalid, 4);
        assert_eq!(report.total_rows, 4);

        let out = rows("name,url,username,password,note\r\nSite,example.org,alice,,\r\n");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].password, "");
    }

    /// The round trip an export makes: what was written is read back as the same logins, the writer quotes
    /// exactly what the reader needs quoted, and an export of nothing is the header and nothing else.
    #[test]
    fn an_export_round_trips_through_the_importer() {
        let original = rows(TAKEOUT);
        let written = format_google_csv(&original);
        assert!(written.starts_with("name,url,username,password,note\r\n"));
        let (again, report) = parse_google_csv(&written).unwrap();
        assert_eq!(again, original);
        assert_eq!(report.skipped_duplicates, 0);
        assert_eq!(report.skipped_invalid, 0);
        assert_eq!(report.total_rows, original.len());

        assert_eq!(format_google_csv(&[]), format!("{GOOGLE_CSV_HEADER}\r\n"));

        let one = vec![Credential::new("a,b", "https://x.com/", "u", "p\nq", "say \"hi\"")];
        let written = format_google_csv(&one);
        assert_eq!(written, "name,url,username,password,note\r\n\"a,b\",https://x.com/,u,\"p\nq\",\"say \"\"hi\"\"\"\r\n");
        assert_eq!(rows(&written), one);
    }
}

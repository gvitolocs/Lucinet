/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! RFC 4180 CSV, read and written here so that a file full of quoted commas and multi-line notes is
//! parsed the same way whether it came from Google or from us.
//!
//! Reading is strict where strictness is cheap and lenient where strictness loses the user's data:
//! a quoted field that is never closed is an error, while a stray `"` inside an unquoted field, or
//! text after a closing quote, is kept as the literal character it looks like.

/// A file that cannot be read as CSV.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A `"` opened a quoted field that end-of-input reached before its closing `"`.
    UnterminatedQuote { row: usize },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::UnterminatedQuote { row } => {
                write!(f, "row {row} opens a quoted field that is never closed")
            }
        }
    }
}

impl std::error::Error for Error {}

const BOM: char = '\u{feff}';

/// Splits CSV into records of fields.
///
/// A leading byte-order mark is dropped. LF, CRLF and a bare CR all end a record, inside a quoted
/// field as well as outside one, so a note written on two lines stays one field. A record is only
/// emitted where the text actually had one: a file ending in a terminator has no empty row after it.
pub fn parse(text: &str) -> Result<Vec<Vec<String>>, Error> {
    let text = text.strip_prefix(BOM).unwrap_or(text);
    let mut records: Vec<Vec<String>> = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    // True while nothing of the current field has been read, which is the only place RFC 4180 lets a
    // quote open one. Anywhere else it is a character the file happens to contain.
    let mut at_field_start = true;
    // True once the record being built has had any byte of its own, so a trailing newline, and an
    // entirely empty file, do not each add a row of one empty field.
    let mut open = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            match c {
                '"' => {
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        field.push('"');
                    } else {
                        quoted = false;
                    }
                }
                _ => field.push(c),
            }
            continue;
        }
        match c {
            '"' if at_field_start => {
                quoted = true;
                at_field_start = false;
                open = true;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                at_field_start = true;
                open = true;
            }
            '\n' | '\r' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
                at_field_start = true;
                open = false;
            }
            c => {
                field.push(c);
                at_field_start = false;
                open = true;
            }
        }
    }
    if quoted {
        return Err(Error::UnterminatedQuote { row: records.len() + 1 });
    }
    if open || !field.is_empty() || !record.is_empty() {
        record.push(field);
        records.push(record);
    }
    Ok(records)
}

/// Whether a field has to be quoted to survive [`parse`] unchanged.
fn needs_quotes(field: &str) -> bool {
    field.contains(|c: char| matches!(c, '"' | ',' | '\n' | '\r'))
}

fn write_field(field: &str, out: &mut String) {
    if !needs_quotes(field) {
        out.push_str(field);
        return;
    }
    out.push('"');
    for c in field.chars() {
        if c == '"' {
            out.push_str("\"\"");
        } else {
            out.push(c);
        }
    }
    out.push('"');
}

/// Writes records as CSV with RFC 4180's CRLF terminators. A field is quoted only where it must be,
/// so the common case stays readable in another tool, and the output reads back to the same fields.
pub fn write(records: &[Vec<String>]) -> String {
    let mut out = String::new();
    for record in records {
        for (i, field) in record.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_field(field, &mut out);
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_rows() {
        assert_eq!(parse("a,b,c\nd,e").unwrap(), vec![vec!["a", "b", "c"], vec!["d", "e"]]);
    }

    #[test]
    fn crlf_and_bare_cr_end_a_record() {
        assert_eq!(parse("a,b\r\nc,d\r\n").unwrap(), vec![vec!["a", "b"], vec!["c", "d"]]);
        assert_eq!(parse("a,b\rc,d").unwrap(), vec![vec!["a", "b"], vec!["c", "d"]]);
    }

    #[test]
    fn quoted_fields_hold_commas_and_newlines() {
        let rows = parse("GitHub,https://github.com,\"a,b\",\"line1\nline2\"").unwrap();
        assert_eq!(rows[0][2], "a,b");
        assert_eq!(rows[0][3], "line1\nline2");
    }

    #[test]
    fn doubled_quote_is_one_quote() {
        assert_eq!(parse("\"say \"\"hi\"\"\"").unwrap(), vec![vec!["say \"hi\""]]);
    }

    #[test]
    fn empty_fields_survive_and_are_not_dropped() {
        // ",,," is four empty fields, not three: separators count, not the values between them.
        assert_eq!(
            parse("a,,c,,\n,,,").unwrap(),
            vec![vec!["a", "", "c", "", ""], vec!["", "", "", ""]]
        );
    }

    #[test]
    fn quoted_empty_field_is_still_a_field() {
        assert_eq!(parse("\"\"").unwrap(), vec![vec![""]]);
        assert_eq!(parse("a,\"\",b").unwrap(), vec![vec!["a", "", "b"]]);
    }

    #[test]
    fn byte_order_mark_is_not_part_of_the_first_header() {
        assert_eq!(parse("\u{feff}name,url\nGitHub,x").unwrap(), vec![vec!["name", "url"], vec!["GitHub", "x"]]);
    }

    #[test]
    fn a_file_of_nothing_has_no_rows() {
        assert_eq!(parse("").unwrap(), Vec::<Vec<String>>::new());
        assert_eq!(parse("\r\n").unwrap(), vec![vec![""]]);
    }

    #[test]
    fn a_record_ending_the_file_is_still_a_record() {
        assert_eq!(parse("a,b\r\n").unwrap(), vec![vec!["a", "b"]]);
    }

    #[test]
    fn unterminated_quote_is_an_error_not_a_hang() {
        assert_eq!(parse("a,\"b,c").unwrap_err(), Error::UnterminatedQuote { row: 1 });
        assert_eq!(parse("x\ny\n\"oops").unwrap_err(), Error::UnterminatedQuote { row: 3 });
    }

    #[test]
    fn a_stray_quote_outside_a_quoted_field_is_kept() {
        assert_eq!(parse("a\"b,c").unwrap(), vec![vec!["a\"b", "c"]]);
        assert_eq!(parse("\"ab\"cd,e").unwrap(), vec![vec!["abcd", "e"]]);
    }

    #[test]
    fn newline_inside_quotes_does_not_split_the_record() {
        let rows = parse("note\r\n\"two\nlines\"\r\nlast").unwrap();
        assert_eq!(rows, vec![vec!["note"], vec!["two\nlines"], vec!["last"]]);
    }

    #[test]
    fn non_ascii_survives_the_split() {
        assert_eq!(parse("münchen,café").unwrap(), vec![vec!["münchen", "café"]]);
    }

    #[test]
    fn write_quotes_only_what_needs_it() {
        let out = write(&[vec!["a".into(), "b,c".into(), "d\ne".into(), "f\"g".into()]]);
        assert_eq!(out, "a,\"b,c\",\"d\ne\",\"f\"\"g\"\r\n");
    }

    #[test]
    fn write_then_parse_is_the_identity() {
        let rows: Vec<Vec<String>> = vec![
            vec!["name".into(), "url".into(), "".into(), "p".into(), "note".into()],
            vec!["GitHub".into(), "https://github.com".into(), "a@b.c".into(), "x,\"y".into(), "l1\nl2\r\nl3".into()],
            vec!["".into(), "".into(), "".into(), "".into(), "".into()],
        ];
        assert_eq!(parse(&write(&rows)).unwrap(), rows);
    }
}

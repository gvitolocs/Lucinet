/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! `daily_digest`: the morning report, read out of the two files and ranked.
//!
//! One command answers "what was this browser like to use this week", which is the question a person
//! dogfooding a build has and cannot ask without opening a developer tool. It takes the paths the wiring
//! already has — the error log's file and the directory the daily files sit in — and returns text: what
//! was missing, what threw, what was slow, where it stuttered, and how little memory was left at the
//! worst moment.
//!
//! Two things shape the format. It is read in a terminal, so it is plain text with a `##` in front of
//! each heading rather than a page: the same output answers a question in an issue and a question on the
//! screen. And it ranks rather than lists, because the fortieth row of a table of four hundred hosts is
//! not a finding — the top [`DIGEST_TOP`] of each kind is what a person acts on.
//!
//! The counts are the error log's own: a key written again at 1, 2, 4, 8 is one error that happened
//! eight times, so its repeat lines are folded before anything is added up, exactly as `about:errors`
//! folds them. Nothing here reads a clock. `days` is a count of the newest daily files, and the window
//! the report covers is whatever those files' names say.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::daily::{DailyEvent, daily_files};
use crate::model::{Event, Kind};
use crate::read::collapse;

/// How many rows each ranked list of the report has.
pub const DIGEST_TOP: usize = 10;

/// How many hosts a row names before it says how many there were.
const HOSTS_SHOWN: usize = 3;

/// How wide the name column of a ranked row is: longer names are cut, because the count beside them is
/// the thing that put the row where it is.
const NAME_WIDTH: usize = 40;

/// How wide the host column of a timed table is.
const HOST_WIDTH: usize = 30;

/// A daily file, as its date and where it is.
type Daily = ((i64, u32, u32), PathBuf);

/// What one name — an API, a message — was seen doing.
#[derive(Default)]
struct Tally {
    count: u64,
    /// Per page host: how often it happened there.
    hosts: BTreeMap<String, u64>,
    /// Where it came from, from the first line that said: `app.js:42`, empty when no line did.
    found_at: String,
}

impl Tally {
    fn bump(&mut self, page_host: &str, count: u64, at: &str) {
        self.count = self.count.saturating_add(count);
        *self.hosts.entry(page_host.to_string()).or_insert(0) += count;
        if self.found_at.is_empty() {
            self.found_at = at.to_string();
        }
    }

    /// The row's hosts, worst first and then by name, so that two runs of one file agree.
    fn shown_hosts(&self) -> Vec<String> {
        let mut hosts: Vec<(String, u64)> = self
            .hosts
            .iter()
            .map(|(host, count)| (host.clone(), *count))
            .collect();
        hosts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        hosts
            .into_iter()
            .map(|(host, _)| named_host(&host))
            .collect()
    }
}

/// One host's share of a timed kind: every value it had, so the report can say how bad and how often.
#[derive(Default)]
struct Timings {
    values: Vec<u64>,
}

impl Timings {
    fn add(&mut self, ms: u64) {
        self.values.push(ms);
    }

    /// The value at or below which 95% of this host's fall — the nearest rank, which is a definition a
    /// person can check against the max beside it. On three samples that is the worst of them, which is
    /// what a sample of three deserves.
    fn p95(&mut self) -> u64 {
        if self.values.is_empty() {
            return 0;
        }
        self.values.sort_unstable();
        let at = (self.values.len() * 95).div_ceil(100).saturating_sub(1);
        self.values[at.min(self.values.len() - 1)]
    }

    fn max(&self) -> u64 {
        self.values.iter().copied().max().unwrap_or(0)
    }
}

/// The lines of `errors.jsonl`, folded, with what reading the file cost.
struct Errors {
    /// One event per key, each carrying its folded count.
    events: Vec<Event>,
    lines: usize,
    corrupt: usize,
}

/// Read `path` as an error log. No file is an empty read rather than a failure: the report says it read
/// nothing and goes on with whatever the daily files have.
fn read_errors(path: &Path) -> Errors {
    let mut raw: Vec<Event> = Vec::new();
    let (mut lines, mut corrupt) = (0usize, 0usize);
    if let Ok(file) = File::open(path) {
        for line in BufReader::new(file).lines() {
            let Ok(text) = line else {
                corrupt += 1;
                break;
            };
            if text.trim().is_empty() {
                continue;
            }
            lines += 1;
            match Event::from_line(&text) {
                Some(event) => raw.push(event),
                None => corrupt += 1,
            }
        }
    }
    Errors {
        events: collapse(&raw),
        lines,
        corrupt,
    }
}

/// The daily lines of `files`, oldest event first, so that a report over two days reads in the order
/// they happened. A line that is not a daily event is skipped, as a corrupt error line is.
fn read_daily(files: &[Daily]) -> Vec<DailyEvent> {
    let mut events = Vec::new();
    for (_, path) in files.iter().rev() {
        let Ok(file) = File::open(path) else { continue };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            if let Some(event) = DailyEvent::from_line(&line) {
                events.push(event);
            }
        }
    }
    events.sort_by_key(DailyEvent::t_ms);
    events
}

/// The report, as text.
///
/// `errlog_path` is the `errors.jsonl` to read, `daily_dir` the directory holding the `daily-*.jsonl`,
/// and `days` how many of those files — newest first — are in the window; 0 asks for the error log
/// alone. Neither path existing is an answer and not an error: the report says nothing was recorded,
/// which is true.
pub fn daily_digest(errlog_path: &Path, daily_dir: &Path, days: usize) -> String {
    let errors = read_errors(errlog_path);
    let files: Vec<Daily> = daily_files(daily_dir).into_iter().take(days).collect();
    let daily = read_daily(&files);

    let mut out = String::from("# Lucinet daily digest\n\n");
    out.push_str(&covered(&files, &errors));
    out.push('\n');

    let (mut missing, mut thrown) = (
        BTreeMap::<String, Tally>::new(),
        BTreeMap::<String, Tally>::new(),
    );
    let mut faults: Vec<String> = Vec::new();
    for event in &errors.events {
        let at = where_of(event);
        match event.kind {
            Kind::MissingApi => missing.entry(name(event)).or_default().bump(
                &event.page_host,
                u64::from(event.count),
                &at,
            ),
            Kind::ScriptException => thrown.entry(name(event)).or_default().bump(
                &event.page_host,
                u64::from(event.count),
                &at,
            ),
            // A fault and a page that never came are not a ranking: there are usually one or two of
            // them, and each one is worth its own line and all of its detail.
            Kind::EnginePanic | Kind::PageNeverLoaded => faults.push(format!(
                "  {:>3}x  {}  {}",
                event.count,
                event.kind.label(),
                said(event, &at)
            )),
            _ => {}
        }
    }

    section(
        &mut out,
        "Missing APIs",
        &ranked(&missing),
        "nothing was recorded as missing",
    );
    section(
        &mut out,
        "Script exceptions",
        &ranked(&thrown),
        "no script exception was recorded",
    );
    faults.sort();
    section(
        &mut out,
        "Faults and pages that never loaded",
        &faults.join("\n"),
        "no Lucinet fault, no page that never loaded",
    );

    let (mut slow, mut janked) = (
        BTreeMap::<String, Timings>::new(),
        BTreeMap::<String, Timings>::new(),
    );
    let mut samples = 0usize;
    let mut least: Option<u64> = None;
    for event in &daily {
        if let Some(mib) = event.available_mib() {
            least = Some(least.map_or(mib, |kept| kept.min(mib)));
        }
        match event {
            DailyEvent::SlowLoad { .. } => slow
                .entry(host_of_row(event))
                .or_default()
                .add(event.frame_ms()),
            DailyEvent::JankFrame { .. } => janked
                .entry(host_of_row(event))
                .or_default()
                .add(event.frame_ms()),
            DailyEvent::MemSample { .. } => samples += 1,
        }
    }

    section(
        &mut out,
        "Slow loads",
        &timings(&mut slow),
        "no load reached the slow threshold",
    );
    section(
        &mut out,
        "Jank frames",
        &timings(&mut janked),
        "no frame reached the jank threshold",
    );

    out.push_str("## Memory\n\n");
    out.push_str(&match least {
        Some(mib) => format!("  least available: {mib} MiB, over {samples} sample(s)\n"),
        // Samples taken, none of them a number: the machine would not say, which is a finding of its
        // own on a build whose memory reading is broken.
        None if samples > 0 => format!("  no sample said what was left, of {samples} taken\n"),
        None => "  no memory sample was recorded\n".to_string(),
    });
    out
}

/// The header: what was read, over which days.
fn covered(files: &[Daily], errors: &Errors) -> String {
    let window = match (files.first(), files.last()) {
        (Some(((year, month, day), _)), Some(((last_year, last_month, last_day), _))) => {
            format!(
                "{year:04}-{month:02}-{day:02} back to {last_year:04}-{last_month:02}-{last_day:02}"
            )
        }
        _ => "no daily files".to_string(),
    };
    let lines = match errors.corrupt {
        0 => format!("{} line(s) of the error log", errors.lines),
        corrupt => format!(
            "{} line(s) of the error log, {corrupt} unreadable",
            errors.lines
        ),
    };
    format!(
        "Read {} daily file(s), {window}, and {lines}.\n",
        files.len()
    )
}

/// The order of a ranked table: worst count first, and the name breaking the tie, so that two runs
/// over one file put the rows in the same order. The name's comparison is spelled with the type it
/// compares because the rows carry borrows of it, and `a.cmp(b)` of two borrows reads as comparing
/// the borrows rather than what they point at.
fn ranked_first(one: &(&String, &Tally), other: &(&String, &Tally)) -> Ordering {
    let by_count = other.1.count.cmp(&one.1.count);
    by_count.then(<String as Ord>::cmp(one.0, other.0))
}

/// A tally map as ranked rows, [`ranked_first`]'s order, the top [`DIGEST_TOP`] of them.
fn ranked(tallies: &BTreeMap<String, Tally>) -> String {
    let width = NAME_WIDTH;
    let mut rows: Vec<(&String, &Tally)> = tallies.iter().collect();
    rows.sort_by(ranked_first);
    rows.truncate(DIGEST_TOP);
    let mut out = String::new();
    for (index, (name, tally)) in rows.iter().copied().enumerate() {
        let at = if tally.found_at.is_empty() {
            String::new()
        } else {
            format!("  ({})", tally.found_at)
        };
        out.push_str(&format!(
            "  {:>3}. {:<width$} {:>6}x  {}{at}\n",
            index + 1,
            cut(name, width),
            tally.count,
            host_list(&tally.shown_hosts())
        ));
    }
    out.trim_end().to_string()
}

/// The timed rows: the hosts that were worst, how often and how bad it got. Sorted by the worst single
/// value, because a host that took twelve seconds once is the finding and one that took two seconds
/// thirty times is the weather.
fn timings(table: &mut BTreeMap<String, Timings>) -> String {
    if table.is_empty() {
        return String::new();
    }
    let width = HOST_WIDTH;
    let mut rows: Vec<(String, usize, u64, u64)> = table
        .iter_mut()
        .map(|(host, timings)| {
            (
                host.clone(),
                timings.values.len(),
                timings.p95(),
                timings.max(),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.3.cmp(&a.3).then(b.2.cmp(&a.2)).then(a.0.cmp(&b.0)));
    rows.truncate(DIGEST_TOP);
    let mut out = format!(
        "  {:<width$} {:>7} {:>8} {:>8}",
        "host", "count", "p95 ms", "max ms"
    );
    for (host, count, p95, max) in rows {
        out.push_str(&format!(
            "\n  {:<width$} {:>7} {:>8} {:>8}",
            cut(&host, width),
            count,
            p95,
            max
        ));
    }
    out
}

/// One ranked section, or the sentence that says this kind did not happen.
fn section(out: &mut String, title: &str, body: &str, none: &str) {
    out.push_str(&format!("## {title}\n\n"));
    if body.trim().is_empty() {
        out.push_str(&format!("  {none}\n"));
    } else {
        out.push_str(body);
        out.push('\n');
    }
    out.push('\n');
}

/// A row's hosts: the worst few, then how many more there were.
fn host_list(hosts: &[String]) -> String {
    match hosts.len() {
        0 => "no host".to_string(),
        shown if shown <= HOSTS_SHOWN => hosts.join(", "),
        _ => format!(
            "{}, +{} more",
            hosts[..HOSTS_SHOWN].join(", "),
            hosts.len() - HOSTS_SHOWN
        ),
    }
}

/// A host as a row names it, including the pages that have none — the same row `about:errors` draws.
fn named_host(page_host: &str) -> String {
    if page_host.is_empty() {
        "(no host)".to_string()
    } else {
        page_host.to_string()
    }
}

/// The host a daily row is filed under.
fn host_of_row(event: &DailyEvent) -> String {
    named_host(event.page_host())
}

/// What an error line is called by in a ranked row: the API name or the message the log kept.
fn name(event: &Event) -> String {
    if event.detail.is_empty() {
        event.kind.label().to_string()
    } else {
        event.detail.clone()
    }
}

/// Where a line said it came from, as the row's parenthetical. Empty when the line said nowhere.
fn where_of(event: &Event) -> String {
    match (event.file.as_str(), event.line) {
        ("", 0) => String::new(),
        ("", line) => format!("line {line}"),
        (file, 0) => file.to_string(),
        (file, line) => format!("{file}:{line}"),
    }
}

/// A fault's own words, and the page it happened on.
fn said(event: &Event, at: &str) -> String {
    let host = named_host(&event.page_host);
    match at.is_empty() {
        true => format!("{host}: {}", event.detail),
        false => format!("{} at {at}: {}", host, event.detail),
    }
}

/// First `max` characters, with the mark of a cut on the end when there were more.
fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut kept: String = text.chars().take(max.saturating_sub(1)).collect();
    kept.push('…');
    kept
}

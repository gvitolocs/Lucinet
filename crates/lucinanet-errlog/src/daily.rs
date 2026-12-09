/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The daily dogfooding log: what the browser noticed about itself, and the file it notices it in.
//!
//! `errors.jsonl` answers "what broke on this site". This answers the softer question the person
//! dogfooding the build asks each morning: what was slow, where did it stutter, did the machine run
//! out of room. The answers are numbers and a host, so they cost a line each rather than a page:
//! a load over [`SLOW_LOAD_MS`], a frame over [`JANK_FRAME_US`] of paint and present (at most one per
//! [`JANK_GAP_MS`] per host, because a page that janks every frame janks once here), and one
//! [`DailyEvent::MemSample`] every [`MEM_SAMPLE_MS`].
//!
//! The lines go to `daily-YYYY-MM-DD.jsonl` beside `errors.jsonl`, named for the UTC date they hold,
//! so a day is one file and a report reads the last few of them. [`DailyLog::start`] prunes the days
//! older than [`DAILY_KEEP_DAYS`] on its way in, which is the whole of the retention story: two weeks
//! of a browser's own complaints is a few hundred kilobytes, and anything older is a different build.
//!
//! The privacy rules here are the error log's and stricter. An incognito session gets a log that
//! records nothing — not a filtered file, no file at all, and no directory made to hold one. Every
//! event carries a host and numbers, and there is no field a page's text could be put in: the
//! constructors take the address apart with [`crate::host_of`] and cap what survives at
//! [`DETAIL_MAX_CHARS`], so a caller that hands over a whole URL by mistake leaves the path and the
//! query in the caller's hands and not in the file.
//!
//! Like the rest of the crate this is pure and deterministic: the clock, the profile directory and
//! the incognito flag arrive as arguments, and the thresholds are constants rather than a setting.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::model::DETAIL_MAX_CHARS;
use crate::page::civil_from_days;
use crate::redact::{host_of, redact_detail, truncate};

/// The name every daily file starts with, and the extension it ends with: `daily-2026-12-02.jsonl`.
pub const DAILY_PREFIX: &str = "daily-";
pub const DAILY_SUFFIX: &str = ".jsonl";

/// How many days of daily files survive a start. Older than this is a different build.
pub const DAILY_KEEP_DAYS: u64 = 14;

/// A load at or over this is slow enough to be worth a line.
pub const SLOW_LOAD_MS: u64 = 2_000;

/// A frame at or over this much paint and present is a jank: 50 ms, three frames' worth at 60 Hz.
pub const JANK_FRAME_US: u64 = 50_000;

/// How far apart two jank lines for one host must be, however many frames it drops.
pub const JANK_GAP_MS: u64 = 1_000;

/// How often the engine is asked what the machine has left.
pub const MEM_SAMPLE_MS: u64 = 60_000;

/// What the daily log records. Three kinds, all of them about the browser's own performance and none
/// about what was on the screen while it was slow.
///
/// Build one with the per-kind functions — [`DailyEvent::slow_load`], [`DailyEvent::jank_frame`],
/// [`DailyEvent::mem_sample`] — which is where the thresholds and the host rules are applied. The
/// variants are public so that a reader can match on them, not so that a writer can skip those.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DailyEvent {
    /// A page that took `load_ms` to load, of which the machine had `available_mib` left at the time.
    SlowLoad {
        t_ms: u64,
        page_host: String,
        load_ms: u64,
        available_mib: u64,
    },
    /// A frame whose paint and present together went over [`JANK_FRAME_US`], timed in microseconds as
    /// the engine loop measures them. `copy_us` is the walk of the damage into the window's page, kept
    /// because a frame can be slow there and nowhere else.
    JankFrame {
        t_ms: u64,
        page_host: String,
        paint_us: u64,
        present_us: u64,
        copy_us: u64,
    },
    /// What the machine had left, how many tabs were open and how deep the history was allowed to go.
    MemSample {
        t_ms: u64,
        available_mib: u64,
        tabs: u32,
        history_depth: u64,
    },
}

impl DailyEvent {
    /// A load worth telling about: `None` below [`SLOW_LOAD_MS`], so a fast page costs nothing.
    ///
    /// `page_host` is the host of the page that loaded; `available_mib` is what the machine had left,
    /// or 0 for "the machine would not say", which the report skips rather than reporting an empty
    /// machine.
    pub fn slow_load(
        t_ms: u64,
        page_host: &str,
        load_ms: u64,
        available_mib: u64,
    ) -> Option<DailyEvent> {
        (load_ms >= SLOW_LOAD_MS).then(|| DailyEvent::SlowLoad {
            t_ms,
            page_host: host_field(page_host),
            load_ms,
            available_mib,
        })
    }

    /// A frame worth telling about: `None` below [`JANK_FRAME_US`]. Whether this host has already had
    /// one this second is the writer's business, not the event's — see [`DailyLog::record`].
    pub fn jank_frame(
        t_ms: u64,
        page_host: &str,
        paint_us: u64,
        present_us: u64,
        copy_us: u64,
    ) -> Option<DailyEvent> {
        Self::is_jank(paint_us, present_us).then(|| DailyEvent::JankFrame {
            t_ms,
            page_host: host_field(page_host),
            paint_us,
            present_us,
            copy_us,
        })
    }

    /// Whether a frame's paint and present together are a jank. The engine asks this before it looks
    /// anything up about the page, so that a fast frame costs a comparison and not a call into Servo.
    pub fn is_jank(paint_us: u64, present_us: u64) -> bool {
        paint_us.saturating_add(present_us) >= JANK_FRAME_US
    }

    /// The machine's state: `history_depth` is how many pages back the engine let the session go, and
    /// `tabs` how many were open to keep.
    pub fn mem_sample(t_ms: u64, available_mib: u64, tabs: u32, history_depth: u64) -> DailyEvent {
        DailyEvent::MemSample {
            t_ms,
            available_mib,
            tabs,
            history_depth,
        }
    }

    /// The name in the file. Stable, as [`crate::Kind::as_str`] is: it is what another build reads back.
    pub fn kind(&self) -> &'static str {
        match self {
            DailyEvent::SlowLoad { .. } => "SlowLoad",
            DailyEvent::JankFrame { .. } => "JankFrame",
            DailyEvent::MemSample { .. } => "MemSample",
        }
    }

    pub fn t_ms(&self) -> u64 {
        match self {
            DailyEvent::SlowLoad { t_ms, .. }
            | DailyEvent::JankFrame { t_ms, .. }
            | DailyEvent::MemSample { t_ms, .. } => *t_ms,
        }
    }

    /// The page this happened on, empty for a sample, which is about the machine and not a page.
    pub fn page_host(&self) -> &str {
        match self {
            DailyEvent::SlowLoad { page_host, .. } | DailyEvent::JankFrame { page_host, .. } => {
                page_host
            }
            DailyEvent::MemSample { .. } => "",
        }
    }

    /// The frame's paint and present together, in the milliseconds the report ranks by. 0 for a
    /// sample, which has no frame.
    pub fn frame_ms(&self) -> u64 {
        match self {
            DailyEvent::JankFrame {
                paint_us,
                present_us,
                ..
            } => (paint_us.saturating_add(*present_us)) / 1_000,
            DailyEvent::SlowLoad { load_ms, .. } => *load_ms,
            DailyEvent::MemSample { .. } => 0,
        }
    }

    /// What the machine had left, or `None` for an event that did not look.
    pub fn available_mib(&self) -> Option<u64> {
        match self {
            DailyEvent::SlowLoad { available_mib, .. }
            | DailyEvent::MemSample { available_mib, .. } => {
                (*available_mib > 0).then_some(*available_mib)
            }
            DailyEvent::JankFrame { .. } => None,
        }
    }

    /// One line of the file, no newline: the event's kind, its time, and its numbers.
    pub fn to_line(&self) -> String {
        let value = match self {
            DailyEvent::SlowLoad {
                t_ms,
                page_host,
                load_ms,
                available_mib,
            } => json!({
                "k": "SlowLoad",
                "t_ms": t_ms,
                "page_host": page_host,
                "load_ms": load_ms,
                "available_mib": available_mib,
            }),
            DailyEvent::JankFrame {
                t_ms,
                page_host,
                paint_us,
                present_us,
                copy_us,
            } => json!({
                "k": "JankFrame",
                "t_ms": t_ms,
                "page_host": page_host,
                "paint_us": paint_us,
                "present_us": present_us,
                "copy_us": copy_us,
            }),
            DailyEvent::MemSample {
                t_ms,
                available_mib,
                tabs,
                history_depth,
            } => json!({
                "k": "MemSample",
                "t_ms": t_ms,
                "available_mib": available_mib,
                "tabs": tabs,
                "history_depth": history_depth,
            }),
        };
        // Only a key that is not a string could fail here, and every key above is a literal.
        serde_json::to_string(&value).unwrap_or_default()
    }

    /// One line back. Read leniently, as an error line is: a field that is not there is 0, and only a
    /// line with no kind or no time on it is dropped. A kind this build does not know costs the line,
    /// which is what lets a newer build's daily file sit in an older one's directory unread.
    pub fn from_line(line: &str) -> Option<DailyEvent> {
        let value: Value = serde_json::from_str(line).ok()?;
        let object = value.as_object()?;
        let t_ms = object.get("t_ms")?.as_u64()?;
        let text = |name: &str| {
            object
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let number = |name: &str| object.get(name).and_then(Value::as_u64).unwrap_or(0);
        Some(match object.get("k")?.as_str()? {
            "SlowLoad" => DailyEvent::SlowLoad {
                t_ms,
                page_host: text("page_host"),
                load_ms: number("load_ms"),
                available_mib: number("available_mib"),
            },
            "JankFrame" => DailyEvent::JankFrame {
                t_ms,
                page_host: text("page_host"),
                paint_us: number("paint_us"),
                present_us: number("present_us"),
                copy_us: number("copy_us"),
            },
            "MemSample" => DailyEvent::MemSample {
                t_ms,
                available_mib: number("available_mib"),
                tabs: number("tabs") as u32,
                history_depth: number("history_depth"),
            },
            _ => return None,
        })
    }
}

/// What a host field of the daily file may hold: a host, redacted and at most [`DETAIL_MAX_CHARS`]
/// characters, and nothing that still looks like a path or a query.
///
/// The engine hands over what [`crate::host_of`] already took apart, so this is the second gate rather
/// than the only one: an address that arrives by mistake is read down to its host, and text that is not
/// a host at all — one with a separator or a space left in it — is dropped rather than recorded.
fn host_field(text: &str) -> String {
    let named = if text.contains("://") || text.starts_with("//") {
        host_of(text)
    } else {
        text.trim().to_string()
    };
    let bounded = truncate(&redact_detail(&named), DETAIL_MAX_CHARS);
    if bounded.contains(['/', '\\', '?', '#', '@', ' ']) {
        return String::new();
    }
    bounded
}

/// The UTC date a timestamp falls on, as the `(year, month, day)` a daily file is named for.
pub fn daily_date(t_ms: u64) -> (i64, u32, u32) {
    civil_from_days(i64::try_from(t_ms / 86_400_000).unwrap_or(i64::MAX))
}

/// The name of the file holding one day's lines.
pub fn daily_name(day: (i64, u32, u32)) -> String {
    let (year, month, day) = day;
    format!("{DAILY_PREFIX}{year:04}-{month:02}-{day:02}{DAILY_SUFFIX}")
}

/// The date in a daily file's name, `None` for a name that is not one. A name with a date that cannot
/// be a date — month 13, day 0 — is not ours either, and is left where it is.
pub fn daily_date_of(name: &str) -> Option<(i64, u32, u32)> {
    let rest = name
        .strip_prefix(DAILY_PREFIX)?
        .strip_suffix(DAILY_SUFFIX)?;
    let mut parts = rest.split('-');
    let (year, month, day) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    (parts.next().is_none() && (1..=12).contains(&month) && (1..=31).contains(&day))
        .then_some((year, month, day))
}

/// The daily files under `dir`, newest date first. A directory with none, or one that cannot be read,
/// is an empty list: there is simply nothing to report.
pub fn daily_files(dir: &Path) -> Vec<((i64, u32, u32), PathBuf)> {
    let mut found: Vec<((i64, u32, u32), PathBuf)> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_name()?.to_str()?;
                Some((daily_date_of(name)?, path))
            })
            .collect(),
        Err(_) => return Vec::new(),
    };
    // Newest date first: the report wants the days nearest today, and that is what `days` counts from.
    found.sort_by(|(first, _), (second, _)| second.cmp(first));
    found
}

/// The day's file: open for appending, or `None` when the directory would not take it.
fn open_append(dir: &Path, day: (i64, u32, u32)) -> Option<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(daily_name(day)))
        .ok()
}

/// Take the daily files older than `keep_days` out of `dir`, as of `now_ms`.
///
/// This happens at a start and nowhere else: a run that stays open for a month keeps writing into one
/// day's file, and the day it finally ends prunes the month it is behind. Only names this crate wrote
/// are touched — a file that is not `daily-<date>.jsonl` is somebody else's, and stays.
fn prune(dir: &Path, now_ms: u64, keep_days: u64) {
    let cutoff = daily_date(now_ms.saturating_sub(keep_days.saturating_mul(86_400_000)));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if daily_date_of(&name).is_some_and(|day| day < cutoff) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The daily telemetry log.
///
/// One writer's business, like [`crate::Log`]: no locks, no threads, no clock of its own. It is cheap
/// to hold and safe to call from a loop, and a line costs one small append. Every gate is here — the
/// incognito flag, the thresholds, the jank rate limit — so that the wiring cannot record what this
/// crate would rather not have recorded.
#[derive(Debug)]
pub struct DailyLog {
    /// `None` is a session that records nothing, which is what [`DailyLog::off`] means and the state
    /// an incognito run is started in. Nothing below it is ever looked at, so no byte goes anywhere.
    dir: Option<PathBuf>,
    /// The date the open file holds, so that the first line of a new day moves the file rather than
    /// appending to yesterday's.
    day: Option<(i64, u32, u32)>,
    /// The live file. `None` after a write that would not go, until the next line tries the door again.
    file: Option<File>,
    /// When each host last had a jank line, which is the whole of the rate limit.
    janked: BTreeMap<String, u64>,
}

impl DailyLog {
    /// Start the daily log of a run whose profile is `profile`, begun at `now_ms`, pruning the days it
    /// no longer keeps.
    ///
    /// `incognito` is the first question and it is asked before the directory: an incognito session
    /// records nothing, so it gets a log that writes nothing, and no directory is made on the way to
    /// writing nothing in it. A run with no profile directory is the same shape for the same reason —
    /// there is nowhere for the lines to outlive the process.
    pub fn start(profile: Option<PathBuf>, incognito: bool, now_ms: u64) -> DailyLog {
        if incognito {
            return DailyLog::off();
        }
        let Some(dir) = profile else {
            return DailyLog::off();
        };
        if std::fs::create_dir_all(&dir).is_err() {
            return DailyLog::off();
        }
        prune(&dir, now_ms, DAILY_KEEP_DAYS);
        let day = daily_date(now_ms);
        let file = open_append(&dir, day);
        DailyLog {
            dir: Some(dir),
            day: Some(day),
            file,
            janked: BTreeMap::new(),
        }
    }

    /// A log that records nothing and owns no file: what an incognito session, a memory-only profile
    /// and a directory that could not be made all carry for the rest of the run.
    pub fn off() -> DailyLog {
        DailyLog {
            dir: None,
            day: None,
            file: None,
            janked: BTreeMap::new(),
        }
    }

    /// Whether this log writes nothing at all.
    pub fn is_off(&self) -> bool {
        self.dir.is_none()
    }

    /// Record one event, if it survives the gates: the day's line appended and flushed, or the queue's
    /// worth of nothing. Never fails upward — a daily log that cannot write is a daily log that says
    /// nothing about this day, and the browser keeps its frames.
    pub fn record(&mut self, event: DailyEvent) {
        let Some(dir) = self.dir.clone() else { return };
        if let DailyEvent::JankFrame {
            page_host, t_ms, ..
        } = &event
        {
            // One line a second for one host, however many frames it drops in between: sixty a second
            // would be the file's whole size spent on the noisiest page, and it would say no more than
            // this says. A suppressed jank leaves the clock alone, so the next line is a second after
            // the last one that was written rather than after the last one that was seen.
            if self
                .janked
                .get(page_host)
                .is_some_and(|at| t_ms.saturating_sub(*at) < JANK_GAP_MS)
            {
                return;
            }
            self.janked.insert(page_host.clone(), *t_ms);
        }
        let day = daily_date(event.t_ms());
        if self.day != Some(day) || self.file.is_none() {
            self.day = Some(day);
            self.file = open_append(&dir, day);
        }
        let mut bytes = event.to_line().into_bytes();
        bytes.push(b'\n');
        // Written as an answer rather than acted on inside the borrow: the file the line was owed is
        // the same field that has to be let go when it refuses.
        let kept = match self.file.as_mut() {
            Some(file) => file.write_all(&bytes).is_ok() && file.flush().is_ok(),
            None => false,
        };
        if !kept {
            // A file that refused one line is not carried: the next line opens the day's door again,
            // and a day whose disk went away simply ends up with fewer numbers in it.
            self.file = None;
        }
    }
}

//! What a run says about itself, and how much of it the next run keeps (CO-C074).
//!
//! Three questions the Mac logs of 2026-12-05 could not answer (`LOG-ISSUES.md` #43 and section B):
//!
//! - **Which build wrote this line?** The log said `0.1.0`, every build of the week said `0.1.0`, and the
//!   answer had to be inferred from the binary's mtime and its strings. Now the commit is stamped in at
//!   compile time (`build.rs`) and is the first line of every session.
//! - **Did this session quit or die?** Four of five sessions ended with no page load and no word, which
//!   reads the same as a crash. A session that comes home through [`crate::exit_now`] now writes a
//!   clean-exit line, and one taken by a signal writes the signal first. A log that ends with neither was
//!   taken by something that answers no handler at all — `SIGKILL`, an out-of-memory kill, a power cut —
//!   or by a panic that unwound out of the main thread, which the runtime ends with its own status and no
//!   word from us; `errors.jsonl` and the crash report are where that one leaves its trace. Which is
//!   itself the answer.
//! - **How big does the folder get?** The bundle's launcher writes one `session-<stamp>.log` a start and
//!   nothing ever removed one: 59 files and 237 MB. A start now keeps the newest few, bounded by a count
//!   and by bytes, both settings.
//!
//! Everything here is the run's own record and nothing else: no page's text, no address, no cookie. The
//! lines are one sentence each, so they cost what the log is worth and not what a flood costs it.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The full source commit this build came from, as `build.rs` stamped it: 40 hex, with `-dirty` when the
/// tree held uncommitted changes, or `unknown` for a source with no git in it.
pub const SOURCE_COMMIT: &str = env!("LUCINANET_GIT_COMMIT");

/// The same commit in the twelve characters a line carries, with the same `-dirty` suffix.
pub const SOURCE_STAMP: &str = env!("LUCINANET_GIT_STAMP");

/// The package version, which is `0.1.0` for every build of every week and is therefore the half of the
/// version line that was never the answer.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The build as one phrase: the version and the commit it was built from.
pub fn build_id() -> String {
    format!("{VERSION} commit {SOURCE_STAMP}")
}

/// The first line of a session log, so that any line in it can be traced to a commit.
pub fn build_line() -> String {
    format!("lucinanet: build {}", build_id())
}

/// Whether a session is open: the way out of `--version`, `--help` and a refused option says nothing about
/// ending, because it never started a session that could end.
static OPEN: AtomicBool = AtomicBool::new(false);

/// When the session began, for the one number in the exit line: how long it was open.
static START: OnceLock<Instant> = OnceLock::new();

/// Say which build this is, as the first line of the log, and remember that a session is open.
pub fn begin() {
    if OPEN.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = START.set(Instant::now());
    eprintln!("{}", build_line());
}

/// Whether [`begin`] has run.
pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// How long this session has been open, or zero for a run that never began one.
pub fn uptime() -> Duration {
    START.get().map_or(Duration::ZERO, |start| start.elapsed())
}

/// The last line of a session that ended by itself, through [`crate::exit_now`].
pub fn exit_line(uptime: Duration) -> String {
    format!("lucinanet: exit clean after {} s", uptime.as_secs())
}

/// Say it, unless this run never opened a session: `--version`, `--help` and a refused option end without
/// one, and a log that never began should not claim to have ended.
pub fn close() {
    if !is_open() {
        return;
    }
    eprintln!("{}", exit_line(uptime()));
}

/// One signal a session can be taken by: the number, the name it is called by, and the whole line its
/// handler writes. The line carries its own newline because a handler hands bytes to `write` and cannot
/// build a string.
#[cfg(unix)]
pub struct Crash {
    /// The `SIG*` number, from this platform's own table rather than copied out of a manual.
    pub signal: libc::c_int,
    /// The name, so that a line reads `SIGSEGV` and not `signal 11`.
    pub name: &'static str,
    /// The line, newline included.
    pub line: &'static str,
}

/// The signals a session is taken by. `SIGKILL` and `SIGSTOP` are not among them: they cannot be caught,
/// which is why a log that ends with neither an exit line nor a signal line says what it says.
///
/// A line names the signal rather than numbering it, because the number is not the same signal on both of
/// our platforms — `SIGBUS` is 10 on macOS and 7 on Linux — while the handler is written with the platform's
/// own `libc::SIG*` and cannot go wrong about which one it was called for. A handler that is about to die
/// cannot format the number either: the line has to be bytes it already has.
#[cfg(unix)]
pub const CRASHES: &[Crash] = &[
    Crash {
        signal: libc::SIGHUP,
        name: "SIGHUP",
        line: "lucinanet: signal SIGHUP: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGINT,
        name: "SIGINT",
        line: "lucinanet: signal SIGINT: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGILL,
        name: "SIGILL",
        line: "lucinanet: signal SIGILL: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGABRT,
        name: "SIGABRT",
        line: "lucinanet: signal SIGABRT: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGBUS,
        name: "SIGBUS",
        line: "lucinanet: signal SIGBUS: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGFPE,
        name: "SIGFPE",
        line: "lucinanet: signal SIGFPE: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGSEGV,
        name: "SIGSEGV",
        line: "lucinanet: signal SIGSEGV: the session ended on a signal, not a quit\n",
    },
    Crash {
        signal: libc::SIGTERM,
        name: "SIGTERM",
        line: "lucinanet: signal SIGTERM: the session ended on a signal, not a quit\n",
    },
];

/// The line for a signal this table does not hold: still a signal, still not a quit.
#[cfg(unix)]
const UNLISTED: &str = "lucinanet: signal: the session ended on a signal, not a quit\n";

/// The line for a signal, without the newline a logger adds.
#[cfg(unix)]
pub fn signal_line(signal: libc::c_int) -> &'static str {
    CRASHES
        .iter()
        .find(|crash| crash.signal == signal)
        .map_or(UNLISTED, |crash| crash.line)
        .trim_end_matches('\n')
}

/// The bytes to hand `write(2)` for a signal: the same line, newline kept.
#[cfg(unix)]
pub fn signal_bytes(signal: libc::c_int) -> &'static [u8] {
    CRASHES
        .iter()
        .find(|crash| crash.signal == signal)
        .map_or(UNLISTED.as_bytes(), |crash| crash.line.as_bytes())
}

/// Say which signal took the session, then die of it as the process would have without this handler.
///
/// The handler is the one place a line is written with `write(2)` rather than `eprintln`: a process that died
/// of a `SIGSEGV` inside an allocation cannot afford a formatter that allocates, and an async-signal-safe
/// `write` to stderr is the only call a handler is allowed to make. `stderr` is where the bundle's launcher
/// sends the log (`2>&1`), so this lands in the same file as every other line of the session.
#[cfg(unix)]
extern "C" fn note_signal(
    signal: libc::c_int,
    _info: *mut libc::siginfo_t,
    _context: *mut core::ffi::c_void,
) {
    let line = signal_bytes(signal);
    // SAFETY: `write` is async-signal-safe, the buffer is `'static` and its length is its own, and fd 2 is
    // open for every session the launcher writes (`2>&1`). A short or failed write is silently the loss of a
    // line, which is the most a handler that is about to die can afford to care about.
    unsafe { libc::write(libc::STDERR_FILENO, line.as_ptr().cast(), line.len()) };
    // SAFETY: putting the default handler back and raising the same signal is how a handler lets the process
    // end the way it would have — with the signal's own exit status, and with the core dump where there is one.
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// Install [`note_signal`] for every signal in [`CRASHES`], so that a session taken by one of them says so.
///
/// Called first, before `install_crash_report`'s Juno handlers: where a handler can say more than the signal
/// — the pc and the faulting address on aarch64 Linux — that one wins, and the rest still get a line.
#[cfg(unix)]
pub fn install_signal_notes() {
    for crash in CRASHES {
        // SAFETY: a zeroed `sigaction` whose handler is an `extern "C"` function of the shape `SA_SIGINFO`
        // asks for, installed one signal at a time with no old action read back. The zeroed mask is the empty
        // set, which is what lets a second signal of another kind still arrive, and no `SA_ONSTACK` is needed
        // because the handler touches no stack beyond its own frame.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = note_signal as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO;
            libc::sigaction(crash.signal, &action, std::ptr::null_mut());
        }
    }
}

// --------------------------------------------------------------------------------- the log folder

/// A megabyte, as the settings count them.
const MIB: u64 = 1024 * 1024;

/// The folder under a home directory the bundle's launcher writes its logs in, spelled as
/// `packaging/macos/launcher.sh` spells it.
pub const LOGS_SUBPATH: &str = "Library/Logs/LucinaNet";

/// `Some` on the platform that has that folder. Elsewhere the engine's console goes wherever whoever
/// started it pointed it, so there is no folder of ours to keep.
const LOGS_HOME: Option<&str> = if cfg!(target_os = "macos") {
    Some(LOGS_SUBPATH)
} else {
    None
};

/// What a start keeps when it has no setting to read: the shipped defaults of the two `general.log_keep_*`
/// fields, taken from the settings crate rather than repeated here, so that this module and a written
/// `prefs.json` can never disagree about what a fresh install keeps.
///
/// The count is the answer for an ordinary week — a session log of the capped size is a few tens of
/// kilobytes, so twenty of them is a couple of megabytes — and the bytes are the answer for the session
/// that found a page able to flood it (`LOG-ISSUES.md` #42: one 120 MB file). Both bounds, whichever
/// comes first.
pub fn default_keep() -> Keep {
    let general = lucinanet_settings::General::default();
    Keep {
        sessions: general.log_keep_sessions as usize,
        bytes: u64::from(general.log_keep_mb) * MIB,
    }
}

/// A log written this recently belongs to this run or the one before it: rotation never takes one.
///
/// The newest file is already safe, because it is kept by count, but a clock that stepped backwards (a
/// sleep, an NTP correction, a VM resumed) can make the live log look old — and losing the log of the run
/// that is writing it is the one thing rotation may not do.
pub const LIVE: Duration = Duration::from_secs(60);

/// What one start keeps of the log folder: the newest `sessions` logs, and no more than `bytes` of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keep {
    /// How many sessions survive. At least one always, whatever is set: see [`plan`].
    pub sessions: usize,
    /// The ceiling on the bytes they hold together.
    pub bytes: u64,
}

impl Default for Keep {
    fn default() -> Self {
        default_keep()
    }
}

impl Keep {
    /// What this profile asks: its two `general.log_keep_*` fields, and [`Keep::default`] for a profile with
    /// no file, an unreadable one or one that is not a settings file at all.
    ///
    /// Clamping is the settings crate's job, so a number out of range arrives here already inside the range
    /// the browser can honour.
    pub fn of_prefs(profile: Option<&Path>) -> Keep {
        let Some(text) = profile.and_then(|dir| std::fs::read_to_string(dir.join(PREFS_FILE)).ok())
        else {
            return Self::default();
        };
        match lucinanet_settings::Settings::from_json(&text) {
            Ok((settings, _)) => Keep {
                sessions: settings.general.log_keep_sessions as usize,
                bytes: u64::from(settings.general.log_keep_mb) * MIB,
            },
            Err(_) => Self::default(),
        }
    }
}

/// The settings file in the profile directory the engine handed this run — the same file
/// `crates/lucinanet-servo/src/errlog_glue.rs` reads one field of, read the same way.
const PREFS_FILE: &str = "prefs.json";

/// Where this platform's session logs are, or `None` where there is no folder of ours.
pub fn log_dir() -> Option<PathBuf> {
    log_dir_in(std::env::var_os("HOME").as_ref())
}

/// [`log_dir`], with the environment as a lookup, so the rule runs windowless the way `decide_profile` does.
pub fn log_dir_in(home: Option<&OsString>) -> Option<PathBuf> {
    let under = LOGS_HOME?;
    let home = home
        .map(PathBuf::from)
        .filter(|h| !h.as_os_str().is_empty())?;
    Some(home.join(under))
}

/// One session log the folder holds, as the plan sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogFile {
    /// The name, without the directory: only a name this module recognises is ever a candidate.
    pub name: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// How long ago it was last written.
    pub age: Duration,
}

/// Is `name` one of ours? The launcher writes `session-YYYYMMDD-HHMMSS.log` (from `date +%Y%m%d-%H%M%S`),
/// so the shape is fixed width and zero padded — which is what makes sorting the names sort the times.
/// Anything else in the folder is somebody else's file and is never touched.
pub fn is_session_log(name: &str) -> bool {
    let Some(stamp) = name
        .strip_prefix("session-")
        .and_then(|rest| rest.strip_suffix(".log"))
    else {
        return false;
    };
    let Some((day, clock)) = stamp.split_once('-') else {
        return false;
    };
    digits(day, 8) && digits(clock, 6)
}

/// Exactly `len` ASCII digits.
fn digits(field: &str, len: usize) -> bool {
    field.len() == len && field.bytes().all(|byte| byte.is_ascii_digit())
}

/// Which of `files` a start takes out, newest first.
///
/// A file is kept while both bounds hold: fewer than `sessions` kept so far, and the kept total still
/// inside `bytes`. The walk runs newest to oldest, so the first file that breaks a bound stands at the edge
/// of what the folder may hold and everything behind it goes with it.
///
/// [`LIVE`] outranks both bounds: the file this run is writing stays however large it is, so a start can
/// never eat the log of the session it is starting.
pub fn plan(files: &[LogFile], keep: Keep) -> Vec<String> {
    let mut newest_first: Vec<&LogFile> = files
        .iter()
        .filter(|file| is_session_log(&file.name))
        .collect();
    newest_first.sort_by(|a, b| b.name.cmp(&a.name));

    let mut removed = Vec::new();
    let mut kept = 0usize;
    let mut bytes: u64 = 0;
    for file in newest_first {
        let over_count = kept >= keep.sessions.max(1);
        let over_bytes = bytes.saturating_add(file.bytes) > keep.bytes;
        if file.age >= LIVE && (over_count || over_bytes) {
            removed.push(file.name.clone());
            continue;
        }
        kept += 1;
        bytes = bytes.saturating_add(file.bytes);
    }
    removed
}

/// What a start took out of the log folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// The names it removed.
    pub removed: Vec<String>,
    /// The bytes they held.
    pub bytes: u64,
}

impl Pruned {
    /// Whether nothing went.
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty()
    }
}

/// Take out what [`plan`] names, and say what went.
///
/// Only names [`is_session_log`] recognises are candidates, so a folder holding somebody else's files is
/// left as it was. A file that cannot be removed is left and not reported: rotation that fails is visible
/// in the folder, and is no reason to stop the browser.
pub fn prune(dir: &Path, keep: Keep) -> Pruned {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Pruned::default();
    };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_session_log(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        // A mtime this run cannot read, or one the clock puts ahead of now, is some past session's as far as
        // this run can tell: only a file written inside the last minute is protected as this run's own.
        let age = meta
            .modified()
            .ok()
            .and_then(|when| when.elapsed().ok())
            .unwrap_or(LIVE * 2);
        files.push(LogFile {
            name,
            bytes: meta.len(),
            age,
        });
    }

    let mut pruned = Pruned::default();
    for name in plan(&files, keep) {
        let bytes = files
            .iter()
            .find(|file| file.name == name)
            .map_or(0, |file| file.bytes);
        if std::fs::remove_file(dir.join(&name)).is_ok() {
            pruned.bytes += bytes;
            pruned.removed.push(name);
        }
    }
    pruned
}

/// Keep the log folder to what this profile asks, and say on the log what was taken.
///
/// A start calls it, once the profile is known. Nothing to prune and nowhere to prune are both silent: a
/// person reading tomorrow's log does not want a line about a folder that did what it was asked.
pub fn rotate_at_start(profile: Option<&Path>) {
    let Some(dir) = log_dir() else { return };
    let pruned = prune(&dir, Keep::of_prefs(profile));
    if pruned.is_empty() {
        return;
    }
    eprintln!(
        "lucinanet: log rotation removed {} session log(s), {} KiB freed",
        pruned.removed.len(),
        pruned.bytes / 1024
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn file(name: &str, bytes: u64, age_secs: u64) -> LogFile {
        LogFile {
            name: name.to_owned(),
            bytes,
            age: Duration::from_secs(age_secs),
        }
    }

    /// Ask this repository whether `revision` is one of its commits, and insist that it is.
    fn assert_git_revision(revision: &str) {
        let kind = std::process::Command::new("git")
            .args(["cat-file", "-t", revision])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        assert_eq!(
            kind.as_deref(),
            Some("commit"),
            "{revision} is not a revision of this tree"
        );
    }

    /// The stamp is the commit this tree was built from and not a number somebody typed: without `build.rs`
    /// there is no value to read at all, and a stamp left behind by an old build is caught here rather than
    /// in the logs.
    #[test]
    fn the_session_line_names_the_commit_this_tree_is_on() {
        let head = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|out| out.status.success())
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned());
        let Some(head) = head else {
            // No git to ask: the build says so instead of naming a revision it cannot show.
            assert_eq!(SOURCE_COMMIT, "unknown");
            assert_eq!(build_line(), "lucinanet: build 0.1.0 commit unknown");
            return;
        };
        assert_git_revision(&head);
        // The stamped revision is one this repository holds and not a number somebody typed. It is not
        // necessarily the newest one: a binary says what it was built from, and `HEAD` moves while a built
        // binary does not — which is exactly why the stamp is taken at compile time.
        assert_git_revision(SOURCE_COMMIT.trim_end_matches("-dirty"));

        // Its shape: 40 hex, with `-dirty` the only suffix the stamp is ever allowed to carry.
        let revision = SOURCE_COMMIT.trim_end_matches("-dirty");
        assert_eq!(revision.len(), 40, "{SOURCE_COMMIT} is not a revision");
        assert!(
            revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "{SOURCE_COMMIT}"
        );
        assert!(
            SOURCE_COMMIT == revision || SOURCE_COMMIT.ends_with("-dirty"),
            "{SOURCE_COMMIT} carries a suffix nobody wrote"
        );
        assert!(!SOURCE_COMMIT.ends_with("--dirty"), "{SOURCE_COMMIT}");

        // The short form is the head of the same revision, with the same suffix.
        assert!(
            SOURCE_STAMP.starts_with(&revision[..12]),
            "the stamp {SOURCE_STAMP} is not the head of the commit {SOURCE_COMMIT}"
        );
        assert_eq!(
            SOURCE_STAMP.ends_with("-dirty"),
            SOURCE_COMMIT.ends_with("-dirty"),
            "one of the two says this tree had uncommitted changes and the other does not"
        );
        assert!(
            build_line().starts_with("lucinanet: build "),
            "{}",
            build_line()
        );
    }

    /// The line, the version and the commit, in one greppable shape.
    #[test]
    fn the_build_line_says_which_build_is_talking() {
        assert_eq!(build_line(), format!("lucinanet: build {}", build_id()));
        assert!(build_id().starts_with(VERSION), "{}", build_id());
        assert!(build_id().contains(" commit "), "{}", build_id());
    }

    /// The two lines that answer "quit or died".
    #[test]
    fn a_session_says_how_it_ended() {
        assert_eq!(
            exit_line(Duration::from_secs(7)),
            "lucinanet: exit clean after 7 s"
        );
        assert_eq!(exit_line(Duration::ZERO), "lucinanet: exit clean after 0 s");
        assert!(
            !exit_line(Duration::from_secs(7)).contains("signal"),
            "a quit is not a crash"
        );
        assert!(
            !exit_line(Duration::from_secs(7)).contains("commit"),
            "and does not say it twice"
        );
    }

    /// A signal says which signal, and never reads like a quit.
    #[cfg(unix)]
    #[test]
    fn a_signal_line_names_the_signal_that_took_the_session() {
        assert_eq!(
            signal_line(libc::SIGSEGV),
            "lucinanet: signal SIGSEGV: the session ended on a signal, not a quit"
        );
        assert_eq!(
            signal_line(libc::SIGTERM),
            "lucinanet: signal SIGTERM: the session ended on a signal, not a quit"
        );
        assert!(!signal_line(libc::SIGSEGV).contains("exit clean"));
        // A signal this table does not hold is still a signal and still not a quit.
        assert_eq!(
            signal_line(99),
            "lucinanet: signal: the session ended on a signal, not a quit"
        );
    }

    /// Every line carries the name of the signal its entry is installed for — and never a number, which
    /// means a different signal on macOS than on Linux — no signal is listed twice, and the bytes a handler
    /// writes are the same line a logger prints.
    #[cfg(unix)]
    #[test]
    fn every_signal_line_names_the_signal_it_is_written_for() {
        let mut seen: Vec<libc::c_int> = Vec::new();
        for crash in CRASHES {
            assert!(
                crash
                    .line
                    .starts_with(&format!("lucinanet: signal {}: ", crash.name)),
                "{} says something else than {}",
                crash.line,
                crash.name
            );
            assert!(
                !crash.line.contains(&crash.signal.to_string()),
                "{} carries the number {} , which is not this signal on the other platform",
                crash.line,
                crash.signal
            );
            assert!(
                crash.line.ends_with('\n'),
                "a handler writes these bytes itself: {}",
                crash.line
            );
            assert_eq!(signal_bytes(crash.signal), crash.line.as_bytes());
            assert_eq!(signal_line(crash.signal), crash.line.trim_end_matches('\n'));
            assert!(
                !seen.contains(&crash.signal),
                "{} is listed twice",
                crash.signal
            );
            seen.push(crash.signal);
        }
        for wanted in [
            libc::SIGSEGV,
            libc::SIGABRT,
            libc::SIGILL,
            libc::SIGBUS,
            libc::SIGFPE,
            libc::SIGTERM,
            libc::SIGHUP,
        ] {
            assert!(seen.contains(&wanted), "{wanted} is not covered");
        }
        assert!(
            !seen.contains(&libc::SIGKILL),
            "SIGKILL cannot be caught, so it is not here"
        );
        assert_eq!(signal_bytes(99), UNLISTED.as_bytes());
        assert_eq!(signal_line(99), UNLISTED.trim_end_matches('\n'));
    }

    /// The rule here and the launcher there must not disagree about where the logs are, or rotation prunes
    /// a folder nobody writes in.
    #[test]
    fn the_log_folder_is_the_one_the_launcher_writes() {
        let launcher = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packaging/macos/launcher.sh"
        );
        let script =
            std::fs::read_to_string(launcher).expect("the bundle's launcher is in this tree");
        assert!(
            script.contains(&format!("logs=\"$HOME/{LOGS_SUBPATH}\"")),
            "the launcher no longer writes $HOME/{LOGS_SUBPATH}, so the rule here is stale"
        );
        assert!(
            script.contains("session-"),
            "and no longer names the files this module prunes"
        );
    }

    #[test]
    fn a_home_that_is_not_there_names_no_folder() {
        assert_eq!(log_dir_in(None), None);
        assert_eq!(log_dir_in(Some(&OsString::from(""))), None);
        #[cfg(target_os = "macos")]
        assert_eq!(
            log_dir_in(Some(&OsString::from("/Users/nez"))),
            Some(PathBuf::from("/Users/nez/Library/Logs/LucinaNet"))
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            log_dir_in(Some(&OsString::from("/home/nez"))),
            None,
            "off the Mac there is no folder of ours"
        );
    }

    /// Only the launcher's own names are candidates, so a folder of somebody else's files loses nothing.
    #[test]
    fn only_a_log_the_launcher_named_is_a_candidate() {
        for ours in ["session-20261204-132301.log", "session-20261113-000000.log"] {
            assert!(is_session_log(ours), "{ours}");
        }
        for not_ours in [
            "session-20261204-132301.log.bak",
            "session-20261204-13230.log",
            "session-2026120-132301.log",
            "session-20261204132301.log",
            "session-20261204-13:23:01.log",
            "session-20261204-132301.txt",
            "session-20261204-132301.log-20261205",
            "errors.jsonl",
            "daily-2026-12-04.jsonl",
            "session-.log",
            "Session-20261204-132301.log",
            "../../etc/passwd",
            "session-20261204-132301.log/",
        ] {
            assert!(!is_session_log(not_ours), "{not_ours}");
        }
    }

    /// The count bound: the newest N stay and everything older goes.
    #[test]
    fn a_start_keeps_the_newest_sessions_and_takes_the_rest() {
        let files: Vec<LogFile> = (0..5)
            .map(|day| file(&format!("session-2026120{day}-100000.log"), 1_000, 3_600))
            .collect();
        let removed = plan(
            &files,
            Keep {
                sessions: 2,
                bytes: 100 * MIB,
            },
        );
        assert_eq!(
            removed,
            vec![
                "session-20261202-100000.log".to_owned(),
                "session-20261201-100000.log".to_owned(),
                "session-20261200-100000.log".to_owned()
            ],
            "the rest go, oldest first"
        );
    }

    /// The byte bound, which is the one that matters after a flooded session: the newest logs stay until the
    /// kept total would pass the ceiling, and everything older goes whatever its count.
    #[test]
    fn a_start_keeps_no_more_than_the_bytes_it_was_given() {
        let files = vec![
            file("session-20261204-100000.log", 60 * MIB, 3_600),
            file("session-20261203-100000.log", 30 * MIB, 86_400),
            file("session-20261202-100000.log", 30 * MIB, 172_800),
            file("session-20261201-100000.log", 20 * MIB, 259_200),
        ];
        // 140 MB of logs asked to fit in 140 MB: the whole folder is the ceiling and nothing goes.
        assert!(
            plan(
                &files,
                Keep {
                    sessions: 20,
                    bytes: 140 * MIB
                }
            )
            .is_empty(),
            "the ceiling is inclusive"
        );
        // The same folder at 100 MB: 60 + 30 fits, the next 30 does not, and the oldest goes with it.
        assert_eq!(
            plan(
                &files,
                Keep {
                    sessions: 20,
                    bytes: 100 * MIB
                }
            ),
            vec![
                "session-20261202-100000.log".to_owned(),
                "session-20261201-100000.log".to_owned()
            ]
        );
        // At 61 MB even the second-newest log does not fit beside the flooded one.
        assert_eq!(
            plan(
                &files,
                Keep {
                    sessions: 20,
                    bytes: 61 * MIB
                }
            ),
            vec![
                "session-20261203-100000.log".to_owned(),
                "session-20261202-100000.log".to_owned(),
                "session-20261201-100000.log".to_owned()
            ]
        );
        // The count is a bound too, and the tighter of the two wins: three of these would be kept by bytes.
        assert_eq!(
            plan(
                &files,
                Keep {
                    sessions: 1,
                    bytes: 140 * MIB
                }
            ),
            vec![
                "session-20261203-100000.log".to_owned(),
                "session-20261202-100000.log".to_owned(),
                "session-20261201-100000.log".to_owned()
            ]
        );
    }

    /// The live log survives both bounds, and a flooded one survives being the only thing over the ceiling.
    #[test]
    fn the_log_this_run_is_writing_is_never_taken() {
        let keep = Keep {
            sessions: 1,
            bytes: 10 * MIB,
        };
        let live = file("session-20261204-100000.log", 120 * MIB, 5);
        assert_eq!(
            plan(
                &[
                    live.clone(),
                    file("session-20261203-100000.log", 1_000, 86_400)
                ],
                keep
            ),
            vec!["session-20261203-100000.log".to_owned()]
        );
        assert!(
            plan(&[live], keep).is_empty(),
            "a run does not delete the log it is writing"
        );
    }

    /// A ceiling of nothing still leaves one log, which is the one a person needs to read.
    #[test]
    fn no_ceiling_still_leaves_the_newest_log() {
        let files = vec![
            file("session-20261204-100000.log", 5_000, 1),
            file("session-20261203-100000.log", 5_000, 86_400),
        ];
        assert_eq!(
            plan(
                &files,
                Keep {
                    sessions: 0,
                    bytes: 0
                }
            ),
            vec!["session-20261203-100000.log".to_owned()]
        );
    }

    /// What the plan names is what goes, and what it does not name is still there afterwards.
    #[test]
    fn pruning_a_folder_takes_exactly_what_the_plan_named() {
        let dir = std::env::temp_dir().join(format!("lucinanet-rotate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a folder to prune");
        let keep = Keep {
            sessions: 2,
            bytes: 100 * MIB,
        };
        let names = [
            "session-20261202-100000.log",
            "session-20261203-100000.log",
            "session-20261204-100000.log",
        ];
        for name in names {
            std::fs::write(dir.join(name), "xxx").expect("a log to prune");
        }
        std::fs::write(dir.join("notes.txt"), b"keep me").expect("somebody else's file");
        // Old enough to be a past session: the live guard is the one thing a test cannot fake with a name.
        for name in names {
            age(&dir.join(name), Duration::from_secs(3 * 86_400));
        }

        let pruned = prune(&dir, keep);
        assert_eq!(
            pruned.removed,
            vec!["session-20261202-100000.log".to_owned()]
        );
        assert_eq!(pruned.bytes, 3);
        assert!(
            Path::new(&dir.join("notes.txt")).exists(),
            "a file that is not ours stays"
        );
        assert_eq!(
            std::fs::read_dir(&dir).expect("the folder").count(),
            3,
            "two logs and the note"
        );

        // No folder, and a folder of nothing ours, are not failures.
        assert_eq!(prune(&dir.join("nope"), keep), Pruned::default());
        std::fs::remove_dir_all(&dir).expect("the throwaway folder goes back");
    }

    /// Put a file's mtime in the past, so that the test does not wait three days for it to look old.
    fn age(path: &Path, ago: Duration) {
        let when = SystemTime::now() - ago;
        let log = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("the log to age");
        log.set_times(std::fs::FileTimes::new().set_modified(when))
            .expect("a mtime that can be set");
    }

    /// The defaults, and what a profile that says something says.
    #[test]
    fn a_profile_can_ask_for_more_or_less_than_the_default() {
        let shipped = lucinanet_settings::General::default();
        assert_eq!(
            Keep::default().sessions,
            shipped.log_keep_sessions as usize,
            "the count is the setting's"
        );
        assert_eq!(
            Keep::default().bytes,
            u64::from(shipped.log_keep_mb) * MIB,
            "and so are the bytes"
        );
        assert_eq!(
            Keep::of_prefs(None),
            Keep::default(),
            "no profile is the default"
        );

        let dir = std::env::temp_dir().join(format!("lucinanet-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a throwaway profile");
        std::fs::write(
            dir.join(PREFS_FILE),
            r#"{"version":1,"general":{"log_keep_sessions":3,"log_keep_mb":5}}"#,
        )
        .expect("a prefs.json");
        assert_eq!(
            Keep::of_prefs(Some(&dir)),
            Keep {
                sessions: 3,
                bytes: 5 * MIB
            }
        );
        assert_eq!(
            Keep::of_prefs(Some(&dir)).bytes,
            5 * 1024 * 1024,
            "the setting counts megabytes"
        );

        // A file that is not a settings file is the default, and not a panic.
        std::fs::write(dir.join(PREFS_FILE), "not json at all").expect("a broken prefs.json");
        assert_eq!(Keep::of_prefs(Some(&dir)), Keep::default());
        std::fs::remove_dir_all(&dir).expect("the throwaway profile goes back");
    }
}

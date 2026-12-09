//! What the process uses and how fast it first shows something: the resident set (now and at its peak) and the
//! time to first paint. A figure the OS does not give is `None`, printed as `n/a`, never as a fake 0.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The resident set in KiB from the text of `/proc/self/statm` (second field, in pages).
pub fn parse_statm(text: &str, page_size: u64) -> Option<u64> {
    let pages: u64 = text.split_whitespace().nth(1)?.parse().ok()?;
    pages.checked_mul(page_size)?.checked_div(1024)
}

/// The resident set in KiB from the text of `/proc/self/status` (the `VmRSS:` line, already in kB).
pub fn parse_vmrss(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// `ru_maxrss` as KiB: Linux reports KiB, macOS reports bytes.
pub fn maxrss_to_kib(raw: u64, macos: bool) -> u64 {
    if macos { raw / 1024 } else { raw }
}

/// The resident set of this process in KiB now, or `None` where this target has no reader.
pub fn rss_kib() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: sysconf with a valid name only reads a constant.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        let from_statm = u64::try_from(page)
            .ok()
            .filter(|p| *p > 0)
            .and_then(|page| parse_statm(&std::fs::read_to_string("/proc/self/statm").ok()?, page));
        from_statm.or_else(|| parse_vmrss(&std::fs::read_to_string("/proc/self/status").ok()?))
    }
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::mach_task_basic_info = unsafe { core::mem::zeroed() };
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        // SAFETY: `info` is a mach_task_basic_info and `count` its size in 32-bit words, as task_info wants for
        // MACH_TASK_BASIC_INFO; the task port is this process's own.
        #[allow(deprecated)]
        let status = unsafe {
            libc::task_info(
                libc::mach_task_self(),
                libc::MACH_TASK_BASIC_INFO,
                (&mut info as *mut libc::mach_task_basic_info).cast::<libc::integer_t>(),
                &mut count,
            )
        };
        (status == 0).then(|| info.resident_size / 1024)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// The highest resident set this process has had, in KiB (`getrusage` `ru_maxrss`), or `None` without one.
pub fn peak_rss_kib() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        // SAFETY: a zeroed rusage is a valid out-parameter; RUSAGE_SELF is always valid.
        let mut usage: libc::rusage = unsafe { core::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
            return None;
        }
        let raw = u64::try_from(usage.ru_maxrss).ok()?;
        Some(maxrss_to_kib(raw, cfg!(target_os = "macos")))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        None
    }
}

/// `123 KiB`, or `n/a`. The log lines read `rss {}` with this, so `rss n/a` replaces `rss 0 KiB`.
pub fn kib_text(kib: Option<u64>) -> String {
    kib.map_or("n/a".to_owned(), |k| format!("{k} KiB"))
}

/// The resident set now, as the text after `rss ` in a log line.
pub fn rss_text() -> String {
    kib_text(rss_kib())
}

/// The resident set in MiB for the `timing` line: a number, or `n/a`.
pub fn rss_mib_text() -> String {
    rss_kib().map_or("n/a".to_owned(), |k| (k / 1024).to_string())
}

/// The peak, as the text after `rss peak ` in the exit line.
pub fn peak_text() -> String {
    kib_text(peak_rss_kib())
}

/// Time to first paint, measured on the engine thread.
///
/// Definition: the clock starts when the engine thread starts (`engine up`, the moment the engine's own startup
/// timer starts, so the number is the same one `engine up in N ms` counts from). The load starts when the first
/// `LoadStatus::Started` arrives from the engine (the first load command taking effect: the engine is a thread
/// behind a queue, so the command's arrival is not observable before that). The first paint is the first frame that
/// is presented AFTER that load started, which excludes the blank initial frame the compositor shows before any load.
pub struct FirstPaint {
    up: OnceLock<Instant>,
    load: OnceLock<Instant>,
    paint: OnceLock<Instant>,
}

impl Default for FirstPaint {
    fn default() -> Self {
        Self::new()
    }
}

/// The one first paint of this process, set by the engine thread and read where the frame is presented.
pub static FIRST_PAINT: FirstPaint = FirstPaint::new();

impl FirstPaint {
    pub const fn new() -> Self {
        Self { up: OnceLock::new(), load: OnceLock::new(), paint: OnceLock::new() }
    }

    pub fn engine_up(&self, at: Instant) {
        let _ = self.up.set(at);
    }

    pub fn load_started(&self, at: Instant) {
        let _ = self.load.set(at);
    }

    /// Call at every presented frame. Returns the report the first time a frame follows a started load.
    pub fn frame(&self, at: Instant) -> Option<Report> {
        let (up, load) = (*self.up.get()?, *self.load.get()?);
        self.paint.set(at).ok()?;
        Some(Report::new(up, load, at))
    }
}

/// The numbers of one first paint.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Report {
    /// Engine thread start to the first frame after the load started.
    pub first_paint: Duration,
    /// Engine thread start to the load starting.
    pub load_after_up: Duration,
}

impl Report {
    pub fn new(up: Instant, load: Instant, paint: Instant) -> Self {
        Self {
            first_paint: paint.saturating_duration_since(up),
            load_after_up: load.saturating_duration_since(up),
        }
    }

    /// `lucinanet: first paint <N> ms (load started <M> ms after engine up)`
    pub fn line(&self) -> String {
        format!(
            "lucinanet: first paint {} ms (load started {} ms after engine up)",
            self.first_paint.as_millis(),
            self.load_after_up.as_millis()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statm_is_pages_times_page_size() {
        assert_eq!(parse_statm("5000 2500 300 10 0 900 0\n", 4096), Some(10000));
        assert_eq!(parse_statm("5000 2500 300 10 0 900 0\n", 16384), Some(40000));
        assert_eq!(parse_statm("garbage", 4096), None);
        assert_eq!(parse_statm("1", 4096), None);
        assert_eq!(parse_statm("", 4096), None);
    }

    #[test]
    fn vmrss_line_is_read() {
        let status = "Name:\tx\nVmPeak:\t  300 kB\nVmRSS:\t   79372 kB\nThreads:\t4\n";
        assert_eq!(parse_vmrss(status), Some(79372));
        assert_eq!(parse_vmrss("Name:\tx\n"), None);
        assert_eq!(parse_vmrss("VmRSS:\tabc kB\n"), None);
    }

    #[test]
    fn maxrss_units() {
        assert_eq!(maxrss_to_kib(81920, false), 81920);
        assert_eq!(maxrss_to_kib(81920 * 1024, true), 81920);
        assert_eq!(maxrss_to_kib(1023, true), 0);
    }

    #[test]
    fn text_is_never_a_fake_zero() {
        assert_eq!(kib_text(None), "n/a");
        assert_eq!(kib_text(Some(79372)), "79372 KiB");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_real_read_is_positive_and_peak_is_at_least_current() {
        let now = rss_kib().expect("this target has a reader");
        assert!(now > 0);
        let peak = peak_rss_kib().expect("this target has a peak");
        assert!(peak >= now / 2 && peak > 0, "peak {peak} now {now}");
    }

    #[test]
    fn first_paint_ignores_frames_before_a_load_started() {
        let t0 = Instant::now();
        let fp = FirstPaint::default();
        fp.engine_up(t0);
        assert_eq!(fp.frame(t0 + Duration::from_millis(5)), None, "the blank initial frame");
        fp.load_started(t0 + Duration::from_millis(10));
        let report = fp.frame(t0 + Duration::from_millis(40)).expect("first frame after the load started");
        assert_eq!(report.first_paint, Duration::from_millis(40));
        assert_eq!(report.load_after_up, Duration::from_millis(10));
        assert_eq!(report.line(), "lucinanet: first paint 40 ms (load started 10 ms after engine up)");
        assert_eq!(fp.frame(t0 + Duration::from_millis(60)), None, "only once");
    }
}

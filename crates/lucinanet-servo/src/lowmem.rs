//! The browser's last resort when the machine is running out of memory: what it gives up, in which order, and
//! when it gives up on the page and quits.
//!
//! LN-C164 (a tracked flaw): on Outlook Web the resident set climbed to 2204 MiB and the watchdog quit. The steps it
//! took in the minute before did nothing, which is why the journal showed 1848 MiB still resident after "freeing
//! caches" and "closing the page":
//!
//! - the purge ran against one arena only. `4096` and `4097` are jemalloc's own sentinels (`MALLCTL_ARENAS_ALL` and
//!   `MALLCTL_ARENAS_DESTROYED`), so the calls were accepted rather than refused - but the reclaim was missing the
//!   rest of what makes a purge give pages back: no `thread.tcache.flush` (objects a thread had freed were still
//!   sitting in its cache, not in an arena), and no `decay` (a purge only drops pages jemalloc had already decided
//!   were free, leaving the dirty ones waiting on the `dirty_decay_ms`/`muzzy_decay_ms` timers). Every arena in
//!   `arenas.narenas` is now purged *and* decayed, by the count jemalloc itself gives, and a refused arena is
//!   reported rather than counted as reclaimed.
//! - the counters were read stale: `stats.resident` and `arena.<i>.dirty` are cached against jemalloc's epoch, so
//!   a purge could run and the "before" and "after" figures be identical. `advance_epoch` bumps the epoch before
//!   and after the reclaim, and a read whose bump was refused returns `None` rather than the stale figure. No glibc
//!   `malloc_trim(0)`: `tikv-jemalloc-sys` interposes `malloc`/`free` process-wide, so the C/system allocations live
//!   in jemalloc's arenas too and trimming glibc's heap under them is unsafe.
//! - the quit was taken in the same pass as the close (both lines at 22:37:12), so the reclamation the close had
//!   just asked for was never measured. The browser now waits `RECLAIM_GRACE` and asks again before it quits, and
//!   the shown page is never the first thing given up while a background tab can be discarded in its place
//!   (Chromium's `TabManager` / `UrgentPageDiscardingPolicy`): caches → background tabs → the shown page → quit.
//!   The quit also requires the browser to be a material contributor (`MATERIAL_RSS_MIB`), so a dip another app
//!   caused on the machine never kills a small browser.
//! - Both steps that navigate to `about:blank` - the background discard and the close - freed nothing of their own
//!   accord: the document being navigated away from goes into the session history - Servo's BFCache keeps the pages
//!   behind Back and Forward alive - so the navigation that was meant to drop the page dropped it into a container
//!   that held it. Each step now holds the history at 0 (`State::history_held`) for as long as the memory is short,
//!   and `engine.rs` puts that depth in place *before* the navigations are issued.
//! - the episode reset only at the top line, so a browser oscillating between 150 and 500 MiB kept a `closed_at`
//!   from a close whose grace had long since run out during the recovery, and the next dip quit on that stale
//!   timestamp. The page steps now reset at their own line, so a later dip starts a fresh ladder.
//!
//! The decisions are pure - a step, given what is left, what is open behind the shown tab, what the browser itself
//! holds and when the last step happened - so they are tested without an engine. The jemalloc calls behind them are
//! at the bottom of this file.

use std::ffi::{CStr, CString};
use std::time::{Duration, Instant};

/// Below this the caches go.
pub const FREE_CACHES_MIB: u64 = 500;
/// Below this the page goes - and, since LN-C164, below this a background tab is discarded in its place first.
pub const CLOSE_PAGE_MIB: u64 = 300;
/// Below this the browser goes.
pub const QUIT_MIB: u64 = 150;
/// The browser has to be holding at least this much before `Step::Quit` is taken (Chromium's own guard against
/// discarding a page a trivial process is not responsible for): a dip this machine did not cause is no reason to
/// throw a small browser away.
pub const MATERIAL_RSS_MIB: u64 = 256;
/// How long the reclamation a step asked for is given before the next one escalates: the pages have to be freed,
/// the arenas purged and the machine asked again, and a page that is still being torn down says nothing about
/// whether any of that worked. Juno has no swap and no OOM killer, so the quit is real; it is only never taken
/// in the same breath as the step it follows.
pub const RECLAIM_GRACE: Duration = Duration::from_secs(5);

/// `LUCINANET_LOW_MEMORY_SCALE`, which moves all three lines for an experiment; unset or not a number is 1, and 1 is
/// the floor ([`clamp`]).
pub fn scale() -> u64 {
    clamp(std::env::var("LUCINANET_LOW_MEMORY_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1))
}

/// The scale's floor is 1: `LUCINANET_LOW_MEMORY_SCALE=0` would multiply all three lines down to 0 MiB, so
/// `available_mib >= 0` always held and the watchdog silently stopped watching.
fn clamp(raw: u64) -> u64 {
    raw.max(1)
}

/// What has been given up already, so that no step is taken twice while the machine stays short.
#[derive(Default, Debug, PartialEq)]
pub struct State {
    caches_freed: bool,
    /// Background tabs were discarded for memory. They reload on focus; the shown page is only closed once the
    /// discard's grace has run its course, so it is never given up before what was behind it.
    background_discarded: bool,
    page_closed: bool,
    /// When the background tabs were discarded: the grace clock the close is measured against.
    discarded_at: Option<Instant>,
    /// When the page was closed: the grace clock the quit is measured against.
    closed_at: Option<Instant>,
    /// The session history is dropped for the discard and for the close and stays dropped until the memory is back:
    /// the pages kept behind Back and Forward are what those steps are for, and a navigation that keeps them keeps
    /// alive the documents the watchdog was trying to free.
    history_held: bool,
}

impl State {
    /// Whether the session history is still held at 0. `HistoryDepth` in `engine.rs` follows this: while it is true
    /// the depth is 0, so no kept page comes back with the next navigation.
    pub fn history_held(&self) -> bool {
        self.history_held
    }

    /// Whether the reclamation a background discard asked for has been given its time: `true` when nothing was ever
    /// discarded (a browser with a single tab has no background tab to give up, so it goes straight to the page),
    /// `true` once `RECLAIM_GRACE` has passed since the discard, `false` while it is still landing.
    fn given_discard_its_time(&self, now: Instant) -> bool {
        self.discarded_at.is_none_or(|at| now.saturating_duration_since(at) >= RECLAIM_GRACE)
    }

    /// The background discard gave up nothing after all - every tab behind the shown one was already a blank shell -
    /// so no reclamation was asked for and the grace is waiting for something that never ran. Forget the discard and
    /// let a later pass take the step again.
    pub fn undo_background_discard(&mut self) {
        self.background_discarded = false;
        self.discarded_at = None;
    }
}

/// What one pass of the watchdog does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Free the engine's caches and return what the allocator holds.
    FreeCaches,
    /// Discard the background tabs: drop their pages but keep their address on the tab, and reload each on focus.
    /// Taken before `ClosePage`, so the tab in front of the person is never the first thing given up while there
    /// is something behind it to discard (`TabManager` / `UrgentPageDiscardingPolicy`). Like `ClosePage` it holds the
    /// session history at 0, because it navigates too.
    DiscardBackgroundTabs,
    /// Close the shown page. The pages kept behind Back and Forward go with it: the session history is dropped
    /// first, or the navigation puts the heavy document into history and keeps it alive instead of freeing it.
    ClosePage,
    /// The last step ran less than `RECLAIM_GRACE` ago and the machine is still short: ask again before escalating.
    Waiting,
    /// Nothing to give up this pass.
    Nothing,
    /// Below `QUIT_MIB`, the close's grace elapsed and the browser is a material contributor: better the browser
    /// than the whole machine.
    Quit,
}

/// One pass of the watchdog, and the only place its order is decided.
///
/// `available_mib` is one sample of the machine, taken this pass; `now` is the same instant, so a test can put the
/// steps at any distance from one another. `has_background_tabs` says whether a live page sits behind the shown
/// one that could be discarded instead of it; `process_rss_mib` is what the browser itself holds, the guard against
/// quitting for a dip another app caused. The scale moves the three lines together.
pub fn step(
    state: &mut State,
    available_mib: u64,
    scale: u64,
    has_background_tabs: bool,
    process_rss_mib: u64,
    now: Instant,
) -> Step {
    if available_mib >= FREE_CACHES_MIB.saturating_mul(scale) {
        // Memory is back: what was given up is given up no more, and the next short pass starts over.
        *state = State::default();
        return Step::Nothing;
    }
    // Past the line the page steps work below, but not yet back to the caches': the browser has recovered enough that
    // the page it gave up is not what is short now, so the close and the discard are given up no more and the history
    // comes back — while the caches, which cost nothing to leave given up, stay gone until the line above. Without
    // this, an oscillation between the quit and close lines kept a `closed_at` whose grace ran out during the
    // recovery, and the next dip escalated straight to a quit on a timestamp that no longer meant anything.
    if available_mib >= CLOSE_PAGE_MIB.saturating_mul(scale) {
        state.page_closed = false;
        state.closed_at = None;
        state.background_discarded = false;
        state.discarded_at = None;
        state.history_held = false;
    }
    if !state.caches_freed {
        state.caches_freed = true;
        return Step::FreeCaches;
    }
    // Below the close line. The shown page is never given up first while a background tab can go in its place.
    if available_mib < CLOSE_PAGE_MIB.saturating_mul(scale) {
        if has_background_tabs && !state.background_discarded {
            state.background_discarded = true;
            state.discarded_at = Some(now);
            // The discard navigates too, so it holds the history exactly as the close does: the pages behind Back and
            // Forward are what it is on its way to dropping, and a navigation that keeps them keeps the document the
            // watchdog was trying to free.
            state.history_held = true;
            return Step::DiscardBackgroundTabs;
        }
        // Nothing behind the shown tab to discard, or the discard has had its grace: the page itself goes.
        if !state.page_closed && state.given_discard_its_time(now) {
            state.page_closed = true;
            state.closed_at = Some(now);
            state.history_held = true;
            return Step::ClosePage;
        }
    }
    if available_mib >= QUIT_MIB.saturating_mul(scale) {
        return Step::Nothing;
    }
    // Below the quit line. Three guards before throwing the browser away: the discard's reclamation has had its
    // time, the close has actually run and had its own grace, and the browser is a material contributor.
    if state.background_discarded && !state.page_closed && !state.given_discard_its_time(now) {
        return Step::Waiting;
    }
    match state.closed_at {
        // The close is recent: its pages may still be on their way back, and quitting now would throw the
        // browser away for a memory figure that is about to change.
        Some(at) if now.saturating_duration_since(at) < RECLAIM_GRACE => Step::Waiting,
        // The close has had its time. But a browser holding little of the machine is not what ran it short — let
        // the machine recover rather than quit for another app's allocation.
        Some(_) if process_rss_mib < MATERIAL_RSS_MIB => Step::Nothing,
        Some(_) => Step::Quit,
        // Never closed the shown page yet (a background discard still landing): nothing has been given up that a
        // quit would be for.
        None => Step::Nothing,
    }
}

/// How many arenas jemalloc has, from `arenas.narenas`, or `None` where the read fails.
pub fn arena_count() -> Option<u32> {
    let mut arenas: u32 = 0;
    let mut len = std::mem::size_of::<u32>();
    // SAFETY: `arenas.narenas` is an `unsigned`, which `arenas` holds and `len` says it holds, and a read takes no
    // new value.
    let code = unsafe { read(c"arenas.narenas", (&mut arenas as *mut u32).cast(), &mut len) };
    (code == 0).then_some(arenas)
}

/// Bumps jemalloc's statistics epoch so the cached `stats.*` and `arena.*.*` counters are refreshed. Without this
/// the "before" and "after" figures of a purge are read from the last epoch and can be identical even though the
/// purge returned pages — the incident this replaces could not tell reclaim from no-reclaim for exactly this reason.
/// Returns whether jemalloc accepted the bump.
pub fn advance_epoch() -> bool {
    // Two distinct variables, not one handed to the call twice: as in and out the same field aliases (UB), and
    // because it starts at 0 it writes 0 back, which does not advance jemalloc's epoch at all. Writing 1 is the
    // documented bump, and the old value comes back in `old`.
    let mut old: u64 = 0;
    let new: u64 = 1;
    let size = std::mem::size_of::<u64>();
    let mut len = size;
    let oldp = (&mut old as *mut u64).cast();
    let newp = (&new as *const u64).cast();
    // SAFETY: `epoch` is a `uint64_t` control. `oldp` is an out-variable of the size `len` says it holds, `newp` a
    // value of that same size, and the two point at separate allocations.
    let code = unsafe { exchange(c"epoch", oldp, &mut len, newp, size) };
    code == 0
}

/// Gives this thread's jemalloc small-object cache (tcache) back to its arena before the purge, so that the objects
/// a thread has freed but not yet returned are counted as freeable rather than sitting in the thread's cache.
pub fn flush_tcache() -> bool {
    // SAFETY: `thread.tcache.flush` is a write-only control that takes no arguments.
    unsafe { control(c"thread.tcache.flush") }
}

/// Gives one arena's dirty pages back to the OS now, or `None` where jemalloc refused the name. `4096` and `4097`
/// are jemalloc's own sentinels (`MALLCTL_ARENAS_ALL`, `MALLCTL_ARENAS_DESTROYED`), so they and every index below
/// `arenas.narenas` are accepted; anything past `4097` is refused. What made the original purge invisible was not the
/// name but the discarded return value, and that it only drops pages jemalloc has already decided are free.
pub fn purge_arena(index: u32) -> Option<()> {
    let name = CString::new(format!("arena.{index}.purge")).ok()?;
    // SAFETY: the name is a valid NUL-terminated jemalloc control, which takes no arguments.
    unsafe { control(&name) }.then_some(())
}

/// Runs one arena's decay now: its dirty pages past their decay time go to muzzy and back to the OS immediately,
/// instead of waiting on the `dirty_decay_ms`/`muzzy_decay_ms` timers pinned in `malloc_conf`. The pair with
/// `purge_arena`, which only drops pages jemalloc has already decided are free.
pub fn decay_arena(index: u32) -> Option<()> {
    let name = CString::new(format!("arena.{index}.decay")).ok()?;
    // SAFETY: the name is a valid NUL-terminated jemalloc control, which takes no arguments.
    unsafe { control(&name) }.then_some(())
}

/// The full reclamation a low-memory step asks of the allocator, and the one entry point the engine calls: bump the
/// epoch, flush this thread's cache, purge *and* decay every arena, and bump the epoch again so the resident figure
/// read straight after reflects what actually came back rather than the cached counters from before it. Because
/// `tikv-jemalloc-sys` interposes `malloc`/`free` process-wide (`unprefixed_malloc_on_supported_platforms`), C/system
/// allocations also live in jemalloc arenas; calling glibc `malloc_trim(0)` under an interposed jemalloc is unsafe
/// and is deliberately avoided. Returns how many arenas it reached, or `None` when their count could not be read.
pub fn reclaim() -> Option<u32> {
    advance_epoch();
    flush_tcache();
    let arenas = arena_count()?;
    // Counted, not assumed: an arena whose purge jemalloc refused did not give anything back, and reporting the
    // whole count for it anyway is the silence that made the original purge impossible to read in the journal.
    let mut reached = 0;
    for index in 0..arenas {
        if purge_arena(index).is_some() {
            decay_arena(index);
            reached += 1;
        }
    }
    advance_epoch();
    Some(reached)
}

/// What jemalloc holds resident, in MiB, from `stats.resident`: the figure the reclaim is measured against, so that
/// a log line can say what came back rather than only that something was asked for. The epoch is bumped first, or
/// the number is the one from before the reclaim ran.
pub fn resident_mib() -> Option<u64> {
    // A bump that jemalloc refused leaves the cached counter from before the reclaim, and a figure off the last
    // epoch is exactly the reading that cannot tell a working purge from none: report nothing rather than that.
    if !advance_epoch() {
        return None;
    }
    let mut bytes: usize = 0;
    let mut len = std::mem::size_of::<usize>();
    // SAFETY: `stats.resident` is a `size_t`, which `bytes` holds and `len` says it holds, and a read takes no
    // new value.
    let code = unsafe { read(c"stats.resident", (&mut bytes as *mut usize).cast(), &mut len) };
    (code == 0).then(|| (bytes as u64) / (1024 * 1024))
}

/// What all initialized arenas hold in dirty pages, in MiB: memory the application has freed and jemalloc has not yet
/// returned. Uses jemalloc's `stats.arenas.4096.pdirty` (`MALLCTL_ARENAS_ALL`) × `arenas.page` (page size in bytes)
/// so uninitialized arenas do not fail with ENOENT. The epoch is bumped first, and a bump that was refused reads the
/// counters from before it, which is the stale figure this whole function exists to avoid.
#[cfg(test)]
fn dirty_mib() -> Option<u64> {
    if !advance_epoch() {
        return None;
    }
    let page_size = read_usize(c"arenas.page")? as u64;
    let total_pages = read_usize(c"stats.arenas.4096.pdirty")? as u64;
    Some(total_pages.saturating_mul(page_size) / (1024 * 1024))
}

/// Reads one `size_t` jemalloc counter.
#[cfg(test)]
fn read_usize(name: &CStr) -> Option<usize> {
    let mut val: usize = 0;
    let mut len = std::mem::size_of::<usize>();
    // SAFETY: `name` is a NUL-terminated jemalloc control for a `size_t`.
    let code = unsafe { read(name, (&mut val as *mut usize).cast(), &mut len) };
    (code == 0).then_some(val)
}

/// SAFETY: `name` is a NUL-terminated jemalloc control name, `old` points at a variable of the size `len` says it
/// holds, and no new value is given.
unsafe fn read(name: &CStr, old: *mut std::ffi::c_void, len: *mut usize) -> i32 {
    // The casts are so the call compiles whichever way the bindings type the two out-pointers.
    unsafe { tikv_jemalloc_sys::mallctl(name.as_ptr(), old.cast(), len.cast(), std::ptr::null_mut(), 0) }
}

/// SAFETY: `name` is a NUL-terminated jemalloc control name, `old`/`len` describe the out-variable (its size in
/// `len`), and `new`/`newlen` are the value written — both matching the control's type.
unsafe fn exchange(
    name: &CStr,
    old: *mut std::ffi::c_void,
    len: *mut usize,
    new: *const std::ffi::c_void,
    newlen: usize,
) -> i32 {
    unsafe { tikv_jemalloc_sys::mallctl(name.as_ptr(), old.cast(), len.cast(), new.cast_mut(), newlen) }
}

/// SAFETY: `name` is a NUL-terminated jemalloc control name, which takes no arguments.
unsafe fn control(name: &CStr) -> bool {
    unsafe { tikv_jemalloc_sys::mallctl(name.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser the size of the incident's, so the process-RSS guard never blocks a test that is only about order.
    const OURS: u64 = MATERIAL_RSS_MIB;

    /// The whole ladder, with the grace between each rung: caches → discard → (grace) close → (grace) quit. No two
    /// rungs are ever taken in the same pass.
    #[test]
    fn the_ladder_is_caches_discard_close_quit() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(step(&mut state, 499, 1, true, OURS, now), Step::FreeCaches);
        assert_eq!(step(&mut state, 299, 1, true, OURS, now), Step::DiscardBackgroundTabs);
        // Below the quit line, but the discard is still landing and the page has not been closed: wait.
        assert_eq!(step(&mut state, 149, 1, false, OURS, now), Step::Waiting);
        // The discard's grace is up: now the shown page goes, and its own grace starts.
        assert_eq!(step(&mut state, 149, 1, false, OURS, now + RECLAIM_GRACE), Step::ClosePage);
        assert_eq!(step(&mut state, 149, 1, false, OURS, now + RECLAIM_GRACE), Step::Waiting);
        // The close is for the pages kept behind Back and Forward, so the session history goes with it.
        assert!(state.history_held(), "the kept pages go with the page");
        // And only after the close's grace does the browser quit.
        assert_eq!(step(&mut state, 149, 1, false, OURS, now + 2 * RECLAIM_GRACE), Step::Quit);

        // but only a browser that is itself a material contributor. A machine another app ran short, with
        // the browser holding a fraction of the quit line, runs on.
        let mut small = State::default();
        step(&mut small, FREE_CACHES_MIB - 1, 1, false, 80, now);
        assert_eq!(step(&mut small, QUIT_MIB - 1, 1, false, 80, now), Step::ClosePage);
        assert_eq!(step(&mut small, QUIT_MIB - 1, 1, false, 80, now + RECLAIM_GRACE), Step::Nothing);
    }

    /// LN-R225 A2/A3: the machine oscillating between the quit and close lines must not quit on a stale grace.
    /// Recovering past `CLOSE_PAGE_MIB` releases the close (and the discard, and the history hold), so a later dip
    /// has to walk the ladder again — close, wait out a fresh grace — instead of escalating on the timestamp of a
    /// close the recovery had already outlived.
    #[test]
    fn a_recovery_past_the_close_line_starts_the_ladder_again() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(step(&mut state, 100, 1, false, OURS, now), Step::FreeCaches);
        assert_eq!(step(&mut state, 100, 1, false, OURS, now), Step::ClosePage);
        assert!(state.history_held(), "the kept pages went with the close");
        // Back to 400 MiB — under the caches' line, so the caches stay given up, but over the close's, so the page
        // steps and the history hold are released.
        let recovered = now + RECLAIM_GRACE + Duration::from_secs(1);
        assert_eq!(step(&mut state, 400, 1, false, OURS, recovered), Step::Nothing);
        assert!(!state.page_closed, "the close is given up no more");
        assert!(state.caches_freed, "the caches are not, until the memory is fully back");
        assert!(!state.history_held(), "and Back and Forward come back with the memory");
        // A fresh dip: the old `closed_at` is gone, so the next pass closes the page again rather than quitting on a
        // grace that ran out during the recovery.
        let dip = recovered + Duration::from_secs(1);
        assert_eq!(step(&mut state, 100, 1, false, OURS, dip), Step::ClosePage, "not a quit on a stale grace");
        assert_eq!(step(&mut state, 100, 1, false, OURS, dip + RECLAIM_GRACE - Duration::from_secs(1)), Step::Waiting);
        assert_eq!(step(&mut state, 100, 1, false, OURS, dip + RECLAIM_GRACE), Step::Quit);

        // The same release for a discard that was waiting out its grace when the memory came back: its clock goes
        // too, so a later dip discards again instead of treating the shown page as already given up.
        let mut tabs = State::default();
        let now = Instant::now();
        assert_eq!(step(&mut tabs, 499, 1, true, OURS, now), Step::FreeCaches);
        assert_eq!(step(&mut tabs, 299, 1, true, OURS, now), Step::DiscardBackgroundTabs);
        assert!(tabs.history_held(), "the discard holds the history too: it navigates");
        assert_eq!(step(&mut tabs, 400, 1, true, OURS, now + Duration::from_secs(1)), Step::Nothing);
        assert!(!tabs.background_discarded, "the discard is given up with the memory");
        assert!(!tabs.history_held(), "and the pages it pushed into history come back");
        assert_eq!(step(&mut tabs, 299, 1, true, OURS, now + Duration::from_secs(2)), Step::DiscardBackgroundTabs, "a later dip discards again");
    }

    /// The point of the reclaim: pages the application has freed are dirty, not returned, until it runs. Read
    /// through jemalloc's own counters, so where jemalloc is not this program's allocator there is nothing to
    /// measure and only the harmless half of the claim is asserted. The whole path the incident's fix is made of:
    /// the epoch bumped, the thread cache flushed, every arena purged *and* decayed, an index past jemalloc's own
    /// sentinels refused rather than counted as reclaimed, and the log line's resident figure readable.
    #[test]
    fn a_reclaim_gives_the_pages_the_application_freed_back() {
        let arenas = arena_count().expect("arenas.narenas reads");
        assert!(arenas > 0, "jemalloc is running");
        assert!(advance_epoch(), "the epoch bumps");
        assert!(flush_tcache(), "the thread cache flushes");
        assert!(decay_arena(0).is_some(), "arena 0 decays");
        // jemalloc 5.x reserves 4096 (MALLCTL_ARENAS_ALL) and 4097 (MALLCTL_ARENAS_DESTROYED); 4098 is out of range.
        assert!(purge_arena(4098).is_none(), "arena 4098 is past jemalloc sentinels and refused");
        assert!(decay_arena(4098).is_none(), "arena 4098 is refused for decay too");
        assert_eq!(reclaim(), Some(arenas), "the reclaim reaches every arena");
        assert!(resident_mib().is_some(), "stats.resident reads");

        const PROBE: usize = 32 << 20;
        let held = vec![7u8; PROBE];
        std::hint::black_box(&held);
        drop(held);
        let before = dirty_mib().expect("the arenas' dirty counters read");
        reclaim();
        let after = dirty_mib().expect("the arenas' dirty counters read");
        assert!(after <= before, "a reclaim never adds dirty pages ({after} of {before} MiB)");
        if before > 0 {
            assert!(after < before, "the reclaim gave them back ({after} of {before} MiB)");
        }
    }
}

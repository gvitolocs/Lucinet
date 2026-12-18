# Spec: session-history depth (Back and Forward from memory)

Code: `crates/lucinanet-history` (`policy.rs` pure and Verus-checked, `ledger.rs`), glue in
`crates/lucinanet-servo/src/engine.rs` (`HistoryDepth`, `history_depth`). Harness: `LUCINANET_LOADS` in
`crates/lucinanet-ui/src/lib.rs`.

## What it does

Servo keeps the pages behind Back and Forward alive (a whole document, script heap and layout each) up to
`session_history_max_length` per side; older entries are closed and Back to them reloads (constellation
`trim_history`: it skips the newest N entries on each side and closes the rest, oldest first, at the next navigation).
Before this change the value was 2, and 0 once memory fell under 500 MiB. Now `HistoryDepth::apply` sets it from the policy
**when a navigation starts or a history entry is left** (`Delegate` sets a flag on `LoadStatus::Started` and in
`notify_history_changed`; the loop samples on the flag). Nothing reads `/proc/meminfo` on a timer for this, which is
also all Servo needs, since it trims only at a navigation.

    depth = max over both sides of
              (all entries fresh ? cap : min(cap, fresh + 1))
    cap   = side_depth(total_mib, available_mib, pressure) = min(max_entries(...), VIEWER_WINDOW = 3)
    fresh = fresh_entries(ages, ttl_secs(total_mib))     # newest entries younger than the time to live

`LUCINANET_HISTORY_DEPTH=n` forces a value (experiments, the harness). The `+1` is the page about to be added. The pref
is a capacity per side, not a count. The ledger (`ledger.rs`) records when each entry was left, from the engine's
`notify_history_changed` list; an entry at the same index with the same URL is the same entry. Because the sample is taken
at a navigation, a pressure spike between two navigations is seen at the next one; `LowMemory` (the browser's last
resort) still frees caches, discards the background tabs, closes the page or quits on its own check, and since LN-C164
(a tracked flaw, `docs/analysis/a tracked flaw-outlook-oom-watchdog.md`) each step that navigates also drops the kept pages:
`HistoryDepth::drop_kept_pages` puts the depth at 0 *before* the navigation to `about:blank` — ahead of both the
background discard and the close, since either one would otherwise push the documents it is freeing into the history
that keeps them alive. Servo trims only at a navigation, and the sample `apply` takes arrives after the one that was
about to be trimmed. The hold is the watchdog's own state
(`lowmem::State::history_held`, set by the discard step and by the step that closes the page): `apply` reads it every pass and the depth is 0
while it is set, so no kept page comes back with the next navigation. It ends when the memory is back above
`CLOSE_PAGE_MIB` — the line the page steps work below, so a browser oscillating between the close and the caches line
gets its Back and Forward back rather than staying held at 0 on a stale episode.

## Tabs

Each tab has its own web view and its own ledger (`Delegate::history` is keyed by `WebViewId`; a ledger is dropped when its
tab is gone, in `HistoryDepth::apply`). Servo has one `session_history_max_length` for all web views, so the policy is
applied to every tab and the pref takes the deepest tab: the memory above the reserve is first shared equally between the
open tabs (`shared_available`, so four tabs on Juno get half the pages one tab would), then each tab gets its `side_depth`,
stale entries of that tab cutting it as before. Pages in background tabs are kept by the same rule; they are not
evicted just for being in the background (Chromium prunes background tabs harder: 1 page on moderate pressure; not adopted yet).

## The policy (`policy.rs`)

Inputs are abstract: `total_mib`, `available_mib`, a pressure level (0 normal, 1 low, 2 critical) and the ages of the
entries in seconds. Nothing in it reads `/proc`.

### Constants and where they come from

Revisions read on 2026-11-11 (raw files, no memory):
- Firefox: `mozilla/gecko-dev` file `docshell/shistory/nsSHistory.cpp`, last commit touching it
  `f6049f2e8076d51d0e9e77928b5697a59407c1d2` (2025-07-07; the file is identical at the mirror head
  `5836a062726f715fda621338a17b51aff30d0a8c`, 2025-07-08, the newest the mirror has) and `docshell/shistory/nsSHistory.h`
  at `5836a062`. The mirror is months behind mozilla-central; re-read searchfox before relying on a later change.
- Chromium: `chromium/src` file `content/browser/back_forward_cache/back_forward_cache_impl.cc` at
  `2656708d386d0176b57be845a59098c23ef375b1` (main, fetched from chromium.googlesource.com). It is no longer under
  `content/browser/renderer_host/` (older notes and some links use that path).

| Constant | Source file | Revision | Their value | Our value |
| --- | --- | --- | --- | --- |
| Viewers by RAM | nsSHistory.cpp `CalcMaxTotalViewers` | gecko-dev f6049f2e | x = log2(KiB) - 14 (bias 15.9 on Android); none if x <= 0, else `(uint32)(x*x - x + 2.001) / 4` | adopt: same values as a table of steps in MiB (64:1, 128:2, 209:3, 310:4, 438:5, 596:6, 789:7, 1024:8); the test compares it with the formula for every MiB up to 64 GiB |
| Cap on viewers | nsSHistory.cpp `CalcMaxTotalViewers` ("Cap it off at 8 max") | gecko-dev f6049f2e | 8 in all | adopt: `MAX_ENTRIES = 8` |
| Viewers per side | nsSHistory.h `VIEWER_WINDOW` | gecko-dev 5836a062 | 3 (viewers live only within index -/+ 3) | adopt: `VIEWER_WINDOW = 3`, our depth is per side, so at most 6 pages alive |
| Pref | nsSHistory.cpp `PREF_SHISTORY_MAX_TOTAL_VIEWERS` | gecko-dev f6049f2e | `browser.sessionhistory.max_total_viewers`, -1 = compute from memory | adopt the idea: computed; `LUCINANET_HISTORY_DEPTH` overrides |
| Time to live | nsSHistory.cpp `CONTENT_VIEWER_TIMEOUT_SECONDS_DEFAULT` | gecko-dev f6049f2e | 30 * 60 s (`browser.sessionhistory.contentViewerTimeout`) | adopt 1800 s from 8 GiB |
| Time to live | back_forward_cache_impl.cc `kDefaultTimeToLiveInBackForwardCacheInSeconds` | chromium 2656708d | 600 s | adopt 600 s below 8 GiB (adapt: the choice of which by RAM is ours, Juno has 4 GiB and no swap) |
| Memory pressure | nsSHistory.cpp `Observe` ("memory-pressure") | gecko-dev f6049f2e | evicts all viewers (max set to 0) | adopt for critical pressure: 0 |
| Cache size | back_forward_cache_impl.cc `kBackForwardCacheSizeCacheSize` | chromium 2656708d | 6 in all (`cache_size`), `foreground_cache_size` 0 = not enforced there | reference: our total is Firefox's, and 2 sides x 3 = 6 happens to equal it |
| Moderate pressure | back_forward_cache_impl.cc `foreground_cache_size_on_moderate_pressure` | chromium 2656708d | 3 (background tabs 1) | adopt: `LOW_PRESSURE_ENTRIES = 3` |
| Critical pressure | back_forward_cache_impl.cc `foreground_cache_size_on_critical_pressure` | chromium 2656708d | 0 (background 0) | adopt: 0 |
| Low-memory devices | back_forward_cache_impl.cc `kBackForwardCacheMemoryControls` | chromium 2656708d | disabled below a field-trial threshold of total RAM (Android only, off by default; the threshold is a server-side param, not in source) | reference; our rule is Firefox's table (0 below 64 MiB) |
| Page cost | none | none | Firefox assumes 4 MB per viewer in its comment | adapt: 250 MiB (`PAGE_COST_MIB`), measured on the build host 2026-11-10: peak RSS 115 MiB (example.com) to 560 MiB (YouTube) with a Servo document; Firefox is 60 times lighter |
| Reserve | none | none | none | adapt: max(500 MiB, total/8) always left to the current page and the system; 500 is the engine `FREE_CACHES_MIB` |
| Share | none | none | none | adapt: kept pages use at most total/4 |
| Pressure levels | none | none | the OS tells (Firefox `memory-pressure`, Chromium `base::MemoryLimit`) | adapt: from a sample, critical below 300 MiB available, low below 500 (engine `CLOSE_PAGE_MIB`, `FREE_CACHES_MIB`) until the OS gives the level |

Not found in source: Chromium field-trial values on real machines (only the compiled defaults above are read, and the
low-memory threshold of `kBackForwardCacheMemoryControls` is a server param). Firefox default of the pref: `-1` in
`modules/libpref/init/all.js` line 155 at gecko-dev 5836a062 (not in `StaticPrefList.yaml`).

Results: Juno (4096 MiB): 0 at 512 MiB available or less, 1 from 762, 2 from 1012, 3 from 1262, 4 in all from 1512 and up,
so per side up to 3 at 1512 (a quarter of the machine); never a fixed 0 or 2. the build host (61440 MiB): 8 in all (3 per side)
whenever more than about 9.7 GiB are available, fewer as it falls, 0 at 7.5 GiB.

Under pressure the oldest entries go first: lowering the depth makes Servo's trim close the farthest entries, and the
ledger's ages cut the stale ones the same way. Back to a closed entry reloads the page; the entry itself is never lost.

## Provenance (docs/porting-guidelines.md of SecretaryIOS)

Behaviour and numbers only, no code taken (Firefox MPL-2.0, Chromium BSD-3-Clause; ours MPL-2.0). The pins are in
`docs/upstreams.toml` of this repository (SecretaryIOS has no copy of LucinaNet entries yet; as for LucinaInference, copy the
two `[[upstream]]` entries into `third_party/UPSTREAMS.toml` when this merges).

| Candidate | Verdict | Why |
| --- | --- | --- |
| Firefox RAM table, cap 8, window 3, 30 min expiry | adopt | Read from source (table above) |
| Firefox memory-pressure eviction of all viewers | adopt | For the critical level |
| Chromium time to live 600 s | adopt | Small machines |
| Chromium moderate-pressure limit 3 and critical 0 | adopt | The low and critical levels |
| Chromium cache size 6 | reference | Same total as our two sides of 3 |
| Page cost, reserve, share, sampling at a navigation | adapt | Servo documents are far heavier than 4 MB and Juno has 4 GiB and no swap |
| Servo fixed `session_history_max_length` (20 upstream, 2 ours before) | reject | Ignores the machine |
| Firefox float `log2` | reject | A table of integers gives the same values for every MiB (tested) and Verus can check it |

## Which layer should own the memory-pressure signal

We control the whole OS, so in the end the **OS should own it**: a system service (or the kernel's memory accounting
exposed through one) that knows every process, publishes `total`, `available` and a pressure level with hysteresis, and
notifies apps (a socket or event on Juno's lucina-eventd, as PSI's `memory.pressure` triggers do on Linux). Reasons:
- The browser sees only its own idea of "available"; the OS can weigh all apps, the page cache and what it can reclaim,
  and can ask each app to give back in an order (caches, then kept pages, then the page).
- Polling `/proc/meminfo` once a second can miss a spike (a page that allocates 300 MiB in under a second) and burns
  wakeups on a device that sleeps; a notification costs nothing until it matters.
- Thresholds (500/300 MiB) belong in one place per machine, not in every app.
- The same signal serves LucinaNet, the viewers and the shell, so they give back consistently.

Until that exists the browser samples: `engine.rs` reads `MemTotal` and `MemAvailable` only when a navigation starts or a
history entry is left (never on a timer, so an idle page and a sleeping Juno cost nothing) and maps them with
`pressure_from_available`.

**Request to the OS side (juno-perf-program, "lever D (memory)"):** pressure levels delivered as an event, with the
thresholds the browser needs (normal / low / critical, and the memory they stand for). The browser has two users of it:
`LowMemory::check` in `engine.rs` (frees caches, closes the page, quits; it keeps reading `/proc/meminfo` once a second as a
safety net, since Juno has no OOM killer, until the signal exists) and the history policy (`HistoryDepth::apply`). Both
switch to the signal together when it lands; who writes that `engine.rs` change is agreed after the tabs work. `LowMemory` (close the page, quit) stays the browser's own last resort.

## Checks

- `cargo test -p lucinanet-history` (16 tests: the table against Firefox's formula for every MiB up to 64 GiB, a full sweep of
  Juno's memory, monotonicity, pressure, side depth, ages, the ledger).
- Verus: `FILES=crates/lucinanet-history/src/policy.rs raster/verify.sh` (23 verified), mutants
  `crates/lucinanet-history/mutants.sh` (15 planted bugs, all refused; one equivalent mutant is noted in the script; the steps of the RAM table are pinned by the tests, not by Verus).
  Both under `verify-gate`. Proved: counts at most 8, none under critical pressure or at the reserve, at most 3 under
  low pressure, at most 3 per side, memory use of the counted pages bounded by what is above the reserve, `keep + evict == len`.
  Not proved: that the ledger matches Servo's real entries, and Servo's trim.

## Harness (`LUCINANET_LOADS`)

A line each: a URL, `back`, `forward`, `click <x> <y>`, `newtab <url>`, `wait <ms>`, and `timing`. With `timing` the first load is timed
too and nothing waits a fixed settle; each step prints one line

    timing step=N cmd=load|back|forward|click arg=.. phase=cold|warm url_ms=.. frame_ms=.. complete_ms=.. loading=0|1 timed_out=0|1 rss_mib=.. load1=..

`url_ms` is the first URL, title or history news, `frame_ms` the first `News::Frame`, `complete_ms` the first
`Loading(false)`; `-` where it never came (a Back from the cache sends no Loading signal, so `complete_ms=-` there is
the proof it came from memory). Times are from the command; step 0 is the process's first load and includes engine
start (cold). Before each step the harness waits for 500 ms of quiet outside the timing. A step without a load ends
300 ms after the last news about the navigation. A `click` is a move, press and release; its first frame can be the
hover repaint.

`newtab <url>` sends `Cmd::NewTab` and is timed like a load (the new tab is shown at once, so its frames and Loading
signals are the shown tab's).

## Measured (the build host, 2026-11-11, load average 19 to 24; raw lines in ~/scratch/lucinanet/harness/results.txt)

Sequence load A, load B, back, forward on the test sites, depth policy (8 on the build host) vs `LUCINANET_HISTORY_DEPTH=0`:
Back and Forward from the kept page take 4 to 40 ms to the first frame and send no Loading signal (`complete_ms=-`); with depth 0
they reload: complete in 27 to 200 ms (Back) and 245 to 1800 ms (Forward), served from the HTTP cache. A crash (SIGSEGV, also in the
Nov 8 binary) on leaving the bbc.com and youtube.com pages in a process cut those rows short; it is not caused by this change.

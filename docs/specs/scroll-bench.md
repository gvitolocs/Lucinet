# Scroll bench: what a scroll costs, per frame

`LUCINANET_SCROLL_BENCH` scrolls a loaded page in wheel steps inside the offscreen `--render` mode and prints, for
every frame the engine presented, where that frame's milliseconds went. It exists because "scrolling is not nice
and fluid" is a claim about frame times, and the only honest answer is a measured distribution: the interval, the
scroll-to-present latency, and the stages of the frame underneath them.

Nothing opens a window. `--render` paints with swgl into a buffer in memory, `lucinanet-ui`'s offscreen path never
reaches `desktop::run`, and a probe build does not even compile the `desktop` feature, so there is no winit in the
binary. The script also runs the child with `DISPLAY` and `WAYLAND_DISPLAY` taken away. It will not steal your
screen. Checked on the artifact, not on the intent: `grep -c winit` over the 145 MB probe binary finds nothing, so
the window code is not merely unused, it is not linked in.

## The command, on the owner's Mac

```sh
# one build, then the three pages at Retina scale, three runs each, tables on stdout and JSON on disk
cargo build --profile probe -p lucinanet-servo --features media,harness   # `--render` is a harness door (docs/harness-doors.md)
scripts/scroll-bench.sh target/probe/lucinanet-servo --out ~/scratch/scroll-bench --scales 2 --runs 3
```

That runs 60 steps of 120 CSS px at scale 2 in a 1740x1090 point window (3480x2180 device px) on

* `long` - a synthetic page the script writes itself: 200 sections, each with a floated SVG thumbnail, three
  paragraphs, a gradient band and a card. The paragraphs are filler - the script picks words out of four lists, so
  they read `the reuses a a.` rather than as sentences, because the lists are words and not phrases. That is
  deliberate to keep it copy-free, and the geometry is what the run measures (text runs, a float, an image, a
  gradient, a bordered block), not the legibility. It does mean one thing: the page's height in CSS pixels is a
  property of those lists, so a page that reads like English is a different page to scroll, and the numbers of the
  two are not comparable;
* `wiki` - <https://en.wikipedia.org/wiki/Rust_(programming_language)>;
* `yt` - a YouTube results page, with `tools/youtube-consent-reject.js` clicked away first and a 6 s settle.

Other things worth running:

```sh
scripts/scroll-bench.sh BIN --pages long --scales 2,1 --runs 3      # scale 1 is the same page at a quarter of the pixels
scripts/scroll-bench.sh BIN --pages long --raster swgl              # the C++ rasterizer instead of the Rust one
scripts/scroll-bench.sh BIN --pages long --pace free                # no pacing: how fast the engine can present at all
scripts/scroll-bench.sh BIN --pages long --threads 4 --lean         # fewer raster threads / no engine diagnostics
LUCINANET_WR_TILE=256x256 scripts/scroll-bench.sh BIN --pages long  # a finer picture-cache grid: what does raster cost then?
```

The files: `table/NAME.txt` (the table, also printed), `json/NAME.json` (per frame), `log/NAME.log` (the run's own
log - the source of the stage columns), `png/NAME.png`, `pages/long.html`. `NAME` is
`<page>-s<scale>-<raster>-<pace>-r<run>`, so two configurations written into one `--out` are two runs; before that
they were one file, and the second configuration's numbers sat in the json the first one's table printed next to.

Directly, without the script, if you want one page you already have:

```sh
env -u DISPLAY -u WAYLAND_DISPLAY LUCINANET_SCALE=2 LUCINANET_RENDER_QUIET_MS=1500 \
    LUCINANET_SCROLL_BENCH=60x120 LUCINANET_SCROLL_BENCH_OUT=/tmp/sb.json \
    LUCINANET_RENDER_STATS=1 LUCINANET_WR_PHASES=1 LUCINANET_LAYOUT_PHASES=1 LUCINANET_SWGL_PROFILE=1 \
    ./lucinanet-servo --render https://en.wikipedia.org/wiki/Rust_\(programming_language\) /tmp/sb.png 3480x2180
```

## The switches

| Switch | Meaning |
|---|---|
| `LUCINANET_SCROLL_BENCH=<steps>x<delta>` | Turn the bench on in `--render` mode. `delta` is CSS px; bare `<steps>` means 120. |
| `LUCINANET_SCROLL_BENCH_PACE=0` | Send the next step as soon as the previous one has a frame, instead of one per 16.7 ms tick. |
| `LUCINANET_SCROLL_BENCH_OUT=<file>` | Write the run as JSON. |
| `LUCINANET_SCROLL_BENCH_LOG=<file>` | The log to read the stages out of. Default `/dev/stderr`, which is where the engine's own diagnostics already go. |
| `LUCINANET_SCALE=<n>` | Device pixels per CSS px, for `--render` too. This is the Retina test: 2 doubles every rasterized pixel. |
| `LUCINANET_RASTER=rust\|swgl`, `LUCINANET_RASTER_THREADS=<n>` | Which rasterizer draws, and how many threads it has. |
| `LUCINANET_WR_TILE=<W>x<H>` | The picture-cache tile size, straight through to WebRender (`painter.rs` in the fork). The knob for the tile-row cost below; unset means WebRender's default. |
| `LUCINANET_RENDER_STATS`, `LUCINANET_WR_PHASES`, `LUCINANET_LAYOUT_PHASES`, `LUCINANET_SWGL_PROFILE` | The diagnostics the stage columns are parsed from. The script turns all four on unless `--lean`. |

The step is a `Cmd::Wheel` - the same message a trackpad produces, `webview.notify_scroll_event` down into Servo's
`WheelEvent` path - with the delta in device px, as the UI process sends it. Not `window.scrollBy`: script-driven
scrolling skips whatever a real wheel does to the compositor, which is exactly the thing being asked about.

## The table

One row per stage, `n`, the percentiles, the mean, and how many frames went over the 16.7 ms and 33.3 ms budgets.

| Column | Where it comes from | What it means |
|---|---|---|
| `frame interval` | wall clock between `News::Frame` | What a dropped frame feels like. Over 16.7 ms is a missed vsync; over 33.3 ms is visibly not fluid. |
| `scroll to present` | the wall clock from sending the step to the `News::Frame` that answers it | Input latency: how long after you flick the pixels change. Measured, not derived: only a frame that answers a step has one, and a step replaced by a newer one has no timing at all - which is what the `async scroll` line counts. |
| `paint: wr update+render` | the engine's `webview.paint()` | Servo's whole frame: document update, display list, WebRender's raster and render. The deferred draws are not executed yet - swgl runs them at flush. |
| `present: swgl flush` | `context.present()`, which is `trace_frame` + `flush` | Where the software rasterizer actually executes the frame it was told to draw. A frame that hit the picture caches has almost nothing to do here. |
| `copy into page` | `context.with_frame` | The readback: 3480x2180 RGBA, about 30 MB, out of the swgl surface into the `Page` the embedder shows. |
| `wr render`, `wr update`, `wr frame build`, `wr upload` | `LUCINANET_RENDER_STATS` | The same frame from inside WebRender: its render, the document update around it, WebRender's own build of the frame, and the texture uploads. These four are what is left of `paint` once the tile columns are subtracted - without them a 32 ms paint with 15 ms of tiles looks like 17 ms nobody accounted for. |
| `documents per frame` | the count of `wr: update` lines of that frame | How many WebRender documents the frame presented. A page with iframes renders one per frame in it, so the stage columns are the sum of that many lines and this says how many. |
| `cache: picture cache` | `LUCINANET_WR_PHASES` | WebRender's own bookkeeping for the frame. |
| `cache: tiles redrawn`, `tiles: ms` | same | How many of the window's tiles were re-rastered, and what it cost. **This is not the number that answers "does it repaint the whole window"**: a tile is a square and the band a scroll uncovers is a strip, so the count is not comparable to a step. The answer is the area a frame re-rastered against the area its steps uncovered (`docs/analysis/scroll-bench-findings.md`, section 6). |
| `colour pass: ms`, `composite: ms` | same | The pass that draws the dirty pixels into the render targets, and the pass that puts the targets on the window. |
| `layout: reflow`, `layout: display list` | `LUCINANET_LAYOUT_PHASES` | Whether scrolling went through layout at all. A frame with no layout lines is a frame where the compositor moved the scroll tree alone. |
| `raster: swgl (window)` | `LUCINANET_SWGL_PROFILE` | The rasterizer's own share of the last two seconds of wall clock, as the run reported it. |
| `draws`, `full-window paints` | `LUCINANET_RENDER_STATS` | The field named `draws` in the log, and how often a document of the frame reported `full_paint`. **The flag is not an answer to "did it paint the whole window"**: `RendererStats::merge` assigns `full_paint: true` to every sample (`src/renderer/mod.rs:4731` of the pinned rev), so the column reads 100 % of the frames and says only that a frame was rendered - finding 3 and section 4 of the findings page. What a whole-window draw *is* visible in is `color`: 96-99 % of the lines with `draws 0` report `color 1`, the frame's one composite of everything, so read `draws` as 'draws besides the composite'. |

A frame is not one document: a page with iframes in it renders one WebRender document per frame element, and each
prints its own line. The stage columns are therefore **summed over the documents presented in that frame**, with
`documents per frame` saying how many were added - 1.15 on the synthetic page, 1.58 on Wikipedia, 26 on the YouTube
run that recorded two frames. An earlier version charged each frame with only the last line it saw, which on a
multi-document page made the tile columns read 0.0 for a frame whose first document had rastered 1.9 Mpx.

The `async scroll:` line at the bottom is the yes/no answer, and it says how much it is worth: it is only evidence
when `LUCINANET_LAYOUT_PHASES` was on, because that is the only line that could have contradicted it.

## Two things the harness itself adds to the numbers

- The YouTube runs load `tools/youtube-consent-reject.js` through `LUCINANET_USER_JS` (engine.rs:998), which polls
  the document for a "Reject all" button every 500 ms for up to 30 seconds. The settle for YouTube is 6 seconds
  (`LUCINANET_RENDER_QUIET_MS=6000`), so the first frames of a YouTube run can fall inside the polling window and
  carry a script timer that a real user would not have running. If a YouTube row looks anomalous in its first
  frames, that is a candidate.
- `LUCINANET_USER_JS` runs on every page, so a run that uses it is not the same configuration as one that does not:
  compare YouTube rows only against other YouTube rows.

## What this cannot see from here

The engine fork and WebRender are separate repositories; from `lucinanet-servo` the frame is a black box that
returns. Three things would sharpen the numbers and are described in the analysis below rather than done:

* WebRender's `RenderResults` (`painter.rs`, in the fork) carries the dirty rect and whether any tile actually
  rasterized. The bench infers re-rastered area from `wr-phases` tiles; the real rect would let it report the
  scroll's own dirty area instead of an area divided by tile size.
* A display-list counter in `WebRenderDocument` (`document.rs`, same fork): `LUCINANET_LAYOUT_PHASES` says whether a
  reflow happened, not how many lists were built and sent.
* Per-frame scripting time: `paint()` is measured as a whole, so if a scroll handler runs, its time lands in
  `paint: wr update+render` without a name of its own.

## the build host: the numbers, and what they are worth

the build host is x86_64 with 24 cores, and it was **not idle**: `uptime` over the run window went 45, 48, 51, 55, 62, 64,
65, 66, 67, 70, 71, 76, 79, 80, 87, 94, 97, 100, and the run log records the same numbers before and after every
run. That is four to five times the core count in runnable tasks, so a frame's wall time here is mostly the
machine's fault, and the medians are not what LucinaNet needs on quiet hardware; the Mac will see better. What
does transfer is **where inside a frame the time goes**, because that is attributed by the engine's own counters.

**What the first matrix could not do, and did not say.** Of the nineteen runs, **six recorded no frame at all** -
the `long` and `wikipedia` paced runs at scale 2 twice each, and YouTube twice: all sixty steps went out and every
one was dropped as stale before a frame appeared. Five more returned 2, 3, 3, 3 or 6 frames. Only the two unpaced `long`
runs came out at sixty, and one Wikipedia run recorded 364 frames for sixty steps: the old loop kept counting frames
after its steps ran out, so that row is a measure of how long the engine painted once told to stop, not of a scroll.
The `scroll to present` count shows the same defect inside runs that did produce frames: the `wikipedia` 1x run
presented 70 frames but could match a step to only 13 of them, and the `long` 1x run 28 frames from 22 matched
steps. That is the benchmark's step plan, not the page's behaviour: the loop as it then was sent its sixty steps on
sixty ticks - a little over one second of input - and ended the run 300 ms after the last frame once they were all
out, under a wall clock budget of five times the tick span. On a machine presenting one frame per quarter second
the frames of those steps arrive mostly *after* the steps are done, which is why so few runs reach sixty frames and
why so few of them answer a step. The loop now keys both its step plan and its stop test on the frames recorded
rather than the steps sent, gives them ten times the tick span plus 30 s, and gives up only on 2 s with no frame at
all.

**Until a matrix re-run with that driver lands, these rows describe the engine's stages; they are not a frame-rate
verdict for the machine.** Two re-runs are queued: `m2/`, the four paced 2x runs again, and `m3/`, the same four
plus a repeat of each and the scale 1x and swgl rows. Until then the rows below stand as stage attribution only.

| page | rasterizer, pace | frames | steps matched | interval p50/p90/p99 ms | paint p50/p90/p99 ms | copy p50/p90 ms | tile raster p50 ms | tiles p50 | area re-rastered |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| long | 2x rust, unpaced | 60 | 60 | 64.0 / 135.3 / 357.3 | 31.4 / 85.9 / 248.7 | 5.0 / 15.7 | 15.2 | 2 | 11.5 % of the window |
| long | 2x rust, unpaced, repeat | 60 | 60 | 105.3 / 196.2 / 312.9 | 45.8 / 133.9 / 190.6 | 8.8 / 26.6 | 20.6 | 2 | 11.5 % |
| long | 2x rust, paced | **0** | 0 | nothing recorded | - | - | - | - | twice; a third try got 3 frames, paint 244.0 |
| long | 2x swgl, paced | 6 and 21 | 6 and 18 | 65.9 / 47.7 | 48.7 / 22.8 | 3.8 / 3.7 | 25.8 / 18.9 | 21 and 6 | 74.4 % and 33.4 % |
| long | 1x rust, paced | 12 and 28 | 9 and 22 | 77.4 / 32.5 | 39.8 / 18.8 | 1.1 / 0.9 | 26.6 / 4.3 | 3 and 1 | 58.0 % and 20.9 % |
| wikipedia | 2x rust, paced | **0** | 0 | nothing recorded | - | - | - | - | twice; a third try got 3 frames, paint 212.7 |
| wikipedia | 2x swgl, paced | 2 and 364 | 2 and 10 | 538.2 / 44.7 | 114.7 / 23.9 | 46.0 / 5.6 | 33.5 / 0.0 | 4 and 0 | 16.3 % and 2.7 % |
| wikipedia | 1x rust, paced | 20 and 70 | 9 and 13 | 97.7 / 59.7 | 69.7 / 32.7 | 0.8 / 0.8 | 0.0 / 0.0 | 0 and 0 | 31.7 % and 12.0 % |
| youtube | 2x rust, paced | **0** | 0 | nothing recorded | - | - | - | - | twice; a third try got 3 frames, paint 46.2, copy 6.5 |

The pairs are the two repeats that the matrix allowed; a `0` in `frames` is a run that measured nothing. The
`area re-rastered` column is the mean over the run of the picture cache's `tiles painted` kilopixels as a share of
the window; a 240 device-px step on a 2180 px-tall window uncovers 11 %.

---

## Where the time goes, and what the measurements say

### Two things about the `m1` rows below

`m1` folded the log lines with last-wins, so on a multi-document page a frame was charged with one arbitrary
document's work, and the display-list flag with one document's answer. The fold now sums the documents, which changes
what the stage columns mean - but not what the frame's own measured numbers mean: `frame interval`,
`scroll to present`, `paint`, `present` and `copy` were always the frame's, from timestamps taken in this process.
The `long` rows are safe in both readings (68 render lines over 59 frames: hardly a second document to lose). For
the Wikipedia and YouTube stage work, the honest numbers are counted from the log lines themselves, in finding 4.
Second: `frame build` and `upload` are new columns, so the residual inside `paint` in these rows has not been
accounted for yet - finding 1 measures the tile share, and the rest is these two plus whatever the fork does not say.

### What the numbers say

1. **`present: swgl flush` is 0.00 ms in every recorded frame of every run**, paced or unpaced, rust or swgl, 1x
   or 2x. Flushing the GL command buffer is not the cost.
2. **The two rasterizers' areas track the strip the scroll uncovered; the ten-times disagreement in the table above
   was a comparison of runs with different steps per frame.** The rows that produced it are `long` 2x rust *unpaced*
   - 2 tiles a frame, 11.5 % of the window over the run - against `long` 2x swgl *paced* - 21 and 6 tiles, 74.4 %
   and 33.4 % - same page, same scale, one step to a frame against several. The confound is the merging, not the
   rasterizer: the re-run's `long 2 rust vsync` rows in section 5 reach the same 6 tiles and the same 1896 kpx as
   the swgl row at 25.0 % of the window. Set against what the steps needed
   (`docs/analysis/scroll-bench-findings.md`, section 6) the two paths agree wherever the frames are comparable.
   At one step per frame and scale 2 they re-raster the same median **2.5 %** of the window, each at 0.23 of the
   strip. Paced at scale 2, rust is 26.5 % over a
   median 3 steps to a frame (1.07 of what moved) and swgl 50.0 % over 4 (1.20). At scale 1 the paced swgl row
   re-rasters a median 47.5 % of the window where the paced rust row re-rasters 3.0 % - a real difference between
   the paths, but normalized by what their steps uncovered (2 steps to a frame for rust, 3 for swgl) that is 0.24
   and 1.01 of the strip: swgl draws about the band it needed and rust a quarter of it, and neither redraws ten
   windows' worth of unchanged tiles. So spec 05's cause (i), "tiles are redrawn that did not change", is measured
   and refuted on the page that is nothing but a scroll, and its Check is not satisfiable there at any quality of
   caching: `tiles redrawn per frame <= 1.0` counts squares while the band a scroll uncovers is a strip, and the
   `6.00 tiles redrawn per frame` it attacks is 4 to 10 tiles a frame in that cell with its area under what moved
   (section 5 and section 6). What survives of spec 05 is its Do (4), the milliseconds per pixel of the band that
   genuinely has to be drawn, and cause (i) as a question for the pages whose areas do *not* behave like this one:
   wiki at scale 2, where the tiles term does not even appear in the render's named parts and 92 % of a 42.5 ms
   render is a part no WebRender column names (section 3, `wiki s2 rust vsync`). Spec 05's own file is not in this
   repository - it is the blocker copy at `~/scratch/lucinanet/blockers/specs/05-scroll-tile-reraster.md`, and it
   carries the same correction, including the Check struck above.
3. **`full_paint: true` on essentially every frame that was recorded** - and the flag says only that a frame was
   rendered: 60/60 and 60/60 on the two 2x unpaced runs, 20/20 and 69/70 on Wikipedia at 1x, 361/363 on the big
   Wikipedia swgl run, 3/3 on YouTube. `RendererStats::merge` assigns `full_paint = true` unconditionally
   (`src/renderer/mod.rs:4731` of the pinned webrender rev), so "WebRender is compositing the whole window frame
   after frame" was a reading of a constant and is struck (`docs/analysis/scroll-bench-findings.md`, section 4 and
   "What this still cannot see"). Whether a frame draws more of the window than it moved is a question of area, and
   for a scroll that is finding 2; the whole-window cost that does survive is the one draw of a frame with `draws 0`
   and `color 1`, which is finding 9. (The `wr composite` column reads 0.00 even in the frames that did 1.9 Mpx of
   tile raster, so that column is not measuring what its name says and no conclusion is drawn from it.)
4. **Scroll is asynchronous on the synthetic page; the two real pages differ from each other.** Counted from the
   log lines themselves, which is exact where the pairing was not: the synthetic page emitted **4** layout lines in
   a 60-frame run and all four were at load - its scroll never went through layout. Wikipedia emitted 1152 layout
   lines in a 363-frame run, but **1124 of them report no phase at all** (`ReflowPhasesRun(0x0)`: the machinery woke
   with nothing to do) and only **16 built a display list**. YouTube, in a run that recorded 2 frames, emitted 245
   layout lines of which **58 built a display list**. So Wikipedia's scroll is not going through layout - something
   wakes layout three times a frame for nothing, and rarely rebuilds; YouTube genuinely re-lays-out while scrolling,
   and it is also the page this matrix could barely measure, so it needs the re-run.
5. **When a step was matched, the step-to-presentation latency was never the problem**: 1.3 to 7.1 ms p50 in every
   run that reported one, and never over the 16.7 ms budget at the median. The interval column is what is bad:
   45 to 538 ms p50 where frames were recorded at all.
6. **The copy is a real second place.** `copy into page` - the frame copied into the shared `Page`, the only part
   between the finished frame and the screen - is 0.8 to 8.8 ms at p50 in the good runs, 19.6 ms and 46.0 ms at
   p50 in the two runs whose only frames were heavy, and 60.3 ms at a maximum: 30 to 60 % of a budget when the
   machine cooperates. It copies the whole window every frame whatever the scroll moved.
7. **The repeats of one configuration disagree with each other by far more than 1.5x, and the disagreement is in
   the area, not the time.** Same page, same scale, same rasterizer, two repeats: the tile raster median is
   **2.8 % of the window against 50 %** (long at 1x, 28 frames against 12) and **25 % against 88 %** (long at 2x
   through swgl, 21 frames against 6). The paint medians move 1.5x (31.4 against 45.8) and the tile times 1.35x
   (15.2 against 20.6). So the *when* is roughly repeatable on this box and the *how much did it redraw* is not,
   which is what the load does to a picture cache: whether a scroll lands on warm tiles depends on what else is
   evicting them. Nothing here should be read as a single-run number, including the Mac's first run.

8. **Scale costs what you would expect, between runs that differ in load**: 18.8 ms of paint at 1x against 31.4 at
   2x, tile raster 4.3 against 15.2 ms - the same page and the same step.
9. **A frame that draws almost nothing still costs 21-26 ms, and it is the whole-window colour pass.** Of the
   `LUCINANET_RENDER_STATS` lines that report `draws 0` - so no document asked for a draw call - **96 to 99 per
   cent still report `color 1`**: exactly one colour draw, which is the composite of the whole window. Their medians:

   | run | no-draw lines | `render` median | `frame_build` median | the rest |
   |---|---|---|---|---|
   | long at 2x, rust | 30 | 21.5 ms | 5.7 ms | ~16 ms |
   | wikipedia at 1x, rust | 80 | 26.5 ms | 5.6 ms | ~21 ms |
   | wikipedia at 2x, swgl | 362 | 23.0 ms | 3.9 ms | ~19 ms |

   No column times that remainder: `composite` reads 0.00 on these very lines and `present` reads 0.00, so the
   ~20 ms sits between the two timers, inside the one draw that puts the whole window on the target. On a box at
   load 45-100 that is not a machine-independent constant, but it *is* a per-document cost that a scroll pays in
   full whether or not the scroll moved any pixels - and Wikipedia runs 1.6 documents to a frame. Two things follow
   for the Mac: this is the row to watch (`wr render` where `draw calls` is 0 or 1), and `draws` is not "draw calls
   of the frame" in the sense its name suggests, since the composite counts in `color` and not in it.

10. **The interval is the pacer's floor at scale 1 and the serial loop at scale 2, and it is not
   `max(16.7 ms, 2 x last paint)` at any scale, because that branch cannot run while a scroll is in flight.**
   Median interval over median paint, per run:

   | run | interval p50 | paint p50 | ratio |
   |---|---|---|---|
   | long 1x rust paced r1 | 77.4 | 39.8 | 1.94 |
   | long 1x rust paced r2 | 32.5 | 18.8 | 1.73 |
   | long 2x rust **unpaced** r1 | 64.0 | 31.4 | 2.04 |
   | long 2x rust **unpaced** r2 | 105.3 | 45.8 | 2.30 |
   | long 2x swgl paced r1 | 65.9 | 48.7 | 1.35 |
   | long 2x swgl paced r2 | 47.7 | 22.8 | 2.09 |
   | wikipedia 1x rust r1 | 97.7 | 69.7 | 1.40 |
   | wikipedia 1x rust r2 | 59.7 | 32.7 | 1.82 |
   | wikipedia 2x swgl r2 | 44.6 | 23.9 | 1.87 |

   The nine ratios stand; the rule they were fitted to is one the code cannot be running. The bench sends a real
   wheel event, not a paint call (`Cmd::Wheel` at `crates/lucinanet-ui/src/lib.rs:603`, sent at `:645`), and
   `Cmd::Wheel` *is* input to the pacer: `engine.rs:1081-1082` restamps `last_input_ms` for exactly `Move`,
   `Button`, `Wheel` and `Key`, through `Pacing::input` (`soft.rs:244-248`). The restamp holds for
   `INPUT_HOLD_MS = 300` ms (`rules/pacing.rs:27`), a scroll run sends a step on every frame, so `input_recent` is
   true on every frame of every run in that table; while it is true `next_frame_us` returns `FASTEST_FRAME_US` and
   nothing else (`rules/pacing.rs:33-45`, where the Verus postcondition is
   `input_recent ==> ret == FASTEST_FRAME_US` and its own test runs a 40 ms paint through it), and `frame_wait`
   never adds a wait to a frame that already overran the interval (`rules/pacing.rs:94-110`). So what the ratio
   measures is the loop's own serial work - the step's layout, the paint, the present, the copy into `Page`, the
   next frame - plus whatever the box adds, and that is why turning the pacer off is not the fix: of the eight cells
   in the findings page's section 3 that have both a `fast` and a `vsync` row, five - both `long` rust cells among
   them - present the unpaced frame as the *slower* of the pair. Sending the steps without waiting only merges more
   of them into each frame. It is also why these nine are a comparison of two medians and not a per-frame pairing. The
   refutation and the cells are `docs/analysis/scroll-bench-findings.md`, "The pacer is not what halves the scroll
   rate", over its section 3.

   The re-runs then put the two cases in separate scales, on the build host, without waiting for another machine. At scale
   1, rust, paced, the long page paints in **7.4 ms and presents 22.9 ms apart**, a ratio of 3.08: that is
   `FASTEST_FRAME_US` (`rules/pacing.rs:29`) doing exactly what its postcondition says, since a frame cannot
   *start* closer than 16 ms apart however cheap the paint is, plus the 14.7 ms of loop that is neither paint, copy
   nor present. At scale 2 the paints run over 40 ms, the floor is invisible, and the interval *is* the serial
   loop. Over the 19 cells the re-runs fill, 11 paced and 8 unpaced, the ratio spans 1.05 to 9.04, widest at yt s1
   rust vsync. So the ratio means two different things in the two scales, and the nine runs above - all at scale 2,
   all on the driver that could not fill a step plan - could only have measured the second of them. **What is not
   known:** how much of that 14.7 ms is engine work and how much is a box at median load 62, which the Mac's same
   cell answers; and whether the floor reading holds at all, since an interval is measured between presentations, so
   a matrix whose interval medians come back well under 16 ms would refute it.

11. **On a box at this load, presentation is capped near 4 Hz** (a 244 ms frame at scale 2 taking 201 ms of paint,
   12 frames of 12 reporting a full-window paint at 1x). Nothing in the bench can tell a load effect from an engine
   effect here; the Mac run is what makes that judgement.

### The fix list, in the order the measurements put it

Row 1 is the per-pixel cost of the band a scroll has to draw, which is the part that transfers because the Mac
paints with swgl. Row 2 is the one term that is pure overhead. A row that has not been measured says so.

| # | Fix | Payoff, from these numbers | Effort | Repo |
|---|---|---|---|---|
| 1 | Measure what a pixel of the band a scroll genuinely has to re-raster costs, per rasterizer and per tile grid - and stop asking why swgl redrew ten times the area, because against the strip its steps uncovered it drew 1.20 of it, and at one step per frame the two paths re-raster the same 2.5 % of the window. | Tile raster is still the biggest named part of a frame on the page that is only a scroll: 63 % of WebRender's render at scale 1, 81 % at scale 2 through rust, 62 % at scale 2 through swgl (`docs/analysis/scroll-bench-findings.md`, section 3). What is not measured is the cost per pixel - the count against spec 05's check is refuted by section 6 of that page, and `area re-rastered` in the m1 table is an area divided by a tile size, not the scroll's own dirty rect. | Unknown until measured: first one `LUCINANET_WR_TILE=256x256` run and one rust-vs-swgl pair **on the Mac** (the script takes `--raster`), which are the two cells this lane left empty by omission and not by measurement; then read the swgl tile invalidation in the fork. | LucinaNet's swgl configuration, probably + WebRender patch |
| 2 | Copy only what changed in `with_frame` instead of the whole window: carry the frame's dirty rows and memcpy those, with the full copy as the fallback for anything that is not a scroll. | The measured `copy into page` is 0.8 to 8.8 ms p50, 19.6 and 46.0 ms p50 in the two runs whose frames were heavy, and 60.3 ms at a maximum - against 31.4 ms of paint in the same frame. It copies 30 MB per frame at scale 2 whatever the scroll moved, so it is scale-quadratic: exactly why a Retina window is worse than a 1x one. | Medium: `soft.rs`, the `Page` handoff in `lucinanet-ui`; needs the dirty rect the fork already computes. | LucinaNet (+ one field out of the fork) |
| 3 | Pay less per boundary, so a frame alternates cheap-and-cheap rather than cheap-and-19 ms: pre-raster the row the scroll is heading into (the engine knows the delta and the velocity the moment it sends the wheel event). | The bimodality is real and measured: the same configuration at 2x averaged 11.5 % of the window per frame with a median of 2.5 % and a maximum of 26 %, i.e. some frames touch nothing and one in four touches a quarter of the window. | Large, and partly outside: WebRender decides what a tile's invalidation means; the embedder side (a prefetch hint) is the part LucinaNet can own. Do it after 1, which may already fix the same thing. | WebRender patch + LucinaNet |
| 4 | Honour the dirty rect in the outer composite, so the one full-window colour draw of a frame that moved 11 % of its height is not a full-window draw. | Now has a magnitude: a render with `draws 0` and `color 1` takes 21-26 ms at the median on this box, of which WebRender accounts for only ~5 ms of `frame_build` - the remaining ~20 ms per document is that draw (finding 9). Wikipedia pays it 1.6 times per frame. `composite` reads 0.00 on those lines, so no column times it today; the clock that would is designed below, in "Next measurement: a clock inside composite and copy". | Large. | WebRender patch |
| 5 | Find what wakes layout three times per frame on Wikipedia, and what rebuilds a display list 58 times in the YouTube run that recorded two frames. | Measured: the synthetic page emitted 4 layout lines in 60 frames and all at load; Wikipedia 1152 lines in 363 frames of which 1124 did no work at all and 16 built a display list; YouTube 245 lines of which 58 built one. The cheap-but-constant wake is a per-frame cost no column shows you spending; the rebuild is the worst kind of frame to drop a scroll on.| Investigate first, with two runs and a saved copy: the same page with the sticky header removed, and `LUCINANET_LAYOUT_PHASES=1` on a local copy so the restyle column says which pass ran. | Engine fork, or nothing |
| 6 | Choose raster threads for the machine and the scale instead of `min(cores, 8)`. | **Not measured**: the build host has 24 cores and ran at load 45-100, so its thread behaviour says nothing about an 8-core M4 where four of the eight are efficiency cores. Raster is the biggest term, so the question is worth asking; the script answers it in one run each way (`--threads 4`). | Small: the count is already an env var (`LUCINANET_RASTER_THREADS`); the policy is the change. | LucinaNet |
| 7 | Find what the 14.7 ms of a paced scale-1 frame is - the part of the interval that is neither paint, copy nor present - before touching the pacer, and treat `FASTEST_FRAME_US`, not the 300 ms hold, as the constant a scroll actually meets. | Measured: `max(16.7 ms, 2 x last paint)` cannot fire while steps are in flight, so finding 10's ratios are the serial loop and the machine. The case the re-runs filled on the build host is 7.4 ms of paint in a 22.9 ms frame, ratio 3.08, which is the floor plus 64 % of loop; at scale 2 the paints pass 40 ms and the floor is invisible. **Not known:** how much of that loop is engine work and how much is contention on a box at median load 62 (`docs/analysis/scroll-bench-findings.md`, section 3 row `long s1 rust vsync`, and "The pacer is not what halves the scroll rate"). | Small, and it is a measurement rather than a patch: one Mac run of the same cell (`--pages long --scales 1 --raster rust`) separates structure from contention. Only after that does `FASTEST_FRAME_US` become a question, and `rules/pacing.rs` is Verus-verified and its spec says what it proves, so a change means updating the proof. | LucinaNet |

Order of payoff on the owner's machine: 1 first, because the swgl path is the path the Mac runs and tile raster is
the largest named part of its frame; the area disagreement that used to be this row's reason is not a disagreement
about unchanged tiles, and finding 2 gives the measurement that says so. Then 2, the whole-window copy, which
is pure overhead and grows with the square of the scale. 3 and 4 are behind a knob and a timer that this side cannot
see properly, so they want evidence from the fork before effort is spent - and the timer row 4 needs is designed
below, not written. 5 is a question to answer with two runs, not a fix. 7 is a measurement on the Mac, not a patch.
Run `scripts/scroll-bench.sh` on the Mac before and after each: the columns that should move for 1 and 3 are
`cache: tiles time` and the re-rastered area against what the frame's steps uncovered - **not**
`cache: tiles redrawn`, whose count is not the quantity either fix moves, since a tile is a square and the band a
scroll uncovers is a strip - `copy into page` for 2, and the `over 16.7` count of `frame interval` for all of them.

### Next measurement: a clock inside composite and copy

Design only; no code is written here, and the point of writing it down is that fix 4 and the unnamed fixed cost need
one number this bench cannot currently produce. What the page has is the frame's three containers - `paint`,
`present`, `copy`, timed in `crates/lucinanet-servo/src/engine.rs:1158-1172` - and WebRender's own parts, timed by
the `LUCINANET_WR_PHASES` patch (`patches/webrender/0003`) inside `Renderer::draw_frame`. Between them they leave
the two steps that a frame with nothing to draw still pays: the composite, and the readback into the buffer the
harness copies out of. The webrender line numbers below are of the pinned rev `29c07a6`.

**Where the timers would go.**

* The composite is not what `wr-phases`' `composite` field times. That field wraps the call to
  `Renderer::composite_frame` (`src/renderer/mod.rs:4078`, into `src/renderer/composite.rs:1219`), which only hands
  the surfaces to the compositor; the swgl work happens later and elsewhere. With `--render`,
  `SoftContext::compositor_config` (`crates/lucinanet-servo/src/soft.rs:81-90`) installs
  `SwCompositor::new(gl, Box::new(NoNativeCompositor), false)`, so the whole-frame composite of
  `patches/webrender/0002` runs inside `webview.paint()` and drains at the two ends of `Renderer::render_impl`
  (`src/renderer/mod.rs:1561`): `self.device.end_frame()` (`:1858`) and `compositor.end_frame(&mut self.device)`
  (`:1880`). Both would be timed there, inside the same `PHASES` gate the 0003 patch already uses, and printed as a
  second line so the existing one stays comparable:
  `wr-phases end render {ms} draw {ms} device_end {ms} compositor_end {ms}`.
* Inside `SwCompositor` (`src/compositor/sw_compositor.rs`), the two halves of the cost would be separated:
  `fn start_compositing` (`:1917`), where patch 0002 stopped clipping `frame_surfaces` to the dirty rects
  (`:1940`) and where every tile of every surface is queued through `queue_composite`, and the
  `composite_thread.wait_for_composites(false)` inside `fn end_frame` (`:1978`, at `:1985`) - the join. Queueing and
  joining are different costs, and only the second is the compositor's work. The same line would count what the
  whole-frame change actually composites - surfaces, tiles and device pixels - since `patches/webrender/0002` is
  whole-window by construction and nothing in the tables says how big that window is next to the 11 % a step moved.
  `wr-sw comp queue {ms} join {ms} surfaces {n} tiles {n} {kpx} kpx`.
* The readback and present pair is in `soft.rs`, where two of the three GL calls are invisible in the columns:
  `present()` (`:121-124`) is `gl.trace_frame(); gl.flush()`, and `with_frame()` (`:69-73`) starts with *the same two
  calls* before the closure that copies. So the flush of the frame is paid once in the `present` column and once in
  the `copy` column, and `copy` is the memcpy plus a flush it never names. The change would time the four pieces -
  `trace_frame`, `flush`, the copy closure, and the same pair inside `present` - and extend the line the harness
  already prints at `engine.rs:1174`, which is the family these counters belong to:
  `lucinanet: paint {us} us, present {us} us, copy {us} us, swgl trace {us} us, swgl flush {us} us, memcpy {us} us`.
  `read_to_image` (`soft.rs:92-110`) flushes too, but only the screenshot path calls it, so a scroll run does not
  pay it.
* Plumbing, so the columns exist: `crates/lucinanet-ui/src/scrollbench.rs` gains one `Line` variant beside
  `Line::WrPhases` (the enum at `:112-138`) and parses the two new lines in `parse_line` (`:143`), fields go on
  `Frame` beside `wr_composite_ms` (`:103`), and `columns()` (`:345-384`) appends them - `wr render (stats)`,
  `wr composite`, `present: swgl flush` and `copy into page` keep their names and their meaning, so the tables
  already in the findings page stay comparable with a run of this instrument. `json()` (`:456`) picks the new columns
  up by the same route, and an absent stage stays absent rather than zero.

**Two cells, one build.** Nothing else: the same binary, the same pages, and 3 runs each, because both cells already
have re-runs to compare against in `docs/analysis/scroll-bench-findings.md`.

```sh
scripts/scroll-bench.sh BIN --pages wiki --scales 2 --raster rust --pace vsync --runs 3
scripts/scroll-bench.sh BIN --pages long --scales 2 --raster rust --pace vsync --runs 3
```

Wikipedia at scale 2 is the clean case: 667 of its 785 frames contain no step, re-raster a median 0.0 % of the
window, and still paint 36.4 ms (section 6). Whatever the new columns say about a frame that drew nothing *is* the
fixed cost, with no tile term to subtract. `long` at scale 2 is the control and the one cell whose re-raster could
be called waste: 126 frames, 6 of them idle at a median 24.9 % of the window for 45.6 ms, over 120 scroll frames
that report 1.07 of the strip they uncovered.

**What each outcome would mean.**

* If `compositor_end` and the swgl `join` carry wiki's idle frames, the fixed cost is patch 0002's whole-frame
  composite, fix 4 is the item that pays, and its size is the kpx that line counts - at which point the 92 % of
  wiki's render that no WebRender column names has a name.
* If instead `device_end`, `swgl flush` or `swgl trace` carries it, the cost is getting the frame out of swgl rather
  than compositing it, and fix 2 - copying only the dirty rows - is the one to do first, with the composite left
  whole-frame because it costs nothing measurable. Note which of the two the harness itself is responsible for:
  `--render` presents into a buffer in memory, so a readback cost found here is a cost of this bench, and only
  transfers to the Mac through the same `with_frame` path.
* If the new columns sum to much less than the paint they are inside, neither is the fixed cost, and the next clock
  moves up into `Renderer::update` and the rest of `render_impl` rather than down into the compositor. That is the
  outcome the tile columns make most likely on wiki, whose render is unnamed rather than composited.
* And if `long`'s 6 idle frames show the same fixed cost as wiki's plus a tile term of their own, the verdict's
  reading of them - the tail of the band the last step uncovered, not a cache thrown away - is confirmed, and spec
  05's cause (i) closes on the last cell where it looked plausible.



### Reading it on the Mac, before changing anything

The M4 has the NEON path and faster cores, so the shape matters more than the absolute milliseconds. Six questions,
each answered by a column of the same table:

* Is it still raster? `cache: tiles time` over `paint`. If the ratio holds near what the build host showed (three
  quarters and up), fixes 2 and 3 are the Mac's fixes too. If it drops to a third, the machine is paying
  something else and the `paint` minus `tiles` minus `colour` remainder is where to look.
* Is the readback significant? `copy into page`, p50 and p90. the build host spent 3.7-20 ms of a 16.7 ms budget on a copy
  that draws nothing; a Mac's memory bandwidth is better and its window is the same 30 MB, so if this is over
  ~2 ms it is the cheapest win on the list.
* Is it the spikes or the floor? `frame interval` p50 against p90, with the `tiles redrawn` count beside them. A
  good p50 with a p90 two or three times worse, and a count column with a fat tail, is the tile-row spike (3). A
  uniformly bad p50 is 1 and 2.
* Does a real page rebuild layout? the `async scroll:` line on wiki and on the YouTube results page. Counted from
  the log lines themselves on the build host, Wikipedia built a display list **16 times in a 363-frame run** - an earlier
  reading of these same logs said "one stepped frame in five", which was the fold's pairing and not the page's
  behaviour - while the synthetic page emitted four layout lines in 60 frames and all four of them were at load.
  YouTube is the one that genuinely re-lays-out: 58 display lists in 245 layout lines. If the Mac shows the same
  split, 5 becomes worth the investigation, because a layout pass in the middle of a flick is the worst frame in
  the run.
* How fast does it present, against how long a frame takes? `frame interval` p50 divided by `paint` p50. Nezopt sat
  at 1.35 to 2.30, and at **2.04 and 2.30 in its two unpaced runs** - which the re-runs put at 1.05 to 9.04 over
  the cells they fill, and which is *not* the pacer's `max(16.7 ms, 2 x last paint)`: that branch cannot fire while
  steps are in flight (finding 10). A Mac that paints a scroll frame in 8 ms should show ~16 ms
  intervals, because `FASTEST_FRAME_US` is the floor it will hit. It is the
  cheapest number on the page to check and needs no code change to obtain.
* What does a frame cost when it has nothing to draw? `wr render` where `draw calls` is 0 or 1, with `documents per
  frame` beside it. Nezopt: 21-26 ms at the median, of which `wr frame build` accounts for 4-6 ms, and Wikipedia
  presents 1.6 documents per frame (finding 9). If a Mac shows the same ~15 ms remainder on a frame that drew
  nothing, the one full-window colour composite is the thing to attack (fix 4), and it would then carry a measured
  number rather than the "unknown" it has now.

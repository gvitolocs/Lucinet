# scroll-bench: what a scroll costs, and what the Mac has to answer

## Summary

**What dominates a frame is not the same thing on the synthetic page and on the two real ones.** On the page that
is nothing but a scroll it is the raster of WebRender's picture-cache tiles: `raster: tiles` is 63 % of WebRender's
render at scale 1, 81 % at scale 2, and 62 % at scale 2 through swgl, and in those three rows the render is 98 %,
95 % and 99 % of the paint respectively, so they are the paint's shares too (section 3: `long s1 rust vsync`,
`long s2 rust vsync`, `long s2 swgl vsync`). Copy and present are rounding beside them. At scale 1 even that is not what sets the
interval: the same row paints in 7.4 ms and presents 22.9 ms apart, and what is left is the serial loop and the
pacer's 16 ms floor. On wiki the largest part of a render is one no WebRender column names - 92 % of it at scale 2
(`wiki s2 rust vsync`) - while 1239 of the 1346 frames of the wiki cell
`wiki 1 rust fast` carry layout lines and 11 of its 60 stepped frames rebuilt a display list (section 4). On yt the cost is not inside `paint` at all: 75 % of an 88.6 ms frame at
scale 2 and 91 % of a 173.7 ms one at scale 1, with display lists of 23.5 ms and 33.2 ms sitting outside the timed
paint (section 3, `yt s2 rust vsync`, `yt s1 rust vsync`).

**Spec 05's cause (i), "tiles are redrawn that did not change", does not survive the area measurement.** Measured
against the strip the steps brought on screen, a frame that a step moved re-rasters a median 1.07 of that strip at
scale 2, 0.24 of it at scale 1, and 1.20 through swgl at scale 2 (section 6: `long 2 rust vsync`, `long 1 rust
vsync`, `long 2 swgl vsync`). The spec's check reads the tile *count*, and the count is above it - every bucket of
the scale-2 rust cell past its first two frames counts 4 to 10 tiles, and the swgl cell 2 to 16 (section 5) - but a
count says nothing about a tile that did not change once the area it covers is under what the steps uncovered, and
`tiles redrawn per frame <= 1.0` is not a condition a scroll can satisfy at any quality of caching, because a tile
is a square and the band a scroll uncovers is a strip. The honest test is a frame with no
step at all on a page that has stopped moving, and there is one such cell: 6 idle frames of 126, re-rastering a
median 24.9 % of a window for 45.6 ms of paint, which this page reads as the tail of the last step rather than a
cache thrown away (section 6, `long 2 rust vsync`).

**The cost that has no column is the one left standing.** On wiki, after the scroll stopped, 1732 of 1851 frames
contain no step, re-raster a median 0.0 % of the window, and still paint 17.7 ms at scale 1; at scale 2 it is 667
of 785 frames for 36.4 ms (section 6). Pooled over every run above, 10349 frames with no step in them re-rastered a median
0.0 % of a window while painting 9.0 ms, and 1000 of the frames that did move re-rastered nothing at all and still
painted a median 21.9 ms (section 6's last paragraph). Nothing times what is left: `present: swgl flush` reads 0.00
in every run of every matrix, the composite of a frame is whole-window by construction
(`patches/webrender/0002`), and the readback is timed only as `copy`, which is 0.6 to 33.4 ms of it.

**Not explained here.** What that fixed per-frame cost is, and how much of it is the composite and how much the
copy - the next measurement is named in `docs/specs/scroll-bench.md`, "Next measurement: a clock inside composite
and copy". Why three quarters of a yt frame falls outside `paint`. Why 92 % of wiki's render stays unnamed. Whether
any of it is the same on the Mac: no Mac number is in these tables, the tree this lane staged for the owner is at
`b40c70f`, and the commands are the section that follows the verdict. And that every millisecond here is nezopt's under load - median 62 over the
re-runs, 92 for the first matrix - so the shares and the ratios are what transfer and the absolute times are a
floor to improve on.

The measurement half of `docs/specs/scroll-bench.md`: the two re-runs that spec says are queued, run against the
committed source, what they say, and the command that finishes the job on the owner's machine. No fix is written
here; the fix list stays in the spec. Two of the spec's findings do change there, and the changed text is what the
spec now says rather than a note beside the old one: finding 2 and fix 1 lose the "swgl redraws ten times the area"
claim to sections 5 and 6, and finding 10 and fix 7 lose the pacer attribution to section "The pacer is not what
halves the scroll rate" below - a rule the code cannot be running while a scroll is in flight.

**The binary is `2c4adb9`** - read off the build log's own start line, so it names
the tree that made these milliseconds rather than the commit this page was written at. The spec's glue pin
`97cdbce8a0` is that merge on main's side (`97cdbce`, which pins the mozjs glue at `8d73eb3d8e`), and the merged
`Cargo.toml` carries the patched webrender at `29c07a6da2`: the tree these runs measured is the tree the spec means.
The scripts the runs went through are this branch's newest, and they are shell, not Rust, so they moved without the
binary. The build was one bq long job under the lock:

```
flock /tmp/lucinanet-servo-build.lock bq run --class long --who scroll-bench -- env \
  CARGO_TARGET_DIR=/home/nez/scratch/lucinanet/target-fullrust-x86 CC=clang CXX=clang++ PYTHON3=python3 \
  cargo +1.99.1 build --profile probe -p lucinanet-servo --features media
```

which finished in 13m37s with rc 0 and staged `bin/lucinanet-servo`, sha256 `b4f9c1a3653a7d5a3df5bce10201878461b27c09d0a1bcba225bf09c5514ac50`,
with `cargo test --profile probe -p lucinanet-ui` green against the same tree. The binary the first matrix ran was
built at 20:38 on Nov 13; the frame-keyed step plan landed at 21:09 (`d6e5472`) and the fold that sums a frame's
documents at 21:00 (`7fcc563`), so those rows were measured by the loop the analysis says is wrong. These are the
first rows measured by the loop the analysis describes.

**Load.** m1 saw 19 runs from 61 to 608 (median 92); the re-runs 53 runs from 36 to 82 (median 62). Every row below carries the load its own run wrote before it started, in its `load` column.
The frame times are still the machine's fault as much as the engine's; what transfers is the *division* of a frame
between its stages, which the engine's own counters do the attributing for.

## The measurement, as the runs made it

Six sections, generated from the run directories by the analysis tool - the reproduce command and the tool's
location are at the end of this page, and the `set` column of the first one says which matrix a row came from (`m1`
is the pre-rewrite driver, `m2` the
paced re-run, `m3` the unpaced one, `m4` the cells the other two left at a single run).

What the re-runs bought is the denominator: the cell that recorded no frame at all under the old driver records
enough now to divide a frame into stages. Both sentences below are counted off the run json, because the first version
of this paragraph was typed from one cell's count and got the number of runs wrong.

Of m1's 17 paced runs, 6 recorded no frame at all, and only 2 returned the thirty or more a frame-by-frame analysis needs (70 frames and 364 frames, on a page that never goes still, running on to its time budget). Its 2 unpaced runs returned 60/60.

44 of the 53 re-runs returned the sixty they asked for, 11 of them the whole run budget instead - 318 to 2890 frames, every one on a page that keeps repainting after the scroll stops. 9 came back thin, and sections 3, 5 and 6 do not read a run under twenty frames: m3 wiki 2x swgl fast, 1 frame; m4 yt 1x rust fast, 1 frame; m2 wiki 2x swgl vsync, 5 frames; m4 wiki 1x rust fast, 9 frames; m3 long 2x rust vsync, 12 frames; m3 yt 2x rust fast, 12 frames; m2 yt 2x rust vsync, 19 frames; m4 yt 1x rust vsync, 22 frames; m4 yt 1x rust vsync, 29 frames.

Sections 5 and 6, the warm-up of a run and the re-raster against the area a scroll uncovers, could not be asked of
three frames, and they are where the answer about tile re-rastering came from.

72 runs read, 72 matched to a load line by the clock, 0 whose block disagreed with the directory
### 1. frames returned, and the frame time, one row per run

| page | s | raster | pace | run | frames | steps | merged | iv p50 | iv p95 | iv max | lat p50 | paint p50 | paint p95 | paint max | copy p50 | copy p95 | present | area % | docs | load | wall s | set |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| long | 1 | rust | fast | r1 | 60 | 60 | 0 | 45.2 | 111.7 | 142.4 | 44.4 | 9.6 | 36.3 | 78.5 | 0.7 | 3.0 | 0.00 | 11.6 | 1.00 | 68.63 | 7 | m3 |
| long | 1 | rust | fast | r1 | 60 | 60 | 0 | 40.2 | 85.1 | 158.2 | 40.1 | 7.9 | 43.5 | 71.6 | 0.7 | 3.0 | 0.00 | 11.6 | 1.00 | 66.91 | 7 | m4 |
| long | 1 | rust | fast | r2 | 60 | 60 | 0 | 59.3 | 115.6 | 161.4 | 58.9 | 8.6 | 44.5 | 53.7 | 0.7 | 4.2 | 0.00 | 11.6 | 1.00 | 67.08 | 7 | m4 |
| long | 1 | rust | fast | r3 | 60 | 60 | 0 | 67.1 | 207.5 | 289.1 | 68.5 | 16.8 | 72.8 | 110.7 | 0.8 | 16.7 | 0.00 | 11.6 | 1.00 | 64.86 | 8 | m4 |
| long | 1 | rust | vsync | r1 | 12 | 60 | 51 | 77.4 | 197.1 | 240.0 | 5.0 | 39.8 | 142.5 | 187.1 | 1.1 | 19.1 | 0.00 | 58.0 | - | 160.03 | 5 | m1 |
| long | 1 | rust | vsync | r2 | 28 | 60 | 38 | 32.5 | 99.4 | 113.4 | 4.7 | 18.8 | 42.1 | 59.4 | 0.9 | 9.5 | 0.00 | 20.9 | - | 143.56 | 5 | m1 |
| long | 1 | rust | vsync | r1 | 63 | 122 | 67 | 23.4 | 115.3 | 156.1 | 6.6 | 7.2 | 42.3 | 108.8 | 0.7 | 2.8 | 0.00 | 23.1 | 1.00 | 42.35 | 5 | m2 |
| long | 1 | rust | vsync | r2 | 62 | 92 | 39 | 22.4 | 58.0 | 72.4 | 4.5 | 7.7 | 25.6 | 52.7 | 0.8 | 2.7 | 0.00 | 17.0 | 1.00 | 41.28 | 6 | m2 |
| long | 1 | swgl | vsync | r1 | 61 | 481 | 424 | 88.2 | 380.2 | 807.6 | 5.6 | 41.1 | 164.8 | 255.1 | 0.9 | 27.4 | 0.00 | 80.7 | 1.00 | 65.47 | 16 | m4 |
| long | 1 | swgl | vsync | r2 | 63 | 135 | 83 | 25.1 | 85.6 | 164.8 | 4.3 | 6.1 | 38.1 | 93.4 | 0.8 | 9.3 | 0.00 | 24.8 | 1.00 | 71.14 | 6 | m4 |
| long | 2 | rust | fast | r1 | 60 | 60 | 0 | 64.0 | 196.3 | 468.3 | 63.8 | 31.4 | 107.8 | 312.6 | 5.0 | 41.2 | 0.00 | 11.5 | - | 69.63 | 10 | m1 |
| long | 2 | rust | fast | r2 | 60 | 60 | 0 | 105.3 | 228.2 | 340.8 | 104.6 | 45.8 | 162.1 | 208.4 | 8.7 | 33.1 | 0.00 | 11.5 | - | 67.05 | 11 | m1 |
| long | 2 | rust | fast | r1 | 60 | 60 | 0 | 78.5 | 296.3 | 403.9 | 78.8 | 47.3 | 155.4 | 274.7 | 5.3 | 20.6 | 0.00 | 11.5 | 1.00 | 73.52 | 12 | m2 |
| long | 2 | rust | fast | r2 | 60 | 60 | 0 | 87.7 | 209.5 | 261.9 | 87.7 | 36.8 | 111.3 | 155.3 | 6.7 | 25.5 | 0.00 | 11.5 | 1.00 | 70.82 | 10 | m2 |
| long | 2 | rust | fast | r1 | 60 | 60 | 0 | 172.0 | 317.1 | 380.6 | 168.4 | 71.7 | 164.0 | 222.9 | 33.4 | 90.4 | 0.00 | 11.5 | 1.00 | 63.98 | 15 | m3 |
| long | 2 | rust | fast | r1 | 60 | 60 | 0 | 71.2 | 155.5 | 306.2 | 72.9 | 34.2 | 91.7 | 227.6 | 6.7 | 27.5 | 0.00 | 11.5 | 1.00 | 71.4 | 10 | m4 |
| long | 2 | rust | fast | r2 | 60 | 60 | 0 | 95.0 | 292.0 | 347.9 | 95.0 | 42.1 | 128.6 | 214.5 | 5.5 | 35.2 | 0.00 | 11.5 | 1.00 | 66.2 | 13 | m4 |
| long | 2 | rust | vsync | r1 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 61.97 | 6 | m1 |
| long | 2 | rust | vsync | r2 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 60.93 | 6 | m1 |
| long | 2 | rust | vsync | r3 | 3 | 60 | 57 | 371.2 | 448.4 | 456.9 | 13.0 | 244.0 | 255.3 | 256.6 | 19.6 | 44.3 | 0.00 | 57.8 | - | 63.03 | 9 | m1 |
| long | 2 | rust | vsync | r1 | 63 | 221 | 161 | 54.0 | 115.0 | 204.9 | 5.7 | 44.8 | 105.9 | 191.9 | 3.5 | 9.0 | 0.00 | 40.4 | 1.00 | 38.84 | 8 | m2 |
| long | 2 | rust | vsync | r2 | 63 | 168 | 108 | 42.5 | 80.6 | 90.6 | 8.5 | 36.2 | 74.5 | 81.4 | 3.4 | 6.5 | 0.00 | 31.0 | 1.00 | 38.05 | 7 | m2 |
| long | 2 | rust | vsync | r1 | 12 | 291 | 279 | 317.8 | 869.7 | 975.2 | 0.1 | 291.0 | 843.0 | 969.7 | 5.0 | 46.5 | 0.00 | 96.5 | 1.00 | 64.7 | 10 | m3 |
| long | 2 | swgl | fast | r1 | 60 | 60 | 0 | 124.5 | 415.4 | 561.1 | 125.1 | 41.3 | 184.4 | 384.3 | 13.8 | 84.0 | 0.00 | 11.5 | 1.00 | 81.23 | 16 | m3 |
| long | 2 | swgl | fast | r1 | 60 | 60 | 0 | 45.5 | 79.1 | 83.7 | 45.8 | 15.5 | 31.9 | 47.3 | 3.9 | 12.5 | 0.00 | 11.5 | 1.00 | 39.38 | 6 | m4 |
| long | 2 | swgl | fast | r2 | 60 | 60 | 0 | 77.2 | 166.0 | 236.5 | 78.5 | 31.0 | 71.1 | 144.1 | 6.9 | 25.3 | 0.00 | 11.5 | 1.00 | 40.1 | 9 | m4 |
| long | 2 | swgl | fast | r3 | 60 | 60 | 0 | 54.4 | 148.5 | 316.4 | 53.4 | 18.7 | 58.8 | 229.8 | 5.8 | 19.9 | 0.00 | 11.5 | 1.00 | 41.96 | 8 | m4 |
| long | 2 | swgl | vsync | r1 | 6 | 60 | 54 | 65.9 | 224.5 | 263.6 | 6.9 | 48.7 | 208.7 | 258.7 | 3.8 | 36.2 | 0.00 | 74.4 | - | 94.53 | 6 | m1 |
| long | 2 | swgl | vsync | r2 | 21 | 60 | 42 | 47.7 | 121.6 | 134.3 | 3.7 | 22.8 | 50.4 | 74.8 | 3.6 | 24.3 | 0.00 | 33.4 | - | 91.65 | 6 | m1 |
| long | 2 | swgl | vsync | r1 | 62 | 474 | 414 | 83.2 | 370.4 | 505.2 | 5.3 | 50.2 | 238.1 | 438.3 | 7.0 | 38.1 | 0.00 | 71.2 | 1.00 | 50.99 | 14 | m2 |
| long | 2 | swgl | vsync | r2 | 62 | 303 | 243 | 57.9 | 220.1 | 273.5 | 3.4 | 36.3 | 157.6 | 209.6 | 5.2 | 20.8 | 0.00 | 53.3 | 1.00 | 50.47 | 12 | m2 |
| wiki | 1 | rust | fast | r1 | 354 | 60 | 0 | 54.8 | 231.4 | 1168.6 | 75.8 | 33.6 | 132.5 | 1366.5 | 0.8 | 7.7 | 0.00 | 4.5 | 1.00 | 67.54 | 42 | m3 |
| wiki | 1 | rust | fast | r1 | 9 | 10 | 1 | 136.7 | 1073.9 | 1476.1 | 186.4 | 41.1 | 190.5 | 208.6 | 0.9 | 4.5 | 0.00 | 51.0 | 1.00 | 63.76 | 11 | m4 |
| wiki | 1 | rust | fast | r2 | 665 | 60 | 0 | 40.0 | 125.1 | 1412.0 | 46.8 | 22.7 | 75.7 | 511.6 | 0.8 | 4.9 | 0.00 | 2.7 | 1.00 | 67.1 | 41 | m4 |
| wiki | 1 | rust | fast | r3 | 318 | 60 | 0 | 43.8 | 197.1 | 1168.2 | 57.7 | 26.1 | 124.8 | 1062.5 | 0.9 | 8.0 | 0.00 | 5.8 | 1.00 | 71.33 | 28 | m4 |
| wiki | 1 | rust | vsync | r1 | 20 | 60 | 51 | 97.7 | 268.3 | 304.0 | 4.8 | 69.7 | 206.3 | 258.5 | 0.8 | 5.0 | 0.00 | 31.7 | - | 136.55 | 19 | m1 |
| wiki | 1 | rust | vsync | r2 | 70 | 60 | 47 | 59.7 | 149.7 | 238.3 | 1.3 | 32.7 | 124.8 | 194.5 | 0.8 | 6.9 | 0.00 | 12.0 | - | 106.87 | 22 | m1 |
| wiki | 1 | rust | vsync | r1 | 1128 | 294 | 234 | 26.6 | 89.8 | 328.7 | 3.9 | 15.0 | 58.8 | 207.8 | 0.7 | 3.8 | 0.00 | 3.8 | 1.00 | 40.22 | 60 | m2 |
| wiki | 1 | rust | vsync | r2 | 723 | 176 | 116 | 43.2 | 132.5 | 228.3 | 5.5 | 26.8 | 90.9 | 176.9 | 0.7 | 5.1 | 0.00 | 4.1 | 1.00 | 45.31 | 55 | m2 |
| wiki | 1 | swgl | vsync | r1 | 2890 | 75 | 24 | 12.7 | 25.9 | 144.1 | 5.7 | 3.8 | 11.0 | 44.9 | 0.6 | 1.7 | 0.00 | 0.5 | 1.00 | 68.25 | 56 | m4 |
| wiki | 1 | swgl | vsync | r2 | 2587 | 170 | 113 | 14.7 | 30.7 | 147.6 | 5.8 | 3.1 | 13.5 | 85.8 | 0.6 | 1.8 | 0.00 | 1.1 | 1.00 | 45.12 | 57 | m4 |
| wiki | 2 | rust | fast | r1 | 60 | 60 | 0 | 191.1 | 350.3 | 401.8 | 191.8 | 169.1 | 297.9 | 385.5 | 11.7 | 59.5 | 0.00 | 17.2 | 1.00 | 63.11 | 30 | m3 |
| wiki | 2 | rust | vsync | r1 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 66.86 | 15 | m1 |
| wiki | 2 | rust | vsync | r2 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 74.97 | 178 | m1 |
| wiki | 2 | rust | vsync | r3 | 3 | 60 | 57 | 478.4 | 693.6 | 717.5 | 4.6 | 212.7 | 640.2 | 687.7 | 14.5 | 58.5 | 0.00 | 20.4 | - | 607.83 | 8 | m1 |
| wiki | 2 | rust | vsync | r1 | 608 | 353 | 293 | 53.6 | 134.0 | 365.9 | 7.4 | 35.3 | 83.7 | 352.1 | 4.0 | 13.4 | 0.00 | 6.1 | 1.00 | 37.16 | 57 | m2 |
| wiki | 2 | rust | vsync | r2 | 177 | 496 | 436 | 74.8 | 302.8 | 450.9 | 4.9 | 53.4 | 298.2 | 425.8 | 4.7 | 16.9 | 0.00 | 17.6 | 1.00 | 39.31 | 36 | m2 |
| wiki | 2 | swgl | fast | r1 | 1 | 2 | 1 | - | - | - | 1.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.0 | 0.00 | - | - | 81.76 | 13 | m3 |
| wiki | 2 | swgl | fast | r1 | 120 | 60 | 0 | 57.5 | 165.4 | 239.0 | 47.0 | 36.4 | 113.1 | 148.2 | 8.1 | 31.4 | 0.00 | 9.1 | 1.00 | 45.2 | 27 | m4 |
| wiki | 2 | swgl | fast | r2 | 477 | 60 | 0 | 47.6 | 142.1 | 314.4 | 65.6 | 27.1 | 103.1 | 272.3 | 5.8 | 22.7 | 0.00 | 2.0 | 1.00 | 51.95 | 44 | m4 |
| wiki | 2 | swgl | fast | r3 | 500 | 60 | 0 | 56.0 | 164.7 | 390.8 | 79.4 | 31.0 | 108.2 | 333.3 | 5.8 | 31.2 | 0.00 | 2.0 | 1.00 | 62.01 | 53 | m4 |
| wiki | 2 | swgl | vsync | r1 | 2 | 60 | 58 | 538.2 | 538.2 | 538.2 | 7.1 | 114.7 | 129.1 | 130.7 | 46.0 | 83.9 | 0.00 | 16.3 | - | 86.84 | 7 | m1 |
| wiki | 2 | swgl | vsync | r2 | 364 | 60 | 50 | 44.6 | 129.1 | 245.7 | 3.8 | 23.9 | 70.9 | 151.5 | 5.6 | 22.4 | 0.00 | 2.7 | - | 80.76 | 38 | m1 |
| wiki | 2 | swgl | vsync | r1 | 434 | 491 | 431 | 65.5 | 245.8 | 747.3 | 3.3 | 36.9 | 153.3 | 695.6 | 6.8 | 39.1 | 0.00 | 6.7 | 1.00 | 57.09 | 58 | m2 |
| wiki | 2 | swgl | vsync | r2 | 5 | 287 | 282 | 336.1 | 959.4 | 1059.2 | 1.7 | 180.4 | 721.9 | 851.9 | 26.1 | 41.5 | 0.00 | 107.1 | 1.00 | 68.51 | 13 | m2 |
| yt | 1 | rust | fast | r1 | 67 | 60 | 0 | 106.2 | 694.0 | 980.4 | 116.1 | 88.0 | 251.3 | 525.0 | 0.9 | 3.4 | 0.00 | 103.4 | 1.00 | 55.79 | 31 | m4 |
| yt | 1 | rust | fast | r2 | 65 | 60 | 0 | 95.2 | 544.5 | 663.5 | 115.1 | 85.2 | 184.1 | 297.7 | 0.8 | 3.1 | 0.00 | 107.9 | 1.00 | 51.91 | 28 | m4 |
| yt | 1 | rust | fast | r3 | 1 | 2 | 1 | - | - | - | 533.6 | 19.9 | 19.9 | 19.9 | 0.7 | 0.7 | 0.00 | 0.0 | 1.00 | 50.33 | 21 | m4 |
| yt | 1 | rust | vsync | r1 | 29 | 627 | 598 | 193.6 | 1052.5 | 1213.9 | 3.1 | 15.6 | 194.9 | 252.0 | 0.8 | 10.0 | 0.00 | 39.6 | 1.00 | 58.63 | 29 | m4 |
| yt | 1 | rust | vsync | r2 | 22 | 616 | 594 | 173.7 | 1540.9 | 1840.4 | 7.7 | 19.2 | 149.6 | 259.4 | 0.8 | 5.4 | 0.00 | 33.1 | 1.00 | 61.96 | 32 | m4 |
| yt | 1 | rust | vsync | r3 | 67 | 212 | 163 | 26.0 | 173.3 | 725.7 | 6.3 | 3.6 | 47.7 | 219.5 | 0.8 | 2.1 | 0.00 | 27.2 | 1.00 | 64.18 | 23 | m4 |
| yt | 2 | rust | fast | r1 | 12 | 13 | 1 | 347.8 | 1346.7 | 1715.9 | 391.4 | 109.5 | 452.6 | 615.6 | 19.2 | 111.8 | 0.00 | 18.5 | 1.00 | 68.66 | 28 | m3 |
| yt | 2 | rust | fast | r1 | 61 | 60 | 0 | 286.2 | 1487.9 | 1901.5 | 286.2 | 206.4 | 1064.6 | 1263.9 | 6.8 | 41.4 | 0.00 | 72.4 | 1.00 | 65.33 | 47 | m4 |
| yt | 2 | rust | fast | r2 | 65 | 60 | 0 | 215.4 | 797.1 | 1515.9 | 228.4 | 212.8 | 713.0 | 1350.7 | 5.3 | 28.5 | 0.00 | 72.5 | 1.00 | 69.28 | 41 | m4 |
| yt | 2 | rust | fast | r3 | 62 | 60 | 0 | 236.5 | 702.4 | 865.9 | 244.8 | 225.7 | 692.0 | 850.0 | 4.9 | 13.0 | 0.00 | 79.8 | 1.00 | 67.43 | 35 | m4 |
| yt | 2 | rust | vsync | r1 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 456.43 | 27 | m1 |
| yt | 2 | rust | vsync | r2 | 0 | 60 | 60 | - | - | - | - | - | - | - | - | - | - | - | - | 289.01 | 18 | m1 |
| yt | 2 | rust | vsync | r3 | 3 | 60 | 57 | 108.5 | 125.5 | 127.4 | 5.1 | 46.2 | 79.0 | 82.6 | 6.5 | 22.9 | 0.00 | 36.9 | - | 215.87 | 21 | m1 |
| yt | 2 | rust | vsync | r1 | 19 | 301 | 282 | 92.9 | 407.0 | 615.6 | 6.1 | 25.0 | 113.6 | 186.5 | 5.9 | 13.8 | 0.00 | 34.9 | 1.00 | 41.31 | 23 | m2 |
| yt | 2 | rust | vsync | r2 | 68 | 567 | 508 | 88.6 | 580.2 | 807.6 | 7.8 | 18.1 | 172.2 | 393.4 | 4.1 | 11.2 | 0.00 | 30.7 | 1.00 | 43.27 | 31 | m2 |
| yt | 2 | swgl | vsync | r1 | 71 | 223 | 164 | 41.4 | 163.0 | 1011.4 | 7.2 | 17.6 | 65.2 | 96.7 | 5.6 | 14.1 | 0.00 | 28.9 | 1.00 | 38.6 | 24 | m4 |
| yt | 2 | swgl | vsync | r2 | 64 | 810 | 750 | 124.9 | 741.4 | 1266.0 | 6.3 | 15.6 | 69.4 | 468.0 | 5.1 | 13.5 | 0.00 | 27.5 | 1.00 | 35.98 | 34 | m4 |

### 2. the spread over the runs of one configuration (median of the per-run medians)

| page | s | raster | pace | runs | sets | frames per run | interval p50 | interval p95 | paint p50 | copy p50 | tiles p50 | tile area % | iv/paint |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| long | 1 | rust | fast | 4 | m3,m4 | m3:60,m4:60,m4:60,m4:60 | 52.2 (40.2..67.1) | 113.6 (85.1..207.5) | 9.1 (7.9..16.8) | 0.7 (0.7..0.8) | 0.0 (0.0..0.0) | 11.6 (11.6..11.6) | 5.74 |
| long | 1 | rust | vsync | 4 | m1,m2 | m1:12,m1:28,m2:63,m2:62 | 27.9 (22.4..77.4) | 107.3 (58.0..197.1) | 13.2 (7.2..39.8) | 0.8 (0.7..1.1) | 4.8 (3.9..26.6) | 22.0 (17.0..58.0) | 2.11 |
| long | 1 | swgl | vsync | 2 | m4 | m4:61,m4:63 | 56.7 (25.1..88.2) | 232.9 (85.6..380.2) | 23.6 (6.1..41.1) | 0.8 (0.8..0.9) | 10.5 (0.8..20.2) | 52.7 (24.8..80.7) | 2.40 |
| long | 2 | rust | fast | 7 | m1,m2,m3,m4 | m1:60,m1:60,m2:60,m2:60,m3:60,m4:60,m4:60 | 87.7 (64.0..172.0) | 228.2 (155.5..317.1) | 42.1 (31.4..71.7) | 6.7 (5.0..33.4) | 15.6 (14.9..26.2) | 11.5 (11.5..11.5) | 2.08 |
| long | 2 | rust | vsync | 4 | m1,m2,m3 | m1:3,m2:63,m2:63,m3:12 | 185.9 (42.5..371.2) | 281.7 (80.6..869.7) | 144.4 (36.2..291.0) | 4.2 (3.4..19.6) | 123.7 (27.4..230.8) | 49.1 (31.0..96.5) | 1.29 |
| long | 2 | swgl | fast | 4 | m3,m4 | m3:60,m4:60,m4:60,m4:60 | 65.8 (45.5..124.5) | 157.3 (79.1..415.4) | 24.8 (15.5..41.3) | 6.4 (3.9..13.8) | 1.4 (1.1..5.0) | 11.5 (11.5..11.5) | 2.65 |
| long | 2 | swgl | vsync | 4 | m1,m2 | m1:6,m1:21,m2:62,m2:62 | 61.9 (47.7..83.2) | 222.3 (121.6..370.4) | 42.5 (22.8..50.2) | 4.5 (3.6..7.0) | 23.3 (18.9..31.9) | 62.3 (33.4..74.4) | 1.45 |
| wiki | 1 | rust | fast | 4 | m3,m4 | m3:354,m4:9,m4:665,m4:318 | 49.3 (40.0..136.7) | 214.2 (125.1..1073.9) | 29.8 (22.7..41.1) | 0.9 (0.8..0.9) | 0.0 (0.0..0.0) | 5.1 (2.7..51.0) | 1.65 |
| wiki | 1 | rust | vsync | 4 | m1,m2 | m1:20,m1:70,m2:1128,m2:723 | 51.4 (26.6..97.7) | 141.1 (89.8..268.3) | 29.8 (15.0..69.7) | 0.7 (0.7..0.8) | 0.0 (0.0..0.0) | 8.0 (3.8..31.7) | 1.73 |
| wiki | 1 | swgl | vsync | 2 | m4 | m4:2890,m4:2587 | 13.7 (12.7..14.7) | 28.3 (25.9..30.7) | 3.4 (3.1..3.8) | 0.6 (0.6..0.6) | 0.0 (0.0..0.0) | 0.8 (0.5..1.1) | 3.98 |
| wiki | 2 | rust | fast | 1 | m3 | m3:60 | 191.1 (191.1..191.1) | 350.3 (350.3..350.3) | 169.1 (169.1..169.1) | 11.7 (11.7..11.7) | 10.5 (10.5..10.5) | 17.2 (17.2..17.2) | 1.13 |
| wiki | 2 | rust | vsync | 3 | m1,m2 | m1:3,m2:608,m2:177 | 74.8 (53.6..478.4) | 302.8 (134.0..693.6) | 53.4 (35.3..212.7) | 4.7 (4.0..14.5) | 0.0 (0.0..63.5) | 17.6 (6.1..20.4) | 1.40 |
| wiki | 2 | swgl | fast | 3 | m4 | m4:120,m4:477,m4:500 | 56.0 (47.6..57.5) | 164.7 (142.1..165.4) | 31.0 (27.1..36.4) | 5.8 (5.8..8.1) | 0.0 (0.0..0.0) | 2.0 (2.0..9.1) | 1.81 |
| wiki | 2 | swgl | vsync | 3 | m1,m2 | m1:364,m2:434,m2:5 | 65.5 (44.6..336.1) | 245.8 (129.1..959.4) | 36.9 (23.9..180.4) | 6.8 (5.6..26.1) | 0.0 (0.0..154.0) | 6.7 (2.7..107.1) | 1.77 |
| yt | 1 | rust | fast | 2 | m4 | m4:67,m4:65 | 100.7 (95.2..106.2) | 619.3 (544.5..694.0) | 86.6 (85.2..88.0) | 0.8 (0.8..0.9) | 20.3 (19.5..21.1) | 105.6 (103.4..107.9) | 1.16 |
| yt | 1 | rust | vsync | 3 | m4 | m4:29,m4:22,m4:67 | 173.7 (26.0..193.6) | 1052.5 (173.3..1540.9) | 15.6 (3.6..19.2) | 0.8 (0.8..0.8) | 2.7 (0.9..3.8) | 33.1 (27.2..39.6) | 11.15 |
| yt | 2 | rust | fast | 4 | m3,m4 | m3:12,m4:61,m4:65,m4:62 | 261.4 (215.4..347.8) | 1071.9 (702.4..1487.9) | 209.6 (109.5..225.7) | 6.0 (4.9..19.2) | 58.6 (53.3..63.2) | 72.4 (18.5..79.8) | 1.25 |
| yt | 2 | rust | vsync | 3 | m1,m2 | m1:3,m2:19,m2:68 | 92.9 (88.6..108.5) | 407.0 (125.5..580.2) | 25.0 (18.1..46.2) | 5.9 (4.1..6.5) | 9.5 (2.7..10.5) | 34.9 (30.7..36.9) | 3.72 |
| yt | 2 | swgl | vsync | 2 | m4 | m4:71,m4:64 | 83.1 (41.4..124.9) | 452.2 (163.0..741.4) | 16.6 (15.6..17.6) | 5.4 (5.1..5.6) | 0.2 (0.1..0.4) | 28.2 (27.5..28.9) | 5.02 |

### 3. where the frame's milliseconds go: the measured containers, then the named parts inside them

Every number below is a median of per-run medians over the runs of the rewritten driver that
returned twenty frames or more - the pre-rewrite rows are in sections 1, 2 and 4, where the count
of frames each run got is the point. Prose on the findings page quotes these cells and nothing else.
Medians do not add, so a named part can exceed the container it is inside (the row reading 117 % of
`wr render` says the two medians came from different frames of the same cell) and the remainder can
come out negative. Read the shares, not the subtraction.

- long s1 rust fast
    frame 52.2 ms = paint 9.1 (17%) + copy 0.7 (1%) + present 0.0 + the rest of the loop 42.4 (81%)
    paint 9.1 ms = wr render 8.5 (93% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.6
    wr render 8.5 ms named parts: wr frame build 10.0 ms (117%) | inside render and unnamed -1.5 (-17% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 42.4, so layout sits inside paint or too small to place
- long s1 rust vsync
    frame 22.9 ms = paint 7.4 (33%) + copy 0.7 (3%) + present 0.0 + the rest of the loop 14.7 (64%)
    paint 7.4 ms = wr render 7.2 (98% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.2
    wr render 7.2 ms named parts: raster: tiles 4.6 ms (63%), wr frame build 4.3 ms (59%), colour pass 0.1 ms (1%) | inside render and unnamed -1.7 (-24% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 14.7, so layout sits inside paint or too small to place
- long s1 swgl vsync
    frame 56.7 ms = paint 23.6 (42%) + copy 0.8 (1%) + present 0.0 + the rest of the loop 32.2 (57%)
    paint 23.6 ms = wr render 23.0 (97% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.6
    wr render 23.0 ms named parts: wr frame build 18.4 ms (80%), raster: tiles 10.5 ms (46%), colour pass 0.2 ms (1%) | inside render and unnamed -6.1 (-27% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 32.2, so layout sits inside paint or too small to place
- long s2 rust fast
    frame 87.7 ms = paint 42.1 (48%) + copy 6.7 (8%) + present 0.0 + the rest of the loop 38.9 (44%)
    paint 42.1 ms = wr render 39.5 (94% of paint) + wr update 0.0 + the part of paint WebRender does not name 2.6
    wr render 39.5 ms named parts: raster: tiles 15.6 ms (39%), wr frame build 7.2 ms (18%), colour pass 0.1 ms (0%) | inside render and unnamed 16.6 (42% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 38.9, so layout sits inside paint or too small to place
- long s2 rust vsync
    frame 48.2 ms = paint 40.5 (84%) + copy 3.4 (7%) + present 0.0 + the rest of the loop 4.3 (9%)
    paint 40.5 ms = wr render 38.5 (95% of paint) + wr update 0.0 + the part of paint WebRender does not name 2.0
    wr render 38.5 ms named parts: raster: tiles 31.3 ms (81%), wr frame build 8.9 ms (23%), colour pass 2.5 ms (6%) | inside render and unnamed -4.2 (-11% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 4.3, so layout sits inside paint or too small to place
- long s2 swgl fast
    frame 65.8 ms = paint 24.8 (38%) + copy 6.4 (10%) + present 0.0 + the rest of the loop 34.6 (53%)
    paint 24.8 ms = wr render 24.2 (98% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.6
    wr render 24.2 ms named parts: wr frame build 8.9 ms (37%), raster: tiles 1.4 ms (6%), colour pass 0.1 ms (0%) | inside render and unnamed 13.8 (57% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 34.6, so layout sits inside paint or too small to place
- long s2 swgl vsync
    frame 70.5 ms = paint 43.3 (61%) + copy 6.1 (9%) + present 0.0 + the rest of the loop 21.2 (30%)
    paint 43.3 ms = wr render 42.8 (99% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.5
    wr render 42.8 ms named parts: raster: tiles 26.4 ms (62%), wr frame build 19.6 ms (46%), colour pass 0.7 ms (2%) | inside render and unnamed -4.0 (-9% of render)
    layout lines of the frame: nothing | frame minus (paint+copy+present) is 21.2, so layout sits inside paint or too small to place
- wiki s1 rust fast
    frame 43.8 ms = paint 26.1 (59%) + copy 0.8 (2%) + present 0.0 + the rest of the loop 16.9 (39%)
    paint 26.1 ms = wr render 24.5 (94% of paint) + wr update 0.0 + the part of paint WebRender does not name 1.6
    wr render 24.5 ms named parts: wr frame build 5.9 ms (24%) | inside render and unnamed 18.6 (76% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 16.9, so layout sits inside paint or too small to place
- wiki s1 rust vsync
    frame 34.9 ms = paint 20.9 (60%) + copy 0.7 (2%) + present 0.0 + the rest of the loop 13.3 (38%)
    paint 20.9 ms = wr render 19.5 (93% of paint) + wr update 0.0 + the part of paint WebRender does not name 1.4
    wr render 19.5 ms named parts: wr frame build 3.7 ms (19%) | inside render and unnamed 15.8 (81% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 13.3, so layout sits inside paint or too small to place
- wiki s1 swgl vsync
    frame 13.7 ms = paint 3.4 (25%) + copy 0.6 (4%) + present 0.0 + the rest of the loop 9.7 (71%)
    paint 3.4 ms = wr render 2.5 (73% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.9
    wr render 2.5 ms named parts: wr frame build 2.5 ms (102%) | inside render and unnamed -0.0 (-2% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 9.7, so layout sits inside paint or too small to place
- wiki s2 rust fast
    frame 191.1 ms = paint 169.1 (89%) + copy 11.7 (6%) + present 0.0 + the rest of the loop 10.2 (5%)
    paint 169.1 ms = wr render 157.5 (93% of paint) + wr update 0.0 + the part of paint WebRender does not name 11.6
    wr render 157.5 ms named parts: wr frame build 17.2 ms (11%), raster: tiles 10.5 ms (7%) | inside render and unnamed 129.8 (82% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 10.2, so layout sits inside paint or too small to place
- wiki s2 rust vsync
    frame 64.2 ms = paint 44.3 (69%) + copy 4.4 (7%) + present 0.0 + the rest of the loop 15.5 (24%)
    paint 44.3 ms = wr render 42.5 (96% of paint) + wr update 0.0 + the part of paint WebRender does not name 1.8
    wr render 42.5 ms named parts: wr frame build 3.5 ms (8%) | inside render and unnamed 39.0 (92% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 15.5, so layout sits inside paint or too small to place
- wiki s2 swgl fast
    frame 56.0 ms = paint 31.0 (55%) + copy 5.8 (10%) + present 0.0 + the rest of the loop 19.2 (34%)
    paint 31.0 ms = wr render 29.0 (93% of paint) + wr update 0.0 + the part of paint WebRender does not name 2.0
    wr render 29.0 ms named parts: wr frame build 4.9 ms (17%) | inside render and unnamed 24.1 (83% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 19.2, so layout sits inside paint or too small to place
- wiki s2 swgl vsync
    frame 65.5 ms = paint 36.9 (56%) + copy 6.8 (10%) + present 0.0 + the rest of the loop 21.7 (33%)
    paint 36.9 ms = wr render 35.0 (95% of paint) + wr update 0.0 + the part of paint WebRender does not name 1.9
    wr render 35.0 ms named parts: wr frame build 5.5 ms (16%) | inside render and unnamed 29.5 (84% of render)
    layout lines of the frame: layout: restyle+trees 0.3 ms | frame minus (paint+copy+present) is 21.7, so layout sits inside paint or too small to place
- yt s1 rust fast
    frame 100.7 ms = paint 86.6 (86%) + copy 0.8 (1%) + present 0.0 + the rest of the loop 13.2 (13%)
    paint 86.6 ms = wr render 77.0 (89% of paint) + wr update 0.0 + the part of paint WebRender does not name 9.6
    wr render 77.0 ms named parts: colour pass 58.3 ms (76%), raster: tiles 20.3 ms (26%), wr frame build 1.7 ms (2%), cache: alpha 0.1 ms (0%) | inside render and unnamed -3.4 (-4% of render)
    layout lines of the frame: layout: display list 19.3 ms, layout: restyle+trees 1.2 ms | frame minus (paint+copy+present) is 13.2, so layout sits outside the timed paint()
- yt s1 rust vsync
    frame 173.7 ms = paint 15.6 (9%) + copy 0.8 (0%) + present 0.0 + the rest of the loop 157.4 (91%)
    paint 15.6 ms = wr render 16.5 (106% of paint) + wr update 0.0 + the part of paint WebRender does not name -0.9
    wr render 16.5 ms named parts: raster: tiles 2.7 ms (16%), wr frame build 1.6 ms (10%), cache: alpha 0.1 ms (1%), colour pass 0.1 ms (1%) | inside render and unnamed 12.1 (73% of render)
    layout lines of the frame: layout: display list 33.2 ms, layout: restyle+trees 9.5 ms | frame minus (paint+copy+present) is 157.4, so layout sits outside the timed paint()
- yt s2 rust fast
    frame 236.5 ms = paint 212.8 (90%) + copy 5.3 (2%) + present 0.0 + the rest of the loop 18.5 (8%)
    paint 212.8 ms = wr render 186.0 (87% of paint) + wr update 0.0 + the part of paint WebRender does not name 26.8
    wr render 186.0 ms named parts: colour pass 115.1 ms (62%), raster: tiles 62.9 ms (34%), wr frame build 2.0 ms (1%), cache: alpha 0.1 ms (0%) | inside render and unnamed 5.9 (3% of render)
    layout lines of the frame: layout: display list 20.1 ms, layout: restyle+trees 0.8 ms | frame minus (paint+copy+present) is 18.5, so layout sits inside paint or too small to place
- yt s2 rust vsync
    frame 88.6 ms = paint 18.1 (20%) + copy 4.1 (5%) + present 0.0 + the rest of the loop 66.4 (75%)
    paint 18.1 ms = wr render 16.0 (88% of paint) + wr update 0.0 + the part of paint WebRender does not name 2.1
    wr render 16.0 ms named parts: raster: tiles 2.7 ms (17%), wr frame build 1.5 ms (9%), colour pass 0.3 ms (2%), cache: alpha 0.1 ms (1%) | inside render and unnamed 11.4 (71% of render)
    layout lines of the frame: layout: display list 23.5 ms, layout: restyle+trees 3.6 ms | frame minus (paint+copy+present) is 66.4, so layout sits outside the timed paint()
- yt s2 swgl vsync
    frame 83.1 ms = paint 16.6 (20%) + copy 5.4 (6%) + present 0.0 + the rest of the loop 61.2 (74%)
    paint 16.6 ms = wr render 15.8 (95% of paint) + wr update 0.0 + the part of paint WebRender does not name 0.8
    wr render 15.8 ms named parts: wr frame build 1.8 ms (11%), colour pass 0.2 ms (2%), raster: tiles 0.2 ms (2%), cache: alpha 0.1 ms (0%) | inside render and unnamed 13.4 (85% of render)
    layout lines of the frame: layout: display list 25.7 ms, layout: restyle+trees 4.4 ms | frame minus (paint+copy+present) is 61.2, so layout sits outside the timed paint()

### 4. layout, the `full_paint` flag, and the frame that had nothing to draw

The flag column is here to be struck out: webrender's `RendererStats::merge` assigns `full_paint = true`
unconditionally (src/renderer/mod.rs:4731 of the pinned rev), so it says a frame was rendered and nothing
about how much of the window it covered. A claim resting on it - every frame repaints the whole window -
is not supported by this diagnostic. Section 6 is where that question can actually be answered.

| page | s | raster | pace | runs | frames | frames with layout | frames that built a list | `full_paint` true (always) | 0-1-draw frames | their wr render p50 | async scroll line |
|---|---|---|---|---|---|---|---|---|---|---|---|
| long | 1 | rust | fast | 4 | 240 | 0 | 0 | 240 | 152 | 5.5 | 60 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| long | 1 | rust | vsync | 4 | 165 | 0 | 0 | 162 | 66 | 4.8 | 9 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| long | 1 | swgl | vsync | 2 | 124 | 0 | 0 | 123 | 35 | 3.0 | 57 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| long | 2 | rust | fast | 7 | 420 | 0 | 0 | 420 | 182 | 24.5 | 60 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| long | 2 | rust | vsync | 6 | 141 | 0 | 0 | 141 | 13 | 15.0 | no frame was presented while the steps went out, so the run says nothing about the scroll |
| long | 2 | swgl | fast | 4 | 240 | 0 | 0 | 240 | 104 | 19.5 | 60 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| long | 2 | swgl | vsync | 4 | 151 | 0 | 0 | 150 | 10 | 14.0 | 6 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| wiki | 1 | rust | fast | 4 | 1346 | 1239 | 38 | 1333 | 1286 | 27.2 | 11 of the 60 frames that followed a step rebuilt a display list: the scroll went through layout |
| wiki | 1 | rust | vsync | 4 | 1941 | 1871 | 14 | 1921 | 1857 | 26.0 | 2 of the 9 frames that followed a step rebuilt a display list: the scroll went through layout |
| wiki | 1 | swgl | vsync | 2 | 5477 | 5174 | 6 | 5461 | 5419 | 2.5 | 2 of the 51 frames that followed a step rebuilt a display list: the scroll went through layout |
| wiki | 2 | rust | fast | 1 | 60 | 52 | 2 | 57 | 32 | 148.5 | 2 of the 60 frames that followed a step rebuilt a display list: the scroll went through layout |
| wiki | 2 | rust | vsync | 5 | 788 | 778 | 12 | 769 | 736 | 49.0 | no frame was presented while the steps went out, so the run says nothing about the scroll |
| wiki | 2 | swgl | fast | 4 | 1098 | 1040 | 6 | 1091 | 1018 | 28.0 | 1 frames followed a step and none reported a reflow at all: the compositor moved the scroll tree alone |
| wiki | 2 | swgl | vsync | 4 | 805 | 755 | 12 | 795 | 767 | 65.5 | 1 of the 2 frames that followed a step rebuilt a display list: the scroll went through layout |
| yt | 1 | rust | fast | 3 | 133 | 85 | 71 | 120 | 14 | 8.0 | 34 of the 60 frames that followed a step rebuilt a display list: the scroll went through layout |
| yt | 1 | rust | vsync | 3 | 118 | 96 | 65 | 115 | 19 | 5.0 | 19 of the 29 frames that followed a step rebuilt a display list: the scroll went through layout |
| yt | 2 | rust | fast | 4 | 200 | 142 | 109 | 177 | 27 | 37.0 | 6 of the 12 frames that followed a step rebuilt a display list: the scroll went through layout |
| yt | 2 | rust | vsync | 5 | 90 | 73 | 59 | 85 | 19 | 14.2 | no frame was presented while the steps went out, so the run says nothing about the scroll |
| yt | 2 | swgl | vsync | 2 | 135 | 117 | 82 | 129 | 19 | 14.8 | 28 of the 59 frames that followed a step rebuilt a display list: the scroll went through layout |

### 5. the frames of a run in the order they came: does a scroll get cheaper once the cache is warm?

Pooled per-frame values, every run of the configuration together, by the position of the frame in its
run. `area` is the tiles a frame re-rastered as a share of the window. A scroll of 120 CSS px in a 1090 CSS
px window uncovers 11 % of it at one step per frame; the paced runs merge two to four steps into a frame, so
the share a frame re-rasters in passing is larger than 11 % and section 6 is what separates that from waste.

| page | s | raster | pace | frames | area % | tiles | paint | interval | kpx |
|---|---|---|---|---|---|---|---|---|---|
| long | 1 | rust | fast | 4 | 0.0 (0.0..0.0) | 0.0 | 7.0 | - | 0 |
| long | 1 | rust | fast | 4 | 0.0 (0.0..0.0) | 0.0 | 2.2 | 29.0 | 0 |
| long | 1 | rust | fast | 4 | 2.2 (2.2..2.2) | 1.0 | 15.7 | 70.3 | 41 |
| long | 1 | rust | fast | 12 | 0.0 (0.0..47.8) | 0.0 | 10.7 | 52.4 | 0 |
| long | 1 | rust | fast | 24 | 0.0 (0.0..50.0) | 0.0 | 8.3 | 44.0 | 0 |
| long | 1 | rust | fast | 48 | 1.3 (0.0..46.9) | 0.5 | 11.6 | 56.8 | 24 |
| long | 1 | rust | fast | 96 | 0.0 (0.0..55.6) | 0.0 | 12.1 | 52.5 | 0 |
| long | 1 | rust | fast | 48 | 0.0 (0.0..50.0) | 0.0 | 7.1 | 50.4 | 0 |
| long | 1 | rust | vsync | 2 | 0.0 (0.0..0.0) | 0.0 | 6.4 | - | 0 |
| long | 1 | rust | vsync | 2 | 25.0 (0.0..50.0) | 2.0 | 55.7 | 93.6 | 474 |
| long | 1 | rust | vsync | 1 | 50.0 | 4.0 | 10.5 | 29.1 | 948 |
| long | 1 | rust | vsync | 6 | 25.0 (0.0..50.0) | 1.5 | 10.6 | 20.8 | 474 |
| long | 1 | rust | vsync | 12 | 2.8 (0.0..46.9) | 1.0 | 6.3 | 23.3 | 52 |
| long | 1 | rust | vsync | 24 | 2.8 (0.0..55.6) | 1.0 | 7.2 | 20.4 | 52 |
| long | 1 | rust | vsync | 48 | 3.0 (0.0..50.0) | 1.0 | 6.8 | 22.2 | 57 |
| long | 1 | rust | vsync | 28 | 3.0 (0.0..104.8) | 1.0 | 11.9 | 25.3 | 57 |
| long | 1 | swgl | vsync | 2 | 25.0 (0.0..50.0) | 2.0 | 54.5 | - | 474 |
| long | 1 | swgl | vsync | 2 | 73.5 (0.0..146.9) | 4.0 | 20.5 | 65.7 | 1394 |
| long | 1 | swgl | vsync | 2 | 25.0 (0.0..50.0) | 2.0 | 11.8 | 49.9 | 474 |
| long | 1 | swgl | vsync | 6 | 48.5 (0.0..155.2) | 2.5 | 5.9 | 69.4 | 919 |
| long | 1 | swgl | vsync | 12 | 50.0 (0.0..154.9) | 3.0 | 36.2 | 88.7 | 948 |
| long | 1 | swgl | vsync | 24 | 49.8 (0.0..155.5) | 3.0 | 18.7 | 56.4 | 944 |
| long | 1 | swgl | vsync | 48 | 49.6 (0.0..301.6) | 3.0 | 15.9 | 54.9 | 942 |
| long | 1 | swgl | vsync | 28 | 3.0 (0.0..146.9) | 1.0 | 5.3 | 22.0 | 57 |
| long | 2 | rust | fast | 5 | 0.0 (0.0..0.0) | 0.0 | 34.2 | - | 0 |
| long | 2 | rust | fast | 5 | 23.5 (23.5..23.5) | 4.0 | 66.7 | 105.6 | 1781 |
| long | 2 | rust | fast | 5 | 2.2 (2.2..2.2) | 2.0 | 40.8 | 72.1 | 165 |
| long | 2 | rust | fast | 15 | 23.5 (0.0..24.3) | 4.0 | 29.8 | 63.6 | 1781 |
| long | 2 | rust | fast | 30 | 0.0 (0.0..26.5) | 0.0 | 27.9 | 62.7 | 0 |
| long | 2 | rust | fast | 60 | 13.0 (0.0..26.5) | 3.0 | 35.0 | 87.6 | 986 |
| long | 2 | rust | fast | 120 | 2.5 (0.0..26.5) | 2.0 | 50.5 | 98.1 | 188 |
| long | 2 | rust | fast | 60 | 12.7 (0.0..26.5) | 3.0 | 51.2 | 103.7 | 966 |
| long | 2 | rust | vsync | 2 | 0.0 (0.0..0.0) | 0.0 | 23.5 | - | 0 |
| long | 2 | rust | vsync | 2 | 25.7 (25.7..25.7) | 6.0 | 42.1 | 62.9 | 1946 |
| long | 2 | rust | vsync | 2 | 24.3 (24.3..24.3) | 6.0 | 32.5 | 48.8 | 1847 |
| long | 2 | rust | vsync | 6 | 23.5 (23.5..50.0) | 4.0 | 24.0 | 36.1 | 1781 |
| long | 2 | rust | vsync | 12 | 26.5 (0.0..50.0) | 7.0 | 36.2 | 37.3 | 2012 |
| long | 2 | rust | vsync | 24 | 25.0 (2.5..73.5) | 6.0 | 35.7 | 43.5 | 1896 |
| long | 2 | rust | vsync | 48 | 47.6 (0.0..147.0) | 10.0 | 48.6 | 56.4 | 3613 |
| long | 2 | rust | vsync | 30 | 26.3 (0.0..76.3) | 7.0 | 35.4 | 42.3 | 1992 |
| long | 2 | swgl | fast | 4 | 0.0 (0.0..0.0) | 0.0 | 41.8 | - | 0 |
| long | 2 | swgl | fast | 4 | 23.5 (23.5..23.5) | 4.0 | 104.8 | 202.1 | 1781 |
| long | 2 | swgl | fast | 4 | 2.2 (2.2..2.2) | 2.0 | 38.3 | 157.6 | 165 |
| long | 2 | swgl | fast | 12 | 23.5 (0.0..24.3) | 4.0 | 39.1 | 80.9 | 1781 |
| long | 2 | swgl | fast | 24 | 0.0 (0.0..26.5) | 0.0 | 24.0 | 75.8 | 0 |
| long | 2 | swgl | fast | 48 | 13.0 (0.0..26.5) | 3.0 | 22.0 | 69.9 | 986 |
| long | 2 | swgl | fast | 96 | 2.5 (0.0..26.5) | 2.0 | 21.9 | 62.3 | 188 |
| long | 2 | swgl | fast | 48 | 12.7 (0.0..26.5) | 3.0 | 21.4 | 58.3 | 966 |
| long | 2 | swgl | vsync | 2 | 11.7 (0.0..23.5) | 2.0 | 32.5 | - | 890 |
| long | 2 | swgl | vsync | 2 | 25.0 (23.5..26.5) | 6.0 | 72.9 | 167.5 | 1896 |
| long | 2 | swgl | vsync | 2 | 75.0 (73.5..76.5) | 16.0 | 122.4 | 137.8 | 5690 |
| long | 2 | swgl | vsync | 6 | 61.7 (49.1..97.9) | 14.0 | 33.9 | 48.5 | 4684 |
| long | 2 | swgl | vsync | 12 | 47.2 (0.0..147.0) | 9.0 | 35.7 | 50.1 | 3584 |
| long | 2 | swgl | vsync | 24 | 50.0 (0.0..123.5) | 12.0 | 42.0 | 60.9 | 3793 |
| long | 2 | swgl | vsync | 48 | 61.7 (0.0..147.0) | 13.0 | 69.9 | 96.4 | 4684 |
| long | 2 | swgl | vsync | 28 | 48.2 (0.0..123.5) | 10.0 | 22.5 | 37.6 | 3654 |
| wiki | 1 | rust | fast | 2 | 273.6 (273.6..273.6) | 17.0 | 1062.5 | - | 5189 |
| wiki | 1 | rust | fast | 3 | 41.7 (41.0..67.3) | 5.0 | 93.9 | 413.0 | 790 |
| wiki | 1 | rust | fast | 3 | 25.7 (0.0..37.8) | 1.0 | 55.5 | 92.3 | 487 |
| wiki | 1 | rust | fast | 8 | 67.8 (0.0..182.0) | 4.0 | 77.6 | 177.5 | 1286 |
| wiki | 1 | rust | fast | 17 | 0.0 (0.0..294.1) | 0.0 | 66.8 | 274.7 | 0 |
| wiki | 1 | rust | fast | 33 | 0.0 (0.0..220.6) | 0.0 | 42.8 | 61.5 | 0 |
| wiki | 1 | rust | fast | 64 | 0.0 (0.0..227.0) | 0.0 | 31.9 | 55.7 | 0 |
| wiki | 1 | rust | fast | 1162 | 0.0 (0.0..73.8) | 0.0 | 24.1 | 43.2 | 0 |
| wiki | 1 | rust | vsync | 1 | 1.7 | 1.0 | 40.5 | - | 32 |
| wiki | 1 | rust | vsync | 2 | 1.1 (0.4..1.7) | 1.0 | 37.3 | 54.8 | 20 |
| wiki | 1 | rust | vsync | 2 | 0.2 (0.0..0.4) | 0.5 | 28.2 | 31.5 | 4 |
| wiki | 1 | rust | vsync | 6 | 1.1 (0.0..119.8) | 1.0 | 34.0 | 40.3 | 20 |
| wiki | 1 | rust | vsync | 12 | 0.0 (0.0..446.3) | 0.0 | 37.6 | 47.9 | 0 |
| wiki | 1 | rust | vsync | 24 | 38.5 (0.0..145.9) | 2.5 | 36.8 | 50.2 | 730 |
| wiki | 1 | rust | vsync | 47 | 0.0 (0.0..297.2) | 0.0 | 47.5 | 59.0 | 0 |
| wiki | 1 | rust | vsync | 1722 | 0.0 (0.0..215.5) | 0.0 | 17.9 | 30.7 | 0 |
| wiki | 1 | swgl | vsync | 1 | 0.4 | 1.0 | 1.6 | - | 8 |
| wiki | 1 | swgl | vsync | 2 | 0.4 (0.4..0.4) | 1.0 | 14.1 | 53.4 | 8 |
| wiki | 1 | swgl | vsync | 2 | 0.4 (0.4..0.4) | 1.0 | 9.9 | 19.1 | 8 |
| wiki | 1 | swgl | vsync | 6 | 0.2 (0.0..72.9) | 0.5 | 10.1 | 26.2 | 4 |
| wiki | 1 | swgl | vsync | 12 | 36.8 (0.0..73.9) | 2.0 | 14.8 | 29.6 | 698 |
| wiki | 1 | swgl | vsync | 23 | 0.0 (0.0..299.5) | 0.0 | 11.3 | 21.5 | 0 |
| wiki | 1 | swgl | vsync | 45 | 0.0 (0.0..146.7) | 0.0 | 8.4 | 23.5 | 0 |
| wiki | 1 | swgl | vsync | 5335 | 0.0 (0.0..219.6) | 0.0 | 3.4 | 13.7 | 0 |
| wiki | 2 | rust | fast | 1 | 6.9 | 1.0 | 177.1 | 184.9 | 524 |
| wiki | 2 | rust | fast | 1 | 6.9 | 1.0 | 261.1 | 288.8 | 524 |
| wiki | 2 | rust | fast | 3 | 36.7 (6.9..36.7) | 7.0 | 141.4 | 158.1 | 2787 |
| wiki | 2 | rust | fast | 5 | 13.3 (0.0..35.2) | 3.0 | 117.1 | 141.7 | 1008 |
| wiki | 2 | rust | fast | 12 | 17.9 (0.0..37.0) | 3.5 | 172.4 | 191.6 | 1359 |
| wiki | 2 | rust | fast | 22 | 0.0 (0.0..73.0) | 0.0 | 191.3 | 260.6 | 0 |
| wiki | 2 | rust | fast | 10 | 33.5 (0.0..36.7) | 6.5 | 138.3 | 158.4 | 2539 |
| wiki | 2 | rust | vsync | 2 | 1.7 (1.7..1.7) | 1.0 | 104.3 | 118.7 | 131 |
| wiki | 2 | rust | vsync | 2 | 1.7 (1.7..1.7) | 1.0 | 104.2 | 113.3 | 131 |
| wiki | 2 | rust | vsync | 6 | 18.4 (0.0..184.1) | 3.5 | 95.1 | 108.9 | 1394 |
| wiki | 2 | rust | vsync | 12 | 109.8 (0.0..363.5) | 21.5 | 108.9 | 112.5 | 8328 |
| wiki | 2 | rust | vsync | 23 | 148.1 (0.0..327.9) | 29.0 | 167.8 | 179.8 | 11237 |
| wiki | 2 | rust | vsync | 42 | 0.0 (0.0..366.1) | 0.0 | 51.4 | 63.8 | 0 |
| wiki | 2 | rust | vsync | 683 | 0.0 (0.0..0.0) | 0.0 | 36.4 | 55.7 | 0 |
| wiki | 2 | swgl | fast | 3 | 0.4 (0.1..1.7) | 1.0 | 23.2 | - | 32 |
| wiki | 2 | swgl | fast | 3 | 0.4 (0.1..1.7) | 1.0 | 61.4 | 77.7 | 32 |
| wiki | 2 | swgl | fast | 3 | 0.0 (0.0..0.1) | 0.0 | 55.7 | 76.9 | 0 |
| wiki | 2 | swgl | fast | 9 | 36.7 (0.0..75.2) | 7.0 | 82.3 | 87.3 | 2786 |
| wiki | 2 | swgl | fast | 18 | 2.6 (0.0..186.0) | 1.0 | 36.2 | 49.1 | 194 |
| wiki | 2 | swgl | fast | 32 | 35.8 (0.0..73.9) | 7.0 | 40.0 | 55.7 | 2718 |
| wiki | 2 | swgl | fast | 70 | 0.0 (0.0..72.4) | 0.0 | 48.0 | 69.9 | 0 |
| wiki | 2 | swgl | fast | 929 | 0.0 (0.0..39.6) | 0.0 | 28.1 | 49.6 | 0 |
| wiki | 2 | swgl | vsync | 1 | 1.7 | 1.0 | 167.1 | 201.8 | 131 |
| wiki | 2 | swgl | vsync | 1 | 1.7 | 1.0 | 51.8 | 130.5 | 131 |
| wiki | 2 | swgl | vsync | 3 | 146.5 (73.5..206.7) | 28.0 | 110.8 | 188.0 | 11113 |
| wiki | 2 | swgl | vsync | 6 | 162.7 (0.0..364.0) | 31.5 | 171.3 | 209.0 | 12342 |
| wiki | 2 | swgl | vsync | 12 | 39.8 (0.0..369.3) | 8.5 | 101.8 | 172.2 | 3023 |
| wiki | 2 | swgl | vsync | 21 | 0.0 (0.0..0.0) | 0.0 | 33.5 | 60.9 | 0 |
| wiki | 2 | swgl | vsync | 368 | 0.0 (0.0..0.0) | 0.0 | 35.1 | 63.7 | 0 |
| yt | 1 | rust | fast | 2 | 140.9 (140.9..140.9) | 6.0 | 133.3 | - | 2672 |
| yt | 1 | rust | fast | 2 | 107.7 (27.6..187.8) | 4.5 | 67.9 | 576.0 | 2043 |
| yt | 1 | rust | fast | 2 | 140.9 (140.9..140.9) | 6.0 | 101.2 | 327.3 | 2672 |
| yt | 1 | rust | fast | 6 | 140.9 (27.6..140.9) | 6.0 | 110.9 | 471.5 | 2672 |
| yt | 1 | rust | fast | 12 | 140.9 (0.0..168.5) | 6.0 | 81.2 | 428.6 | 2672 |
| yt | 1 | rust | fast | 24 | 140.9 (0.0..281.8) | 6.0 | 141.4 | 180.5 | 2672 |
| yt | 1 | rust | fast | 48 | 140.9 (0.0..375.7) | 6.0 | 88.4 | 92.8 | 2672 |
| yt | 1 | rust | fast | 36 | 94.6 (0.0..182.3) | 4.5 | 54.2 | 63.3 | 1794 |
| yt | 1 | rust | vsync | 3 | 0.0 (0.0..140.9) | 0.0 | 15.6 | - | 0 |
| yt | 1 | rust | vsync | 3 | 140.9 (131.9..140.9) | 6.0 | 252.0 | 479.8 | 2672 |
| yt | 1 | rust | vsync | 3 | 100.8 (0.0..140.9) | 6.0 | 96.5 | 183.2 | 1911 |
| yt | 1 | rust | vsync | 9 | 98.3 (0.0..140.9) | 5.0 | 50.9 | 172.1 | 1864 |
| yt | 1 | rust | vsync | 18 | 4.3 (0.0..194.7) | 1.0 | 17.6 | 106.4 | 82 |
| yt | 1 | rust | vsync | 33 | 4.3 (0.0..194.7) | 1.0 | 8.4 | 104.0 | 82 |
| yt | 1 | rust | vsync | 29 | 4.3 (2.2..4.3) | 1.0 | 2.7 | 14.1 | 82 |
| yt | 1 | rust | vsync | 18 | 2.2 (0.0..127.1) | 1.0 | 4.0 | 68.4 | 41 |
| yt | 2 | rust | fast | 3 | 117.4 (7.0..117.4) | 20.0 | 262.9 | - | 8908 |
| yt | 2 | rust | fast | 3 | 9.6 (0.0..114.7) | 4.0 | 54.6 | 332.1 | 727 |
| yt | 2 | rust | fast | 3 | 23.5 (7.2..114.7) | 4.0 | 75.1 | 398.8 | 1781 |
| yt | 2 | rust | fast | 9 | 52.7 (0.0..117.4) | 11.0 | 284.9 | 478.6 | 4001 |
| yt | 2 | rust | fast | 18 | 42.1 (0.0..117.4) | 7.0 | 161.2 | 187.9 | 3196 |
| yt | 2 | rust | fast | 36 | 112.6 (0.0..305.3) | 19.0 | 217.4 | 236.4 | 8542 |
| yt | 2 | rust | fast | 71 | 108.8 (0.0..262.5) | 20.0 | 277.8 | 318.4 | 8253 |
| yt | 2 | rust | fast | 43 | 39.7 (0.0..302.2) | 8.0 | 132.8 | 152.3 | 3014 |
| yt | 2 | rust | vsync | 1 | 129.8 | 23.0 | 393.4 | - | 9850 |
| yt | 2 | rust | vsync | 1 | 117.4 | 20.0 | 108.4 | 185.3 | 8908 |
| yt | 2 | rust | vsync | 1 | 31.3 | 7.0 | 62.3 | 79.6 | 2372 |
| yt | 2 | rust | vsync | 3 | 110.5 (0.0..234.8) | 19.0 | 138.6 | 146.6 | 8384 |
| yt | 2 | rust | vsync | 6 | 35.5 (0.0..93.5) | 7.5 | 63.2 | 104.6 | 2691 |
| yt | 2 | rust | vsync | 12 | 33.1 (0.0..117.4) | 6.5 | 39.1 | 73.5 | 2514 |
| yt | 2 | rust | vsync | 24 | 1.8 (0.0..171.3) | 1.0 | 15.1 | 83.8 | 135 |
| yt | 2 | rust | vsync | 20 | 0.9 (0.0..91.3) | 1.0 | 15.4 | 91.7 | 67 |
| yt | 2 | swgl | vsync | 2 | 117.4 (117.4..117.4) | 20.0 | 60.3 | - | 8908 |
| yt | 2 | swgl | vsync | 2 | 105.1 (95.4..114.7) | 18.0 | 62.6 | 72.1 | 7970 |
| yt | 2 | swgl | vsync | 2 | 56.0 (0.0..112.0) | 10.0 | 105.6 | 230.5 | 4250 |
| yt | 2 | swgl | vsync | 6 | 117.4 (0.0..128.0) | 20.0 | 51.9 | 65.5 | 8908 |
| yt | 2 | swgl | vsync | 12 | 102.0 (0.0..217.6) | 19.0 | 38.9 | 70.0 | 7738 |
| yt | 2 | swgl | vsync | 24 | 1.8 (0.0..128.0) | 1.0 | 14.6 | 68.0 | 135 |
| yt | 2 | swgl | vsync | 46 | 1.8 (0.0..103.6) | 1.0 | 13.8 | 37.2 | 135 |
| yt | 2 | swgl | vsync | 39 | 0.9 (0.0..117.4) | 1.0 | 18.1 | 111.7 | 67 |

### 6. what a frame re-rastered, against what the scroll uncovered

`need` is the strip the frame's steps brought on screen - steps since the last frame, times the 120 CSS px
of a step, times the scale, clipped to the window - as a share of the window. `tile` is what WebRender said
it re-rastered into its picture cache (`wr-phases tiles .. kpx`, the dirty rect of every tile target, from
the patch in patches/webrender/0003). `ratio` is tile over need, so 1.0 is a renderer that draws exactly
what moved and 3.0 one that redraws two windows' worth of unchanged tiles for each one it needed.

`scroll` counts the frames a step moved; `idle` the ones whose step index did not advance. A run keeps
recording until 300 ms after the last frame, so a page that has reached the bottom, or that repaints itself
(yt's video, wiki's late loads), runs to its time budget with hundreds of idle frames. On the two static
pages an idle frame has nothing new to show, so whatever it re-rasters is the waste spec 05 asks about; on
yt it is the next video frame, so idle means something else there - and so, for that matter, does a
scroll frame, since the video repaints whether or not the page moved: the 12x in yt's unpaced row is the
picture moving, not a cache being thrown away.

`need` is a model and not a measurement: it assumes every answered step moves the page. That holds
to the end on the synthetic one (section 5's last bucket of it still re-rasters a quarter of a window),
but a real page can swallow a step into an inner scroller or a carousel, so wiki's 0.00 ratio is the
model overstating the need and not a renderer that draws nothing. Read the ratio on the long page; the
`idle` columns carry no assumption at all, since the step index did not move whatever the page did.

| page | s | raster | pace | frames | scroll | idle | steps/f | need % | tile % | ratio | idle tile % | idle paint |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| long | 1 | rust | fast | 240 | 236 | 4 | 1.0 | 11.0 (11.0..11.0) | 0.0 (0.0..55.6) | 0.00 (0.00..5.05) | 0.0 (0.0..0.0) | 7.0 |
| long | 1 | rust | vsync | 125 | 107 | 18 | 2.0 | 22.0 (11.0..100.0) | 3.0 (0.0..104.8) | 0.24 (0.00..4.54) | 0.0 (0.0..55.6) | 3.6 |
| long | 1 | swgl | vsync | 124 | 109 | 15 | 3.0 | 33.0 (11.0..100.0) | 47.5 (0.0..301.6) | 1.01 (0.00..6.67) | 3.0 (0.0..105.2) | 4.4 |
| long | 2 | rust | fast | 300 | 295 | 5 | 1.0 | 11.0 (11.0..11.0) | 2.5 (0.0..26.5) | 0.23 (0.00..2.41) | 0.0 (0.0..0.0) | 34.2 |
| long | 2 | rust | vsync | 126 | 120 | 6 | 3.0 | 33.0 (11.0..100.0) | 26.5 (0.0..147.0) | 1.07 (0.00..2.23) | 24.9 (23.5..76.3) | 45.6 |
| long | 2 | swgl | fast | 240 | 236 | 4 | 1.0 | 11.0 (11.0..11.0) | 2.5 (0.0..26.5) | 0.23 (0.00..2.41) | 0.0 (0.0..0.0) | 41.8 |
| long | 2 | swgl | vsync | 124 | 120 | 4 | 4.0 | 44.0 (11.0..100.0) | 50.0 (0.0..147.0) | 1.20 (0.00..8.81) | 50.0 (48.4..50.0) | 29.9 |
| wiki | 1 | rust | fast | 1337 | 177 | 1160 | 1.0 | 11.0 (11.0..11.0) | 0.0 (0.0..294.1) | 0.00 (0.00..26.71) | 0.0 (0.0..273.6) | 24.4 |
| wiki | 1 | rust | vsync | 1851 | 119 | 1732 | 3.0 | 33.0 (11.0..100.0) | 5.1 (0.0..446.3) | 0.16 (0.00..6.69) | 0.0 (0.0..73.8) | 17.7 |
| wiki | 1 | swgl | vsync | 5477 | 106 | 5371 | 2.0 | 22.0 (11.0..88.1) | 0.0 (0.0..299.5) | 0.00 (0.00..6.80) | 0.0 (0.0..74.2) | 3.4 |
| wiki | 2 | rust | fast | 60 | 59 | 1 | 1.0 | 11.0 (11.0..11.0) | 0.0 (0.0..73.0) | 0.39 (0.00..6.63) | 0.0 | 176.6 |
| wiki | 2 | rust | vsync | 785 | 118 | 667 | 4.0 | 44.0 (11.0..100.0) | 0.0 (0.0..366.1) | 0.00 (0.00..3.66) | 0.0 (0.0..0.0) | 36.4 |
| wiki | 2 | swgl | fast | 1097 | 177 | 920 | 1.0 | 11.0 (11.0..11.0) | 0.0 (0.0..186.0) | 0.00 (0.00..16.90) | 0.0 (0.0..39.6) | 27.4 |
| wiki | 2 | swgl | vsync | 434 | 60 | 374 | 5.0 | 55.0 (11.0..100.0) | 0.0 (0.0..369.3) | 0.00 (0.00..3.69) | 0.0 (0.0..0.0) | 34.9 |
| yt | 1 | rust | fast | 132 | 118 | 14 | 1.0 | 11.0 (11.0..11.0) | 140.9 (0.0..375.7) | 12.80 (0.00..34.12) | 42.8 (0.0..177.3) | 33.7 |
| yt | 1 | rust | vsync | 118 | 100 | 18 | 5.0 | 55.0 (11.0..100.0) | 4.3 (0.0..194.7) | 0.20 (0.00..11.54) | 2.2 (0.0..96.1) | 2.5 |
| yt | 2 | rust | fast | 188 | 177 | 11 | 1.0 | 11.0 (11.0..11.0) | 95.0 (0.0..305.3) | 8.81 (0.00..27.73) | 3.5 (0.0..122.6) | 116.1 |
| yt | 2 | rust | vsync | 68 | 59 | 9 | 5.0 | 55.0 (11.0..100.0) | 1.8 (0.0..234.8) | 0.06 (0.00..3.01) | 0.9 (0.9..74.1) | 12.8 |
| yt | 2 | swgl | vsync | 135 | 119 | 16 | 4.0 | 44.0 (11.0..100.0) | 1.8 (0.0..217.6) | 0.08 (0.00..7.41) | 0.9 (0.0..81.0) | 19.5 |

Over the 2612 frames pooled above that a step moved the page: the strip uncovered is a median 11.0 of a window,
the area re-rastered a median 4.3 of one, a ratio of 0.39; 1000 of them re-rastered nothing at all and still
painted a median 21.9 ms. The other 10349 frames had no step in them at all - the page had reached the bottom,
or keeps animating by itself - and re-rastered a median 0.0 of a window while painting 9.0 ms.


## The verdict, in two lines

**What dominates a frame.** On the page that is nothing but a scroll, the raster of WebRender's picture-cache tiles:
`raster: tiles` is 63 % of WebRender's render at scale 1 and 81 % at scale 2 on the rust port, 62 % on swgl,
and the render is 93-99 % of the paint on those cells, so those are the paint's shares too; copy and present are a rounding error beside them. At scale 1 even that is not what sets the interval - a 7.4 ms paint in a 22.9 ms frame, the rest the
pacer's floor and the loop - while at scale 2 the paint has grown past the floor and the frame *is* the raster. On the two real pages the raster is not the story at all: wiki's frame goes into layout, into a display-list
rebuild on the frames that have one, and into the part of a render that no WebRender column names (92 % of it on
wiki at scale 2, section 3), and yt's into what happens outside `paint` - 75 % of the frame on `yt s2 rust vsync` and
91 % on `yt s1 rust vsync`, section 3.

**Which of spec 05 follows from that.** Its cause (i) - "tiles are redrawn that did not change" - is measured now, in
the 63/63/12 frames the re-runs returned where the pre-rewrite driver returned 0/0/3, in the `long 2x rust vsync` cell, and it is not what happens: a frame that
a step moved re-rasters a median **1.07x** the strip that scroll uncovered at scale 2, **0.24x** of it at scale 1
and 1.20x on swgl at scale 2, because the tiles ahead of the viewport were rastered already (section 6). So Do (3), "fix the invalidation, not the drawing", has nothing on this page
that is only a scroll to fix: the Check's `tiles redrawn per frame <= 1.0` is not a condition a scroll can satisfy at
any quality of caching, because a tile is a square and the band a scroll uncovers is a strip. And the `6.00 tiles
redrawn per frame` the spec quotes is real - it is the median of that cell's 63-frame runs, first half and second half
alike, and not three cold frames of a broken one - but those six tiles are 26.5 % of the window against the
33.0 % the merged steps brought on screen, so the count is over the check while the area is under what moved. Its
Do (2), the instrument, is now read off: one run with `LUCINANET_WR_INVALIDATION=1`, and WebRender's own reasons are
ValidRectChanged 654, PrimCount 654, NoSurface 652, SurfaceOpacityChanged 554, ScaleChanged 24, 2538 invalidations in all - 652 of them (26 %) on a tile that had never been drawn (`NoTexture`/`NoSurface`), the rest naming a reason that means content already drawn was thrown away, over 340 distinct tile positions. That is why the spec's shape and its cost come apart - `ValidRectChanged` and `PrimCount` say a drawn tile's
validity changed, and the areas say the pixels that came with it were the strip the scroll needed - and so what
survives of spec 05 is its Do (4), the milliseconds per pixel of the band that genuinely has to be drawn, and its
cause (i) as a question for the pages where the areas do *not* behave like this one.

Two numbers point somewhere else, and they are the reason not to close this as "no bug". The frames wiki paints
*after* its scroll has stopped - 1732 of 1851 frames, no step in them, a median 0.0 % of the window re-rastered for 17.7 ms of paint at scale 1, 667 of 785 frames, no step in them, a median 0.0 % of the window re-rastered for 36.4 ms of paint at scale 2 - re-raster nothing and still
cost what they cost: a fixed cost per frame, below the tiles, in the composite and the copy, which is whole-frame by
construction (`patches/webrender/0002`) and timed only as `copy`. And on the `long` page at scale 2, the one cell in
the grid where a re-raster of unchanged tiles could be called wasteful: 6 of 126 frames, no step in them, a median 24.9 % of the window re-rastered for 45.6 ms of paint. A quarter of a window is the
tail of the band the last step uncovered rather than a cache thrown away, but it is the only entry in these tables
that spec 05's wording would catch. No fix is written here: the next measurement is the one that puts a clock inside
that fixed cost, on a machine that is not this one.

### The pacer is not what halves the scroll rate

The spec's finding 10 read the interval-to-paint ratio - 1.35 to 2.30 in its nine runs; 1.05 to 9.04 over the 19 cells the re-runs fill, 11 paced and 8 unpaced, its widest cell yt s1 rust vsync at 9.04 - as the
pacer's `max(16 ms, 2 x last paint)`, and fix 7 asked to "treat a scroll in flight as recent input instead of
a 300 ms wall-clock hold". Both are rewritten in `docs/specs/scroll-bench.md` on the strength of the numbers below.
The code already did what fix 7 asked, which means the ratio was fitted to a rule that is not the rule that was
running:

* the bench sends a real wheel event, not a paint call: `Cmd::Wheel` at `lib.rs:603`, sent at `lib.rs:645`;
* `Cmd::Wheel` *is* input to the pacer - `engine.rs:1081-1082` restamps `last_input_ms` for exactly `Move`,
  `Button`, `Wheel` and `Key`, through `Pacing::input` (`soft.rs:244-248`);
* the restamp holds for `INPUT_HOLD_MS = 300` ms (`rules/pacing.rs:27`), and a scroll run sends a step every frame,
  so on every frame of every run in these tables `input_recent` is true - the hold never gets to expire;
* while it is true `next_frame_us` returns `FASTEST_FRAME_US` and nothing else (`rules/pacing.rs:33-45`; the Verus
  postcondition is `input_recent ==> ret == FASTEST_FRAME_US`, and its own test runs a 40 ms paint through it);
* and `frame_wait` never adds a wait to a frame that already overran the interval (`rules/pacing.rs:94-110`, tested
  with "the last frame ran long: no wait").

So during a scroll the pacer asks for 16 ms and then stands aside, and what the tables measure as the interval is
the loop's own serial work - the step's layout, the paint, the present, the copy into `Page`, the next frame - plus
whatever the box adds on top. That is why the interval comes out a multiple of the paint rather than the paint
itself, and why turning the pacer off is not the fix: of the eight cells in section 3 that have both a `fast` and a
`vsync` row, five - both `long` rust cells among them - present the unpaced frame as the *slower* of the pair, and
the three that come out faster do not add up to a free-running loop being the answer. The serial loop is the
cost, and sending the steps without waiting only means more of them are merged into each frame: turning the pacer
off turns the merging up, not the waiting down.

The re-runs found that floor on nezopt, without waiting for another machine: the long page at scale 1, rust, paced - 2 runs - paints in 7.4 ms and still comes 22.9 ms apart, a ratio of 3.08. That is `FASTEST_FRAME_US`
(`rules/pacing.rs:29`) doing exactly what its Verus postcondition says, with a paint a third its length - the frame
cannot *start* closer than 16 ms apart however cheap the paint is, so at scale 1 the ratio is a constant and not a
cost. The scale-2 rows are the opposite case: a paint over 40 ms, the floor invisible, and the interval is the
serial loop. Finding 10's ratio therefore means two different things in the two scales, and its nine runs - all at
scale 2, all on the driver that could not fill a step plan - could only have measured the second of them.

So the rule fix 7 described cannot fire while steps are in flight, and what the Mac has to say is narrower
than the spec asked. Its scrolls will paint somewhere between these two cases, probably nearer the scale-1 one; if
its scale-2 rows come back with a paint under 16 ms and an interval of about 16, then on the Mac too the frame rate
is capped by a constant rather than by the raster, and the finding to write is about `FASTEST_FRAME_US` and not
about the 300 ms hold. A matrix whose interval medians come back well under 16 ms would refute this reading - an
interval is measured between presentations, so a short frame after a long one can arrive inside 16 ms of the
previous one - and then the pacer is back in the frame, as finding 10 originally put it.

## The command, on the owner's Mac

Three things have to hold before a Mac number means anything, and two of them are not about the Mac.

**The tree has to carry the rewritten driver.** `mono-mac` is assembled from **main**, and main does not have
`d6e5472` (the step plan keyed on frames recorded) or `7fcc563` (the fold that sums a frame's documents). Run the
bench from `mono-mac` and the paced rows come back with the 0-6 frames of the pre-rewrite loop, which is the
thing these re-runs exist to replace. So, on nezopt, not on the Mac:

```sh
~/scratch/lucinanet-ci/bin/refresh-mac.sh --lucinanet-rev b40c70f4ce3233b56763576dc1701e03582ece83 --out scroll-bench-mac
grep -m3 -E 'resolved|subject|date' /home/nez/scratch/lucinanet-ci/scroll-bench-mac/MANIFEST.txt
```

This lane ran it: the tree is at **b40c70f** (scroll-bench: the invalidation histogram lands, and it contradicts one verdict sentence), staged 2026-11-16 16:45Z with `exit=0` in the job log, its `scripts/scroll-bench.sh` is the same as the bytes this branch carries, and `tools/youtube-consent-reject.js` is in it, so the `yt` page is the consent-rejected page nezopt scrolled. The revision is a docs commit, which is fine: the two things the Mac needs from the branch are the
driver rewrite and the portable script, and any revision after both carries them. `--out` refuses to touch
`mono-mac` itself, and the tree it writes carries `MANIFEST.txt` naming the revision, which is the check that the Mac
is holding the code the tables above were measured with.

**The build has to have `media`, and does not need `desktop`.** Without `media`,
`servo::set_media_backend(lucinanet_media::backend)` is never compiled in (`crates/lucinanet-servo/src/engine.rs:959-960`),
the YouTube results page answers with its "your browser can't play this video" interstitial, and the page being
scrolled is a different page from the one nezopt scrolled. `desktop` is not needed: `--render` is dispatched
before the desktop arm (`crates/lucinanet-ui/src/lib.rs:845-852`, and `desktop::run` only follows it at `:854`), so the bench never asks for a window, and a
binary built without the feature proves it by not containing winit at all. That matters more on macOS than on
Linux, where the script's `env -u DISPLAY` is the guard: on a Mac there is no way to take the display away from a
process that wants one. Build `desktop,media` if you want the shipped app's own number instead - the measured
path is the same `SoftContext` (`engine.rs:857`) either way, and it needs no GPU, no EGL and no surface
(`soft.rs` header) - but then know that a window-less run is a property of the code, not of the environment.

```sh
cd <the tree on the Mac>
cargo build --profile probe -p lucinanet-servo --features media      # what nezopt ran: opt-level 2, cgu 16, no LTO
```

`probe` is the profile the tables above were measured with (`Cargo.toml:16-22`), so the absolute milliseconds are
comparable machine to machine. For the app's own number, `cargo build --release -p lucinanet-servo --features
desktop,media` and the same commands against `target/release/lucinanet-servo`; every question below is answered
by either.

**The script has to run on bash 3.2 with no GNU tools.** It is checked on that basis, not assumed: the findings tool
- the original kept outside the repository, named at the end of this page - searches the script with the comments
stripped and finds no GNU-only program out of the 15 looked for (`seq`, `timeout`, `nproc`, `tac`, `realpath`, `stat -c`, `date -d`, `sha256sum`, `sed -i`, `sort -V`, `xargs -0`, `grep -P`, `readlink -f`, `comm -z`, `tr -Z`) and no bash-4 construct (`declare -A`, `${v^^}`, `mapfile`, `&>`) either. `seq` was the one GNU-only command ever in it
and is gone (`757d525`); the filler it generated is spelled out instead, and nothing asks for `nproc` because
the engine picks its own thread count. What is left is bash 2/3 vocabulary (arrays, `+=`, C-style `for`,
here-strings, `${arr[@]+"${arr[@]}"}` to read an empty array under `set -u`) over BSD tools (`sed -n`, `grep -m1`,
`tail -20`, `wc -c`, `df -h`, `date +%s`, `env -u`), and the page is generated with `printf` rather than a GNU
`seq` loop. It is invoked with `bash` because its shebang is `#!/usr/bin/env bash`, which on a Mac is 3.2. That is a
static check plus a Linux smoke run, not a Mac run; a Mac run is the proof, and `pages/long.html` below is what
shows whether the difference mattered.

### The runs

```sh
B=target/probe/lucinanet-servo
O=$HOME/scratch/scroll-bench-mac
export LUCINANET_PROFILE_DIR=none

bash scripts/scroll-bench.sh $B --out $O --pages long,wiki,yt --scales 2,1 --runs 3 --raster rust
bash scripts/scroll-bench.sh $B --out $O --pages long,wiki,yt --scales 2,1 --runs 3 --raster swgl
bash scripts/scroll-bench.sh $B --out $O --pages long,wiki,yt --scales 2,1 --runs 3 --pace free
bash scripts/scroll-bench.sh $B --out $O --pages long,wiki,yt --scales 2,1 --runs 3 --raster swgl --pace free
```

18 runs each - a little over the whole 24-cell grid of the findings table, three runs to a cell - and the first
line is the one that answers the verdict; the rest fill the grid. Each invocation prints its table to stdout and
leaves five files per run under `$O`: `table/NAME.txt`, `json/NAME.json`, `log/NAME.log`, `png/NAME.png` and, for
the synthetic page, `pages/long.html`, with `NAME` = `<page>-s<scale>-<raster>-<pace>-r<run>` so that two
configurations written into one `--out` stay two runs.

Two single runs are worth the extra minute, both of them the questions nezopt cannot answer:

```sh
bash scripts/scroll-bench.sh $B --out $O-threads --pages long --scales 2 --runs 1 --threads 4
LUCINANET_WR_TILE=256x256 bash scripts/scroll-bench.sh $B --out $O-tile --pages long --scales 2 --runs 1 --raster swgl
```

and a third, because the run that answered it here is one cell of one machine: nezopt's histogram is
`long 2 rust vsync` and nothing else, so a Mac histogram is the only way to know whether the reasons are the same
elsewhere. It costs an env variable and not a patch:

```sh
LUCINANET_WR_INVALIDATION=1 bash scripts/scroll-bench.sh $B --out $O-inval --pages long --scales 2 --runs 1 --raster rust
grep -o 'wr-inval tile at [^:]*: [A-Za-z]*' "$O-inval"/log/*.log | awk -F': ' '{print $2}' | sort | uniq -c | sort -rn
```

WebRender's reasons are `NoTexture`/`NoSurface` - the tile was never drawn, which is what a scroll does to the band
it uncovers - against `PrimCount`, `Content`, `ValidRectChanged`, `ScaleChanged`, `SurfaceOpacityChanged`, which
each mean a tile that *was* drawn got thrown away. A histogram of the first kind is spec 05's step 2 answered; one
of the second is the bug it was written for.

### What to send back

```sh
{ sw_vers; sysctl -n machdep.cpu.brand_string hw.model hw.ncpu hw.memsize; uptime; df -h /;
  shasum -a 256 "$O"/pages/long.html; } > "$O"/machine.txt
cd "$(dirname "$O")" && tar czf scroll-bench-mac.tgz --exclude '*/png' "$(basename "$O")"
```

The tarball (the pngs are the bulk and the analysis does not read them) plus `machine.txt`. `LUCINANET_PROFILE_DIR=none`
is set above because these runs visit public pages and must not touch a profile.

The one line that decides whether any of it is comparable: on nezopt `pages/long.html` is **194307 bytes,
sha256 `6f51e13eab05cfd7a2663713e6683c685311a4f61b12b80a547baced5c19c522`**. The page is written by the script from
four lists of words, so its height in CSS pixels - which is what a 120 px step is a step *of* - is a property of
those lists. If the Mac's `shasum` differs, the geometry differs and the `long` rows of the two machines are not
the same scroll.

### The questions, restated against the columns

The spec's six (`docs/specs/scroll-bench.md`, "Reading it on the Mac, before changing anything"), with the fifth
corrected and one addition:

* **Is it still raster?** `raster: tiles` over `paint`, which section 3 prints as a share. nezopt: 63 % of the
  render on the synthetic page at scale 1 and 81 % at scale 2, and *nothing* on wiki, where the tiles term reports
  zero while 92 % of the render stays unnamed. Whether a real page's frame cost is raster at all is the single biggest thing this machine cannot say.
* **Is the readback significant?** `copy into page` p50. nezopt: 0.7-19.6 ms of a 16.7 ms budget, on a copy that
  draws nothing.
* **Spikes or floor?** `frame interval` p50 against p95 beside `cache: tiles redrawn`.
* **Does a real page rebuild layout?** the `async scroll:` line, and the `layout:` columns - which only the
  rewritten driver records per frame, so this is a question the pre-`m1` rows cannot answer.
* **How fast does it present, against how long a frame takes?** `interval p50 / paint p50`. The spec predicted the
  pacer would pin a Mac at 16 ms with an 8 ms paint; the re-runs found that case on nezopt without waiting, since
  the long page at scale 1, rust, paced - 2 runs - paints in 7.4 ms and still comes 22.9 ms apart, a ratio of 3.08. What the Mac answers is whether the *rest of the loop* - the 9-71 % of the interval that is neither paint,
  copy nor present on nezopt, and the whole of that s1 gap - is contention or structure. On a quiet machine it
  should fall to a few milliseconds; if it stays at a third of the frame, something in the loop is serial that no
  column times, and the finding is about the loop rather than the raster.
* **What does a frame cost when it has nothing to draw?** `wr render` where `draw calls` is 0 or 1, with
  `documents per frame` beside it - the new `wr docs` column, which nezopt had to be re-measured to produce at all.
  On the static pages these are the frames that re-raster nothing and still paint ~24 ms (section 6), which is the
  number spec 05's "tiles redrawn per frame" was standing in for.
* **New, because the re-runs can answer it here:** what fraction of a frame's milliseconds does WebRender not
  name? `wr render` minus its own phase columns reached 92 % on nezopt; if the Mac's remainder is the same size in
  absolute milliseconds, the un-named draw is a per-document cost and not a load artefact.

## What this still cannot see

* **The absolute milliseconds are still nezopt's.** The quiet gate never got the machine it was waiting for:
  `matrix2.sh` asks for load 40 and starts anyway after 15 minutes, and every run's own `load` column says what it
  got. m2 ran 37 to 74 (median 43, 16 runs); m4 ran 36 to 71 (median 64, 29 runs); m1 ran 61 to 608 (median 92, 19 runs). So a `p50` here is a floor to improve on, not the engine's cost; the
  ratios and the shares inside a frame are what transfer, and they are the part that moved least with the load.
* **`present: swgl flush` reads 0.00 in every run of every matrix.** The bench times `context.present()` and the
  number comes back zero, which is either a timer that does not wrap the thing it names or a flush that genuinely
  costs nothing because the work happened earlier, inside paint. Nothing here can tell which, and the fix list's
  "copy the whole window" row depends on that distinction: the copy is timed and real (0.6-33.4 ms), the present is
  timed and empty.
* **The unnamed part of a render is still unnamed.** `wr render` minus WebRender's own phase columns leaves 92 %
  of the render on wiki at scale 2, and a far smaller share on the synthetic page - almost none of a real page's
  render is attributed to a named stage. The phase lines are WebRender's breakdown of its own call; whatever is between them and `paint` is not
  instrumented, and on a real page it is bigger than every named part.
* **A frame's interval is not a scroll's interval on the two real pages.** The driver records until 300 ms after
  the last frame, so a page that reaches the bottom of its scroll, or that repaints itself (yt's video, wiki's late
  loads), runs on to its time budget: the 14 wiki re-runs section 6 reads carry 11041 frames between them (60 to 2890 in a run), and 10225 of them - 93 % - have no step in them at all. Section 6 counts the two populations separately, and every `p50`
  in sections 1, 2 and 4 is a median over both kinds. The
  `long` rows are the only ones where the two populations are nearly the same size.
* **The `full_paint` flag says nothing, and the claim that used it is struck.** `RendererStats::merge` assigns
  `full_paint = true` unconditionally (`src/renderer/mod.rs:4731` of the pinned webrender rev), so "every frame
  painted the whole window" was a reading of a constant. Whether a frame repaints more of the window than it needs
  is answered instead by area, in section 6, and there the answer for a scroll is that it does not.
* **`LUCINANET_WR_TILE` and `--threads` were not swept.** Both are questions the spec asks (row 1's knob, row 6's
  thread count) and both cost one run each; the grid above used the defaults for everything, so the tile-grid and
  thread-count cells are empty by omission, not by measurement.
* **Why a tile was invalidated is answered for one cell and one page.** The pinned WebRender ships
  `LUCINANET_WR_INVALIDATION` (patch 0003), so spec 05's step 2 needed a flag and not an engine change: `$LANE/inv-run.sh`
  ran it on `long 2 rust vsync`, and the reasons are ValidRectChanged 654, PrimCount 654, NoSurface 652, SurfaceOpacityChanged 554, ScaleChanged 24, 2538 invalidations in all - 652 of them (26 %) on a tile that had never been drawn (`NoTexture`/`NoSurface`), the rest naming a reason that means content already drawn was thrown away, over 340 distinct tile positions. One run of one synthetic cell at one scale; wiki and yt
  have no histogram, and neither has a single unpaced or swgl row.
* 10 cells have fewer than three re-runs - long 1x rust vsync (2 runs); long 1x swgl vsync (2 runs); long 2x swgl vsync (2 runs); wiki 1x rust vsync (2 runs); wiki 1x swgl vsync (2 runs); wiki 2x rust fast (1 run); wiki 2x rust vsync (2 runs); wiki 2x swgl vsync (2 runs); yt 2x rust vsync (2 runs); yt 2x swgl vsync (2 runs). A cell of one run is a number and not a spread; nothing below rests on one of them alone.

## How these tables were made

Three bq jobs, one per matrix, each a single job as the rules require, run one after the other by
`~/scratch/lucinanet/scroll-bench/run-matrices.sh` and `run-m4.sh` once the build above had staged its binary:

```
bq run --class long --max-wait 10800 --who scroll-bench -- env TMPDIR=$HOME/scratch/tmp \
  bash ~/scratch/lucinanet/scroll-bench/matrix2.sh > logs/run-matrix2.log 2>&1      # m2, the paced re-run
bq run --class long --max-wait 10800 --who scroll-bench -- ... matrix3.sh ...        # m3, the unpaced re-run
bq run --class long --max-wait 10800 --who scroll-bench -- ... matrix4.sh ...        # m4, the unpaced repeats
#   and the cells the other two left empty: scale 1 throughout, and swgl where only m1 had tried it
```

`matrix2.sh` and `matrix3.sh` are the previous lane's, unchanged; `matrix4.sh` is this lane's and only fills cells.
The matrices hold no build lock - they execute a binary and compile nothing - and `matrix2.sh` waits for load 40
before it starts timing, with a 15-minute cap, which is why the load column has the shape it has.

The tables above are then generated from those directories, and nothing in them is typed from memory:

```
cd ~/scratch/lucinanet/scroll-bench
cargo run --release --offline --manifest-path ~/Projects/Lucina/LucinaNet/tools/scroll-bench-tables/Cargo.toml -- \
  --base "$PWD" m1 m2 m3 m4 logs/run-matrix.log logs/run-matrix2.log logs/run-matrix3.log logs/run-matrix4.log
python3 py/scroll-bench-findings.py m1 m2 m3 m4 logs/run-matrix.log ...  # regenerates this page from the same directories
```

**The tables are in the tree now, as `tools/scroll-bench-tables`:** a crate of its own workspace, the standard library
and serde_json and no engine, so it builds in seconds and needs no build lock. It prints what the Python printed, byte
for byte - over the 72 runs above its output is the reference file's 46,555 bytes with the same sha256,
`73475928465df7b64ac701b697407c2e9ced81fc664764fc248038deb03b1c41` - and `tests/fixture/` keeps ten of those runs, the
job log excerpt that names their clocks and the tables the Python printed for them, so that claim is a test and not a
sentence. The Python that made these tables first is retired and stays where it was, outside the repository, at
`~/scratch/lucinanet/scroll-bench/py/`: the owner's rule is that new tools are Rust, and this is that rule applied. It
is left in place rather than deleted because `scroll-bench-findings.py`, the splicer of the second command, is still
Python and imports it for the same numbers. (`tools/scroll-bench-tables/README.md` gives the recipe for re-making the
expected file, which has to set the runs' mtimes because git carries none.) The run directories above are the source
either way, and they are what a reader has to trust or re-make: each run's
`json/*.json` carries the frame values, the matrix's own job log carries the load and wall time around the run, and
the two are matched by the clock - a run is the only thing that writes its json, and the log block that surrounds that
timestamp is the run's.

What else is in the tree is the prose this page is spliced from, in `docs/analysis/sections/`: `template.md` for the
frame of the page, `pacer.md`, `mac.md`, `verdict.md` and `gaps.md` for its sections, with `{{...}}` markers where the
tool substitutes a computed figure. So the second command recomputes the commit id, the load each matrix ran under,
what every run returned for a frame count, the shares inside a frame, the ratio range and the gap list from the tree
and the runs instead of quoting them, and the prose survives a re-run because its numbers come from the same json the
tables do, over the same set of runs. Two things are the exception, and both are named by the section they come from
rather than computed: the summary at the top of this page, and any sentence that quotes a cell of the tables below by
hand. A reader who re-runs the tool over these directories gets every number above from the runs themselves; a reader
without them has the tables and the cells the prose points at, and can check one against the other.

A fifth job, queued behind matrix4 by `run-inv.sh`, answers the one question section 6 cannot: *why* each tile was
invalidated. It is one run of the `long 2 rust vsync` cell with `LUCINANET_WR_INVALIDATION=1` in the environment
(`inv-run.sh`), and it prints a histogram of WebRender's own reasons to `logs/inv.log`. No engine change, because
the pinned webrender already ships the flag.

A sixth, `run-mac.sh`, waits for that one and then runs `run-mac-tree.sh`: it stages the Mac tree at this branch's
head with `~/scratch/lucinanet-ci/bin/refresh-mac.sh --lucinanet-rev <head> --out scroll-bench-mac`, so the owner's
step is a copy and a build rather than a fetch of a branch whose driver the Mac has to have. Its log is
`logs/mac-tree.log`, and the `MANIFEST.txt` it writes is the check the Mac section asks for.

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

**The binary is `{{HEAD}}`**{{MERGED}} - read off the build log's own start line, so it names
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

**Load.** {{LOAD}}. Every row below carries the load its own run wrote before it started, in its `load` column.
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

{{M1SHORT}}

{{RRSHORT}}

Sections 5 and 6, the warm-up of a run and the re-raster against the area a scroll uncovers, could not be asked of
three frames, and they are where the answer about tile re-rastering came from.

{{TABLES}}

## The verdict, in two lines

{{VERDICT}}

{{PACER}}

## The command, on the owner's Mac

{{MAC}}

## What this still cannot see

{{GAPS}}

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

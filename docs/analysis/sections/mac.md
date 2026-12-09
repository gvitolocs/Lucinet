Three things have to hold before a Mac number means anything, and two of them are not about the Mac.

**The tree has to carry the rewritten driver.** `mono-mac` is assembled from **main**, and main does not have
`d6e5472` (the step plan keyed on frames recorded) or `7fcc563` (the fold that sums a frame's documents). Run the
bench from `mono-mac` and the paced rows come back with the 0-6 frames of the pre-rewrite loop, which is the
thing these re-runs exist to replace. So, on nezopt, not on the Mac:

```sh
~/scratch/lucinanet-ci/bin/refresh-mac.sh --lucinanet-rev {{MACTREE_REV}} --out scroll-bench-mac
grep -m3 -E 'resolved|subject|date' /home/nez/scratch/lucinanet-ci/scroll-bench-mac/MANIFEST.txt
```

{{MACTREE}} The revision is a docs commit, which is fine: the two things the Mac needs from the branch are the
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
stripped and finds {{PORTABLE}}. `seq` was the one GNU-only command ever in it
and is gone (`{{FIXCOMMIT}}`); the filler it generated is spelled out instead, and nothing asks for `nproc` because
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

* **Is it still raster?** `raster: tiles` over `paint`, which section 3 prints as a share. nezopt: {{T1}} of the
  render on the synthetic page at scale 1 and {{T2}} at scale 2, and *nothing* on wiki, where the tiles term reports
  zero while {{WIKIUNN}} of the render stays unnamed. Whether a real page's frame cost is raster at all is the single biggest thing this machine cannot say.
* **Is the readback significant?** `copy into page` p50. nezopt: 0.7-19.6 ms of a 16.7 ms budget, on a copy that
  draws nothing.
* **Spikes or floor?** `frame interval` p50 against p95 beside `cache: tiles redrawn`.
* **Does a real page rebuild layout?** the `async scroll:` line, and the `layout:` columns - which only the
  rewritten driver records per frame, so this is a question the pre-`m1` rows cannot answer.
* **How fast does it present, against how long a frame takes?** `interval p50 / paint p50`. The spec predicted the
  pacer would pin a Mac at 16 ms with an 8 ms paint; the re-runs found that case on nezopt without waiting, since
  {{S1}}. What the Mac answers is whether the *rest of the loop* - the 9-71 % of the interval that is neither paint,
  copy nor present on nezopt, and the whole of that s1 gap - is contention or structure. On a quiet machine it
  should fall to a few milliseconds; if it stays at a third of the frame, something in the loop is serial that no
  column times, and the finding is about the loop rather than the raster.
* **What does a frame cost when it has nothing to draw?** `wr render` where `draw calls` is 0 or 1, with
  `documents per frame` beside it - the new `wr docs` column, which nezopt had to be re-measured to produce at all.
  On the static pages these are the frames that re-raster nothing and still paint ~24 ms (section 6), which is the
  number spec 05's "tiles redrawn per frame" was standing in for.
* **New, because the re-runs can answer it here:** what fraction of a frame's milliseconds does WebRender not
  name? `wr render` minus its own phase columns reached {{WIKIUNN}} on nezopt; if the Mac's remainder is the same size in
  absolute milliseconds, the un-named draw is a per-document cost and not a load artefact.

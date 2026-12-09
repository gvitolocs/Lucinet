* **The absolute milliseconds are still nezopt's.** The quiet gate never got the machine it was waiting for:
  `matrix2.sh` asks for load 40 and starts anyway after 15 minutes, and every run's own `load` column says what it
  got. {{M2LOAD}}; {{M4LOAD}}; {{M1LOAD}}. So a `p50` here is a floor to improve on, not the engine's cost; the
  ratios and the shares inside a frame are what transfer, and they are the part that moved least with the load.
* **`present: swgl flush` reads 0.00 {{PRESENTZERO}}.** The bench times `context.present()` and the
  number comes back zero, which is either a timer that does not wrap the thing it names or a flush that genuinely
  costs nothing because the work happened earlier, inside paint. Nothing here can tell which, and the fix list's
  "copy the whole window" row depends on that distinction: the copy is timed and real ({{COPYRANGE}}), the present is
  timed and empty.
* **The unnamed part of a render is still unnamed.** `wr render` minus WebRender's own phase columns leaves {{WIKIUNN}}
  of the render on wiki at scale 2, and a far smaller share on the synthetic page - almost none of a real page's
  render is attributed to a named stage. The phase lines are WebRender's breakdown of its own call; whatever is between them and `paint` is not
  instrumented, and on a real page it is bigger than every named part.
* **A frame's interval is not a scroll's interval on the two real pages.** The driver records until 300 ms after
  the last frame, so a page that reaches the bottom of its scroll, or that repaints itself (yt's video, wiki's late
  loads), runs on to its time budget: {{WIKIIDLE}}. Section 6 counts the two populations separately, and every `p50`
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
  ran it on `long 2 rust vsync`, and the reasons are {{INV}}. One run of one synthetic cell at one scale; wiki and yt
  have no histogram, and neither has a single unpaced or swgl row.
* {{GAPCELLS}}

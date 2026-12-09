**What dominates a frame.** On the page that is nothing but a scroll, the raster of WebRender's picture-cache tiles:
`raster: tiles` is {{T1}} of WebRender's render at scale 1 and {{T2}} at scale 2 on the rust port, {{TSWGL}} on swgl,
and the render is {{REND}} of the paint on those cells, so those are the paint's shares too; copy and present are a rounding error beside them. At scale 1 even that is not what sets the interval - {{S1SHORT}}, the rest the
pacer's floor and the loop - while at scale 2 the paint has grown past the floor and the frame *is* the raster. On the two real pages the raster is not the story at all: wiki's frame goes into layout, into a display-list
rebuild on the frames that have one, and into the part of a render that no WebRender column names ({{WIKIUNN}} of it on
wiki at scale 2, section 3), and yt's into what happens outside `paint` - 75 % of the frame on `yt s2 rust vsync` and
91 % on `yt s1 rust vsync`, section 3.

**Which of spec 05 follows from that.** Its cause (i) - "tiles are redrawn that did not change" - is measured now, in
{{CELLHIST}}, and it is not what happens: a frame that
a step moved re-rasters a median **{{R2}}** the strip that scroll uncovered at scale 2, **{{R1}}** of it at scale 1
and {{R2SWGL}} on swgl at scale 2, because the tiles ahead of the viewport were rastered already (section 6). So Do (3), "fix the invalidation, not the drawing", has nothing on this page
that is only a scroll to fix: the Check's `tiles redrawn per frame <= 1.0` is not a condition a scroll can satisfy at
any quality of caching, because a tile is a square and the band a scroll uncovers is a strip. And the `6.00 tiles
redrawn per frame` the spec quotes is real - it is the median of that cell's 63-frame runs, first half and second half
alike, and not three cold frames of a broken one - but those six tiles are {{T2AREA}} of the window against the
{{T2NEED}} the merged steps brought on screen, so the count is over the check while the area is under what moved. Its
Do (2), the instrument, is now read off: one run with `LUCINANET_WR_INVALIDATION=1`, and WebRender's own reasons are
{{INV}}. That is why the spec's shape and its cost come apart - `ValidRectChanged` and `PrimCount` say a drawn tile's
validity changed, and the areas say the pixels that came with it were the strip the scroll needed - and so what
survives of spec 05 is its Do (4), the milliseconds per pixel of the band that genuinely has to be drawn, and its
cause (i) as a question for the pages where the areas do *not* behave like this one.

Two numbers point somewhere else, and they are the reason not to close this as "no bug". The frames wiki paints
*after* its scroll has stopped - {{WIKIIDLE1}} at scale 1, {{WIKIIDLE2}} at scale 2 - re-raster nothing and still
cost what they cost: a fixed cost per frame, below the tiles, in the composite and the copy, which is whole-frame by
construction (`patches/webrender/0002`) and timed only as `copy`. And on the `long` page at scale 2, the one cell in
the grid where a re-raster of unchanged tiles could be called wasteful: {{LONGIDLE}}. A quarter of a window is the
tail of the band the last step uncovered rather than a cache thrown away, but it is the only entry in these tables
that spec 05's wording would catch. No fix is written here: the next measurement is the one that puts a clock inside
that fixed cost, on a machine that is not this one.

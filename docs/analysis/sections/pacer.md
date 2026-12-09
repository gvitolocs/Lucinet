### The pacer is not what halves the scroll rate

The spec's finding 10 read the interval-to-paint ratio - 1.35 to 2.30 in its nine runs; {{RATIO}} - as the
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

The re-runs found that floor on nezopt, without waiting for another machine: {{S1}}. That is `FASTEST_FRAME_US`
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

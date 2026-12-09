//! Which part of a frame changed, and the row copies that follow from it.
//!
//! Every frame copies the whole window twice: once out of swgl's framebuffer into [`crate::Page`]
//! (`lucinanet-servo`'s `copy_frame`) and once out of the frame into the window's surface
//! (`desktop.rs`). At a 2560 x 1600 window that is 16.4 MB of memcpy each (`REPORT-CPU.md`, CPU #3).
//! A playing video changes the rectangle it is drawn in and nothing else, so both copies can take the
//! damaged rows alone.
//!
//! Each caller has its own, already-sound answer. The engine has WebRender's, which it announces to the
//! native compositor it was handed ([`Damage`] below, `soft.rs`'s `start_compositing`); nothing is assumed,
//! so an unknown frame is the whole window. The window has the toolkit's: `lucina_app::app::Core::paint`
//! returns the tiles whose content differs from the frame last presented, and outside them the surface
//! still holds what it was given, so they are all it has to send again — when the buffer says it still
//! holds that frame, which is what [`copy_whole_buffer`] decides.

/// A pixel rectangle of a window: `x`, `y` from its top left, `w` x `h` px. An empty one has no side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const EMPTY: Rect = Rect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    };

    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    /// The window itself, which is what a copy takes when nothing is known.
    pub const fn whole(w: u32, h: u32) -> Rect {
        Rect {
            x: 0,
            y: 0,
            w: w as i32,
            h: h as i32,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub const fn right(self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(self) -> i32 {
        self.y + self.h
    }

    /// The smallest rectangle holding both. An empty side contributes nothing, so a first or a lone
    /// rectangle passes through.
    pub fn union(self, other: Rect) -> Rect {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: self.bottom().max(other.bottom()) - y,
        }
    }

    /// The part both hold, empty when they only touch at an edge. An empty answer is `Rect::EMPTY` itself, so
    /// one rectangle out of two that do not meet contributes nothing to a later union.
    pub fn intersect(self, other: Rect) -> Rect {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let (right, bottom) = (
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        if right <= x || bottom <= y {
            return Rect::EMPTY;
        }
        Rect {
            x,
            y,
            w: right - x,
            h: bottom - y,
        }
    }

    /// Cut to a `w` x `h` window, keeping the origin where it is, so a rectangle that hangs off an edge
    /// still lines up with the rows it does cover.
    pub fn clipped(self, w: u32, h: u32) -> Rect {
        self.intersect(Rect::whole(w, h))
    }
}

/// What a frame says changed. `Whole` is the safe answer: it is what a frame says when the engine has not
/// said anything, and it copies everything, exactly as before there was a damage report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Damage {
    Whole,
    Part(Rect),
}

impl Default for Damage {
    fn default() -> Damage {
        Damage::Whole
    }
}

impl Damage {
    /// Nothing changed: a frame whose copies are all empty.
    pub const fn none() -> Damage {
        Damage::Part(Rect::EMPTY)
    }

    pub fn rect(r: Rect) -> Damage {
        Damage::Part(r)
    }

    pub fn is_whole(self) -> bool {
        matches!(self, Damage::Whole)
    }

    /// Say that `r` changed too: the union of what was known and this, `Whole` once nothing is known.
    pub fn add(&mut self, r: Rect) {
        if let Damage::Part(held) = self {
            *held = held.union(r);
        }
    }

    /// One frame's report from the engine: these rectangles and no others changed.
    ///
    /// The first one replaces the unknown — `add` could not, because `Whole` is the answer that must never be
    /// narrowed by a part of an answer — and any later report of the same frame joins it. A report that names
    /// nothing changes nothing, so a frame the engine said nothing about, or said "no rectangles" about out of
    /// some policy of its own, is copied whole rather than not at all. That is what makes the missing report
    /// safe: it costs pixels, never a wrong frame.
    pub fn report(&mut self, rects: impl IntoIterator<Item = Rect>) {
        let mut named = Rect::EMPTY;
        for r in rects {
            named = named.union(r);
        }
        if named.is_empty() {
            return;
        }
        if self.is_whole() {
            *self = Damage::Part(named);
        } else {
            self.add(named);
        }
    }

    /// The rectangle of a `w` x `h` window to take from a frame, clipped to the window so a report that
    /// runs past an edge — or past nothing at all, when the window has shrunk since — copies rows that exist.
    pub fn region(self, w: u32, h: u32) -> Rect {
        match self {
            Damage::Whole => Rect::whole(w, h),
            Damage::Part(r) => r.clipped(w, h),
        }
    }
}

/// Copy the rows of `region` from one `w` x `h` window of packed `0x00RRGGBB` pixels to another, both of
/// which are `dst` and `src`. `src_top_down` says whether the source's first row is the window's top row:
/// swgl's framebuffer counts from the bottom, and a buffer that came out of the software compositor does
/// not (`soft.rs`'s `top_down`). Returns the pixels written, so a run can say how little a frame cost.
///
/// A buffer shorter than the window writes nothing: the callers size theirs before asking, and a frame
/// that is mid-resize is a frame to repaint whole rather than one to read past the end of.
pub fn copy_region(
    dst: &mut [u32],
    src: &[u32],
    w: usize,
    h: usize,
    src_top_down: bool,
    region: Rect,
) -> usize {
    if region.is_empty() || dst.len() < w * h || src.len() < w * h {
        return 0;
    }
    // The part of the report that is inside the window, which is the part that can be copied.
    let (x0, y0) = (region.x.max(0), region.y.max(0));
    let (x1, y1) = (region.right().min(w as i32), region.bottom().min(h as i32));
    if x0 >= x1 || y0 >= y1 {
        return 0;
    }
    let (x0, y0, width) = (x0 as usize, y0 as usize, (x1 - x0) as usize);
    let mut copied = 0;
    for row in y0..(y1 as usize) {
        // The window's row `row` is the source's row `row` from the top, or from the bottom.
        let from = if src_top_down { row } else { h - 1 - row };
        let (to, at) = (row * w + x0, from * w + x0);
        dst[to..to + width].copy_from_slice(&src[at..at + width]);
        copied += width;
    }
    copied
}

/// Copy the whole `w` x `h` window: what a frame whose damage is unknown, or a screenshot, takes.
pub fn copy_window(dst: &mut [u32], src: &[u32], w: usize, h: usize, src_top_down: bool) -> usize {
    copy_region(
        dst,
        src,
        w,
        h,
        src_top_down,
        Rect::whole(w as u32, h as u32),
    )
}

/// Copy `rects` — which may overlap, and may run off an edge — out of one packed window of pixels into
/// another of the same size. Both count from the top, which is how the frame and the window's surface are
/// laid out, so no row is flipped here. Returns the pixels written.
pub fn copy_rects(dst: &mut [u32], src: &[u32], w: usize, h: usize, rects: &[Rect]) -> usize {
    let mut copied = 0;
    if dst.len() < w * h || src.len() < w * h {
        return copied;
    }
    for r in rects {
        copied += copy_region(dst, src, w, h, true, *r);
    }
    copied
}

/// Whether a frame has to go into the window's surface whole, rather than rectangle by rectangle.
///
/// `age` is the surface buffer's own answer for how many frames ago it was last presented. Only `1` says
/// it still holds the frame last shown, so that only the damaged rectangles are missing from it. `0` says
/// its contents are unspecified — which is every frame on the Mac, where the CoreGraphics backend
/// allocates a fresh zero-filled (black) buffer each time round (`softbuffer` 0.4.8, `backends/cg.rs`) —
/// and `2` or more says it holds a frame older than the last one, so it is stale wherever the toolkit did
/// not repaint, which a rectangle copy would leave showing. A buffer or a frame that is not `w` x `h` is a
/// window mid-resize, and which of its pixels are stale is not known either.
///
/// Kept here rather than in `desktop.rs` because the whole-buffer answer is the Mac's, and a Juno host
/// never compiles the window: this way one host tests both platforms' arm, as `to_key_for` does.
pub fn copy_whole_buffer(age: u8, w: usize, h: usize, buf_len: usize, px_len: usize) -> bool {
    age != 1 || w * h != buf_len || w * h != px_len
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect::new(x, y, w, h)
    }

    /// A 4 x 3 window whose pixel is its `y * 4 + x`, so a copy says where it came from.
    fn window() -> Vec<u32> {
        (0..12).collect()
    }

    #[test]
    fn the_union_of_two_rectangles_holds_both() {
        assert_eq!(r(0, 0, 4, 4).union(r(6, 6, 2, 2)), r(0, 0, 8, 8));
        // Inside, above, below: the outer one stays the answer.
        assert_eq!(r(2, 2, 4, 4).union(r(3, 3, 1, 1)), r(2, 2, 4, 4));
        assert_eq!(r(2, 2, 4, 4).union(r(-2, -2, 2, 2)), r(-2, -2, 8, 8));
        // Touching at an edge is not overlapping, but the copy has to hold both.
        assert_eq!(r(0, 0, 4, 4).union(r(4, 0, 4, 4)), r(0, 0, 8, 4));
    }

    #[test]
    fn an_empty_rectangle_adds_nothing_to_a_union() {
        // A frame whose only report is empty is the frame that changed nothing, not the whole window.
        assert_eq!(Rect::EMPTY.union(r(1, 2, 3, 4)), r(1, 2, 3, 4));
        assert_eq!(r(1, 2, 3, 4).union(Rect::EMPTY), r(1, 2, 3, 4));
        assert_eq!(Rect::EMPTY.union(Rect::EMPTY), Rect::EMPTY);
        assert!(r(4, 4, 0, 9).is_empty() && r(4, 4, 9, 0).is_empty());
    }

    #[test]
    fn damage_joins_every_rectangle_it_is_given() {
        let mut d = Damage::none();
        d.add(r(100, 80, 640, 360));
        d.add(r(120, 60, 10, 10));
        assert_eq!(d, Damage::rect(r(100, 60, 640, 380)));
        // Once nothing is known, no report can narrow it again.
        let mut whole = Damage::Whole;
        whole.add(r(0, 0, 1, 1));
        assert_eq!(whole, Damage::Whole);
    }

    #[test]
    fn damage_clips_to_the_window_and_unknown_damage_is_the_window() {
        assert_eq!(
            Damage::rect(r(1000, 700, 640, 360)).region(1280, 800),
            r(1000, 700, 280, 100)
        );
        assert_eq!(
            Damage::rect(r(-30, -30, 40, 40)).region(1280, 800),
            r(0, 0, 10, 10)
        );
        // A report from a bigger window than this one: the origin survives, the far edge is cut.
        assert_eq!(
            Damage::rect(r(0, 0, 2560, 1600)).region(1280, 800),
            r(0, 0, 1280, 800)
        );
        assert_eq!(
            Damage::rect(r(2000, 2000, 10, 10)).region(1280, 800),
            Rect::EMPTY
        );
        assert_eq!(Damage::Whole.region(640, 480), r(0, 0, 640, 480));
        assert!(Damage::none().region(640, 480).is_empty());
    }

    #[test]
    fn an_intersect_keeps_only_what_both_hold() {
        assert_eq!(r(0, 0, 10, 10).intersect(r(5, 5, 10, 10)), r(5, 5, 5, 5));
        assert_eq!(r(0, 0, 10, 10).intersect(r(10, 0, 10, 10)), Rect::EMPTY);
        assert_eq!(r(0, 0, 10, 10).intersect(Rect::EMPTY), Rect::EMPTY);
    }

    #[test]
    fn a_region_copies_its_rows_and_leaves_the_rest_alone() {
        let src = window();
        let mut dst = vec![7u32; 12];
        // Rows 1 and 2, columns 1 and 2: the four pixels between them, and nothing else.
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(1, 1, 2, 2)), 4);
        assert_eq!(dst, vec![7, 7, 7, 7, 7, 5, 6, 7, 7, 9, 10, 7]);
    }

    #[test]
    fn a_region_of_a_bottom_first_source_copies_the_same_pixels() {
        // The same 4 x 3 window with its rows in the other order: row 0 of the buffer is the window's bottom.
        let src: Vec<u32> = window().chunks_exact(4).rev().flatten().copied().collect();
        assert_eq!(src, vec![8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3]);
        let mut dst = vec![7u32; 12];
        assert_eq!(copy_region(&mut dst, &src, 4, 3, false, r(1, 1, 2, 2)), 4);
        assert_eq!(dst, vec![7, 7, 7, 7, 7, 5, 6, 7, 7, 9, 10, 7]);
        // The whole window either way, and the flip is undone.
        let mut flat = vec![0u32; 12];
        assert_eq!(copy_window(&mut flat, &src, 4, 3, false), 12);
        assert_eq!(flat, window());
    }

    #[test]
    fn a_first_report_narrows_the_unknown_and_a_later_one_joins_it() {
        // Nothing was said: the whole window, which is what a frame cost before there were reports at all.
        let mut d = Damage::Whole;
        assert_eq!(d.region(100, 50), Rect::whole(100, 50));
        // The engine names one video's rectangle: that is the frame, and the rest of it is already on the page.
        d.report([r(10, 20, 30, 40)]);
        assert_eq!(d, Damage::rect(r(10, 20, 30, 40)));
        // A second report of the same frame joins the first rather than replacing it.
        d.report([r(0, 0, 5, 5)]);
        assert_eq!(d, Damage::rect(r(0, 0, 40, 60)));
        // And a plain `add` still widens it.
        d.add(r(60, 60, 1, 1));
        assert_eq!(d, Damage::rect(r(0, 0, 61, 61)));
    }

    #[test]
    fn a_report_that_names_nothing_says_nothing() {
        // The unknown is not narrowed to the empty frame: a report of no rectangles is a frame the engine did
        // not describe, and describing nothing must not come out as having changed nothing.
        let mut d = Damage::Whole;
        d.report(Vec::new());
        assert_eq!(d, Damage::Whole);
        d.report([Rect::EMPTY, r(50, 50, 0, 4)]);
        assert_eq!(d, Damage::Whole);
        // Once there is a report, an empty one adds no area to it.
        d.report([r(10, 10, 2, 2)]);
        d.report(Vec::new());
        assert_eq!(d, Damage::rect(r(10, 10, 2, 2)));
        // An empty rectangle is copied as nothing, which is what a window of no damage means downstream.
        assert_eq!(
            copy_region(&mut vec![7u32; 4], &[1, 2, 3, 4], 2, 2, true, Rect::EMPTY),
            0
        );
    }

    #[test]
    fn a_region_is_cut_to_the_window_it_copies_into() {
        let src = window();
        let mut dst = vec![7u32; 12];
        // Wanted rows 2..5 of a 3-row window: only row 2 is there, and nothing is read past it.
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(0, 2, 4, 3)), 4);
        assert_eq!(dst, vec![7, 7, 7, 7, 7, 7, 7, 7, 8, 9, 10, 11]);
        // Off the right edge: of the four columns wanted, the window has the one at x = 3.
        let mut dst = vec![7u32; 12];
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(3, 0, 4, 1)), 1);
        assert_eq!(dst, vec![7, 7, 7, 3, 7, 7, 7, 7, 7, 7, 7, 7]);
        // Off the top: wanted rows -2..2 of a 3-row window, which is its rows 0 and 1.
        let mut dst = vec![7u32; 12];
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(0, -2, 4, 4)), 8);
        assert_eq!(dst[..8], [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(dst[8..], [7, 7, 7, 7]);
        // Wholly outside the window, below and right, above and left: nothing is copied, and nothing is read.
        let mut dst = vec![7u32; 12];
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(0, -4, 4, 2)), 0);
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(4, 0, 4, 1)), 0);
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(9, 9, 4, 4)), 0);
        assert!(dst.iter().all(|px| *px == 7));
    }

    #[test]
    fn a_copy_that_would_run_past_a_short_buffer_writes_nothing() {
        let src = window();
        let mut short = vec![0u32; 11];
        assert_eq!(copy_region(&mut short, &src, 4, 3, true, r(0, 0, 4, 3)), 0);
        assert_eq!(copy_region(&mut short, &src, 4, 3, true, Rect::EMPTY), 0);
        assert!(short.iter().all(|px| *px == 0));
    }

    #[test]
    fn a_buffer_that_does_not_hold_the_last_frame_is_copied_whole() {
        // The Mac's CoreGraphics buffer: fresh, zero-filled and black every frame, so a rectangle copy
        // would leave everything outside the damaged tiles black.
        assert!(
            copy_whole_buffer(0, 4, 3, 12, 12),
            "age 0 is a buffer of unspecified contents"
        );
        // A multi-buffered backend whose buffer is the frame from before last: stale outside the tiles.
        assert!(copy_whole_buffer(2, 4, 3, 12, 12));
        assert!(copy_whole_buffer(3, 4, 3, 12, 12));
        // The frame last shown, and both are the window's size: only the damaged rectangles go over.
        assert!(!copy_whole_buffer(1, 4, 3, 12, 12));
        // A window mid-resize is copied whole at any age, because which of its pixels are stale is not known.
        assert!(
            copy_whole_buffer(1, 4, 3, 11, 12),
            "a surface a pixel short"
        );
        assert!(copy_whole_buffer(1, 4, 3, 12, 11), "a frame a pixel short");
        assert!(
            copy_whole_buffer(1, 4, 3, 13, 13),
            "both longer than the window"
        );
        assert!(
            copy_whole_buffer(1, 4, 3, 0, 0),
            "and an empty pair of buffers"
        );
    }

    #[test]
    fn overlapping_rectangles_copy_twice_and_the_second_wins() {
        // The toolkit's tiles do not overlap, but a caller that handed two of the same rows must still
        // end with the source's pixels, not with a half-written row.
        let src = window();
        let mut dst = vec![7u32; 12];
        assert_eq!(
            copy_rects(&mut dst, &src, 4, 3, &[r(0, 0, 2, 1), r(1, 0, 2, 1)]),
            4
        );
        assert_eq!(dst, vec![0, 1, 2, 7, 7, 7, 7, 7, 7, 7, 7, 7]);
        assert_eq!(copy_rects(&mut dst, &src, 4, 3, &[]), 0);
    }
}

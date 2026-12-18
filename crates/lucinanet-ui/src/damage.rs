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
    fn a_region_copies_its_rows_and_leaves_the_rest_alone() {
        let src = window();
        let mut dst = vec![7u32; 12];
        // Rows 1 and 2, columns 1 and 2: the four pixels between them, and nothing else.
        assert_eq!(copy_region(&mut dst, &src, 4, 3, true, r(1, 1, 2, 2)), 4);
        assert_eq!(dst, vec![7, 7, 7, 7, 7, 5, 6, 7, 7, 9, 10, 7]);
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

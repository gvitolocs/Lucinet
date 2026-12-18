//! The toolbar's icons are Lucide's SVGs, rasterized here and nowhere else.
//!
//! Incognito, VPN, History, Password Fill and the bookmark star used to be polygons this crate
//! stepped by hand, so each chrome drew its own version and none of them matched the icon it was
//! meant to be. Every one of them is now the official Lucide path data (`assets/icons`, ISC), run
//! through `resvg` and stored as an alpha mask: one source of truth, and the shape a designer drew
//! rather than one approximated with lines.
//!
//! A mask is the coverage of the icon's stroke at a given pixel size, one byte per pixel. Both
//! chromes want exactly that and tint it themselves: glass composites it with `ink` onto the canvas
//! ([`draw_glass`]), the classic toolkit mixes it into the plate it filled a moment before
//! ([`draw_alpha`]). One rasterization serves both.
//!
//! The SVGs are `include_str!`, so they live in the binary: no asset search, no run-time read,
//! nothing to install beside the executable.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use lucina_glass::canvas::{Canvas, Color};
use resvg::tiny_skia;
use resvg::usvg;

/// A Lucide icon the chrome draws. The variants are the nine files under `assets/icons`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LucideIcon {
    /// `hat-glasses.svg` — Incognito.
    HatGlasses,
    /// `shield.svg` — VPN, off.
    Shield,
    /// `shield-check.svg` — VPN, on.
    ShieldCheck,
    /// `shield-ban.svg` — Adblock.
    ShieldBan,
    /// `message-circle.svg` — Lucina Chat.
    MessageCircle,
    /// `history.svg` — History.
    History,
    /// `key-round.svg` — Password Fill.
    KeyRound,
    /// `star.svg` — the bookmark star, off.
    Star,
    /// `star-filled.svg` — the bookmark star, on.
    StarFilled,
}

impl LucideIcon {
    /// The icon's official path data, embedded in the binary.
    fn svg(self) -> &'static str {
        match self {
            LucideIcon::HatGlasses => include_str!("../assets/icons/hat-glasses.svg"),
            LucideIcon::Shield => include_str!("../assets/icons/shield.svg"),
            LucideIcon::ShieldCheck => include_str!("../assets/icons/shield-check.svg"),
            LucideIcon::ShieldBan => include_str!("../assets/icons/shield-ban.svg"),
            LucideIcon::MessageCircle => include_str!("../assets/icons/message-circle.svg"),
            LucideIcon::History => include_str!("../assets/icons/history.svg"),
            LucideIcon::KeyRound => include_str!("../assets/icons/key-round.svg"),
            LucideIcon::Star => include_str!("../assets/icons/star.svg"),
            LucideIcon::StarFilled => include_str!("../assets/icons/star-filled.svg"),
        }
    }
}

const ALL: [LucideIcon; 9] = [
    LucideIcon::HatGlasses,
    LucideIcon::Shield,
    LucideIcon::ShieldCheck,
    LucideIcon::ShieldBan,
    LucideIcon::MessageCircle,
    LucideIcon::History,
    LucideIcon::KeyRound,
    LucideIcon::Star,
    LucideIcon::StarFilled,
];

/// The largest mask cached. A toolbar icon is 18 dp, so this is already far past what either
/// chrome asks for; the bound is here so that a scaled-up window, a caller that gets a large
/// number from a layout pass, or a probe cannot grow the cache without limit.
pub(crate) const MAX_SIDE: u32 = 256;

/// The parsed tree of an icon, built once on first use. Parsing is the expensive half of drawing
/// an icon, and the nine files never change at run time.
fn tree(icon: LucideIcon) -> Arc<usvg::Tree> {
    static TREES: OnceLock<HashMap<LucideIcon, Arc<usvg::Tree>>> = OnceLock::new();
    let trees = TREES.get_or_init(|| {
        let opts = usvg::Options::default();
        ALL.map(|k| (k, parse(k, &opts))).into_iter().collect()
    });
    trees[&icon].clone()
}

/// Parse one staged file. `expect` rather than a fallback: the SVG is compiled into this binary
/// and [`every_staged_icon_parses_and_inks`] proves it parses.
fn parse(icon: LucideIcon, opts: &usvg::Options<'_>) -> Arc<usvg::Tree> {
    let tree = usvg::Tree::from_str(icon.svg(), opts).expect("a staged Lucide SVG parses");
    Arc::new(tree)
}

/// Rasterized masks, keyed by icon and side length. Both chromes redraw at every scale change and
/// every hover, so the same (icon, size) pair returns many times per second; rendering one 24x24
/// Lucide path costs enough that doing it per frame is not acceptable.
static RASTER: LazyLock<Mutex<HashMap<(LucideIcon, u32), Arc<Vec<u8>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// The alpha mask of `icon` at `side_px` a side, clamped to [`MAX_SIDE`].
///
/// Lucide icons are strokes, so what comes back is mostly zero: the lit bytes are the stroke, and
/// they are anti-aliased. Only coverage is kept, never colour — that is what lets one raster serve
/// a grey icon, an accent one and a white one on a dark plate alike.
fn coverage(icon: LucideIcon, side_px: u32) -> Arc<Vec<u8>> {
    let side = side_px.clamp(1, MAX_SIDE);
    let key = (icon, side);
    let mut cache = RASTER.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(hit) = cache.get(&key) {
        return hit.clone();
    }
    let tree = tree(icon);
    let size = tree.size();
    let scale = side as f32 / size.width().max(size.height()).max(1.0);
    let mut pm = tiny_skia::Pixmap::new(side, side).expect("a clamped side always allocates");
    let m = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, m, &mut pm.as_mut());
    let mask = pm.data().chunks_exact(4).map(|px| px[3]).collect::<Vec<u8>>();
    let mask = Arc::new(mask);
    cache.insert(key, mask.clone());
    mask
}

/// Draw `icon` centred on the physical-pixel point `(cx, cy)`, `size_dp` across, in `ink`.
///
/// The mask is scaled by the canvas' own `k` — an 18 dp icon at k=2 is the 36 px mask — so the
/// stroke is rasterized at the size it is shown at and stays crisp at any window scale. Pixels are
/// blended rather than written, which is what makes the stroke anti-aliased against whatever the
/// glass band already painted there.
pub(crate) fn draw_glass(
    cv: &mut Canvas,
    icon: LucideIcon,
    cx: f32,
    cy: f32,
    size_dp: f32,
    ink: Color,
) {
    let side = cv.s(size_dp).round().clamp(1.0, MAX_SIDE as f32) as u32;
    let x0 = (cv.s(cx) - side as f32 * 0.5).round() as i32;
    let y0 = (cv.s(cy) - side as f32 * 0.5).round() as i32;
    let mask = coverage(icon, side);
    for y in 0..side {
        let row = &mask[(y * side) as usize..((y + 1) * side) as usize];
        for (x, &a) in row.iter().enumerate() {
            if a > 0 {
                cv.blend_px(x0 + x as i32, y0 + y as i32, ink, a as f32 / 255.0);
            }
        }
    }
}

/// Hand `icon`'s alpha mask to `put` at `side_px` a side, row by row, for a chrome that has no
/// canvas to blend onto. `put(x, y, alpha)` receives only the lit pixels.
pub(crate) fn draw_alpha(icon: LucideIcon, side_px: u32, put: &mut dyn FnMut(u32, u32, u8)) {
    let side = side_px.clamp(1, MAX_SIDE);
    let mask = coverage(icon, side);
    for y in 0..side {
        let row = &mask[(y * side) as usize..((y + 1) * side) as usize];
        for (x, &a) in row.iter().enumerate() {
            if a > 0 {
                put(x as u32, y, a);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lit pixels of an icon at `side_px`: count, and the strongest alpha among them.
    fn cover(icon: LucideIcon, side_px: u32) -> (usize, u8) {
        let want = side_px.clamp(1, MAX_SIDE);
        let mut lit = 0usize;
        let mut top = 0u8;
        let mut put = |x: u32, y: u32, a: u8| {
            assert!(x < want && y < want, "a pixel outside its own square: {x},{y}");
            lit += 1;
            top = top.max(a);
        };
        draw_alpha(icon, side_px, &mut put);
        (lit, top)
    }

    /// Every staged file parses and draws, at both the size an icon is shown at and the size it is
    /// shown at on a Retina window. A file that would not parse takes the browser down on the first
    /// toolbar paint, so it has to be proven here rather than found on a desktop.
    #[test]
    fn every_staged_icon_parses_and_inks() {
        for icon in ALL {
            let (some, _) = cover(icon, 18);
            let (more, top) = cover(icon, 36);
            assert!(some >= 16, "{icon:?}: {some} lit pixels at 18 px");
            assert!(more > some, "{icon:?}: no more ink at 36 px than at 18");
            assert!(top >= 128, "{icon:?}: never fully opaque even at 36 px");
        }
    }
}

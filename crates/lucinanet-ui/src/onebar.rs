//! The one-row top bar of docs/design/one-bar.md, as arithmetic and nothing else: [`BarLayout::new`] takes the window's
//! width, the scale factor, the tab count and the two states that move rectangles (editing, and the tabs that do not fit)
//! and answers where every piece of the bar sits. No drawing, no engine types, no toolkit: the sizes are this module's own
//! constants, so the fitting rule can be read and tested on its own before `glass.rs` and `browser.rs` move over (the later
//! pieces). `chrome.rs`'s two-row `Layout` is untouched here and nothing here calls into it.
//!
//! Points are the design's units and are what the caller passes in; everything comes back in device pixels, multiplied by
//! `scale`, as `chrome.rs` does. The band is therefore BAR_H tall in every state, 44 points times the scale, which is the
//! one number the engine's top inset has to be told (docs/design/one-bar.md acceptance 7).
//!
//! The fitting rule is deliberately restated here rather than borrowed from lucina-glass `browser_rules`: that proved unit
//! sizes the two-row chips, and the one-row rule is a different rule - a capsule that *is* the active tab, inactive tabs
//! that go compact all at once, and one chip that folds the rest. The drawer may use `browser_rules::centre` to centre the
//! host text inside the field rectangle returned here; it has no part in the fitting.

use std::cmp::Reverse;

// The design's numbers, docs/design/one-bar.md "Geometry" and "Widths", in points.
/// The band's height: 44 points, so `BAR_H` times the scale in device px, in every state, and what the engine is told.
pub const BAR_H: f32 = 44.0;
/// A capsule's height (a tab, the field, the overflow chip), centred in the band.
pub const CAPSULE_H: f32 = 30.0;
/// A capsule's top edge.
pub const CAPSULE_Y: f32 = (BAR_H - CAPSULE_H) / 2.0;
/// A capsule's corner radius.
pub const CAPSULE_R: f32 = CAPSULE_H / 2.0;
/// A button is this wide and this tall, centred in the band.
pub const BTN: f32 = 28.0;
/// A button's top edge.
pub const BTN_Y: f32 = (BAR_H - BTN) / 2.0;
/// A button's corner radius.
pub const BTN_R: f32 = 8.0;
/// The gap between neighbours, and the padding at the window's sides.
pub const GAP: f32 = 6.0;
pub const PAD: f32 = 10.0;
/// What macOS reserves for the window buttons: pass it as `left_inset` and the first control starts at that x.
pub const INSET_MACOS: f32 = 78.0;
/// The most a `left_inset` may claim; past it the inset is this (window buttons are far narrower).
pub const INSET_MAX: f32 = 400.0;
/// The field (the active tab): narrowest, the width the rule starts from, and widest when not editing.
pub const FIELD_MIN: f32 = 220.0;
pub const FIELD_PREF: f32 = 360.0;
pub const FIELD_MAX: f32 = 520.0;
/// The field while editing: grows to this and never past the star. The run it sits in stops short of the star's `+` by
/// construction, so this cap is all the rule needs.
pub const FIELD_EDIT_MAX: f32 = 640.0;
/// An inactive tab in its full form: narrows to this before it goes compact, never wider than this, title ellipsised.
pub const TAB_FULL_MIN: f32 = 96.0;
pub const TAB_FULL_MAX: f32 = 160.0;
/// An inactive tab in its compact form: a favicon circle.
pub const TAB_COMPACT: f32 = 30.0;
/// The width of each of the row's state controls, points: the star's own square, since each of them is a glyph now rather
/// than a word in a capsule. All six are cut out of [`Part::DragRegion`] by [`icon_slots`], the one place that says where
/// they are, so the hit-test and the two drawers cannot land on different pixels. A control whose square the stretch has no
/// room for is not placed at all: an empty box draws nothing and takes no press, and the room is decided here, once
/// (LN-C014 put the first two of them on the row, LN-C018 the VPN and Fill pills among them, LN-C022 took the words off
/// all four and LN-C169 the Chat and Adblock buttons beside them).
pub const ICON_W: f32 = BTN;
/// The overflow chip's width. docs/design/one-bar.md says what it shows (the folded tabs' count) and not how wide it is,
/// so this is this module's own number: two digits in a capsule.
pub const CHIP_W: f32 = 44.0;

/// What the window knows, and [`BarLayout::new`] turns into rectangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarInput {
    /// The window's width, points.
    pub width: f32,
    /// Device px per point. Not finite, or not positive, is taken as 1.
    pub scale: f32,
    /// Points kept free at the bar's left end for the window buttons: 0 on Juno, [`INSET_MACOS`] on macOS. The first
    /// control starts at this x, or at the side padding, whichever is further right.
    pub left_inset: f32,
    /// The engine's tab count.
    pub tabs: usize,
    /// The active tab's index in the engine's list, not among the visible ones. Out of range is clamped; no tabs is no
    /// field at all.
    pub active: usize,
    /// The field holds the full URL with a caret instead of the host.
    pub editing: bool,
    /// Back and forward are always placed: these say only whether the drawer draws them live.
    pub can_back: bool,
    pub can_forward: bool,
}

/// What a pointer in the band lands on. There is no close part: a full-form tab's close button is drawn on hover inside the
/// tab's own rectangle, and whether it is there is the drawer's decision, told by [`Placed::compact`] being false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Back,
    Forward,
    /// An inactive tab, full or compact, at this index of the engine's list.
    Tab(usize),
    /// The active tab: the field's text area, between [`Part::FieldIcon`] and [`Part::FieldReload`]. The capsule around all
    /// three is [`BarLayout::field_capsule`].
    Field,
    /// The reload, or stop while loading, icon at the field's right end, inside the capsule.
    FieldReload,
    /// The lock, warning or search icon at the field's left end, inside the capsule.
    FieldIcon,
    /// The new-tab `+`.
    NewTab,
    /// LucinaNet: closes the shown tab, right after the `+`. Given up together with the `+` when the bar is too narrow.
    CloseTab,
    /// The chip holding the count of the tabs that did not fit; a click opens the tab list sheet.
    OverflowChip,
    /// The flexible empty space between the `+` and the star: the window's drag region.
    DragRegion,
    Star,
    Menu,
}

/// One placed part, device px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub part: Part,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// An inactive tab in its compact form; false for every other part.
    pub compact: bool,
}

impl Placed {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    /// Left and top edges in, right and bottom out: two touching boxes never both take a point. A box a narrow window
    /// squeezed to no width takes nothing.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.w > 0.0 && x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn overlaps(&self, o: &Placed) -> bool {
        self.w > 0.0 && o.w > 0.0 && self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
}

/// One state control's share of the drag stretch: where it starts and how wide it got. `w == 0.0` is the room running
/// out, and an empty box draws nothing and takes no press. The height is not here: the row's buttons are of a piece, and
/// both chromes centre the controls in the band themselves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub x: f32,
    pub w: f32,
}

/// What [`icon_slots`] placed, left to right, so that neither chrome has to remember which position is which.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowIcons {
    /// The password Fill icon: the row carries it only while the shown page has an account stored
    /// ([`crate::News::PasswordMatch`], `browser.rs`), and it is the first of the six to go when the room runs out.
    pub fill: Slot,
    pub incognito: Slot,
    /// Lucina Chat, the bubble next to incognito.
    pub chat: Slot,
    /// Adblock, the shield with the slash through it.
    pub adblock: Slot,
    pub vpn: Slot,
    /// History keeps the stretch's right edge and so is the star's neighbour, which is why it is the last to go.
    pub history: Slot,
}

impl RowIcons {
    /// The x the window's drag area stops at: where the row's controls begin. The Fill icon is the leftmost of them,
    /// and stands at the incognito icon's own edge when there is no Fill icon to draw, so this one edge is the whole
    /// question - which is what it was while there were only two controls and the pill was the leftmost.
    pub fn left(&self) -> f32 {
        self.fill.x
    }
}

/// The row's state controls cut out of a stretch of the band - which is [`Part::DragRegion`], from `x` to `x + w`,
/// in either of the two units the row is read in: device px for the browser's hit-test, points for the glass's canvas,
/// which is why the scale is said rather than assumed. History comes off the right edge, then the VPN icon, then
/// Adblock and the Chat bubble beside it, then the incognito one, then the Fill icon while `fill` asks for one. Each
/// takes the whole [`ICON_W`] square or nothing at all:
/// a glyph cut down to a narrower box would read as a clip rather than an icon, so unlike the pills these are never
/// squeezed. What does not fit is 0 wide and stands at the edge the next one was to come off, which keeps the squares
/// that did fit against the stretch's right edge and gives the rest of it back to the drag region - the leftmost control
/// is the first to go, so a narrow window loses its icons and keeps its drag with no second rule to say when
/// (LN-C018, LN-C022 for the squares and LN-C169 for the Chat and Adblock bubbles).
pub fn icon_slots(x: f32, w: f32, scale: f32, fill: bool) -> RowIcons {
    let (side, gap) = (ICON_W * scale, GAP * scale);
    // `right` is the edge the next control's square would come off: the whole thing or nothing, and never past `x`.
    let place = |right: f32| {
        let right = right.max(x);
        if right - x >= side { Slot { x: right - side, w: side } } else { Slot { x: right, w: 0.0 } }
    };
    // A control that gave up hands on the very edge it was given: with nothing drawn there is nothing for its gap to
    // separate, so a chain of them collapses onto one point instead of eating a gap each from the stretch.
    let leave = |s: Slot| if s.w > 0.0 { s.x - gap } else { s.x };
    let history = place(x + w);
    let vpn = place(leave(history));
    let adblock = place(leave(vpn));
    let chat = place(leave(adblock));
    let incognito = place(leave(chat));
    // With no Fill icon asked for, its slot is the empty one at the incognito icon's own edge: nothing to draw, nothing
    // to press, and nothing that moves the other four.
    let fill = if fill { place(leave(incognito)) } else { Slot { x: incognito.x, w: 0.0 } };
    RowIcons { fill, incognito, chat, adblock, vpn, history }
}

/// Which branch of the fitting rule the window landed in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Every inactive tab keeps its full form ([`TAB_FULL_MAX`], or shrunk inside its band) and the field is at its
    /// preferred width. The state when there is no inactive tab either.
    Full,
    /// Every inactive tab compact, the field at its preferred width (640 while editing).
    Compact,
    /// Every inactive tab compact and the field shrunk between [`FIELD_MIN`] and its preferred width. In a window below
    /// the bar's floor ([`BarLayout::new`], step 5) the field is under [`FIELD_MIN`] here, and nowhere else.
    FieldShrunk,
    /// Compact tabs, the field at [`FIELD_MIN`] or - only in that same degenerate window - what the room leaves it, and the
    /// tabs furthest from the active one folded away.
    Folded,
}

/// Where the bar's pieces sit. A pure value: the same [`BarInput`] always gives the same `BarLayout`, and nothing here
/// depends on what a page, a title or a favicon says.
#[derive(Clone, Debug, PartialEq)]
pub struct BarLayout {
    /// The band's height, device px: 44 points times the scale, in every state.
    pub band_h: f32,
    /// Every placed part, left to right.
    pub parts: Vec<Placed>,
    /// The inactive tabs that are not placed, ascending - the chip's count is this list's length, and the drawer shows them
    /// in the tab list sheet. Empty whenever the bar holds every tab; the only non-empty case without a chip is a window
    /// so narrow that the chip's own width was given up for the field's ([`BarLayout::new`], step 4).
    pub overflow: Vec<usize>,
    /// The field's capsule: its left edge and width, device px. The drawer paints the capsule here and hangs the
    /// suggestions sheet off its bottom edge at the same width; [`Part::Field`] is the text strip inside it.
    pub field_x: f32,
    pub field_w: f32,
    /// A capsule's top edge, device px, so the drawer does not re-derive it.
    pub capsule_y: f32,
    pub fit: Fit,
    pub scale: f32,
    /// The window's width, device px: the right edge nothing crosses.
    pub width_px: f32,
    /// Carried through from the input: the geometry does not depend on them, the drawing does.
    pub can_back: bool,
    pub can_forward: bool,
}

/// Derived widths land on a 1/1024-point grid, rounded down. A width out of a division would otherwise come back a float
/// hair larger than the room it was made from, and a hair is enough for the next control to overlap it.
fn grid(v: f32) -> f32 {
    if v <= 0.0 {
        0.0
    } else {
        (v * 1024.0).floor() / 1024.0
    }
}

/// The room the tab run gets, and the right-pinned controls' positions, for one set of spacings. Everything in points.
struct Frame {
    /// The run's first item's x.
    run_start: f32,
    /// Where the run may end: the `+` and the gaps around it still fit before the star.
    run_limit: f32,
    plus_w: f32,
    /// The close-tab button: as wide as the `+`, and gone with it.
    close_w: f32,
    star_x: f32,
    star_w: f32,
    menu_x: f32,
    menu_w: f32,
}

impl Frame {
    /// The star and the menu are pinned from the window's right edge and everything else packs from the left, which is
    /// what leaves the middle to the drag region. A control that has been given up is here with width 0, so the space it
    /// and its gap took comes back to what is left.
    fn of(width: f32, x0: f32, gap: f32, sm: f32, pad: f32, shed_plus: bool, shed_star: bool, shed_menu: bool) -> Frame {
        let plus_w = if shed_plus { 0.0 } else { BTN };
        let star_w = if shed_star { 0.0 } else { BTN };
        let menu_w = if shed_menu { 0.0 } else { BTN };
        let menu_x = width - pad - menu_w;
        let star_x = menu_x - sm - star_w;
        Frame {
            run_start: x0 + BTN + gap + BTN + gap + plus_w + gap,
            run_limit: star_x - gap - plus_w - gap,
            plus_w,
            close_w: plus_w,
            star_x,
            star_w,
            menu_x,
            menu_w,
        }
    }

    /// The width the run has to itself.
    fn room(&self) -> f32 {
        (self.run_limit - self.run_start).max(0.0)
    }
}

/// What the fitting rule asks the run for.
struct Plan {
    fit: Fit,
    /// An inactive tab's width.
    tab: f32,
    /// The field's capsule width.
    field: f32,
    /// The inactive tabs that stay in the run, the rest going into the chip.
    visible: usize,
    /// Whether the chip stands at the run's end.
    chip: bool,
    /// What the run occupies, its own gaps included.
    total: f32,
    /// The run's item count: how much a point off `gap` buys back.
    items: usize,
}

/// The rule of docs/design/one-bar.md, in order: the field at its preferred width (640 while editing) and every inactive
/// tab full while they all fit; all of them compact when the full ones do not; the field shrinking toward its minimum when
/// the compact ones still do not; and only then the tabs furthest from the active one folded into one chip.
///
/// `floor` is what the field may not go under - [`FIELD_MIN`], except in the degenerate squeeze of [`BarLayout::new`], where
/// it is the room that is left. `chip_allowed` is false when that squeeze has given up the chip too. [`Frame::room`] is never
/// negative, so a window with no room at all still asks here for a full [`FIELD_MIN`]; what it gets back is clipped whole.
fn fit_run(room: f32, gap: f32, n_in: usize, editing: bool, chip_allowed: bool, floor: f32) -> Plan {
    let target = if editing { FIELD_EDIT_MAX } else { FIELD_PREF };
    let n = n_in as f32;
    let hi = floor.max(target);

    // Full form: at the top of the band if everything fits there, else shrunk inside the band, before any tab is made
    // compact. While editing the design puts every inactive tab compact regardless of space, so both steps are skipped.
    if !editing && n_in > 0 {
        let full = |w: f32| Plan { fit: Fit::Full, tab: w, field: target, visible: n_in, chip: false, total: n * (w + gap) + target, items: n_in + 1 };
        if n * TAB_FULL_MAX + target + n * gap <= room {
            return full(TAB_FULL_MAX);
        }
        let w = grid((room - target - n * gap) / n);
        if w >= TAB_FULL_MIN {
            return full(w);
        }
    }

    let compact = |f: f32, fit: Fit| Plan { fit, tab: TAB_COMPACT, field: f, visible: n_in, chip: false, total: n * (TAB_COMPACT + gap) + f, items: n_in + 1 };
    if n * TAB_COMPACT + target + n * gap <= room {
        // Nothing to make compact is still the roomy state.
        return compact(target, if n_in == 0 { Fit::Full } else { Fit::Compact });
    }
    // The raw difference, not [`grid`]'s clamped one: what the compact tabs leave is negative when there is nothing left,
    // and a 0 read as "the field still fits in it" would place every tab in a window that holds none of them.
    let shrunk = room - n * (TAB_COMPACT + gap);
    if shrunk >= floor {
        return compact(grid(shrunk), Fit::FieldShrunk);
    }

    // Fold. The chip costs its width and a gap and holds the tabs furthest from the active one; what the tabs leave grows
    // the field back up from its floor toward its target.
    let per = TAB_COMPACT + gap;
    let chip_slot = if chip_allowed { CHIP_W + gap } else { 0.0 };
    let base = floor + chip_slot;
    let visible = if room >= base { ((room - base) / per).floor() as usize } else { 0 }.min(n_in);
    let folded = n_in - visible;
    let chip = folded > 0 && chip_allowed;
    let tabs_w = visible as f32 * per + if chip { CHIP_W + gap } else { 0.0 };
    let field = grid((room - tabs_w).clamp(floor, hi)).max(floor);
    Plan { fit: if folded > 0 { Fit::Folded } else { Fit::FieldShrunk }, tab: TAB_COMPACT, field, visible, chip, total: tabs_w + field, items: visible + 1 + usize::from(chip) }
}

/// The inactive tabs that go into the chip, ascending: the `visible` nearest the active tab stay, so those that go are the
/// furthest from it. Two tabs at the same distance - one each side of the active one - and the higher index goes first.
fn folded(tabs: usize, active: usize, visible: usize) -> Vec<usize> {
    let dist = |t: usize| if t > active { t - active } else { active - t };
    let mut by_distance: Vec<(usize, usize)> = (0..tabs).filter(|t| *t != active).map(|t| (dist(t), t)).collect();
    by_distance.sort_by_key(|(d, t)| Reverse((*d, *t)));
    // The worst-first list keeps its `visible` last entries, which are the nearest the active tab; the head is what goes.
    let keep = visible.min(by_distance.len());
    let mut gone: Vec<usize> = by_distance[..by_distance.len() - keep].iter().map(|(_, t)| *t).collect();
    gone.sort_unstable();
    gone
}

/// A part's box, in points: capsules and buttons differ only in y and h.
fn at(part: Part, x: f32, w: f32, capsule: bool, compact: bool) -> Placed {
    let (y, h) = if capsule { (CAPSULE_Y, CAPSULE_H) } else { (BTN_Y, BTN) };
    Placed { part, x, y, w, h, compact }
}

/// Nothing crosses the window's right edge and nothing sits on its neighbour. The list is in left to right order, so a part
/// that cannot start before the edge is put at the edge with no width. In every window wide enough for the rule this is a
/// no-op; it runs again in device px because scaling a sum is not scaling its parts and adding them back, and a float hair
/// of slack between two boxes is enough for a point to sit in both.
fn pack(parts: &mut [Placed], width: f32) {
    let mut lo = 0.0f32;
    for b in parts {
        b.x = b.x.max(lo).clamp(0.0, width);
        b.w = b.w.min(width - b.x).max(0.0);
        lo = b.x + b.w;
    }
}

impl BarLayout {
    /// The bar for this window, tab count and state. The parts come back in the bar's order: back, forward, the tabs in
    /// tab order with the field in the active tab's slot, the overflow chip when it stands, the `+`, the drag region, the
    /// star, the menu.
    ///
    /// **A window narrower than the bar's minimum.** The field never goes below [`FIELD_MIN`] and is never clipped or
    /// pushed out of view; the room is bought instead, in this order, each step exhausted before the next takes over:
    /// 1. the drag region - it is the flexible space, so this is no degradation at all;
    /// 2. the gaps between the controls, all of them together, down to nothing;
    /// 3. last of the spacing, the star/menu pair: their own gap, then the padding after the menu;
    /// 4. the widths of the controls right of the field, least useful first - the menu, the star, the `+`, then the
    ///    overflow chip - each given width 0, still in the list, still in order, taking no click. The chip is last of them
    ///    because it is what makes the folded tabs reachable: when it too is gone, [`BarLayout::overflow`] still names the
    ///    tabs that did not fit, and nothing in the bar shows them;
    /// 5. the field itself, below [`FIELD_MIN`], by only as much as the window leaves it: still whole, never clipped.
    ///
    /// Back and forward are never given up. The floor before step 5 is the row's start, two buttons and [`FIELD_MIN`]: 286
    /// points on Juno, 354 with the macOS inset. Below it the field is what shrinks, and it is the only thing that ever is.
    pub fn new(i: &BarInput) -> BarLayout {
        let width = if i.width.is_finite() { i.width.max(0.0) } else { 0.0 };
        let scale = if i.scale.is_finite() && i.scale > 0.0 { i.scale } else { 1.0 };
        let inset = if i.left_inset.is_finite() { i.left_inset.clamp(0.0, INSET_MAX) } else { 0.0 };
        let x0 = inset.max(PAD).min(width);
        let has_field = i.tabs > 0;
        let active = if has_field { i.active.min(i.tabs - 1) } else { 0 };
        let n_in = if has_field { i.tabs - 1 } else { 0 };

        // The spacings and the gives-up, solved until the run's content fits the room. The nominal values are the design's;
        // every step below is one of the five above, in order.
        let mut gap = GAP;
        let mut sm = GAP;
        let mut pad = PAD;
        let mut shed_menu = false;
        let mut shed_star = false;
        let mut shed_plus = false;
        let mut shed_chip = false;
        let mut squeeze = false;
        let mut f = Frame::of(width, x0, gap, sm, pad, shed_plus, shed_star, shed_menu);
        let mut p = fit_run(f.room(), gap, n_in, i.editing, !shed_chip, if squeeze { f.room() } else { FIELD_MIN });
        // At most one pass per step: three of spacing, four of widths, one of the squeeze.
        for _ in 0..12 {
            if !has_field || p.total <= f.room() {
                break;
            }
            let deficit = p.total - f.room();
            // A point off the gap buys back five (three before the run: back, forward, close; two after it: +, star) and one per gap inside the run.
            let buys = 5.0 + p.items.saturating_sub(1) as f32;
            if gap > 0.0 {
                gap = (gap - deficit / buys).max(0.0);
            } else if sm > 0.0 {
                sm = (sm - deficit).max(0.0);
            } else if pad > 0.0 {
                pad = (pad - deficit).max(0.0);
            } else if !squeeze {
                if !shed_menu {
                    shed_menu = true;
                } else if !shed_star {
                    shed_star = true;
                } else if !shed_plus {
                    shed_plus = true;
                } else {
                    // The chip is the last width, and with it goes the field's minimum: no room is left to buy anywhere
                    // else, and the field stays whole rather than clipped.
                    shed_chip = true;
                    squeeze = true;
                }
            } else {
                break;
            }
            f = Frame::of(width, x0, gap, sm, pad, shed_plus, shed_star, shed_menu);
            p = fit_run(f.room(), gap, n_in, i.editing, !shed_chip, if squeeze { f.room() } else { FIELD_MIN });
        }

        // Place, left to right, in points.
        let mut out: Vec<Placed> = Vec::new();
        let mut cur = x0;
        out.push(at(Part::Back, cur, BTN, false, false));
        cur += BTN + gap;
        out.push(at(Part::Forward, cur, BTN, false, false));
        cur += BTN + gap;
        // The close-tab button stands with the arrows, the shown tab's own controls.
        out.push(at(Part::CloseTab, cur, f.close_w, false, false));
        cur += f.close_w + gap;
        let gone = folded(i.tabs, active, p.visible);
        // The tabs before the field are the inactive ones left of the active tab that were not folded away.
        let before = (0..active).filter(|t| gone.binary_search(t).is_err()).count() as f32;
        let field_x_slot = if has_field { cur + before * (p.tab + gap) } else { 0.0 };
        if has_field {
            for t in 0..i.tabs {
                if t == active {
                    // The capsule tiles into its icon, its text and its reload, so no part is inside another and no point
                    // of it is dead beyond the 1-point corner of an icon against the capsule's rounded end.
                    let w = p.field;
                    if w >= 2.0 * BTN {
                        out.push(at(Part::FieldIcon, cur, BTN, false, false));
                        out.push(at(Part::Field, cur + BTN, w - 2.0 * BTN, true, false));
                        out.push(at(Part::FieldReload, cur + w - BTN, BTN, false, false));
                    } else {
                        out.push(at(Part::Field, cur, w, true, false));
                    }
                    cur += w + gap;
                } else if gone.binary_search(&t).is_err() {
                    out.push(at(Part::Tab(t), cur, p.tab, true, p.tab == TAB_COMPACT));
                    cur += p.tab + gap;
                }
            }
            if p.chip {
                out.push(at(Part::OverflowChip, cur, CHIP_W, true, false));
                cur += CHIP_W + gap;
            }
        }
        out.push(at(Part::NewTab, cur, f.plus_w, false, false));
        cur += f.plus_w + gap;
        let drag_w = (f.star_x - gap - cur).max(0.0);
        // The drag region is the band's whole height: a window drag starts anywhere in the bar's empty space.
        out.push(Placed { part: Part::DragRegion, x: cur, y: 0.0, w: drag_w, h: BAR_H, compact: false });
        out.push(at(Part::Star, f.star_x, f.star_w, false, false));
        out.push(at(Part::Menu, f.menu_x, f.menu_w, false, false));

        pack(&mut out, width);
        let field_x = field_x_slot.clamp(0.0, width);
        let field_w = if has_field { p.field.min(width - field_x).max(0.0) } else { 0.0 };

        for b in &mut out {
            b.x *= scale;
            b.y *= scale;
            b.w *= scale;
            b.h *= scale;
        }
        pack(&mut out, width * scale);
        let fx = field_x * scale;
        let fw = (field_w * scale).min((width * scale - fx).max(0.0));
        BarLayout {
            band_h: BAR_H * scale,
            parts: out,
            overflow: gone,
            field_x: fx,
            field_w: fw,
            capsule_y: CAPSULE_Y * scale,
            fit: if has_field { p.fit } else { Fit::Full },
            scale,
            width_px: width * scale,
            can_back: i.can_back,
            can_forward: i.can_forward,
        }
    }

    /// The part under (`x`, `y`) device px, or nothing: outside the band, in the padding, or on a part a narrow window
    /// squeezed to no width.
    pub fn part_at(&self, x: f32, y: f32) -> Option<Part> {
        self.parts.iter().find(|b| b.contains(x, y)).map(|b| b.part)
    }

    /// The box a part sits in.
    pub fn placed(&self, part: Part) -> Option<Placed> {
        self.parts.iter().copied().find(|b| b.part == part)
    }

    /// The field's capsule, which is not itself a part: the drawer paints it and hangs the suggestions sheet off it.
    pub fn field_capsule(&self) -> Option<Placed> {
        if self.field_w <= 0.0 {
            return None;
        }
        Some(Placed { part: Part::Field, x: self.field_x, y: self.capsule_y, w: self.field_w, h: CAPSULE_H * self.scale, compact: false })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn juno(width: f32, scale: f32, tabs: usize, active: usize, editing: bool) -> BarInput {
        BarInput { width, scale, left_inset: 0.0, tabs, active, editing, can_back: true, can_forward: true }
    }

    fn put(l: &BarLayout, part: Part) -> Placed {
        l.placed(part).unwrap_or_else(|| panic!("no {part:?} in the bar"))
    }

    /// The bar's order, with the three parts inside the field's capsule folded back into the one slot they share.
    fn spine(l: &BarLayout) -> Vec<Part> {
        l.parts.iter().map(|b| b.part).filter(|p| !matches!(p, Part::FieldIcon | Part::FieldReload)).collect()
    }

    /// Every invariant that has to hold whatever the window, the tab count or the state is.
    fn holds(l: &BarLayout, i: &BarInput, ctx: &str) {
        let s = if i.scale.is_finite() && i.scale > 0.0 { i.scale } else { 1.0 };
        let w = if i.width.is_finite() { i.width.max(0.0) } else { 0.0 };
        assert_eq!(l.band_h, BAR_H * s, "{ctx}: the band is 44 points, in every state");
        assert_eq!(l.width_px, w * s, "{ctx}");

        for (a, x) in l.parts.iter().enumerate() {
            for y in &l.parts[a + 1..] {
                assert!(!x.overlaps(y), "{ctx}: {x:?} overlaps {y:?}");
            }
        }
        for b in &l.parts {
            assert!(b.x >= 0.0 && b.right() <= l.width_px, "{ctx}: {b:?} is out of [0, {}]", l.width_px);
            assert!(b.y >= 0.0 && b.bottom() <= l.band_h, "{ctx}: {b:?} is out of the band");
        }
        for p in l.parts.windows(2) {
            assert!(p[1].x >= p[0].right(), "{ctx}: {:?} starts before {:?} ends", p[1], p[0]);
        }

        let sp = spine(l);
        assert_eq!(&sp[..3], [Part::Back, Part::Forward, Part::CloseTab], "{ctx}: the pair and the close button are first");
        assert_eq!(&sp[sp.len() - 3..], [Part::DragRegion, Part::Star, Part::Menu], "{ctx}: drag region, star, menu last");
        assert_eq!(sp[sp.len() - 4], Part::NewTab, "{ctx}: the + is the drag region's left neighbour");

        let run = &sp[3..sp.len() - 4];
        // The tabs, in tab order, with the field in the active tab's own slot: the indices they name ascend.
        let named: Vec<usize> = run
            .iter()
            .filter(|p| **p != Part::OverflowChip)
            .map(|p| match p {
                Part::Tab(t) => *t,
                Part::Field => i.active.min(i.tabs.saturating_sub(1)),
                other => panic!("{ctx}: {other:?} does not belong in the tab run"),
            })
            .collect();
        for w2 in named.windows(2) {
            assert!(w2[1] > w2[0], "{ctx}: the run is out of tab order: {named:?}");
        }
        let chips: Vec<Part> = run.iter().filter(|p| **p == Part::OverflowChip).copied().collect();
        assert!(chips.len() <= 1, "{ctx}: more than one overflow chip");
        // The chip stands exactly when there is something to fold, until its own width is one of the losses the narrow
        // window forces; from there the folded tabs have no chip, and the ladder says nothing else could have gone first.
        let shed = l.parts.iter().any(|b| b.w == 0.0);
        if l.overflow.is_empty() {
            assert!(chips.is_empty(), "{ctx}: a chip with nothing to fold");
        } else if !shed {
            assert_eq!(chips.len(), 1, "{ctx}: the chip stands exactly when there is something to fold");
        }
        if i.tabs == 0 {
            assert!(run.is_empty(), "{ctx}: no tabs, no run");
            assert!(l.overflow.is_empty() && l.field_w == 0.0, "{ctx}: no field either");
        } else {
            assert_eq!(named.len(), run.len() - chips.len(), "{ctx}: the field is missing from the run");
            // Every inactive tab is either placed or in the chip, and the chip's count is exactly the list it names.
            let placed = run.iter().filter(|p| matches!(p, Part::Tab(_))).count();
            assert_eq!(placed + l.overflow.len(), i.tabs - 1, "{ctx}: tabs lost between the run and the chip");
            assert_eq!(&l.overflow, &{
                let mut v = l.overflow.clone();
                v.sort_unstable();
                v
            }, "{ctx}: the folded indices are listed ascending");
            for t in l.overflow.windows(2) {
                assert!(t[1] > t[0], "{ctx}: repeated folded index");
            }
            // What is left is nearer the active tab than anything folded: the furthest go first.
            let dist = |t: usize| if t > i.active { t - i.active } else { i.active - t };
            for v in run.iter().filter_map(|p| if let Part::Tab(t) = p { Some(*t) } else { None }) {
                for g in &l.overflow {
                    assert!(dist(v) <= dist(*g), "{ctx}: tab {v} at distance {} stayed while {g} at {} folded", dist(v), dist(*g));
                }
            }
        }
        assert_eq!(*l, BarLayout::new(i), "{ctx}: the same input twice is the same bar");
    }

    /// The nominal bar: the design's spacing everywhere, every control alive, the field inside its band.
    fn nominal(l: &BarLayout, i: &BarInput, ctx: &str) {
        let s = i.scale;
        assert_eq!(put(l, Part::Back).x, i.left_inset.max(PAD) * s, "{ctx}: the first control is at the inset");
        assert_eq!(put(l, Part::Menu).right(), l.width_px - PAD * s, "{ctx}: the padding after the menu");
        for p in [Part::Back, Part::Forward, Part::NewTab, Part::Star, Part::Menu] {
            assert_eq!(put(l, p).w, BTN * s, "{ctx}: {p:?} was given up in a window that has room");
        }
        assert_eq!(put(l, Part::Forward).x - put(l, Part::Back).right(), GAP * s, "{ctx}: the first gap");
        assert_eq!(put(l, Part::Menu).x - put(l, Part::Star).right(), GAP * s, "{ctx}: the star/menu gap");
        let hi = if i.editing { FIELD_EDIT_MAX } else { FIELD_MAX };
        assert!(l.field_w >= FIELD_MIN * s, "{ctx}: field {} is under its minimum", l.field_w);
        assert!(l.field_w <= hi * s, "{ctx}: field {} is over its maximum", l.field_w);
        assert!(l.field_x + l.field_w <= l.width_px - PAD * s, "{ctx}: the field ends short of the window's own padding");
        assert!(l.field_x >= i.left_inset.max(PAD) * s, "{ctx}: a field sits right of the window buttons");
        if i.tabs == 0 {
            assert_eq!((l.field_x, l.field_w), (0.0, 0.0), "{ctx}: a bar with no tab has no field to hang a sheet on");
        }
        let star = put(l, Part::Star);
        assert!(l.field_x + l.field_w <= star.x, "{ctx}: the field reaches the star");
    }

    #[test]
    fn every_window_in_the_matrix_is_one_valid_bar() {
        for tabs in [1usize, 3, 12, 40] {
            for width in [700.0f32, 1100.0, 1920.0] {
                for scale in [1.0f32, 2.0] {
                    for active in [0usize, tabs / 2, tabs - 1] {
                        for editing in [false, true] {
                            for inset in [0.0f32, INSET_MACOS] {
                                let i = BarInput { width, scale, left_inset: inset, tabs, active, editing, can_back: true, can_forward: true };
                                let ctx = format!("n{tabs} w{width} s{scale} a{active} editing{editing} inset{inset}");
                                let l = BarLayout::new(&i);
                                holds(&l, &i, &ctx);
                                nominal(&l, &i, &ctx);
                                let chip = l.placed(Part::OverflowChip);
                                if let Some(c) = chip {
                                    assert_eq!(c.w, CHIP_W * scale, "{ctx}: the chip's width");
                                    assert_eq!(c.h, CAPSULE_H * scale, "{ctx}: the chip is a capsule");
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tab_count_no_bar_can_hold_is_still_one_bar() {
        // Whatever the window, the run holds only the tabs that fit and one chip naming the rest, so the bar stays a bar.
        // What a fold costs is the folded indices' vector and its sort - the tab count, once.
        let mut i = juno(1920.0, 1.0, 20_000, 10_000, false);
        for width in [4096.0f32, 1920.0, 700.0, 320.0, 0.0] {
            for inset in [0.0f32, INSET_MACOS] {
                i.width = width;
                i.left_inset = inset;
                let l = BarLayout::new(&i);
                let ctx = format!("20000 tabs at {width} inset {inset}");
                holds(&l, &i, &ctx);
                assert_eq!(l.fit, Fit::Folded, "{ctx}: nothing could ever hold twenty thousand tabs");
                assert!(l.overflow.len() > 19_000, "{ctx}");
                assert!(l.parts.len() < 200, "{ctx}: the bar stayed a bar: {} parts", l.parts.len());
            }
        }
        // A window wide enough for the whole list holds the whole list, and says so by placing every tab itself.
        let l = BarLayout::new(&juno(20_000_000.0, 1.0, 20_000, 10_000, false));
        assert_eq!(l.fit, Fit::Full);
        assert!(l.overflow.is_empty() && l.placed(Part::OverflowChip).is_none());
        // Nineteen thousand nine hundred and nine capsules, the field's capsule cut into three, and the seven fixed controls.
        assert_eq!(l.parts.len(), 20_000 + 9);
        assert_eq!(l.field_w, FIELD_PREF);
        assert_eq!(put(&l, Part::Menu).right(), 20_000_000.0 - PAD);
    }
}


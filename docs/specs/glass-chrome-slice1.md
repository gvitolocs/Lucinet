# Glass chrome, slice 1: the top bar

Status: slice 1 of the glass browser chrome (`docs/design/browser-glass.md`, approved Juno mockup).
Default per platform, in code (`chrome::default_mode`, `cfg!(target_os = "macos")`): **glass on the macOS desktop build, classic on
Juno and every other build** until the laptop measurement. `LUCINANET_CHROME=classic|glass` overrides on both; it is read once at
startup (`chrome::Settings::from_env`). If the owner's review of the PNGs says they do not hold up, `DEFAULT_MACOS` goes back to
`Mode::Classic` in this branch (one constant).

## What is in it

- `crates/lucinanet-ui/src/chrome.rs`: the switch (`Mode`, `parse_mode`), the strip inset (`parse_inset`), `Layout` (every
  rectangle of the bar, in dp, one struct for drawing and for hit testing) and the blur-fallback rule. Plain tested Rust.
  **Un-proved**: no Verus in this slice, so the proof workflow can decide whether `Layout` earns a rules crate.
- `crates/lucinanet-ui/src/glass.rs`: `GlassChrome` draws the tab strip and the toolbar with the lucina-glass kit (tab chips with
  initial or spinner and close cross, selected chip in the ACCENT ring, plus, back/forward/reload, address capsule with lock,
  host and path) onto a CPU canvas and hands the pixels to `Ui::pixels` over the band at the top.
- `crates/lucinanet-ui/src/browser.rs`: glass mode only changes where the bars are and what is painted on top. Keys, shortcuts, the
  address `TextEdit`, the omnibox and every `Cmd` sent are the classic code. The classic widgets are still called (with the
  layout's rectangles) so ids, focus order and keyboard activation are the same; the glass pixels are painted over them at the
  end of the pass, after the page blit.
- `crates/lucinanet-ui/src/shot.rs`: `LUCINANET_CHROME_SHOT=<png>` for `--render` writes the window with its bars (plain
  `--render` writes only the page).
- Pin: `lucina-app` and `lucina-glass` at LucinaOS main `55a684805d40` (commit `6b9f9bc`; the widgets branch `glass-browser-widgets`
  at `bad51316ae6f` merged, so the re-pin the project lead owed is done). **Dev-only**: an unreleased pin, it must become a release
  before this ships. Compiling and testing against it showed no API drift from what this slice was written to.
- The `lib.rs` `browser::to_url` call (E0603 since `to_url` moved to `address.rs`) is fixed: `address::to_url`.

## Decisions

- **Layout numbers** come from the mockup renderer (`docs/design/browser-glass/render/src/chrome.rs`): strip at (12, 10) dp, 36 dp
  controls, 44 dp strip, 48 dp toolbar, page starts 10 dp under the toolbar (120 dp).
- **Tab widths**: the kit's `TabChip::width` (proved), at most 210 dp. The minimum is Firefox's `browser.tabs.tabMinWidth`, 76
  (browser/app/profile/firefox.js on gecko-dev master, read 2026-11-11). Chromium's constants could not be read from source in this
  session, so none are cited. When the tabs do not fit at 76 dp the window of visible tabs holds the shown one and the others
  scroll out (no overflow control yet). Firefox also hides the close button on inactive tabs under `tabClipWidth` (140); the kit's
  chip always draws it, so that rule is not applied.
- **Narrow windows**: the toolbar sheds forward when the address field would be under 120 dp (back and reload stay). Below about
  220 dp wide nothing more is shed (still no overlap, tested).
- **Hit testing**: the kit's `tap` over each drawn box with no growth: on a desktop pointer the hit area is the drawn area. The kit's
  44 dp minimum would make the 36 dp buttons 2 dp apart overlap; 44 dp is for Diana's touch layout.
- **Left inset**: `Layout::new(.., left_inset, ..)`, `LUCINANET_CHROME_LEFT_INSET` (dp, default 0, capped at 400 and at half the
  strip) shifts the chips and the + button right; the capsule keeps its width so macOS window buttons sit over its left end.
  `Browser::set_left_inset` is the hook for a host (not called by any host yet).
- **Address field**: the existing `TextEdit` still takes keys and clicks (its click area is `Layout::text`). Glass draws its text,
  selection and caret from `TextEdit`'s text, cursor and anchor (Lato, scrolled by the kit's `scroll_for_caret`, caret blink by
  the kit's `caret_visible`). Known gap: a click's caret position is computed by the toolkit in DejaVu metrics, so it can differ
  by a few pixels from the Lato text drawn.
- **No inert controls**: every drawn control acts (test `every_control_the_glass_bar_draws_does_something`; `Part` has no member
  without an action). Left out until something stands behind them:
  the downloads button (the downloads strip shows itself while a download runs and for 10 s after; there is no view to open) and the
  menu (the browser has none). Back, forward, reload, the zoom reset button (only while zoomed), the star at the address field's
  right end (wired by `wire-bookmarks`), tabs, close, + and the address field all act.
- **macOS window buttons**: the strip's left inset (`LUCINANET_CHROME_LEFT_INSET`, dp; 76 fits the three traffic lights) leaves the
  left end of the strip capsule free: nothing is drawn in it, the glass shows through. A macOS host with a full-size content view
  (transparent title bar) puts the real buttons there, over the capsule; `Browser::set_left_inset(76.0)` is the hook for that host.
  The default inset is 0 because the current desktop host (a normal title bar, buttons outside the content) needs none.
- **Suggestions dropdown** is still the classic list; in glass mode it takes the bar's tint and ink (`glass::dropdown_colours`).
  Next slice: Popover and ListRow, then dialogs, the downloads strip and settings.
- **Real data only**: tab titles, hosts, loading, back/forward, zoom and notes come from the browser's own state; no sample text.

## Backdrop

The page sits below the bars (as today), so nothing is under the glass. The backdrop is the page frame's top rows, mirrored about
the seam (the first page row next to the bar's bottom edge) and stretched over the band, taken at half resolution, blurred
(3 box passes), and kept until a hash of the samples changes. **Known limit**: true page-under-bars needs engine support (render
full height with a top inset); follow-up. The glass tint and ink come from the kit's adaptive function (`Adaptive`, region luma of
the backdrop, one per capsule, flip animated over 0.22 s).

- Recompute only on change: `Backdrop::sample` hashes the half-resolution samples (no allocation kept, no blur); `refresh` blurs
  only if the hash changed. The chrome canvas is drawn again only if what it shows changed (tabs, address, caret phase, state,
  backdrop generation, flip in progress). Counter tests: 50 identical frames give one recompute and one blur.
- Budget: `chrome::BLUR_BUDGET_MS` = 12 ms (one 60 Hz frame is 16.7 ms and the page needs room), a starting value, **unmeasured on
  Juno**. A blur over budget is logged, the bars are drawn as solid tinted capsules (kit `Paint` with no backdrop, luma still read
  from the samples), later blurs are skipped, and one in `REPROBE_EVERY` (8) page changes tries again.
- Writes: none off the engine thread beyond the test PNG of `shot.rs` (on the render thread).

## Page rectangle and engine size in both modes

`Browser::view` cuts the bars off the top of `ui.area()` first: classic cuts 34 and 48 reference pixels, glass cuts one band of
`glass::band_px(layout, k).1` pixels (the layout's `page_top` dp at the toolkit's `k`, rounded up to an even number because the
kit reads a half-size backdrop only over an even canvas). `self.page_rect = ui.area()` is taken after that in both modes, and
everything that touches the page reads `page_rect` and `scale`: the engine is started once with
`Starting { width: page_rect.w, height: page_rect.h, scale: k }`; `page_input`, `inside()` (pointer to page pixels, relative to the
page rectangle's corner) and the wheel use the same rectangle. So the engine's viewport is always the visible page and page
clicks are not shifted by the taller glass bar. The window did not resize when this was written (the desktop host was
fixed-size, `LUCINANET_SIZE`); LN-C021 made it resizable and took the slice's "not in this slice": `view` works the page's
rectangle out again on the window's new frame - at the `k` the window opened with, which the toolkit keeps - and tells the
engine through `Cmd::Resize`, so the engine's viewport is the visible page whatever the window's size. Test:
`page_clicks_are_not_shifted_in_either_chrome_and_the_engine_has_the_page_rectangle`, and, for the resize,
`a_resized_window_is_the_window_that_opened_at_the_new_size`.

## Which path draws the glass band on the desktop window

`desktop.rs` runs `Core::paint()` and copies `core.frame.px` into the softbuffer buffer. The glass band is painted into that
frame by `Ui::pixels` in `Browser::view`, so the desktop window shows it with no change to `desktop.rs`; that window is what the
owner looks at on the Mac. No `lucina-app` change was needed.

## Measured

See the commit messages and the final report for the test counts, the `cargo check` exit codes and the draw times
(`first draw`, `unchanged frame`) from the render shots in `~/scratch/lucinanet/glass-chrome/shots/`.

## Unknowns

- Draw times on Juno's CPU and on the Mac M4; the 12 ms budget is a guess until measured there.
- `lucina-glass` on `aarch64-apple-darwin` (not installed on the build host, unverified).
- Whether the toolkit's dirty tracking resends the whole band for a caret blink.
- Non-Latin page titles: the kit's text is Lato, with no CJK or Arabic fallback.
- Hover and pressed states of the glass controls are not drawn (the toolkit's hover would need a redraw per move).
- Overflowed tabs have no scroll control; a count or chevron is the next step.

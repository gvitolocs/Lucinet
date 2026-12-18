# LucinaNet on iPhone: the glass design

The desktop's glass look (`docs/design/browser-glass.md`, tokens from the `lucina-glass` kit) on iPhone conventions.
Swift draws it; every decision (what an address opens, what is recorded, the Incognito switch, the VPN state) is still
Rust's, behind `RustBridge`.

## Tokens (from `lucina-glass/src/tokens.rs`)

| Token | Value | Used for |
| --- | --- | --- |
| `ACCENT` | `#7F8FE0` | the active tab ring, the selected segment, the progress line, links in sheets. Nothing else is tinted. |
| `CARBON` / `PAPER` | `#1C1C1E` / `#F2F2F7` | the tint of the glass in dark / light, and the ground of the start page and tab grid. |
| Glass | material + `CARBON` at 42 % (dark), `PAPER` at 55 % (light), 0.75 pt rim | every bar, pill and card over the page. |
| Thick glass | the same at 62 % / 78 % | sheets, suggestions: anything that carries text. |
| Radii | pill, 28 (sheets), 18 (cards), 12 (thumbnails) | the kit's `radius::LG`, `MD`, `SM`. |
| Night sky | black to deep indigo with stars | start page and tab grid in dark mode; light mode is a quiet paper gradient. |

## Screens

- **Browse**: the page runs edge to edge under one floating glass bar at the bottom, within thumb reach: back, the
  address pill (lock, host, reload or stop, a thin accent progress line), the tab count and the menu in a single row.
  While the page scrolls down the interface hides as one: the bar goes and the blur under the status bar goes with it,
  so the page runs edge to edge and the notch area is clear. Scrolling up, the end or top of the page, a finished
  load, or a tap at the top or bottom edge brings both back together (one state, one animation). Insets are the
  system's safe area, and the page inset never changes. While the blur is gone the clock and battery take their
  light or dark style from the page's own top edge (the root hosting controller's status bar style).
- **Address**: tapping the pill opens it for editing with the address selected. Back, tabs and menu give way to
  Cancel, and suggestions (the same history rows, filtered) grow upward from the pill. Enter still asks Rust what to open.
- **Tabs**: a grid of page cards (a snapshot, the site mark, the title, a close button); the active card is ringed in
  the accent. Segments Tabs / Private; its own dock has Close all, New tab, Done. Private tabs share one non-persistent
  data store that is dropped with the last private tab, and Rust's Incognito switch follows the active tab.
- **Start page**: the night sky, the wordmark, one glass search button, recent sites from the history. In a
  private tab it says what Incognito keeps (nothing) instead of listing recents.
- **Menu**: a bottom sheet of icon-over-label actions (History, Share, Find in page, New tab, Private tab, Forward,
  Copy link, Reload), and Close all tabs. History is its own sheet with Clear.

## iPhone conventions

Dark and light follow the system. Text uses Dynamic Type styles and bar heights scale with it. Safe areas are left to
the system (Dynamic Island, home indicator), and the page is inset by the measured bar height so nothing is hidden.
Every icon button has an accessibility label and a 44 pt hit area. Pop-ups (`target=_blank`) open as tabs;
JavaScript alert, confirm and prompt dialogs are shown natively.

## Name, app icon and site icons

- The browser's visible name is **Lucinet** (home-screen label, start page, menu, notices). The bundle id, the target
  and scheme names, folders and crates keep their old names until a migration plan exists.
- The app icon is the approved mark (`assets/logo`) on a full-bleed square, in the mark's colours, with dark and tinted
  variants for iOS 18+ (`IconSources/`, `Sources/Assets.xcassets`).
- Wherever a site is listed (the address pill, start-page tiles, tab cards, history rows, the menu header) it is drawn
  with its own icon, the largest the page's link tags name (apple-touch-icon, then icon), or `/favicon.ico` on the same
  origin when it names none; web-manifest icons are not read, because that would be a request the page has not
  already made. Icons are cached per origin in `profile/icons` (300 entries, 12 MB, 14 days). A private tab downloads
  for itself and never writes the cache. With no icon the site is a letter tile in the theme's colours.

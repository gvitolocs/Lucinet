//! From a key press to what the window does about it: `lucinanet-shortcuts` names the command, [`plan`] turns the
//! command into one of the few things the window can do today (docs/specs/wiring-shortcuts-zoom.md). Pure, so the
//! mapping is tested without a window or an engine.

use lucina_app::keys::Press;
use lucinanet_shortcuts::{Command, Context, Mods, Profile};

use crate::ZoomStep;
use crate::TabInfo;

/// Whose Firefox table `macos` says this is: the macOS chords on a Mac, where the command key is Cmd and Cmd+9
/// means the last tab, the Linux ones everywhere else, where Alt does both. `macos` is passed in rather than read
/// here, as everywhere the platform matters (`desktop::mods_for`, `desktop::left_inset_for`, `browser::to_key_for`),
/// so both arms are the same test on one host.
///
/// Nothing calls this with `true` yet, on purpose. A Mac build cannot read the macOS table until the window stops
/// handing a Cmd press over as `ctrl` ([`PROFILE`] and `lucinanet-shortcuts/PORTING.md` hold the reason), and the
/// flip belongs in this one line once it does.
pub const fn profile_for(macos: bool) -> Profile {
    if macos {
        Profile::FirefoxMac
    } else {
        Profile::Firefox
    }
}

/// Whose defaults the keys follow. Firefox: its zoom table (20..500 %) is the one `lucinanet-zoom` is read against
/// in the batch notes, and its Linux key table is a superset of what the strip already did (Ctrl+T/W/Tab).
///
/// The Linux table, on every host (and the lead's call on it): `desktop::mods_for` folds a Mac's Cmd
/// into `ctrl` (which is what carries ⌘V to the page as Ctrl+V, and what `browser::to_key_for` undoes
/// for the page alone), so `Profile::FirefoxMac`'s `meta` rows could not be reached from a real window, while the
/// Ctrl rows this constant answers today with a folded Cmd would be gone. `profile_for` is the selector waiting
/// for that fold to lift, which is a separate change to `desktop.rs`, `browser.rs` and `beyond_the_table` below.
pub const PROFILE: Profile = Profile::Firefox;

/// What the window does for a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Select the address and give it the keys.
    FocusAddress,
    NewTab,
    CloseTab(u32),
    SelectTab(u32),
    Back,
    Forward,
    Reload,
    Zoom(ZoomStep),
    /// Bookmark the shown page, or remove its bookmarks (Ctrl+D, and the star).
    ToggleBookmark,
    /// The find bar goes up (Ctrl+F).
    FindOpen,
    /// The next match of what the find bar holds.
    FindNext,
    /// The match before the current one.
    FindPrev,
    /// The find bar goes down: Esc was the bar's own key, not the load's or the page's.
    FindClose,
    /// The downloads panel goes up over the page, or down if it was already up (Ctrl+Shift+Y). What it shows is
    /// what the chrome already holds, so nothing is asked of the engine.
    ShowDownloads,
    /// The downloads panel goes down: Esc was the panel's own key, not the load's or the page's. The history panel
    /// goes down the same way (one of the two is up at a time), so the one Esc closes whichever is.
    CloseDownloads,
    /// The history panel goes up over the page, or down if it was already up (Ctrl+H). The list is the engine's: the
    /// window asks for it when the panel goes up.
    ShowHistory,
    /// The bookmarks panel goes up over the page, or down if it was already up (Ctrl+Shift+O, Ctrl+B). The list is the
    /// engine's: the window asks for it when the panel goes up.
    ShowBookmarks,
    /// The VPN panel goes up over the page, or down if it was already up. No chord names it: the exits are the
    /// tailnet's and the machine's, so the pill is the press that puts the list up and [`crate::Cmd::ListVpnPeers`]
    /// is the ask. Esc closes it with the rest ([`Action::CloseDownloads`]).
    ShowVpnPeers,
    /// The Adblock popup goes up under the bar's shield, or down if it was already up. What it says is state
    /// the engine reports ([`crate::News::AdblockState`]), so opening it asks for that read; the two pills inside it are
    /// the only thing that changes anything. No chord names it, as with the VPN exits: the button is the press.
    ShowAdblock,
    /// The Adblock popup itself (per-site pause, the count), now that the shield's press is the switch.
    ShowAdblockPanel,
    /// The Lucina Chat popup goes up beside the incognito hat, or down if it was already up. The history it
    /// shows is the window's own, so nothing is asked of the engine to open it - only a question sends
    /// [`crate::Cmd::ChatPrompt`]. No chord: the bubble is the press.
    ShowChat,
    /// Incognito mode goes on, or back off (Cmd+Shift+N / Ctrl+Shift+N, and the bar's pill). The window is the state's
    /// owner: it shows the badge, tells the engine with [`crate::Cmd::SetIncognito`], and starts the engine that way.
    ToggleIncognito,
    /// The settings page: the bar's ⋮ button and the `,` chord ([`settings_chord`]). The window does not hold the
    /// page - it asks the engine to load `about:settings`, the same way a link to a page does.
    OpenSettings,
    /// End the browser. Not a way out of its own: the desktop host already exits on this flag for a window close.
    Quit,
    /// The browser owns the shortcut but has no feature behind it yet: the press is taken and nothing happens.
    Unwired,
    /// Not the browser's now: the press goes on to the page. Only Esc while a load runs and no overlay of the
    /// window's own is up, until a stop exists.
    PassToPage,
}

/// The command a press is, with the context the window is in: a load in flight, the find bar up or down, a text
/// field holding the keys, the downloads panel up or down. `None` means the press is not a shortcut.
pub fn command(press: Press, loading: bool, find_bar_open: bool, text_field_focused: bool, downloads_open: bool) -> Option<Command> {
    let mods = Mods {
        ctrl: press.mods.ctrl,
        shift: press.mods.shift,
        alt: press.mods.alt,
        meta: press.mods.meta,
    };
    let found = lucinanet_shortcuts::lookup(PROFILE, press.code, mods, context(loading, find_bar_open, text_field_focused));
    // Esc with the panel up is the browser's own even with no load in flight, which the table cannot say: it names
    // the key `Stop` and enables it only while a load runs, and a panel opened on demand has nothing to stop.
    // Chromium's `IDC_CLOSE_FIND_OR_STOP` is the precedent for the shape of it - the command is enabled by
    // `CanCloseFind(...) || stop enabled`, so an open overlay makes the key the browser's on its own. The command
    // is the same one the bar's state is read against; `plan` decides between the two overlays.
    if found.is_none() && downloads_open && press.code == lucinanet_shortcuts::code::ESC && mods == Mods::default() {
        return Some(Command::Stop);
    }
    found.or_else(|| beyond_the_table(press, mods, cfg!(target_os = "macos")))
}

/// The chords this window answers that the Firefox table does not name, tried only when the table said nothing. Each is
/// a key the *other* browser binds, which is the key people look for; the table's own rows still win, so nothing here
/// shadows a binding Firefox really has.
///
/// `macos` is injected rather than read here, as everywhere the Cmd fold matters (`browser::to_key_for`, `desktop.rs`):
/// a Cmd reaches the toolkit as `ctrl` only on a Mac, and the same code on Linux must keep Ctrl+Y the page's own redo.
fn beyond_the_table(press: Press, mods: Mods, macos: bool) -> Option<Command> {
    // Ctrl+Shift+N, and Cmd+Shift+N where Cmd arrives folded: Chromium's incognito. Firefox's own Ctrl+Shift+P is in
    // the table, and `plan` turns both chords into the same action.
    if press.code == lucinanet_shortcuts::code::N && mods.ctrl && mods.shift && !mods.alt && !mods.meta {
        return Some(Command::NewPrivateWindow);
    }
    // Cmd+Y on a Mac, Chromium's history key. Ctrl+Shift+Y stays the downloads panel, as the table says, and plain
    // Ctrl+Y on Linux stays the page's own redo.
    if macos && press.code == lucinanet_shortcuts::code::Y && mods.ctrl && !mods.shift && !mods.alt && !mods.meta {
        return Some(Command::ShowHistory);
    }
    None
}

/// Whether the press is the settings chord: `,` held with the command key. It cannot be a [`Command`] to look up,
/// because `lucinanet-shortcuts` has no settings command to name, and the Linux table this build reads
/// ([`PROFILE`]) has no comma row either. It is the key people look for on both hosts, which is why the window
/// takes it rather than leaving it to the page.
///
/// The same bits are both keys, for the reason `beyond_the_table` gives: a Mac's Cmd arrives as `ctrl`
/// (`desktop::mods_for`) and every other host's Ctrl arrives as `ctrl`, so no `macos` argument could tell
/// the two apart. Super is the desktop's and stays out, and Shift and Alt make different keys.
///
/// The caller asks only after [`command`] refused the press, which matters for the day [`profile_for`] selects the
/// macOS table for a real Mac: that table binds `key_stop_mac` to the comma with accel, and the row must win
/// before this chord does.
pub fn settings_chord(press: Press) -> bool {
    press.code == lucinanet_shortcuts::code::COMMA
        && press.mods.ctrl
        && !press.mods.shift
        && !press.mods.alt
        && !press.mods.meta
}

/// What the window is doing, as the matcher sees it. The find bar's state changes no answer of the table - it has
/// no find-bar rows in either profile, and `lucinanet-shortcuts` tests that - but [`plan`] reads the same state to
/// give Esc to the bar rather than to the load, so the window hands its real state over rather than a pinned false.
pub fn context(loading: bool, find_bar_open: bool, text_field_focused: bool) -> Context {
    Context { loading, find_bar_open, text_field_focused }
}

/// What the window does for `command`: the find bar and the downloads panel up or down, `tabs` in strip order, the
/// shown tab's id, and whether it can go back and forward (the buttons are greyed out the same way).
///
/// Every command the table can name appears here, so adding a feature means changing one arm. The ones with no
/// feature behind them today are [`UNWIRED`].
pub fn plan(command: Command, find_bar_open: bool, downloads_open: bool, tabs: &[TabInfo], active: u32, back: bool, forward: bool) -> Action {
    match command {
        Command::NewTab => Action::NewTab,
        Command::CloseTab => Action::CloseTab(active),
        Command::NextTab | Command::PreviousTab => {
            let step = if command == Command::NextTab { 1 } else { -1 };
            match neighbour(tabs, active, step) {
                Some(id) => Action::SelectTab(id),
                None => Action::Unwired,
            }
        },
        Command::SelectTab(n) => match tabs.get(usize::from(n).wrapping_sub(1)) {
            Some(tab) => Action::SelectTab(tab.id),
            // Fewer tabs than the number: nothing to select, as in both browsers.
            None => Action::Unwired,
        },
        Command::SelectLastTab => match tabs.last() {
            Some(tab) => Action::SelectTab(tab.id),
            None => Action::Unwired,
        },
        // Chromium's Ctrl+K and Firefox's Ctrl+J/K go to a search field; here the address bar searches, so it is
        // the same place (PORTING.md of the wiring, adapt).
        Command::FocusAddressBar | Command::FocusSearch => Action::FocusAddress,
        Command::Back if back => Action::Back,
        Command::Forward if forward => Action::Forward,
        Command::Back | Command::Forward => Action::Unwired,
        // The engine reloads from the cache rules it has; there is no bypass switch to flip yet.
        Command::Reload | Command::ReloadBypassCache => Action::Reload,
        Command::ZoomIn => Action::Zoom(ZoomStep::In),
        Command::ZoomOut => Action::Zoom(ZoomStep::Out),
        Command::ZoomReset => Action::Zoom(ZoomStep::Reset),
        // Both browsers add a new page and, on a bookmarked one, offer its removal; here the key is a toggle like the star.
        Command::BookmarkPage => Action::ToggleBookmark,
        // Ctrl+F opens the find bar, the other two move through its matches. The bar and the matches are the next
        // change; the keys stop being the unwired bucket here.
        Command::Find => Action::FindOpen,
        Command::FindNext => Action::FindNext,
        Command::FindPrevious => Action::FindPrev,
        // The downloads panel: the key puts the chrome's own rows up over the page and, once up, the same key is
        // the way out. It asks the engine for nothing, so no state but the window's own decides it.
        Command::ShowDownloads => Action::ShowDownloads,
        // The history panel is the same kind of view, with a list the engine reads from its store when it goes up.
        Command::ShowHistory => Action::ShowHistory,
        // And the bookmarks panel: the same view over the bookmarks the engine lists from its local store.
        Command::ShowBookmarks => Action::ShowBookmarks,
        // Neither browser opens a second window here - one window, and its chrome says what it is - so the private
        // window's key is the mode of the window there is. `browser.rs` is where that is decided.
        Command::NewPrivateWindow => Action::ToggleIncognito,
        // The browser's own end. Closing the window is not this: one window, and its close is the same exit already.
        Command::Quit => Action::Quit,
        // Esc with the bar up is the bar's close before it is anything else: Chromium's `IDC_CLOSE_FIND_OR_STOP`
        // runs its `CanCloseFind` branch ahead of the stop, and Firefox's findbar handles the key in its widget
        // rather than in a `<key>`. The table cannot say it, having no find-bar row, so the state says it here.
        Command::Stop if find_bar_open => Action::FindClose,
        // Then the panel's, in the order Chromium's `ExecuteCloseFindOrStop` tries the two: `CanCloseFind` ahead of
        // `CanCloseDownloads`. Both states are the window's, neither table having a row for either overlay.
        Command::Stop if downloads_open => Action::CloseDownloads,
        // Esc stops a load in both browsers; the engine has no stop, so the page keeps the key.
        Command::Stop => Action::PassToPage,
        _ => Action::Unwired,
    }
}

/// The commands that are matched and taken but do nothing yet, for the document and its test.
pub const UNWIRED: &[Command] = &[
    Command::ReopenClosedTab,
    Command::NewWindow,
    Command::CloseWindow,
    Command::ClearBrowsingData,
    Command::Home,
    Command::Fullscreen,
    Command::Print,
    Command::SavePage,
    Command::ViewSource,
    Command::DevTools,
];

fn neighbour(tabs: &[TabInfo], active: u32, step: i32) -> Option<u32> {
    let at = tabs.iter().position(|t| t.id == active)? as i32;
    let n = tabs.len() as i32;
    Some(tabs[(at + step).rem_euclid(n) as usize].id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lucina_app::keys::Mods as KeyMods;
    use lucinanet_shortcuts::code;

    fn tabs(n: u32) -> Vec<TabInfo> {
        (1..=n)
            .map(|id| TabInfo { id, title: String::new(), url: String::new(), loading: false, registrable_domain: None })
            .collect()
    }

    fn press(code: u16, ctrl: bool, shift: bool, alt: bool) -> Press {
        Press { code, mods: KeyMods { ctrl, shift, alt, ..KeyMods::default() } }
    }

    #[test]
    fn presses_become_commands_through_the_table() {
        let c = |code, ctrl, shift, alt| command(press(code, ctrl, shift, alt), false, false, false, false);
        assert_eq!(c(code::T, true, false, false), Some(Command::NewTab));
        assert_eq!(c(code::T, true, true, false), Some(Command::ReopenClosedTab));
        assert_eq!(c(code::L, true, false, false), Some(Command::FocusAddressBar));
        assert_eq!(c(code::D, false, false, true), Some(Command::FocusAddressBar));
        assert_eq!(c(code::EQUAL, true, false, false), Some(Command::ZoomIn));
        assert_eq!(c(code::KP_MINUS, true, false, false), Some(Command::ZoomOut));
        assert_eq!(c(code::N0, true, false, false), Some(Command::ZoomReset));
        assert_eq!(c(code::LEFT, false, false, true), Some(Command::Back));
        // A bare letter, Ctrl+C and Ctrl+Alt+T are the page's or the field's.
        assert_eq!(c(code::T, false, false, false), None);
        assert_eq!(c(code::C, true, false, false), None);
        assert_eq!(c(code::T, true, false, true), None);
        // Super is the desktop's.
        let mut meta = press(code::T, true, false, false);
        meta.mods.meta = true;
        assert_eq!(command(meta, false, false, false, false), None);
        // Esc is the browser's only while a load runs (the downloads panel, tested below, is the other thing that
        // makes it the browser's with no load in flight).
        assert_eq!(command(press(code::ESC, false, false, false), false, false, false, false), None);
        assert_eq!(command(press(code::ESC, false, false, false), true, false, false, false), Some(Command::Stop));
    }

    /// Every command the firefox table can produce has a place: wired, or on the unwired list, and the two lists
    /// do not overlap. A command added to the crate later fails here until someone decides what it does. The find
    /// bar's and the panel's two states are both read, so a command that only does something with one of them up is
    /// not silently counted as doing nothing.
    #[test]
    fn every_command_in_the_table_is_wired_or_listed_unwired() {
        let t = tabs(2);
        for (find_bar_open, downloads_open) in [(false, false), (false, true), (true, false), (true, true)] {
            for binding in lucinanet_shortcuts::bindings(PROFILE) {
                let action = plan(binding.command, find_bar_open, downloads_open, &t, 1, true, true);
                let listed = UNWIRED.contains(&binding.command);
                match action {
                    Action::Unwired => {
                        // Unwired by state (no such tab, nothing to go back to) or by list; never silently by accident.
                        let by_state = matches!(
                            binding.command,
                            Command::SelectTab(_) | Command::SelectLastTab | Command::NextTab | Command::PreviousTab
                        );
                        assert!(listed || by_state, "{:?} does nothing and is not listed", binding.command);
                    },
                    _ => assert!(!listed, "{:?} is wired and listed unwired", binding.command),
                }
            }
        }
    }
}

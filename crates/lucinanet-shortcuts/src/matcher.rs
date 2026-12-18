/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// The match from a key press to a command, and the two reads a menu needs. Matching is one equality over
// (physical key, modifiers) in the profile's table: the exactness is what Firefox's `KeyEventHandler` and
// Chromium's `Accelerator::Matches` both do, and it is what keeps Ctrl+T from firing when the person means
// Ctrl+Alt+T.

use crate::bindings;
use crate::code::name;
use crate::{Binding, Command, Context, Mods, Profile};

/// The command for a key press, or None, which means the press goes on to the page.
///
/// The modifiers must match exactly: Ctrl+T is not Ctrl+Shift+T and not Ctrl+Alt+T. `meta` is part of a match
/// only in a profile where it is the command key ([`Profile::meta_is_command`]): the Linux desktop owns the
/// Super key and neither Linux table names it, while the macOS table's Cmd chords are `meta` rows.
///
/// Of `Context` only `loading` changes the answer, for Esc: it stops a load and is the page's key otherwise.
/// `find_bar_open` belongs to the find bar - neither table has a find-bar Esc entry, so the wiring hands the key
/// to the bar before asking (Chromium's `IDC_CLOSE_FIND_OR_STOP` does the same thing in one command) - and
/// `text_field_focused` filters nothing in either source - see PORTING.md.
pub fn lookup(profile: Profile, code: u16, mods: Mods, cx: Context) -> Option<Command> {
    if mods.meta && !profile.meta_is_command() {
        return None;
    }

    let binding = bindings(profile).iter().find(|b| b.code == code && b.mods == mods)?;

    // Firefox's `Browser:Stop` and Chromium's `IDC_CLOSE_FIND_OR_STOP` are enabled only while a load is in
    // flight, so an idle page keeps its Esc (dialogs, fullscreen, the page's own handlers).
    if binding.command == Command::Stop && !cx.loading {
        return None;
    }

    Some(binding.command)
}

/// The shortcut text to show in a menu for `binding`: "Ctrl+Shift+T", "Alt+Left", "F5", "Ctrl+KP +".
///
/// Modifiers come in the order Ctrl, Shift, Alt, as Firefox's `ShortcutUtils::getModifierString` and Chromium's
/// `Accelerator::GetShortcutText` list them on Linux. Meta is not written out: no Linux table entry holds one,
/// and a menu would be advertising a chord [`lookup`] never answers to in those profiles. The command key of the
/// macOS table is [`label_mac`]'s business.
pub fn label(binding: &Binding) -> String {
    let mut text = String::new();
    if binding.mods.ctrl {
        text.push_str("Ctrl+");
    }
    if binding.mods.shift {
        text.push_str("Shift+");
    }
    if binding.mods.alt {
        text.push_str("Alt+");
    }
    text.push_str(name(binding.code));
    text
}

/// The shortcut text a macOS menu shows for `binding`: "⌘T", "⇧⌘T", "⌃⌘F", "⌘←", "⌥⌘I".
///
/// Every part of it is Firefox's own macOS rendering. The four glyphs and the empty separator come from
/// `toolkit/locales/en-US/chrome/global-platform/mac/platformKeys.properties` @33abb90 (VK_CONTROL ⌃, VK_ALT ⌥,
/// VK_SHIFT ⇧, VK_COMMAND_OR_WIN ⌘, `MODIFIER_SEPARATOR=`), so the modifiers run together with no "+" between
/// them. The order is `ShortcutUtils.getModifierString`, which builds shift, alt, ctrl, reverses that list when
/// the OS is Darwin (its own comment is "macOS menus list modifiers as Control, Option, Shift, Command") and
/// appends the command key last. The two arrows are the glyphs `getKeyString` returns on macOS; every other key
/// keeps the name [`label`] uses, from the same `keys.properties` bundle Firefox reads.
pub fn label_mac(binding: &Binding) -> String {
    let mut text = String::new();
    if binding.mods.ctrl {
        text.push('\u{2303}');
    }
    if binding.mods.alt {
        text.push('\u{2325}');
    }
    if binding.mods.shift {
        text.push('\u{21e7}');
    }
    if binding.mods.meta {
        text.push('\u{2318}');
    }
    text.push_str(match binding.code {
        crate::code::LEFT => "\u{2190}",
        crate::code::RIGHT => "\u{2192}",
        other => name(other),
    });
    text
}

/// The first binding listed for `command`, which is the one its menu shows; None if the profile has none.
pub fn binding_for(profile: Profile, command: Command) -> Option<&'static Binding> {
    bindings(profile).iter().find(|b| b.command == command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code;

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, meta: false };
    const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, meta: false };
    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, meta: false };
    const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false, meta: false };
    const CTRL_ALT: Mods = Mods { ctrl: true, shift: false, alt: true, meta: false };
    const CTRL_META: Mods = Mods { ctrl: true, shift: false, alt: false, meta: true };
    const ALT: Mods = Mods { ctrl: false, shift: false, alt: true, meta: false };
    const META: Mods = Mods { ctrl: false, shift: false, alt: false, meta: true };
    const SHIFT_ALT: Mods = Mods { ctrl: false, shift: true, alt: true, meta: false };

    // The macOS profile's command-key sets: `mods.meta` is Cmd there, which is what Firefox's `accel` means
    // on that platform (`ShortcutUtils.sys.mjs` sets the clover leaf for `accel` when the OS is Darwin).
    const META_SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, meta: true };
    const META_ALT: Mods = Mods { ctrl: false, shift: false, alt: true, meta: true };

    const PROFILES: [Profile; 2] = [Profile::Firefox, Profile::Chromium];
    const MAC: Profile = Profile::FirefoxMac;

    /// The digit row and its keypad twins, in the order 1..=9.
    const DIGITS: [u16; 9] = [code::N1, code::N2, code::N3, code::N4, code::N5, code::N6, code::N7, code::N8, code::N9];
    const KP_DIGITS: [u16; 9] = [
        code::KP_1,
        code::KP_2,
        code::KP_3,
        code::KP_4,
        code::KP_5,
        code::KP_6,
        code::KP_7,
        code::KP_8,
        code::KP_9,
    ];
    const LETTERS: [u16; 26] = [
        code::A, code::B, code::C, code::D, code::E, code::F, code::G, code::H, code::I, code::J, code::K, code::L,
        code::M, code::N, code::O, code::P, code::Q, code::R, code::S, code::T, code::U, code::V, code::W, code::X,
        code::Y, code::Z,
    ];

    /// The label of the menu binding of `command` in `profile`.
    fn first_label(profile: Profile, command: Command) -> String {
        label(binding_for(profile, command).expect("the command has a menu binding"))
    }

    /// The macOS text of the menu binding of `command` in `profile`.
    fn first_label_mac(profile: Profile, command: Command) -> String {
        label_mac(binding_for(profile, command).expect("the command has a menu binding"))
    }

    /// The label of the table entry with exactly this key and these modifiers.
    fn label_of(profile: Profile, key: u16, mods: Mods) -> String {
        let found = bindings(profile)
            .iter()
            .find(|b| b.code == key && b.mods == mods)
            .expect("the table has this entry");
        label(found)
    }

    /// The whole matcher in one place: a chord the table carries answers its command, and a chord it does not
    /// carries nothing, so the press goes on to the page. Modifiers match exactly - Ctrl+T is not Ctrl+Alt+T -
    /// and the pairs where the two browsers part are the ones a wiring is most likely to get wrong.
    #[test]
    fn lookup_answers_the_tables_chord_and_nothing_else() {
        let cx = Context::default();
        for profile in PROFILES {
            // Tabs, which is what lucinanet-ui's `tab_key` answers today and must not move (rule 6).
            assert_eq!(lookup(profile, code::T, CTRL, cx), Some(Command::NewTab), "{profile:?}");
            assert_eq!(lookup(profile, code::W, CTRL, cx), Some(Command::CloseTab), "{profile:?}");
            assert_eq!(lookup(profile, code::T, CTRL_SHIFT, cx), Some(Command::ReopenClosedTab), "{profile:?}");
            assert_eq!(lookup(profile, code::W, CTRL_SHIFT, cx), Some(Command::CloseWindow), "{profile:?}");
            assert_eq!(lookup(profile, code::TAB, CTRL, cx), Some(Command::NextTab), "{profile:?}");
            assert_eq!(lookup(profile, code::TAB, CTRL_SHIFT, cx), Some(Command::PreviousTab), "{profile:?}");
            assert_eq!(lookup(profile, code::PAGE_DOWN, CTRL, cx), Some(Command::NextTab), "{profile:?}");
            assert_eq!(lookup(profile, code::PAGE_UP, CTRL, cx), Some(Command::PreviousTab), "{profile:?}");

            // The address bar: Ctrl+L and Alt+D, and nothing with an extra modifier on it.
            assert_eq!(lookup(profile, code::L, CTRL, cx), Some(Command::FocusAddressBar), "{profile:?}");
            assert_eq!(lookup(profile, code::D, ALT, cx), Some(Command::FocusAddressBar), "{profile:?}");
            assert_eq!(lookup(profile, code::L, CTRL_SHIFT, cx), None, "{profile:?}");
            assert_eq!(lookup(profile, code::L, CTRL_ALT, cx), None, "{profile:?}");
            assert_eq!(lookup(profile, code::L, ALT, cx), None, "{profile:?}");

            // Find and reload.
            assert_eq!(lookup(profile, code::F, CTRL, cx), Some(Command::Find), "{profile:?}");
            assert_eq!(lookup(profile, code::G, CTRL, cx), Some(Command::FindNext), "{profile:?}");
            assert_eq!(lookup(profile, code::F3, NONE, cx), Some(Command::FindNext), "{profile:?}");
            assert_eq!(lookup(profile, code::G, CTRL_SHIFT, cx), Some(Command::FindPrevious), "{profile:?}");
            assert_eq!(lookup(profile, code::F3, SHIFT, cx), Some(Command::FindPrevious), "{profile:?}");
            assert_eq!(lookup(profile, code::R, CTRL, cx), Some(Command::Reload), "{profile:?}");
            assert_eq!(lookup(profile, code::F5, NONE, cx), Some(Command::Reload), "{profile:?}");
            assert_eq!(lookup(profile, code::R, CTRL_SHIFT, cx), Some(Command::ReloadBypassCache), "{profile:?}");
            assert_eq!(lookup(profile, code::F5, CTRL, cx), Some(Command::ReloadBypassCache), "{profile:?}");

            // Navigation and the window commands.
            assert_eq!(lookup(profile, code::LEFT, ALT, cx), Some(Command::Back), "{profile:?}");
            assert_eq!(lookup(profile, code::RIGHT, ALT, cx), Some(Command::Forward), "{profile:?}");
            assert_eq!(lookup(profile, code::HOME, ALT, cx), Some(Command::Home), "{profile:?}");
            assert_eq!(lookup(profile, code::F11, NONE, cx), Some(Command::Fullscreen), "{profile:?}");
            assert_eq!(lookup(profile, code::F12, NONE, cx), Some(Command::DevTools), "{profile:?}");
            assert_eq!(lookup(profile, code::I, CTRL_SHIFT, cx), Some(Command::DevTools), "{profile:?}");
            assert_eq!(lookup(profile, code::DELETE, CTRL_SHIFT, cx), Some(Command::ClearBrowsingData), "{profile:?}");

            // Zoom: the character key with and without Shift ("+" is Shift+"=" on a US layout) and the keypad.
            assert_eq!(lookup(profile, code::EQUAL, CTRL, cx), Some(Command::ZoomIn), "{profile:?}");
            assert_eq!(lookup(profile, code::EQUAL, CTRL_SHIFT, cx), Some(Command::ZoomIn), "{profile:?}");
            assert_eq!(lookup(profile, code::KP_PLUS, CTRL, cx), Some(Command::ZoomIn), "{profile:?}");
            assert_eq!(lookup(profile, code::MINUS, CTRL, cx), Some(Command::ZoomOut), "{profile:?}");
            assert_eq!(lookup(profile, code::MINUS, CTRL_SHIFT, cx), Some(Command::ZoomOut), "{profile:?}");
            assert_eq!(lookup(profile, code::KP_MINUS, CTRL, cx), Some(Command::ZoomOut), "{profile:?}");
            assert_eq!(lookup(profile, code::N0, CTRL, cx), Some(Command::ZoomReset), "{profile:?}");
            assert_eq!(lookup(profile, code::KP_0, CTRL, cx), Some(Command::ZoomReset), "{profile:?}");
            assert_eq!(lookup(profile, code::EQUAL, NONE, cx), None, "{profile:?}");
            assert_eq!(lookup(profile, code::N0, ALT, cx), None, "{profile:?}");

            // Selecting a tab: Alt+1..9 on Linux Firefox (`NUM_SELECT_TAB_MODIFIER` is alt under XP_GNOME),
            // Ctrl and Alt on Chromium, and the keypad types the same characters in both.
            for (i, key) in DIGITS.iter().enumerate() {
                let n = i as u8 + 1;
                let want = if n <= 8 { Command::SelectTab(n) } else { Command::SelectLastTab };
                let (firefox, chromium) = (ALT, CTRL);
                assert_eq!(lookup(Profile::Firefox, *key, firefox, cx), Some(want), "Firefox Alt+{n}");
                assert_eq!(lookup(Profile::Firefox, KP_DIGITS[i], firefox, cx), Some(want), "Firefox Alt+KP {n}");
                assert_eq!(lookup(Profile::Firefox, *key, chromium, cx), None, "Firefox Ctrl+{n}");
                assert_eq!(lookup(Profile::Chromium, *key, chromium, cx), Some(want), "Chromium Ctrl+{n}");
                assert_eq!(lookup(Profile::Chromium, *key, ALT, cx), Some(want), "Chromium Alt+{n}");
                assert_eq!(lookup(Profile::Chromium, KP_DIGITS[i], ALT, cx), Some(want), "Chromium Alt+KP {n}");
                assert_eq!(lookup(Profile::Chromium, *key, NONE, cx), None, "Chromium {n} alone");
            }

            // Where the two browsers part: Ctrl+J is the search bar in Firefox and downloads in Chromium, and
            // Ctrl+Shift+Y is Firefox's downloads panel.
            assert_eq!(lookup(Profile::Firefox, code::J, CTRL, cx), Some(Command::FocusSearch));
            assert_eq!(lookup(Profile::Chromium, code::J, CTRL, cx), Some(Command::ShowDownloads));
            assert_eq!(lookup(Profile::Firefox, code::Y, CTRL_SHIFT, cx), Some(Command::ShowDownloads));
            assert_eq!(lookup(Profile::Chromium, code::Y, CTRL_SHIFT, cx), None);
            // Chromium's Shift+F5 bypasses the cache; Firefox has no such entry.
            assert_eq!(lookup(Profile::Chromium, code::F5, SHIFT, cx), Some(Command::ReloadBypassCache));
            assert_eq!(lookup(Profile::Firefox, code::F5, SHIFT, cx), None);
            // Firefox's Linux-only twins of the Alt arrows ride on the bracket keys.
            assert_eq!(lookup(Profile::Firefox, code::BRACKETLEFT, CTRL, cx), Some(Command::Back));
            assert_eq!(lookup(Profile::Firefox, code::BRACKETRIGHT, CTRL, cx), Some(Command::Forward));
            assert_eq!(lookup(Profile::Chromium, code::BRACKETLEFT, CTRL, cx), None);

            // Rule 4: without Ctrl or Alt only the function keys are browser shortcuts, so every letter, digit,
            // Space and Enter - Shift or not - reaches the page and the focused control.
            for key in LETTERS.iter().chain(DIGITS.iter()) {
                assert_eq!(lookup(profile, *key, NONE, cx), None, "{profile:?} code {key}");
                assert_eq!(lookup(profile, *key, SHIFT, cx), None, "{profile:?} shift {key}");
            }
            assert_eq!(lookup(profile, code::SPACE, NONE, cx), None, "{profile:?}");
            assert_eq!(lookup(profile, code::ENTER, NONE, cx), None, "{profile:?}");
            // Backspace is never bound: Firefox's `cmd_handleBackspace` only goes back on a non-default pref.
            assert_eq!(lookup(profile, code::BACKSPACE, NONE, cx), None, "{profile:?}");
        }
    }

    /// Of `Context` only `loading` changes the answer, for Esc: it stops a load and is the page's key otherwise.
    /// `find_bar_open` and `text_field_focused` filter nothing in either source, so no binding is filtered by
    /// the caret either.
    #[test]
    fn esc_stops_only_while_loading() {
        let loading = Context { loading: true, ..Context::default() };
        for profile in PROFILES {
            assert_eq!(lookup(profile, code::ESC, NONE, loading), Some(Command::Stop), "{profile:?}");
            // Rule 3: an open find bar is not in the table, so the wiring lets the bar take the key first.
            let find_and_loading = Context { find_bar_open: true, ..loading };
            assert_eq!(lookup(profile, code::ESC, NONE, find_and_loading), Some(Command::Stop), "{profile:?}");
            assert_eq!(lookup(profile, code::ESC, SHIFT, loading), None, "{profile:?}");
            assert_eq!(lookup(profile, code::ESC, CTRL, loading), None, "{profile:?}");
            // Idle, Esc is the page's and the window's (dialogs, fullscreen), never a table hit.
            assert_eq!(lookup(profile, code::ESC, NONE, Context::default()), None, "{profile:?}");
            let in_field = Context { text_field_focused: true, ..Context::default() };
            assert_eq!(lookup(profile, code::ESC, NONE, in_field), None, "{profile:?}");
        }
        // No binding of either profile is filtered by the caret or the find bar, and only the Esc one needs
        // the load in flight.
        for profile in PROFILES {
            for binding in bindings(profile) {
                let idle = Context::default();
                let plain = lookup(profile, binding.code, binding.mods, idle);
                assert_eq!(
                    lookup(profile, binding.code, binding.mods, Context { text_field_focused: true, ..idle }),
                    plain,
                    "{profile:?} {binding:?} differs in a text field"
                );
                assert_eq!(
                    lookup(profile, binding.code, binding.mods, Context { find_bar_open: true, ..idle }),
                    plain,
                    "{profile:?} {binding:?} differs with the find bar open"
                );
                let want = if binding.command == Command::Stop { None } else { Some(binding.command) };
                assert_eq!(plain, want, "{profile:?} {binding:?}");
                assert_eq!(lookup(profile, binding.code, binding.mods, loading), Some(binding.command));
            }
        }
    }

    /// Rule 1: Super is the desktop's on Linux, so a chord with it answers to nothing there. On macOS it *is*
    /// the command key, and `mods.meta` is the field that carries it.
    #[test]
    fn meta_is_the_command_key_only_in_the_mac_profile() {
        assert!(Profile::FirefoxMac.meta_is_command());
        for profile in PROFILES {
            assert!(!profile.meta_is_command(), "{profile:?} is a Linux table");
            for binding in bindings(profile) {
                let with_meta =
                    Mods { ctrl: binding.mods.ctrl, shift: binding.mods.shift, alt: binding.mods.alt, meta: true };
                assert_eq!(lookup(profile, binding.code, with_meta, Context::default()), None, "{profile:?} {binding:?}");
                let loading = Context { loading: true, ..Context::default() };
                assert_eq!(lookup(profile, binding.code, with_meta, loading), None, "{profile:?} {binding:?}");
            }
            assert_eq!(lookup(profile, code::T, META, Context::default()), None, "{profile:?} keeps Super");
        }
        // The Mac profile answers the command key alone, and still refuses a chord the table does not carry.
        assert_eq!(lookup(MAC, code::T, META, Context::default()), Some(Command::NewTab));
        assert_eq!(lookup(MAC, code::T, META_ALT, Context::default()), None, "Cmd+Opt+T is nobody's");
        assert_eq!(lookup(MAC, code::T, SHIFT_ALT, Context::default()), None);
        assert_eq!(lookup(MAC, code::T, Mods { shift: true, ..META }, Context::default()), Some(Command::ReopenClosedTab));
        // Ctrl is not the command key there: the Mac table has no Ctrl+letter rows at all.
        for key in [code::T, code::W, code::L, code::R, code::Q, code::N, code::D, code::F, code::K] {
            assert_eq!(lookup(MAC, key, CTRL, Context::default()), None, "Ctrl+{key} is nobody's on a Mac");
        }
    }

    /// The macOS profile: the same commands as Linux Firefox with the platform's own chords, the rows the
    /// `#ifdef XP_MACOSX` branches add, and the Linux-only ones it drops.
    #[test]
    fn the_mac_profile_chords() {
        let cx = Context::default();
        let loading = Context { loading: true, ..Context::default() };
        // Cmd for the chords Linux writes Ctrl on.
        assert_eq!(lookup(MAC, code::T, META, cx), Some(Command::NewTab), "Cmd+T");
        assert_eq!(lookup(MAC, code::W, META, cx), Some(Command::CloseTab), "Cmd+W");
        assert_eq!(lookup(MAC, code::L, META, cx), Some(Command::FocusAddressBar), "Cmd+L");
        assert_eq!(lookup(MAC, code::R, META, cx), Some(Command::Reload), "Cmd+R");
        assert_eq!(lookup(MAC, code::Q, META, cx), Some(Command::Quit), "Cmd+Q");
        assert_eq!(lookup(MAC, code::J, META, cx), Some(Command::ShowDownloads), "Cmd+J");
        assert_eq!(lookup(MAC, code::Y, META, cx), Some(Command::ShowHistory), "Cmd+Y");
        assert_eq!(lookup(MAC, code::BACKSPACE, META_SHIFT, cx), Some(Command::ClearBrowsingData), "Cmd+Shift+Backspace");
        for (i, key) in DIGITS.iter().enumerate() {
            let n = i as u8 + 1;
            let want = if n <= 8 { Command::SelectTab(n) } else { Command::SelectLastTab };
            assert_eq!(lookup(MAC, *key, META, cx), Some(want), "Cmd+{n}");
            assert_eq!(lookup(MAC, KP_DIGITS[i], META, cx), Some(want), "Cmd+KP {n}");
            assert_eq!(lookup(MAC, *key, CTRL, cx), None, "Ctrl+{n} selects nothing here");
        }
        // The tab cycle keeps the physical Control, because Cmd+Tab is the Finder's.
        assert_eq!(lookup(MAC, code::TAB, CTRL, cx), Some(Command::NextTab));
        assert_eq!(lookup(MAC, code::TAB, CTRL_SHIFT, cx), Some(Command::PreviousTab));
        // `goBackKb`/`goForwardKb` move from the non-macOS alt to the macosx accel.
        assert_eq!(lookup(MAC, code::LEFT, META, cx), Some(Command::Back), "Cmd+Left");
        assert_eq!(lookup(MAC, code::RIGHT, META, cx), Some(Command::Forward), "Cmd+Right");
        // The rows that exist only because this is a Mac.
        assert_eq!(lookup(MAC, code::F, META_ALT, cx), Some(Command::FocusSearch), "Cmd+Opt+F");
        assert_eq!(lookup(MAC, code::U, META_ALT, cx), Some(Command::ViewSource), "Cmd+Opt+U");
        assert_eq!(lookup(MAC, code::I, META_ALT, cx), Some(Command::DevTools), "Cmd+Opt+I");
        assert_eq!(lookup(MAC, code::F, CTRL_META, cx), Some(Command::Fullscreen), "Cmd+Ctrl+F");
        assert_eq!(lookup(MAC, code::RIGHT, META_ALT, cx), Some(Command::NextTab));
        assert_eq!(lookup(MAC, code::LEFT, META_ALT, cx), Some(Command::PreviousTab));
        assert_eq!(lookup(MAC, code::BRACKETRIGHT, META_SHIFT, cx), Some(Command::NextTab));
        assert_eq!(lookup(MAC, code::COMMA, META, loading), Some(Command::Stop), "Cmd+. stops a load");
        assert_eq!(lookup(MAC, code::COMMA, META, cx), None, "idle, Cmd+. is the page's");
        // The chords `#ifdef XP_MACOSX` drops or moves, which the Mac profile must not answer to.
        assert_eq!(lookup(MAC, code::F4, CTRL, cx), None, "Ctrl+F4 is CLOSE_TAB off macOS only");
        assert_eq!(lookup(MAC, code::D, ALT, cx), None, "Alt+D is inside #ifndef XP_MACOSX");
        assert_eq!(lookup(MAC, code::F5, CTRL, cx), None);
        assert_eq!(lookup(MAC, code::LEFT, ALT, cx), None);
        assert_eq!(lookup(MAC, code::Y, CTRL_SHIFT, cx), None, "Ctrl+Shift+Y is XP_GNOME's");
        assert_eq!(lookup(MAC, code::J, CTRL, cx), None, "Ctrl+J is the Linux search bar");
        assert_eq!(lookup(MAC, code::H, CTRL, cx), None, "Ctrl+H is Linux's key_gotoHistory");
        assert_eq!(lookup(MAC, code::H, META, cx), None, "Cmd+H is the application menu's Hide");
    }

    /// What the menus read: the label of a binding, the first binding listed for a command, and the macOS
    /// glyphs Firefox's own `platformKeys.properties` gives.
    #[test]
    fn labels_and_binding_for() {
        for profile in PROFILES {
            for command in [
                Command::NewTab,
                Command::CloseTab,
                Command::NextTab,
                Command::PreviousTab,
                Command::SelectLastTab,
                Command::FocusAddressBar,
                Command::FocusSearch,
                Command::Find,
                Command::ShowBookmarks,
                Command::Reload,
                Command::ReloadBypassCache,
                Command::Stop,
                Command::ZoomIn,
                Command::DevTools,
            ] {
                let first = bindings(profile).iter().position(|b| b.command == command);
                let got = binding_for(profile, command);
                match first {
                    Some(i) => assert_eq!(got, bindings(profile).get(i), "{profile:?} {command:?}"),
                    None => assert_eq!(got, None, "{profile:?} {command:?}"),
                }
            }
            // The rows the menus show, which is what the order of the tables is for.
            assert_eq!(first_label(profile, Command::FocusSearch), "Ctrl+K");
            assert_eq!(first_label(profile, Command::Find), "Ctrl+F");
            assert_eq!(first_label(profile, Command::Stop), "Esc");
        }
        // Where the two browsers part, and the one command with no binding in one profile.
        assert_eq!(first_label(Profile::Firefox, Command::ReopenClosedTab), "Ctrl+Shift+T");
        assert_eq!(first_label(Profile::Chromium, Command::NextTab), "Ctrl+Tab");
        assert_eq!(first_label(Profile::Firefox, Command::Back), "Alt+Left");
        assert_eq!(first_label(Profile::Firefox, Command::SelectTab(1)), "Alt+1");
        assert_eq!(first_label(Profile::Chromium, Command::SelectTab(1)), "Ctrl+1");
        assert_eq!(first_label(Profile::Firefox, Command::ShowDownloads), "Ctrl+Shift+Y");
        assert_eq!(first_label(Profile::Chromium, Command::ShowDownloads), "Ctrl+J");
        assert_eq!(first_label(Profile::Firefox, Command::NewPrivateWindow), "Ctrl+Shift+P");
        assert_eq!(first_label(Profile::Chromium, Command::NewPrivateWindow), "Ctrl+Shift+N");
        assert_eq!(binding_for(Profile::Chromium, Command::Quit), None);
        assert_eq!(first_label(Profile::Firefox, Command::Quit), "Ctrl+Q");

        // Modifiers come in the order Ctrl, Shift, Alt, and a key with no modifiers is just its name.
        assert_eq!(label_of(Profile::Firefox, code::F5, NONE), "F5");
        assert_eq!(label_of(Profile::Firefox, code::F3, SHIFT), "Shift+F3");
        assert_eq!(label_of(Profile::Chromium, code::KP_PLUS, CTRL), "Ctrl+KP +");
        assert_eq!(label_of(Profile::Firefox, code::BRACKETRIGHT, CTRL), "Ctrl+]");
        let odd = Binding { code: code::TAB, mods: Mods { ctrl: true, shift: true, alt: true, meta: false }, command: Command::Find };
        assert_eq!(label(&odd), "Ctrl+Shift+Alt+Tab");

        // The macOS text: the four glyphs, no separator, and the command key last.
        assert_eq!(first_label_mac(MAC, Command::NewTab), "\u{2318}T");
        assert_eq!(first_label_mac(MAC, Command::ReopenClosedTab), "\u{21e7}\u{2318}T");
        assert_eq!(first_label_mac(MAC, Command::Fullscreen), "\u{2303}\u{2318}F");
        assert_eq!(first_label_mac(MAC, Command::DevTools), "\u{2325}\u{2318}I");
        assert_eq!(first_label_mac(MAC, Command::Back), "\u{2318}\u{2190}");
        assert_eq!(first_label_mac(MAC, Command::Forward), "\u{2318}\u{2192}");
        assert_eq!(first_label_mac(MAC, Command::NextTab), "\u{2303}Tab");
        assert_eq!(first_label_mac(MAC, Command::Stop), "Esc");
        assert_eq!(label_mac(&Binding { code: code::F12, mods: Mods::default(), command: Command::DevTools }), "F12");
        // The Mac menu writes no modifier name and no plus: `MODIFIER_SEPARATOR` is empty on that platform.
        for binding in bindings(MAC) {
            let text = label_mac(binding);
            for word in ["Ctrl", "Alt", "Shift", "Meta", "Cmd"] {
                assert!(!text.contains(word), "{binding:?} labels as {text:?}");
            }
        }
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The system clipboard behind the page (CO-R238): what the engine asks the browser for when a focused field
//! is pasted into, and what it hands back when the page copies.
//!
//! Servo asks its embedder through `ClipboardDelegate` (`components/servo/clipboard_delegate.rs`): a paste
//! event's `clipboardData` is filled from `get_text` and a copy, a cut, `document.execCommand("copy")` or a
//! settled `navigator.clipboard.writeText` comes back as `set_text` (`components/script/dom/document/editing.rs`,
//! `fire_clipboard_event` and `write_content_to_the_clipboard`, and `components/script/dom/clipboard/clipboard.rs`).
//! A `WebViewBuilder` left without one uses `DefaultClipboardDelegate`, which is `arboard` too, so this is not
//! a working path made new. It is here for the two things that one leaves open:
//!
//! * A pasteboard the process cannot reach is invisible. The engine turns a failed read into an empty string
//!   before the page ever sees it (`editing.rs`: the `recv()` answer is `unwrap_or_default`ed) and the default
//!   delegate reports the failure with `log::warn!` under the `servo` target, which an ordinary run drops:
//!   `RUST_LOG` defaults to `error,lucinanet_media=info,paste-trace=info` (`engine.rs`, `setup_logging`). So
//!   "Cmd+V pastes nothing" reaches the day's log as nothing at all, and an empty pasteboard cannot be told
//!   from one the process was refused. Every answer here goes out on `paste-trace`, which a run does keep.
//! * `arboard` answers `ContentNotAvailable` for a pasteboard that holds no text - a picture or a file was
//!   copied - and that is not a failure. It is an empty read, and saying so is what keeps the line honest.
//!
//! The trait carries text alone: `get_text` gives and `set_text` takes a `String`. An image therefore cannot
//! reach a page's paste event or leave through `navigator.clipboard` from here; that needs a byte-carrying
//! part in the fork's trait and a `Kind::File` in the event's data store.

use std::sync::Mutex;

use lucinanet_ui::PASTE_TRACE;
use servo::{ClipboardDelegate, StringRequest, WebView};

/// One read of the system pasteboard, told apart by what it means rather than by what the page gets.
enum Read {
    /// The text on the pasteboard - which may genuinely be nothing.
    Text(String),
    /// The pasteboard could not be read at all, with the reason the platform gave.
    Unavailable(String),
}

/// What `arboard` answering a text read means. Only an unreachable pasteboard is a failure: a pasteboard that
/// holds no text is an empty read, and a page pasting after a picture copy has to see that as no text rather
/// than as a broken clipboard.
fn classify(result: Result<String, arboard::Error>) -> Read {
    match result {
        Ok(text) => Read::Text(text),
        Err(arboard::Error::ContentNotAvailable) => Read::Text(String::new()),
        Err(error) => Read::Unavailable(error.to_string()),
    }
}

/// The page's clipboard, through `arboard`: the Mac's `NSPasteboard`, the X11 `CLIPBOARD` selection.
pub struct SystemClipboard {
    /// One handle, kept for the process. `arboard` opens the pasteboard for each transfer, and on X11 the
    /// client that owns the `CLIPBOARD` selection has to stay around to answer another application's request
    /// for what was last copied - a handle per copy would be gone before the next application asked. A handle
    /// whose *opening* failed is not kept, so the next paste asks again: one refusal at startup would pin the
    /// whole session to a clipboard of its own.
    client: Mutex<Option<arboard::Clipboard>>,
}

impl SystemClipboard {
    fn new() -> Self {
        Self {
            client: Mutex::new(None),
        }
    }

    /// Run `use_client` on an open handle, opening it first if there is none. The arboard error comes back as
    /// it gave it, because what one means depends on the operation: `ContentNotAvailable` is an empty
    /// pasteboard on a read and nothing worth a word on a write. Saying so is the caller's job.
    fn with<T>(
        &self,
        use_client: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, arboard::Error> {
        let mut held = self
            .client
            .lock()
            .unwrap_or_else(|dropped| dropped.into_inner());
        if held.is_none() {
            match arboard::Clipboard::new() {
                Ok(client) => *held = Some(client),
                Err(error) => return Err(error),
            }
        }
        use_client(held.as_mut().expect("a handle was opened just above"))
    }
}

impl ClipboardDelegate for SystemClipboard {
    fn clear(&self, _webview: WebView) {
        if let Err(error) = self.with(arboard::Clipboard::clear) {
            log::warn!(
                target: PASTE_TRACE,
                "paste-trace: clipboard: the system clipboard refused to clear ({error}), so what was on it stays there"
            );
        }
    }

    fn get_text(&self, _webview: WebView, request: StringRequest) {
        // One answer on every path, and only one. A request left unanswered is dropped by Servo into
        // `Err("No response sent to request.")`, which names neither the pasteboard nor the page.
        match classify(self.with(arboard::Clipboard::get_text)) {
            Read::Text(text) => {
                log::info!(
                    target: PASTE_TRACE,
                    "paste-trace: clipboard: a paste gets {text_len} bytes of text from the system clipboard",
                    text_len = text.len()
                );
                request.success(text);
            }
            Read::Unavailable(reason) => {
                log::warn!(
                    target: PASTE_TRACE,
                    "paste-trace: clipboard: the system clipboard refused the read ({reason}), so a paste finds nothing"
                );
                request.failure(reason);
            }
        }
    }

    fn set_text(&self, _webview: WebView, new_contents: String) {
        let bytes = new_contents.len();
        match self.with(|client| client.set_text(new_contents)) {
            Ok(()) => log::info!(
                target: PASTE_TRACE,
                "paste-trace: clipboard: a copy wrote {bytes} bytes of text to the system clipboard"
            ),
            Err(error) => log::warn!(
                target: PASTE_TRACE,
                "paste-trace: clipboard: the copy did not reach the system clipboard ({error}), so a paste elsewhere will not find it"
            ),
        }
    }
}

/// The one clipboard of the engine thread, which is the only thread that builds a web view: `run` owns it and
/// every tab's `WebViewBuilder` is handed the same handle, as Servo asks that one client keep the selection it
/// owns for as long as the process does.
pub fn shared() -> std::rc::Rc<SystemClipboard> {
    thread_local! {
        static CLIPBOARD: std::rc::Rc<SystemClipboard> = std::rc::Rc::new(SystemClipboard::new());
    }
    CLIPBOARD.with(std::rc::Rc::clone)
}

#[cfg(test)]
mod tests {
    use super::{Read, SystemClipboard, classify};

    /// A pasteboard holding no text - what a picture or a file copy leaves - is an empty read, not a broken
    /// clipboard. Called a failure it would be the same nothing as an unreachable one, which is exactly the
    /// pair the owner's report cannot tell apart.
    #[test]
    fn a_pasteboard_with_no_text_reads_empty() {
        assert!(
            matches!(classify(Err(arboard::Error::ContentNotAvailable)), Read::Text(text) if text.is_empty())
        );
        assert!(matches!(classify(Ok(String::new())), Read::Text(text) if text.is_empty()));
        assert!(matches!(classify(Ok("842135".to_owned())), Read::Text(text) if text == "842135"));
    }

    /// A pasteboard the process cannot reach - not held, not supported, never opened - stays a failure, with
    /// the platform's reason on it.
    #[test]
    fn an_unreachable_pasteboard_is_a_failure_and_keeps_its_reason() {
        for error in [
            arboard::Error::ClipboardNotSupported,
            arboard::Error::ClipboardOccupied,
            // What `arboard::Clipboard::new()` answers where there is no pasteboard to reach.
            arboard::Error::Unknown {
                description: "no pasteboard here".to_owned(),
            },
        ] {
            let why = error.to_string();
            assert!(
                matches!(classify(Err(error)), Read::Unavailable(ref reason) if reason == &why),
                "a refused pasteboard must not read as an empty one"
            );
        }
    }

    /// The handle round trips text through the real system clipboard: what a page's copy puts there is what
    /// the next paste reads back. Needs a pasteboard to reach, so a run with none says so - an empty one is
    /// reached, which is why only a refused read skips: under Xvfb the board starts empty, and on the owner's
    /// Mac it is the real thing (`tests/web/clipboard.sh`).
    #[test]
    fn the_handle_round_trips_text_through_the_system_clipboard() {
        let clipboard = SystemClipboard::new();
        let marker = "lucinanet-clipboard-roundtrip";
        if !matches!(
            clipboard.with(arboard::Clipboard::get_text),
            Ok(_) | Err(arboard::Error::ContentNotAvailable)
        ) {
            return eprintln!(
                "lucinanet: no system clipboard to reach here, so the round trip is not measured"
            );
        }
        clipboard
            .with(|client| client.set_text(marker))
            .expect("the pasteboard takes a write");
        let read = clipboard
            .with(arboard::Clipboard::get_text)
            .expect("the pasteboard answers a read");
        assert_eq!(
            read, marker,
            "what the page copied is not what a paste finds there"
        );
    }
}

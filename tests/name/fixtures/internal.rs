// tests/name/fixtures/internal.rs — NOTHING here may be reported.
// CO-C125: the checker looks inside strings, not at code. This fixture is the proof
// that a rename of the internals stays out of its way: if the scanner starts shouting
// at comments, paths or identifiers, it will be switched off within a week.

//! The module doc says Servo, and that is a sentence about the fork, not a label.

/* A block comment that names
   Servo on a second line too. */

use servo::{Servo, WebView};
use servo_media_player::Player;

fn krate() -> &'static str {
    "lucinanet-servo" // the allowlisted crate name, in a string, and still internal
}

fn path() -> String {
    format!("crates/lucinanet-servo/src/{}.rs", "engine")
}

fn untouched() -> &'static str {
    "the tab title, drawn as the page wrote it"
}

fn _code(_: Servo, _: WebView, _: Player) {}

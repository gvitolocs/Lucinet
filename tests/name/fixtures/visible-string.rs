// tests/name/fixtures/visible-string.rs — every line here MUST be reported.
// CO-C125: these are the shapes a person can actually read. A fixture the checker
// walks past is a hole in the checker, so tests/name/test-check-visible-names.sh
// counts the hits, not just the exit code.

fn heading() -> &'static str {
    "Servo crashed!"
}

fn paragraph() -> String {
    format!("{} is powered by Servo since 2020", "Lucinet")
}

// The trap: a char literal holding a quote must not desync the scanner, so the
// string that follows it is still seen.
fn after_a_char_literal() -> &'static str {
    let _quote = '"';
    "still visible: servo says hello"
}

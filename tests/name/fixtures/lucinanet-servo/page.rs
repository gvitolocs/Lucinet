// tests/name/fixtures/lucinanet-servo/page.rs — MUST be reported, even though the
// path says lucinanet-servo. A pattern that does not spell [|] is tried against the
// string alone, or every label written under that crate would excuse itself.

fn heading() -> &'static str {
    "Servo is the engine"
}

// tests/name/fixtures/visible-raw-html.rs — a page the app serves itself, the way
// about:home is written (crates/lucinanet-servo/src/home.rs:195). MUST be reported.

const HEAD: &str = r#"<!doctype html>
<html lang="en">
<head><title>Servo — the browser page</title></head>
<body>
<h1 class="brand">Servo</h1>
"#;

// r##"..."## nests one hash deeper, and the line after the opening stays inside it.
const TAIL: &str = r##"
<p>Servo painted this.</p>
"##;

const CLEAN: &str = "</body>\n</html>\n";

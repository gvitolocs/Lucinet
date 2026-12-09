// Names that are not text a person reads, so the word rule never looks at them:
// crate and module names, environment variables, argv[0], a kebab-case tool name.
use lucinanet_servo::proxy::net_proxy;
fn dir() -> std::path::PathBuf { std::env::var("LUCINANET_SHARE").unwrap().into() }
fn argv() -> &'static str { "lucinanet-bin" }
fn doc() -> &'static str { "see lucinanet-engine" } // a comment never counts

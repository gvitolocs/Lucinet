# Spec: `tools/sitecheck`, the daily-sites table from `lucinanet --render` logs

Work in `/home/user/Projects/.worktrees/LucinaNet/sitecheck` (branch `sitecheck`). Commit there; do not merge or push. Do not touch
any other directory.

## What

A small standalone Rust tool (like `tools/sitejs`: its own `Cargo.toml` with an empty `[workspace]` table, not a member of the
LucinaNet workspace) that turns the stderr logs of `lucinanet --render` runs into a per-site pass/fail table. It only parses text: it
never runs the browser itself, so it needs no Servo and builds in seconds. It must build for x86-64 and for
`aarch64-unknown-linux-musl` (std only plus at most `serde`/`serde_json`; no C dependencies, no network crates).

## Input

`sitecheck [--json] [--scroll-ms N] [--load-ms N] <log>...` — each `<log>` is a file holding one site's run, the stderr of:
`LUCINANET_TIMING=1 LUCINANET_CONSOLE=1 LUCINANET_SCROLL_TEST=6 lucinanet --render <url> out.png 1280x720`.
The first line of each log file may be `# url <url>` (the harness writes it); otherwise the url is taken from the `phase navigation`
line, else the file name.

Lines that matter (examples copied from real logs; match them exactly as shown, ignore everything else):
- `render: complete true in 5310 ms, rss 170816 KiB` → loaded = true, load time 5310 ms, rss 170816 KiB.
  `render: complete false in 120000 ms, ...` → loaded = false.
- `lucinanet: load Complete in 1532 ms, rss 170484 KiB` → page load event time (may be absent).
- `render: down to frame 82123 us` and `render: up to frame 4512 us` → scroll step times in microseconds (down steps and up steps).
- `console Error: <text>` → a console error (count them, keep the first 3 texts, each cut to 120 chars).
- `lucinanet: signal 11 at pc 0x..., ...`, a line containing `panicked at`, or `Aborted` → crashed = true, keep a
  REDACTED record of it: `thread=<name> location=<file:line[:col]> shim=<name> reason=<Panic|OutOfMemory|Crash>`, only
  the fields the line carries. Never the message: the engine's own words belong to the session log and to the crash
  page, and nothing here reaches a report or an agent.
- `mozjs_sys (Rust): <name> is not implemented` → crashed = true, reason `shim=<name> reason=Crash`.
- `phase navigation Ok(String("[[\"<url>\",...` → the url (first quoted string after `[[\"`).

## Output

Default: a Markdown table, one row per log, columns:
`site | loaded | load ms | page load ms | scroll median ms | scroll worst ms | console errors | verdict`.
Scroll times use the **down** steps only, in ms with no decimals. Verdict:
- `CRASH` if crashed (with the reason in a footnote list under the table),
- `FAIL load` if not loaded or load ms > `--load-ms` (default 15000),
- `FAIL scroll` if scroll median > `--scroll-ms` (default 50) or there are no scroll steps,
- otherwise `PASS`.
`--json` prints one JSON object per log instead (same fields, snake_case, scroll steps as arrays of ms).
Exit code 0 always when parsing succeeded (the table carries the verdicts); 2 on a usage error or unreadable file.

## Tests (required, `cargo test` in `tools/sitecheck`)

Put three small sample logs in `tools/sitecheck/tests/data/` built from the examples above: a passing site, a site with slow scroll
(down steps 406, 501, 530 ms) and a crash (`mozjs_sys (Rust): JS_TransplantObject is not implemented` then `Aborted`). Test the parsed
values, the verdicts, the median (even and odd counts), and the Markdown and JSON outputs.

## Also

- `tools/sitecheck/README.md`: what it is and the exact command lines above.
- Plain English comments that say why; no TODO/FIXME, no `todo!()`/`unimplemented!()` (a checker refuses them).
- Check: `cd tools/sitecheck && cargo test && cargo build --release`.
- Commit with a message saying what and why, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

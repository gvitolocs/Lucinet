# Spec: downloads in LucinaNet (Servo fork + embedder)

Two worktrees, both yours; commit in each, do not merge or push:
- Servo fork: `/home/user/Projects/.worktrees/LucinaNet-servo/downloads` (branch `downloads`, off `lucinanet` eec588925).
- LucinaNet: `/home/user/Projects/.worktrees/LucinaNet/downloads` (branch `downloads`, LucinaNet main). Point its
  `crates/lucinanet-servo/Cargo.toml` `servo` and `servo-allocator` paths at the fork worktree above for this branch only
  (say so in the commit; the merge will point them back).
Never touch the main checkouts `/home/user/Projects/Lucina/LucinaNet` or `/home/user/Projects/Lucina/LucinaNet-servo`.

## Why

The owner wants LucinaNet as his daily browser on Juno. Servo has no downloads: a link to a PDF, ZIP or any
`Content-Disposition: attachment` response is turned into a document (garbage text, or nothing). Chromium and Firefox save it.

## Behaviour (as Chromium's, the reference)

1. A navigation response is a download when (HTML "navigate", step "handle as a download"):
   - `Content-Disposition` is `attachment` (any parameters), or the link had a `download` attribute (`<a download>`), or
   - its MIME type is not one Servo can show as a document (show: text/html, application/xhtml+xml, XML types, text/plain and other
     text/*, image/*, audio/* and video/* that the media backend handles, application/json, application/pdf is NOT shown → download).
   Subresource fetches (img, script, fetch()) are never downloads.
2. Then the navigation is cancelled (the current page stays, no history entry), and the body that is already being fetched is
   written to a file instead — do not fetch twice (a POST or a one-time link would break). Cookies, auth and redirects therefore
   behave exactly as for the navigation.
3. File name: `Content-Disposition` `filename*` (RFC 5987/6266) then `filename`, else the `download` attribute, else the last URL
   path segment, else `download`. Sanitise: no path separators, no leading dots, no control characters, at most 200 bytes;
   if the name exists add ` (1)`, ` (2)`... before the extension. Write to `<name>.part`, rename when complete; delete the `.part`
   on failure or cancel.
4. Directory: `$LUCINANET_DOWNLOADS` if set, else `/data/home/Downloads` when it exists (Juno), else `$HOME/Downloads`
   (the build host desktop); create it if missing.
5. The embedder is told: started (id, file name, total size if known), progress (bytes, at most 4 times a second),
   finished (path) or failed (reason). The UI can cancel a download by id.

## Servo side (fork)

- Find where the navigation response arrives (`components/script/dom/servoparser/mod.rs` `ParserContext::process_response`,
  and/or the constellation/navigation fetch in `components/script/navigation.rs`; read both and choose the place where the
  response headers are known but before a document is created). Decide "download or document" there with the rules above.
- Stream the body to the file off the script thread (the net/resource thread or a small writer thread); keep the script thread free.
- New embedder messages and `WebViewDelegate` methods, following how existing ones are added (`components/shared/embedder`,
  `components/servo/webview_delegate.rs`, `components/servo/servo.rs` dispatch): `notify_download_started`, `notify_download_progress`,
  `notify_download_finished` (Ok(path) / Err(reason)), and `WebView::cancel_download(id)` (or a `DownloadId` handle).
- Tests: unit tests for the decision (header/MIME table, `download` attribute) and for the file-name rules (filename*, utf-8,
  `../` attempts, collisions) in the crate where you put them; `cargo test -p <that crate>` must pass. Keep `cargo check -p servo` ok.

## LucinaNet side

- `crates/lucinanet-servo/src/engine.rs`: implement the new delegate methods, forward as `News::Download { id, name, received,
  total, state }` (state: Running, Done(path), Failed(reason)); `Cmd::CancelDownload(id)`.
- `crates/lucinanet-ui/src/browser.rs`: a small downloads strip at the bottom of the window while any download is running or
  finished in the last 10 s: name, progress bar or "Saved to <path>", a cancel × while running. Theme as the bar.
- `crates/lucinanet-ui/src/desktop.rs` keeps compiling.

## Constraints and checks

- Rust only, no new C. Comments say why; no TODO/FIXME or stubs (diffgate refuses them).
- `cargo test -p lucinanet-ui`, `cargo check -p lucinanet-servo`, `cargo check -p lucinanet-ui --features desktop` in the LucinaNet
  worktree; the fork crate tests above.
- A manual check you can run headless: `LUCINANET_DOWNLOADS=/tmp/dl cargo run --release -p lucinanet-servo --features desktop,harness --
  --render https://www.rfc-editor.org/rfc/rfc6266.txt /tmp/a.png` must NOT download (text is shown), and a page whose link points at
  a `Content-Disposition: attachment` URL (serve one locally with a tiny Rust test server in the test, not Python) must save the file.
- Commit in both worktrees (messages say what and why, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`), then
  print what you built, the file list, and how you tested it.

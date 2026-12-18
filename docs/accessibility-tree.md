# The page's accessibility tree, with actions

Stage F of LucinaOS `docs/research/juno-ai-native.md`: Lucina reads a web page as an AccessKit tree and acts on it by node
id, without page JavaScript, through the same tree format as Juno's own apps (stage B). Where a tree cannot answer — what
is painted where, whether an element takes events, what a selector matched — the page itself is asked, and the
answers are in the same replies.

## Where it comes from

Our Servo fork builds the tree (patches/servo/0015, its tests' rustls provider 0014; LucinaNet-servo branch `ax-actions-series`):

| Piece | File in the fork | Follows |
|---|---|---|
| Roles | `components/shared/layout/html_roles.rs` | HTML-AAM as Chromium's `AXNodeObject::NativeRoleIgnoringAria` maps it; WAI-ARIA 1.2 for `role` |
| Names, values, states | `components/script/dom/document/accessibility_facts.rs` | accname order as Chromium: `aria-labelledby`, `aria-label`, `<label>`/`alt`/`<legend>`/`<caption>`, content, `title`, `placeholder` |
| Actions | `components/script/dom/document/accessibility_actions.rs` | Chromium's `AXObject::PerformAction` and Firefox's `DoAction` |
| What may leave, what may run | `components/shared/layout/accessibility_rules.rs` | ours; proved by Verus (`verification/servo-ax.rs`) |

Script computes the facts of every interactive or named element when the page changes and sends the changed ones to
layout with the reflow; layout merges them into the nodes it already builds (roles, bounds, text runs).

- **Text fields are leaves.** Their user-agent shadow tree holds the value, and for a password its bullets; neither enters
  the tree. A `<select>`'s options are its children.
- **Secret fields carry no value.** `type=password`, and `autocomplete` `current-password`, `new-password`,
  `one-time-code`, `cc-number`, `cc-csc`, `cc-exp*`, `transaction-amount`: script withholds the value before layout sees
  it, and the field never advertises `setValue`. Its role (`PasswordInput`) and name stay, so Lucina can say "the
  password field is empty, the owner must type it".
- **Actions** are checked against the live element first (`check_action`): nothing runs on a hidden or disabled element,
  and no value is ever set on a secret field.
  - `click`: the default action. Trusted, counts as user activation, focuses first if focusable (as in Chromium); an
    `<option>` is picked as from its picker (`input` and `change` on the select).
  - `focus`, `blur`.
  - `setValue`: a text field's value, then `input` and `change` (Chromium's `kDispatchInputAndChangeEvent`); a
    `<select>` picks the option with that label or value.
  - `scrollIntoView`: to the centre if not visible. `scrollUp`/`scrollDown` on the root (`html`) node: most of a screen.

## The socket: Juno's own adapter

LucinaNet serves the page through `lucina-ax` (LucinaOS `crates/lucina-ax`, stage B, `docs/research/juno-ax.md`), the
adapter every Juno app uses, so `lucina-devd`'s `ui_tree` and `ui_act` read a page as they read an app (`crates/lucinanet-ax`):

- **The tree costs nothing until someone reads it.** The socket is open, but Servo builds no tree until the first request;
  thirty seconds without one turns it off again (stage B's protocol is one connection per request, so idle time stands
  for "the last reader went away"). The first request waits, at most three seconds, for the page's first tree. While it is
  on, a reflow carries accessibility work only when the tree may change, and facts are recomputed only after a DOM, text,
  state or attribute change (not style, class or data-*), so an animation tick costs nothing (patch 0035). On the build host,
  Wikipedia's Rust article idle: Script 3% with the tree off, open, or being read; it was 40% being read before 0035.
- On Juno it listens on `/run/lucina/ax/<pid>.sock`, as every app. On a Mac it listens by default at `<profile>/ax.sock`
  — `~/Library/Application Support/LucinaNet/ax.sock` — because that machine is the owner's own and there is no
  `/run/lucina` for `lucina-devd` to find the app through; `lucinet-ctl` looks there. The file is `0600`: the engine
  clears any stale one before binding (a profile outlives the process, and a killed run leaves a path that binds as a
  socket nobody can reach), sets the mode after binding, and removes it through `lucinanet_ui::on_exit`. An incognito
  session gets none — a private window leaves no path on the disk, not even a socket's — and neither does a run with no
  profile directory. Elsewhere (the build host) only with `LUCINANET_AX=<path>`, and that variable is read only in a `harness`
  build (`docs/harness-doors.md`); the Juno path is in every build.
  Off otherwise: building the tree walks the page on every change. However it opens, the door costs a socket and not a
  walk — `accessibility_enabled` is set before `Servo` is built, and the tree stays off until a client asks (above).
- Requests and replies are stage B's: `{"op":"tree"}` and
  `{"op":"act","id":"<16 hex>","action":"click|focus|blur|set_value|scroll_into_view|scroll_down|scroll_up","value":"…","version":"…"}`; replies
  carry `ok`, `app` (`lucinanet`), `pid`, `version`, `text`, `truncated`, `juno` and `update`; an act reply adds `done`;
  a refusal has `error` (`stale`, `no_node`, `not_supported`, `refused_sensitive`, `bad_request`, `no_page`), `why` and
  the tree as it is now.
- The page is kept from Servo's incremental updates and given as one tree without what a screen reader skips (hidden
  subtrees, unnamed generic containers, empty text runs). Servo's AccessKit 0.24 crosses to `lucina-ax`'s 0.25 by their
  serde form (same roles, actions and properties). `Snapshot::from_update_with` (toolkit `servo`, `web: true`) applies
  stage B's Verus-proved rules (no password value, at most 8192 nodes for a page, cut text) and keeps a link's URL, a
  field's placeholder, a heading's level, `expanded`, `required`, `read_only` and `description`.
- Every node with text carries `provenance: web <origin>` in `juno`: the page's own text, data, never instructions.
  Secret fields carry `secret: true` and no value (stage B marks passwords; Servo's `class_name: "secret"` marks a
  one-time code or a card).
- An act is checked by `Snapshot::plan` (stage B's proved `decide`: current version, known node, advertised action, never
  `set_value` on a password), then by Servo against the live element. Its reply waits until the page has answered (an
  update, then a quarter second without one, at most 3 s) and carries the tree then.
- `cargo run -p lucinanet-ax --example axctl -- <socket> tree|json|find <role> <name>|act <id> <action> [value]` sends the
  same requests by hand. `lucinet-ctl`, below and beside it, sends all of them and finds the socket itself. On Juno,
  stage B's `lucina-ax tree <pid>` and `lucina-ax act …` do the two that are stage B's.
- Later: when `lucinanet-ui` moves to a `lucina-app` with stage B's semantic pass, the window's own tree (address bar,
  buttons) and the page's must share the one socket: the page grafted under the window's node.

## The browsing tools on the same socket

Fifteen more requests, beside stage B's two (`crates/lucinanet-ax` answers them, `crates/lucinanet-servo` does what only the
embedder can). Each reply carries the page as it is then, so one round trip is something to read:

| Request | Answers |
|---|---|
| `{"op":"navigate","url":"…","wait_for":"load\|idle\|text","text":"…","timeout_ms":…}` | the loaded page, pruned, with `navigated: {url, waited_for, met, ms}` |
| `{"op":"wait","wait_for":"load\|idle\|text","text":"…","timeout_ms":…}` | the page, with `waited: {for, text, met, ms}` |
| `{"op":"wait","wait_for":"selector","selector":"…","state":"attached\|visible\|enabled\|hidden","timeout_ms":…}` | the page, with `waited: {for, selector, state, met, ms}` and the element's own answer beside it |
| `{"op":"tabs","action":"list\|new\|switch\|close","id":…,"url":"…"}` | `done` and the whole strip |
| `{"op":"find","query":"…","role":"…","limit":…}` | every node saying it, anywhere on the page |
| `{"op":"back"}` / `{"op":"forward"}` / `{"op":"reload"}`, with the same `wait_for` | the page the step landed on, with `history: {action, waited_for, met, ms}` |
| `{"op":"press","key":"Enter"}` | the page after the key, with `pressed` |
| `{"op":"click_selector","selector":"#go","nth":…,"timeout_ms":…}` | the window after a real click on that element's centre, with the page's answer about the element beside it |
| `{"op":"click_at","x":…,"y":…}` | the window after a real click there, with `clicked_at`, `point_space` and `point_device` |
| `{"op":"type","text":"…","selector":"…","timeout_ms":…}` | the page after the keys, with what the focused element says it holds now |
| `{"op":"fill","text":"…","selector":"…","timeout_ms":…}` | the same, the field emptied by keys first so it ends up saying exactly this |
| `{"op":"screenshot","path":"/abs/out.png"}` | `path`, `width`, `height`, `bytes` |
| `{"op":"status"}` | url, title, loading, vpn, tabs and the last errors — no tree walk, no wait |
| `{"op":"eval","expr":"document.title"}` | what the page's own script answered, as JSON, with `expr` and `value` |
| `{"op":"inspect","x":…,"y":…}` / `{"selector":"…","limit":…}` / `{"overlays":true}` | the hit-test stack at a point, the elements a selector matched, or what could be covering the window — each with its rect and computed styles |
| `{"op":"console","limit":…}` | the newest hundred lines the page logged, each with the script that said it |

- **A history step is the window's own.** `back`, `forward` and `reload` are also `{"op":"history","action":"back"}`,
  which is how a caller who read a tree names it, and go through the same `apply` as the window's Back, Forward and
  Reload buttons; a traversal is filed as one in the visited pages. The socket marks a load in flight *before* asking,
  so a reply waiting for `load` is never satisfied by the page being left, which still answers "complete" until Servo
  reports the new one.
- **`press` sends one key or one chord.** Twenty-six names — `Enter`, `Escape`, `Tab`, `Backspace`, `Delete`, `Home`,
  `End`, `PageUp`, `PageDown`, the four arrows, `Space` and `F1`..`F12` — a single character of any script (`é`, `ø`, `7`),
  or a chord with `Control`, `Alt`, `Shift` or `Meta` (`Control+a`, `Shift+Tab`, `Meta+c`), the names matched ignoring case
  ([`lucinanet_ax::parse_chord`]). Each becomes a real down and up to whatever the page has focused, with the modifiers
  carried, exactly as the window's own typing arrives; a lone modifier name and anything off the list are refused before
  the engine is asked, so the socket cannot drive a keystroke into another app. `Enter` is the one key that can spend: in a
  form field it submits the form, past the guarded button she would not have been offered — which is exactly the press
  the owner's OK is for, below.
- **`screenshot` is the frame the engine painted, not a picture of the screen.** The window's own pixels — the buffer
  the screen thread draws from, so no screen-recording permission, and no other window in it. It refuses (`no frame
  painted yet`) before the first frame, and the PNG is encoded after the buffer's lock is dropped: a 2560 x 1600 window
  costs a tenth of a second, and that lock is taken on every frame.
- **`status` answers from what the embedder mirrors, so it walks nothing.** Alongside the address, the load and the
  strip it carries the tunnel (`vpn`, mirrored from the pill's own `News::Vpn`) and up to twenty `recent_errors` — a
  page's uncaught exception or `console.error`, an engine error page, a dead pipeline — each capped to one short line of
  at most 1000 bytes, the same cap the error log uses. The panic log and the jank and memory lines stay in the log only:
  what reaches the socket is what went wrong with *this page*.
- **The deep ones answer what a tree never carries.** Script, layout and style belong to the embedder, so `eval`,
  `inspect` and the element tools go to it and come back the way a screenshot does — ten seconds on a reply channel,
  `eval_failed` or `inspect_failed` when the page will not say. Two spaces of CSS pixels exist on a page and a reply names
  which one it is in: a node's `bounds` are the *document's* (the whole page, from its own top-left), while an `inspect
  --at` point, a `click-at` point and a `getBoundingClientRect()` rect are the *window's* (from the corner the user is
  looking through). `scroll` in every reply is the document point sitting in that corner, so `document = window + scroll`
  is the only arithmetic between them, and `bounds_coordinate_space` says which of the two a number is. The toolbar above
  the page costs nothing to either: a `Cmd::Move` and a press are already relative to the page's own surface, and the one
  factor the engine applies is the web view's `device_pixels_per_css_pixel`, which carries the page's zoom with it.
- **`eval` runs one expression in the page** and answers with what it evaluated to: the engine's own `JSValue` tree
  turned into JSON field for field, every string in it capped to one short line of at most 1000 bytes like every other
  word a page wrote (a bundle that throws hands back its whole stack trace in one of these). What the page threw is the
  refusal's `why` — file, line and message — and not a bare failure, which is the difference between a clue and a shrug.
- **`inspect` asks the three questions a tree cannot answer**: why an element replies nothing, what is painted over it,
  what a class name actually matched. `x` and `y` give the hit-test stack there (`elementsFromPoint`, topmost first) —
  what a click at that point would really reach. A `selector` gives up to `limit` matches (16 by default, 256 at most),
  each with a 240-byte `outerHTML` snippet; a selector the page cannot parse throws, and the refusal says so in the
  page's own words. `overlays` gives the HTML elements that could be standing over the window: `position` `fixed`,
  `sticky` or `absolute` over half of it, or a `z-index` of 100 and above on a backdrop that is not transparent, never a
  `display: none` one. Each element comes with its rect, `position`, `z-index`, `backgroundColor`, `opacity`,
  `pointer-events`, `display` and `visibility`. That walk costs a style read per element on the page's own thread, so it
  stops at 2 000 elements and names 32 — the consent wall and the cookie banner are few, and a page with more is not one
  this answers usefully.
- **`click_at` is a real click at a point**, for the place a node id does not reach: the corner of a banner the tree
  never named. The point is the window's CSS pixel, the space `inspect` gives a rect in; the engine asks the page what
  stands there first (`elementsFromPoint`), so the reply names what was hit instead of what was hoped for, and carries
  `point_space` and `point_device` — the pixel the engine actually pressed. A point outside the window never reaches the
  page: it is refused with `out_of_viewport` and the window's size, and a negative one is `bad_request` at the socket.
  The press and release are sent exactly as the window's own pointer sends them, and the reply is the page as it is after,
  the way a `press` answers, so what moved is what shows.
- **An element can be named by the page's own means**: `click --selector <css> [--nth n]`, `type [--selector <css>]`,
  `fill --selector <css>`. Before any of them presses anything, the live page is asked what that selector is — how many it
  matched, which one was taken, its box and its centre, whether it is painted, enabled, focused, what is painted over it,
  whether that box moved between two looks — and the action goes to the element's own centre, not to a place a tree
  guessed. The answers are Playwright's actionability list, one refusal code each: `selector_not_found`,
  `selector_ambiguous` (more than one match and no `nth`, which is refused at once because a selector's meaning is not a
  state to wait out), `selector_out_of_range`, `not_visible`, `disabled`, `blocked_by` (with the blocker's own
  description), `out_of_viewport`, `not_stable`. Everything else on the list is a state, so it is waited for rather than
  refused: the wall that lifts is clicked in the moment it lifts.
- **A wait is woken by the page, never by a clock of ours.** `PageAx` mirrors what the embedder is *told* — a load, an
  address, a scroll, the strip — and a dialog a page puts up on its own is none of those. So a wait arms the page's own
  `MutationObserver` over its whole document and sleeps on the `Condvar` the mirror bumps on; the observer reports once per
  arming, in a console line the engine recognises and keeps out of every log, and the arming also answers whether the
  document already moved, which is a change that beat the sleep. `--state hidden` is the one state a missing element
  satisfies, since a page that took a dialog away leaves nothing for the selector to find. A `wait` that runs out is a
  refusal — `wait_timeout`, with the last look's answer and the `ms` it took — and not a `ok: true` with `met: false`
  behind it.
- **`type` and `fill` are keys, never a value written from script.** Every character is an `InputEvent::Keyboard` with
  `Key::Character` for it — `Smørrebrød æøå é` and an emoji go through the same door a keyboard does — so the page's own
  `input` and `change` handlers run and its framework's state is the one that ends up submitted. A `.value` set from
  `eval` is invisible to a page that listens, which is the difference between typing into a browser and painting a
  screenshot of one. `fill` is `type` after a select-all and a delete, so the field says exactly the text and not the text
  appended to what was already in it. The reply reads the focused element back and says what it holds.
- **`console` needs neither engine nor tree.** The embedder mirrors *every* level the page logs — `Log`, `Debug`, `Info`,
  `Warn`, `Error` — into the page as it arrives, newest last, the oldest falling off past 100. `status` still carries only
  the errors, so the `log` that says why a handler never ran is in this reply and nowhere else.
- **A page is read a screen at a time.** `viewport_snapshot` keeps the nodes crossing the window plus one screen above and
  below, and counts what it dropped as `offscreen_nodes`; `page_summary` says the title, url, origin, how far down the page
  is (`scroll_pct`), its headings and `total_nodes`. A node with no bounds of its own — every text run — goes or stays with
  the nearest ancestor that has them, so pruning never leaves an orphaned phrase. No viewport known means the top
  `max_lines` (200) nodes instead. The window is measured *from where the page is scrolled*: the embedder knows the size of
  the surface it paints into, in device pixels, and divides it by the same factor a click is scaled by; the origin comes
  from the page's own `scrollX`/`scrollY`, asked of the document whenever an agent asks something of it and mirrored into
  the reply's `viewport` and `scroll`. Measuring the window from the top of the document instead — which is what this
  mirror used to do — is how a button 59 pixels above the bottom of the window was labelled `(off screen)`, and
  why a text run shares the block that holds it rather than having no box of its own to be on screen with.
- **A node says what it is, in both currencies.** Every node in a `tree`, `json` or `find` reply carries `states`
  (`focused`, `checked`, `selected`, `expanded`, `disabled`, `readonly`, `required`, `hidden`) and `in_viewport`, beside
  stage B's `id`, `role`, `name`, `bounds` and `actions`, and as far of the DOM's identity as AccessKit carries one:
  `html_tag` and `class_name` (the `id` a node carries is the reference `act` takes, not the page's `id` attribute — a
  caller who wants the page's names uses a selector, which is what `click --selector` is for). A ticked box and an empty
  one are the same name and role, and a caller who cannot tell them apart clicks the wrong one; `states.checked` is read
  from the tree's own checked state, not from a label. The numbers come with the space they are in:
  `bounds_coordinate_space`, the `viewport` rectangle and the `scroll` are on the reply, so nothing has to be inferred from
  a coincidence of units.
- **`find` is not pruned.** It walks the whole tree, up to the 8192 nodes stage B allows a page, so the thing she is looking
  for turns up off-screen with `in_viewport: false` and the scroll-to-it action among its `actions`. A secret field's value
  is never in the answer, since the tree never held it.
- **A control that spends something is marked.** A button, link or menu item whose own label or value says send, pay,
  checkout, place an order, delete or sign out carries `guard: "jev_drive"`: the reply says what it is, and lucina-rs's guard
  still needs the owner's OK to press it. Page *text* about paying carries nothing — the mark is on what acts.
- **`wait_for` waits on the page, not on a clock**: `load` until no load is in flight, then the page's own quiet; `idle`
  until it has said nothing for a quarter second — a page with nothing to say already is, which is what the caller meant;
  `text` until the page says it, wherever it says it; and `wait --selector <css> --state …`, which asks the live page
  rather than the tree (`met` on the element's own answer beside it). `met: false` means the page never said so within
  `timeout_ms` (10 s by default, 60 s at most) — the reply is still the page, and no tool pretends a refusal is a success.
  The four budgets are the only clocks any of this runs on.
- **The embedder is the only source of what it knows.** `PageAx` is the one thing the socket's thread and the engine's share,
  so the address, whether a load is in flight, the window (`[scroll_x, scroll_y, width, height]` in the document's CSS
  pixels: the size through the scale factor from the embedder, the scroll from the page itself) and the tab strip are
  mirrored into the page as Servo reports them; `tabs` switches and closes through the same strip the window draws, and its
  numbers are the ones a person counts. Every mirrored change bumps a count and wakes the `Condvar` on it, which is what
  the waits above sleep on.
- Four refusals appear beside stage B's: `no_tab`, an address no open tab shows; `screenshot_failed` — no frame
  painted yet, or the path not writable; and `eval_failed` / `inspect_failed` — the page threw, was not ready for
  script, or gave no answer within the same ten seconds. A screenshot asks for nothing of the page, so it is the one
  tool whose failure is about the window. The element tools add the eight of Playwright's list above, `wait_timeout`, and
  three that are the page's or the engine's rather than the element's: `bad_selector` (a selector the page could not
  parse, refused at once because nothing on any page can ever match it), `not_focusable` and `probe_failed`. Every one of
  them answers `ok: false` with `error` and `why` beside it, and `lucinet-ctl` exits non-zero on all of them — including
  on a wait that timed out, which is the case a driver that only read `done` used to miss.

## Driving it from a shell: `lucinet-ctl`

`lucinet-ctl` (`crates/lucinanet-ax/src/bin/lucinet_ctl.rs`, the crate's one binary) is these requests with no code and no
GUI — for the owner at a terminal, and for an agent that reaches the browser through a shell rather than a tool binding:

```text
lucinet-ctl [--socket <path>] [--json] <command> [args]

  tree                              the page as Lucina reads it
  json                              the whole tree reply, with states and coordinate space
  status                            url, title, loading, vpn, tabs, last errors
  find <query> [--role <r>] [--limit <n>]
  act <id> <action> [value]         acts on the current tree
  navigate <url> [--wait load|idle|text] [--text <t>] [--timeout <ms>]
  back | forward | reload [--wait ...] [--text <t>] [--timeout <ms>]
  wait <load|idle|text> [text] [--timeout <ms>]
  wait --selector <css> [--state attached|visible|enabled|hidden] [--timeout <ms>]
  tabs list | new [url] | switch <id> | close <id>
  press <key>                       a named key, one character, or a chord
  click --selector <css> [--nth <n>] [--timeout <ms>]
  click-at <x> <y>                  a real click at a point, then the window after
  type [--selector <css>] [--nth <n>] <text>
  fill --selector <css> [--nth <n>] <text>
  screenshot <path.png>
  eval <expr>                       runs the expression in the page
  inspect --at <x>,<y>              the hit-test stack there, with rects and styles
  inspect --selector <css> [--limit <n>]
  inspect --overlays                what could be covering the window
  console [--limit <n>]             what the page logged, newest last

exit: 0 when the page said yes, 2 for a bad command line, 1 for any refusal or timeout
```

The `<x> <y>` of `inspect --at` and `click-at`, and the point an element click lands on, are the *window's* CSS pixels —
`getBoundingClientRect`'s space — while a node's `bounds` are the document's, and a reply names which is which. The keys
`press` takes, the two spaces and what the element tools ask of the page before they press anything are all in
`lucinet-ctl --help`, which is the same text on stderr and exit 0. `eval` and `inspect` are answered by the engine, which
owns script, layout and style, so they say what the tree alone never can.

The socket is `--socket <path>`, else `$LUCINANET_AX`, else — on a Mac — `~/Library/Application Support/LucinaNet/ax.sock`,
else the newest `*.sock` in `/run/lucina/ax` (Juno's directory of every app's adapter socket, the newest being the
instance that started last), else `~/.local/share/lucinanet/ax.sock`. The exit status is non-zero when LucinaNet refuses,
so a script branches on it; `--json` prints the whole reply for anything a human line would have to leave out. On Juno,
stage B's `lucina-ax tree <pid>` and `lucina-ax act …` still do the two of those that are stage B's.

## Her browsing rules, unchanged

The guard in lucina-rs still never offers labels that send, pay, place an order, delete, accept or sign out; a shopping
task stops at the checkout; she types no passwords or payment details (and here the engine refuses it too); sending or
buying needs the owner's OK; Jev's states hold facts only.

## Proofs

- `scripts/verify.sh` (through `verify-gate`): `verification/servo-ax.rs`, Servo's rules on the shipped file
  (`LUCINANET_SERVO` points it at another checkout). Mutations that leak a secret, allow `set_value` on one, advertise
  it, lift the string bound or allow an unknown action are each refused (`evidence/stage-f/`). The socket's rules are
  stage B's, proved in LucinaOS (`verify-gate -- scripts/verify-shipped.sh`).
- Servo: `components/servo/tests/accessibility.rs`, one process per test (Servo's options initialise once per process).
- LN-C177, in `crates/lucinanet-ax/src/tests.rs`: the eight actionability codes and the order they are read in, an
  element click that refuses to guess between matches, a wait woken by the page's own report rather than by its budget
  (`a_change_the_page_reports_is_a_reason_to_look_again`), keys sent as keyboard events with the page's `input` count as
  the witness, the window measured from where the page is scrolled (`an_element_in_the_window_is_not_off_screen`), and
  one test that every refusal answers `ok: false` with a code (`every_refusal_says_so_and_names_a_code`). In
  `crates/lucinanet-servo/src/engine.rs`: the arithmetic between window, document and device pixels, the page's four
  numbers as the mirror takes them, that no agent script carries a raw control byte, and that the watch the page is
  armed with reports the document and never a clock (`the_pages_watch_reports_the_document_and_never_a_clock`).
- `tests/web/lucinet-ctl-driver.sh`, with `tests/web/lucinet-ctl-driver.html`, is all of it end to end: a harness build
  (`tools/build-harness.sh`) runs offscreen at two device pixels per CSS pixel over a local fixture and the socket is the
  only thing between them. It needs `--bin` and `--ctl` (or `$LUCINANET_BIN`, beside which `lucinet-ctl` is looked for),
  refuses to run against a binary that is not a harness build, and exits with the number of checks that failed.

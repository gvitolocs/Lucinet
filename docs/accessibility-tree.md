# The page's accessibility tree, with actions

Stage F of LucinaOS `docs/research/juno-ai-native.md`: Lucina reads a web page as an AccessKit tree and acts on it by node
id, without page JavaScript, through the same tree format as Juno's own apps (stage B).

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
  state or attribute change (not style, class or data-*), so an animation tick costs nothing (patch 0035). On nezopt,
  Wikipedia's Rust article idle: Script 3% with the tree off, open, or being read; it was 40% being read before 0035.
- On Juno it listens on `/run/lucina/ax/<pid>.sock`, as every app. On a Mac it listens by default at `<profile>/ax.sock`
  — `~/Library/Application Support/LucinaNet/ax.sock` — because that machine is the owner's own and there is no
  `/run/lucina` for `lucina-devd` to find the app through; `lucinet-ctl` looks there. The file is `0600`: the engine
  clears any stale one before binding (a profile outlives the process, and a killed run leaves a path that binds as a
  socket nobody can reach), sets the mode after binding, and removes it through `lucinanet_ui::on_exit`. An incognito
  session gets none — a private window leaves no path on the disk, not even a socket's — and neither does a run with no
  profile directory. Elsewhere (nezopt) only with `LUCINANET_AX=<path>`, and that variable is read only in a `harness`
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

Twelve more requests, beside stage B's two (`crates/lucinanet-ax` answers them, `crates/lucinanet-servo` does what only the
embedder can). Each reply carries the page as it is then, so one round trip is something to read:

| Request | Answers |
|---|---|
| `{"op":"navigate","url":"…","wait_for":"load\|idle\|text","text":"…","timeout_ms":…}` | the loaded page, pruned, with `navigated: {url, waited_for, met, ms}` |
| `{"op":"wait","wait_for":"load\|idle\|text","text":"…","timeout_ms":…}` | the page, with `waited: {for, text, met, ms}` |
| `{"op":"tabs","action":"list\|new\|switch\|close","id":…,"url":"…"}` | `done` and the whole strip |
| `{"op":"find","query":"…","role":"…","limit":…}` | every node saying it, anywhere on the page |
| `{"op":"back"}` / `{"op":"forward"}` / `{"op":"reload"}`, with the same `wait_for` | the page the step landed on, with `history: {action, waited_for, met, ms}` |
| `{"op":"press","key":"Enter"}` | the page after the key, with `pressed` |
| `{"op":"screenshot","path":"/abs/out.png"}` | `path`, `width`, `height`, `bytes` |
| `{"op":"status"}` | url, title, loading, vpn, tabs and the last errors — no tree walk, no wait |
| `{"op":"eval","expr":"document.title"}` | what the page's own script answered, as JSON, with `expr` and `value` |
| `{"op":"inspect","x":…,"y":…}` / `{"selector":"…","limit":…}` / `{"overlays":true}` | the hit-test stack at a point, the elements a selector matched, or what could be covering the window — each with its rect and computed styles |
| `{"op":"click_at","x":…,"y":…}` | the window after a real click there, with `clicked_at` |
| `{"op":"console","limit":…}` | the newest hundred lines the page logged, each with the script that said it |

- **A history step is the window's own.** `back`, `forward` and `reload` are also `{"op":"history","action":"back"}`,
  which is how a caller who read a tree names it, and go through the same `apply` as the window's Back, Forward and
  Reload buttons; a traversal is filed as one in the visited pages. The socket marks a load in flight *before* asking,
  so a reply waiting for `load` is never satisfied by the page being left, which still answers "complete" until Servo
  reports the new one.
- **`press` sends one key, never a chord.** Nine names: `Enter`, `Escape`, `Tab`, `Backspace`, `ArrowUp`, `ArrowDown`,
  `ArrowLeft`, `ArrowRight`, `Space`, matched ignoring case. A down and an up with no code and no modifiers, to whatever
  the page has focused — as the window's own typing arrives. Anything else is refused before it reaches the engine, so
  the socket cannot drive `Cmd-S` or a keystroke into another app. `Enter` is the one of the nine that can spend: in a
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
- **The four deep ones answer what a tree never carries.** Script, layout and style belong to the embedder, so `eval`
  and `inspect` go to it and come back the way a screenshot does — ten seconds on a reply channel, `eval_failed` or
  `inspect_failed` when the page will not say. `<x> <y>` are always CSS pixels, the units a node's `bounds` are in.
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
  never named. Press and release, sent exactly as the window's own pointer sends them, scaled from CSS to device pixels
  by the web view's factor; the reply is the page as it is after, the way a `press` answers, so what moved is what
  shows.
- **`console` needs neither engine nor tree.** The embedder mirrors *every* level the page logs — `Log`, `Debug`, `Info`,
  `Warn`, `Error` — into the page as it arrives, newest last, the oldest falling off past 100. `status` still carries only
  the errors, so the `log` that says why a handler never ran is in this reply and nowhere else.
- **A page is read a screen at a time.** `viewport_snapshot` keeps the nodes crossing the window plus one screen above and
  below, and counts what it dropped as `offscreen_nodes`; `page_summary` says the title, url, origin, how far down the page
  is (`scroll_pct`), its headings and `total_nodes`. A node with no bounds of its own — every text run — goes or stays with
  the nearest ancestor that has them, so pruning never leaves an orphaned phrase. No viewport known means the top
  `max_lines` (200) nodes instead. Servo gives the embedder the window's size and no scroll offset, so the window is the
  document's top and `content_below` counts the distance to the lowest node: what is *below* is named, not guessed at.
- **`find` is not pruned.** It walks the whole tree, up to the 8192 nodes stage B allows a page, so the thing she is looking
  for turns up off-screen with `in_viewport: false` and the scroll-to-it action among its `actions`. A secret field's value
  is never in the answer, since the tree never held it.
- **A control that spends something is marked.** A button, link or menu item whose own label or value says send, pay,
  checkout, place an order, delete or sign out carries `guard: "jev_drive"`: the reply says what it is, and lucina-rs's guard
  still needs the owner's OK to press it. Page *text* about paying carries nothing — the mark is on what acts.
- **`wait_for` waits on the page, not on a clock**: `load` until no load is in flight, then the page's own quiet; `idle`
  until it has changed and then gone quiet for a quarter second; `text` until the page says it. `met: false` means the page
  never said so within `timeout_ms` (10 s by default, 60 s at most) — the reply is still the page, and no tool pretends a
  refusal is a success.
- **The embedder is the only source of what it knows.** `PageAx` is the one thing the socket's thread and the engine's share,
  so the address, whether a load is in flight, the window's size (device pixels through the scale factor, because the tree's
  bounds are CSS pixels) and the tab strip are mirrored into the page as Servo reports them; `tabs` switches and closes
  through the same strip the window draws, and its numbers are the ones a person counts.
- Four refusals appear beside stage B's: `no_tab`, an address no open tab shows; `screenshot_failed` — no frame
  painted yet, or the path not writable; and `eval_failed` / `inspect_failed` — the page threw, was not ready for
  script, or gave no answer within the same ten seconds. A screenshot asks for nothing of the page, so it is the one
  tool whose failure is about the window.

## Driving it from a shell: `lucinet-ctl`

`lucinet-ctl` (`crates/lucinanet-ax/src/bin/lucinet_ctl.rs`, the crate's one binary) is these requests with no code and no
GUI — for the owner at a terminal, and for an agent that reaches the browser through a shell rather than a tool binding:

```text
lucinet-ctl [--socket <path>] [--json] <command> [args]

  tree | json                 the page as Lucina reads it, or the whole reply
  status                      url, title, loading, vpn, tabs, last errors
  find <query> [--role r] [--limit n]
  act <id> <action> [value]   acts on the current tree (its version is fetched first)
  navigate <url> [--wait load|idle|text] [--text t] [--timeout ms]
  back | forward | reload | wait <load|idle|text> [text]
  tabs list | new [url] | switch <id> | close <id>
  press <key>                 one of the nine
  screenshot <path.png>
  eval <expr>                 runs the expression in the page, prints what it evaluated to
  inspect --at <x>,<y>        the hit-test stack there, with rects and computed styles
  inspect --selector <css> [--limit n]
  inspect --overlays          everything that could be covering the window
  click-at <x> <y>            a real click at a point, then the window as it is after
  console [--limit n]         what the page logged (the newest n lines)
```

The `<x> <y>` of `inspect --at` and `click-at` are CSS pixels, the same units a node's `bounds` carries. `eval` and
`inspect` are answered by the engine, which owns script, layout and style, so they say what the tree alone never can.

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

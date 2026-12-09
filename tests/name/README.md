# Visible names: nothing a person reads says "Servo" or "LucinaNet"

CO-C125 (CO-R250), finding 4 of `PLAY-CRASH.md`. The owner's words: *"its not serve enymore its
lucinaengine"*. The screenshot that started it said **"Servo crashed! Send failed (Disconnected)"**.

CO-R273, same owner, 17:40Z: *"its lucinet why you still write lucinanet"*. Build 46 still showed
the old browser name in the Finder, the menu bar and about:home. So **LucinaNet** became the second
banned name of this same check, and a `--bundle` mode was added for the release gate. The browser is
**Lucinet**; where a sentence names the engine it is **LucinaEngine**.

```
tests/name/check-visible-names.sh                      sweep the trees that ship text
tests/name/check-visible-names.sh -v                   also print what was allowlisted, and why
tests/name/check-visible-names.sh FILE|DIR...          scan given files (a directory is swept for
                                                       the same extensions the default walk uses)
tests/name/check-visible-names.sh --bundle PATH.app    a built Mac bundle: what Finder, the menu bar
                                                       and the permission prompts show
tests/name/test-check-visible-names.sh                 the check's own tests, on fixtures
```

Exit 0 = clean, 1 = violations (each printed as `file:line: "the string"`), 2 = usage error.
`sh` and `awk` only: no build, no network, no display, so it belongs in a fast tier.

## Where this runs

There is no aggregate runner in this repository, and `.lucina/pipeline.toml` makes the merge gate
**diffgate only** (`cargo = "off"`: a `cargo check` here compiles all of Servo and blows the
10-minute limit). The tier a build-free check belongs to is therefore the one `tests/harness-gate/`
uses: the commands a person runs before pushing, cited by `docs/release-checklist.md`. Both places
say so now:

* `docs/release-checklist.md` step 0 — `sh tests/name/test-check-visible-names.sh` then
  `sh tests/name/check-visible-names.sh`, before anything is pushed or installed;
* `docs/release-checklist.md` step 3 — `--bundle` on the staged `.app`;
* `tools/release/README.md` — the same two lines next to `check-release-binary.sh`.

It is **not** wired into `scripts/mac-build-agent/build-agent.sh`, whose post-build muted checks
would otherwise be its natural home: `scripts/mac-build-agent/tests/test-flow.sh:39` asserts the
exact list of checks the agent runs, and an existing test's expectation is not this change's to edit.
Adding it there is a one-line change to `agent-checks.conf` plus that test, for CO.

## What counts

Only text a person can read:

- the **content of a string literal** in `crates/`, `ios/`, `packaging/`, `assets/`,
  `blitz/`, `raster/`, `swgl/` (`.rs`, `.swift`, `.c`, `.h`, `.m`, `.mm`);
- the same in shipped **`.js` / `.css`**, single quotes included;
- **element text and attribute values** in `.html`, `.xml`, `.plist`, `.plist.in`, `.strings`,
  `.xib`, `.storyboard`, `.svg` — this is where `CFBundleDisplayName` and a permission prompt live;
- the **values** of `manifest.app`, the home-screen entry (its `title` is what Juno draws).

Rust **raw strings are followed across lines**, which is how the app writes its own pages:
`about:home` is one `r#"..."#` (`crates/lucinanet-servo/src/home.rs:195`), so a `<h1>Servo</h1>`
added there tomorrow is a hit. Comments and code are not strings, so `use servo::...`, crate and
module names, paths, feature keys, env variables and log targets are not reported — renaming those
is a different change with its own plan.

## The second name, and why it is matched as a word

`Servo` is matched anywhere inside a string, as it always was. `LucinaNet` is matched as a **word**,
in any case (`LucinaNet`, `Lucinanet`, `LUCINANET`): the characters on either side may not be a
letter, a digit, `_` or `-`. This is the whole reason the second name did not need an entry per file.
The internals keep the word inside a longer one — `lucinanet-ui`, `LucinaNet-servo`, `LUCINANET_SHARE`,
`lucinanet-bin`, `mod lucinanet_ax` — so they are not text and are never reported, and what *is*
caught is a label: `Welcome to LucinaNet`, `About LucinaNet`, the window title `LucinaNet`, the folder
`LucinaNet.app`, the last segment of a bundle id, and `LucinaNet is built on Servo` (one string,
reported once, naming both).

## The allowlists

One file per banned name, so that an exception can be read as a decision about that name:
`servo-allowlist.txt` (`--allowlist`) and `lucinanet-allowlist.txt` (`--lucinanet-allowlist`);
`--allowlist -` switches a name's exceptions off, which is how the fixtures are tested.

`servo-allowlist.txt`, one `<ERE> :: reason` per line. A pattern is tried against the string
content; only one that spells `[|]` — the form `<path>[|]<content>` — is tried against the path as
well, which is how an exception gets pinned to one file. Pin what you can: before that rule existed,
the entry `lucinanet-servo` matched the *path* of every file under `crates/lucinanet-servo/`, so any
label written there excused itself. `fixtures/lucinanet-servo/page.rs` is that hole, kept as a
regression. A line with no reason is refused (exit 2) — the file is a record of decisions, not a way
to make a finding quiet. It is CO-R250's file untouched: 8 entries, 22 strings of the tree's 235.

`lucinanet-allowlist.txt` holds 26 entries carrying 213 strings, in six classes, each with its
reason: the executable's
own name where a log or usage line starts with it; the bundle identifiers; the folders that hold a
person's cookies, sign-ins and logs; install paths; one-machine fields the frame-log parser and the
User-Agent carry; and the **test data** a suite hands in. The three lowercase rules are anchored at the
**start** of the string (`^lucinanet:`, `^lucinanet[ ]`, `^lucinanet$`) precisely so that a
capitalised label can never hide behind them: the token `lucinanet` as a whole string is the command,
`LucinaNet` as a whole string is still a finding. `fixtures/lucinanet/` proves both sides.

The install-path class is the one a rename tempts a person to delete. `/Apps/LucinaNet.app/Contents/...` in
`crates/lucinanet-ui/src/fonts.rs` is the **LucinaOS** install tree, not the Mac bundle: the module derives the
font directory from the executable's own path (`install_font_dir`), so those strings are the layout a test hands
in, and the Mac rename needs nothing there. `package-macos.sh` takes its `.icns` stem from `--output`, which is
how the release bundle and its icon came to say Lucinet in one change.

Renaming a bundle id or a profile folder is a **separate change with a tested migration** — do it
here and the owner loses their cookies and sign-ins. `--bundle` is the gate that makes the shipped
bundle say Lucinet without touching those keys.

## The bundle mode

`--bundle path/to/Lucinet.app` checks the built thing rather than the tree, because after the packager fills
`@ICON_FILE@` and `@BUNDLE_ID@` — and after Xcode fills `$(PRODUCT_NAME)` on iOS — the sources no longer say
what a person reads:

* the folder is `Lucinet.app` (Finder draws that name);
* `CFBundleName` and `CFBundleDisplayName` are both `Lucinet`;
* `NSHumanReadableCopyright`, every `NS*UsageDescription` and every `.strings` **value** under
  `Contents/Resources` carry neither banned name;
* `CFBundleIdentifier` is exempt — a reverse-DNS key, not text, and renaming it strands the app's
  own preferences — and `-v` prints that exemption rather than passing it quietly.

`/usr/libexec/PlistBuddy` is used when it exists; `VISIBLE_NAMES_PLIST=awk` forces the awk reader,
which is the only one nezopt has, so the same fixtures are proven under both.

## What the sweep found, and what it did not

One person-visible string said Servo, and it is fixed:

- `crates/lucinanet-ax/src/lib.rs` — the refusal `"no such action in Servo"` now names
  **LucinaEngine**. It is what the accessibility socket answers with, so it reaches the agent's
  transcript and anyone driving `axctl`.

Two names stay, recorded in the allowlist rather than hidden:

- `Source::toolkit = "servo"` (`crates/lucinanet-ax/src/lib.rs:350`) is an identifier in the class of
  a log target — compared by `lucina-ax` beside `web: true` (`docs/accessibility-tree.md:55`) and
  never drawn. **CO decides whether the token renames too**; it is the closest thing in this repo to
  the User-Agent, which this task leaves alone.
- `"servo built"` (`crates/lucinanet-servo/src/engine.rs:1485`) is a `phase()` timing label that
  `eprintln`s only while the timing switch is on: a log line, not app text.

The User-Agent already says `LucinaNet/0.1` and nothing else
(`crates/lucinanet-ui/src/platform.rs:47`), so no Servo ships there from this repo. CO-R273 left the
token as it found it — sites choose what to serve from a UA — and pinned it, with that reason, in
`lucinanet-allowlist.txt`. Whether it renames is CO's call.

## What CO-R273 renamed

Every string the sweep reported has been changed, not allowlisted, unless it is in one of the six
classes above. Person-visible, in order of how often a person meets it: the window title
(`crates/lucinanet-ui/src/lib.rs:1226`), about:home's `<title>`, brand line and hint
(`crates/lucinanet-servo/src/home.rs`), the session-error page and its plain-text twin, the clear
confirmation, the daily digest's heading and its all-clear line (`crates/lucinanet-errlog/`),
`Kind::EnginePanic`'s row label — which names the engine, so it is **LucinaEngine fault**
(`model.rs:71`) — the AX app-intent refusal, the `soft.rs` panic message, `manifest.app`'s `title`,
`packaging/macos/Info.plist.in`'s two name keys and the `<title>`/`<desc>` of the five logos.

Round 1 left five **oracles** — `crates/lucinanet-ax/src/tests.rs:643`,
`crates/lucinanet-errlog/src/tests.rs:814` (the page heading), `:1375` (the fault row), `:1424` (the
digest title) and `crates/lucinanet-servo/src/home.rs:316` (the brand line) — asserting the old
wording, RED by design, because an existing test's expectation is not a rename's to edit. **CO
sanctioned them** in round 2: the visible name is the owner's order, so those five now assert the new
text, and the five allowlist pins that were holding them went in the same commit. What the file still
pins is data, not wording: `:1116`'s negative assertion about a phrase no string of this tree holds
in either spelling, and the titles `visits.rs:396` and `browser.rs` invent for a page.

**The words in the screenshot are not in this repo.** `crates/lucinanet-ui/src/browser.rs:2264`
draws its own heading, `"This page crashed"`, then the engine's reason **verbatim** (`:2265`), and
`about:home`/`about:errors` are written here in LucinaNet's voice. So "Servo crashed!" and
`Send failed (Disconnected)` arrive as the engine's own text: `PLAY-CRASH.md:23` points them at
LucinaNet-servo's `components/default-resources/resources/crash.html` and at `servo_constellation`.
This worktree cannot read that repo, so those two pointers are the evidence on record, not something
this check verified — and they are finding 3's fix in CO's worktree, not this one's. What CO-C125
owes is the sentence above: the app repo now has no visible Servo of its own, and the gate keeps it
that way.

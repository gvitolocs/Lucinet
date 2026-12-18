# github-home: the signed-out https://github.com/ home paints its chrome and an empty body

Task `github-home`, branch `github-home` off main `4386f27`, host the build host x86_64.
Binary: `~/scratch/lucinanet/github-home/lucinanet-servo`, a copy of `~/scratch/lucinanet/pin-glue5/lucinanet-servo-glue5`
of 2026-11-13 20:03, 145194784 bytes, sha256 `3ba0f8560d9213356037e4429457397a8181ea0e26b4305753a14546c13b8728` —
the same binary the 30-site sweep ran, so the sweep's frame reproduces here.
All renders 1366x900, `LUCINANET_PROFILE_DIR=none` (no cookies, no profile, signed out), plain GETs, no credentials.
Tracers live in `~/scratch/lucinanet/github-home/harness/` and are not part of the repo.

## The cause, in one line

Nothing is missing and nothing is thrown: GitHub server-renders the whole home inside `<react-app>` with the hero at
inline `style="opacity:0"`, and **only React's first client render clears it** — and that render runs here as one
uninterrupted **7.9 s, 11.2 s, 12.3 s** task on the script thread (three runs). A snapshot taken before it ends shows
the header, which is not opacity-gated, and an empty body. It is a timing race, not a gap.

## What the signed-out home actually is (so "the feed needs login" is ruled out)

`curl -s -A 'Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0' https://github.com/` → HTTP 200,
525852 bytes, `<body class="logged-out env-production page-responsive">`, title "GitHub · Change is constant. GitHub
keeps you ahead." It is a **marketing page**, not a dashboard. There is no `/dashboard-feed` request and no
`include-fragment` for it, because a signed-out visitor has no dashboard.

Its structure:

```text
<main class="font-mktg">
  <react-app app-name="landing-pages" initial-path="/home"
             style="display: block; min-height: calc(100vh - 64px);"
             data-attempted-ssr="true" data-ssr="true" data-lazy="false">
    <script type="application/json" data-target="react-app.embeddedData">   (137 KB Contentful JSON)
    <div data-target="react-app.reactRoot">                                  (241109 B of server-rendered markup)
```

Class inventory of that server-rendered markup: `Cell` ×200, `DataMarquee` ×121, `ColorDivider` ×48,
`FeatureGrid` ×48, `RepositoryPanel`/`RepositoryContent`/`RepositoryName`/`RepositoryDescription`/`RepositoryStars`
×12 each, `Intro` ×13, `HeroSequence`, `SignUpForm` ×10, `TestimonialsSection` ×9, `CustomerStory` ×9.

So **the live activity feed — "repo forked from …", "repo starred …", "branch merged …" — is server-rendered** and is
in the bytes the anonymous visitor is sent. Nothing on this page needs an account. Exactly two elements ship with
inline `opacity:0`: `.Intro__content__klpGdB` (the hero text and sign-up box) and `.Intro__mona__Wywr6D` (the ducky).

## Renders, no probe, 1366x900

| `LUCINANET_RENDER_QUIET_MS` | max | settled after load | frames | PNG bytes | verdict |
|---|---|---|---|---|---|
| 8000 | 12000 | 9136 ms | 9 | 15385 | chrome only, body empty — `home.quiet8000.blank.png` |
| 12000 | 12000 | 12049 ms | 35 | 77898 | hero, sign-up, feed painted |
| 15000 | 15000 | 15009 ms | 83 | 82377 | hero, sign-up, feed painted — `home.quiet16000.painted.png` |
| 20000 | 20000 | 20028 ms | 244 | 78377 | hero, sign-up, feed painted |

The sweep's own line, from `~/scratch/sites30/runs/2026-11-13/sites/github-home.err`:
`render: settled 1587 ms after load (6 frames, quiet 1500 ms, at most 12000 ms)` — the **default** window, which lands
5–10 s before the reveal every time. The control `/github/gitignore` on the same binary and window paints fully
(`repo-gitignore.png`, 164697 bytes) because a repo page is not React-hydrated and carries no opacity-gated content.

## The blank frame is a race, measured

Five renders at the window this task was asked to use (quiet 8000, max 12000), no probe:

| run | settled after load | PNG bytes |
|---|---|---|
| 1 | 12022 ms | 79939 painted |
| 2 | 12011 ms | 80535 painted |
| 3 | **8227 ms** | **15383 blank** |
| 4 | 12003 ms | 81526 painted |
| 5 | 12011 ms | 81606 painted |

Runs 1, 2, 4, 5 ran out the 12 s ceiling and so snapshotted after the reveal. Run 3 is the one the report saw: the
page painted **no frame for the whole 8 s quiet window** — because its script thread was blocked — so the harness
declared it settled at 8227 ms and captured the empty body. That is the mechanism, and it is why the frame is
reported as empty "with no log line": at that instant the page had genuinely done nothing observable.

## What the probes read (five tracers, `LUCINANET_USER_JS`)

Nothing fails. `~/scratch/lucinanet/github-home/harness/`:

* **absent web APIs** on this build: `WebAssembly`, `Element.prototype.animate`, `Animation`,
  `navigator.serviceWorker`, `navigator.connection`, `navigator.userAgentData`, `Element.prototype.setInternals`,
  `Internals`, `importScripts`, `HTMLInputElement.prototype.showPicker`, `FencedFrameConfig`. None of them is what
  stops this page — the reveal happens anyway, and `ResizeObserver`, `IntersectionObserver`, `MutationObserver`,
  `structuredClone`, `ReadableStream`, `CompressionStream`, `EventSource`, `requestIdleCallback`, `scheduler` and
  `CSS` are all present. `CSS.supports("selector(:has(*))")` is `false`, which costs the page stylesheet rules —
  quantified under "Also true on this page", and not the feed.
* **custom elements**: `customElements.define` ran 70–71 times (`include-fragment`, `live-region`, `details-menu`,
  `tool-tip`, `relative-time`, `select-panel`, `turbo-frame`, …). `react-app` **is registered and upgraded**:
  `ctor=eq registered=yes attempted-ssr=true ssr=true`. No element that matters never upgraded.
* **network**: `fetch` 0 calls and `XMLHttpRequest` 0 calls across the entire boot. There is no hung request to
  blame, because the marketing home asks for nothing beyond its own assets.
* **errors**: no unhandled rejection. One uncaught error, and it is the page's own, not ours:
  `Error: Hero video failed to load (media error 4).` at `landing-pages-…js:426:105981` in `hE`, called from
  `react-dom-client-…js:1:154598`. The hero is
  `<video class="HeroSequence__video" src="…/hero-light-402fcc3b21efb4cd.mp4" muted playsInline preload="metadata">`
  and that file genuinely is HEVC — `ffprobe` on the fetched bytes: `codec_name=hevc profile=Main 2560x1726`, one
  `hvc1` box — which is what the engine itself says: `lucinanet-media: H.265 video is not playable on this laptop
  without the server converting it`. **The video is not the gate**: stripping its `src` at t=54 ms left the reveal at
  10722 ms, unchanged.
* **the DOM was never empty**: `main` measured `rect=1366x7230@0,68`, `textChars=142077`, `html=378333` at every
  sample, including the ones where the PNG was blank. The content is laid out and invisible.
* **the reveal itself**: `.Intro__content__klpGdB` went `inline="opacity:0"` → `"opacity: 0;"` (React re-rendered it)
  → `""`, computed opacity 0 → 1, at t=11384 ms.

## Where the 8–12 s goes

* A MessageChannel ping measured one gap of **7804 ms** beginning right after `load` (which fired at 2385 ms).
  A setTimeout ladder measured the longest blocking task at **7931 ms, 11240 ms, 12339 ms** in three runs.
* It is **not** DOM, CSS or layout. Wall-clock accounting over the whole boot of every DOM call the page makes:
  `querySelector n=35419 ms=71`, `querySelectorAll n=548 ms=37`, `getBoundingClientRect n=69 ms=42`,
  `offsetHeight n=15 ms=34`, `appendChild n=1420 ms=18`, `setAttribute n=2713 ms=13`, `createElement n=1147 ms=13`,
  `addEventListener n=1212 ms=1`, `attachShadow n=26 ms=0` — about **200 ms in total**.
* It **is** React. Refusing `customElements.define("react-app", …)` while leaving all 2084 server-rendered elements
  in place removes the stall completely — the 3/6/9/12/15 s timers then fire at 3362/6002/9006/12003/15014 ms, on
  time — and the hero never reveals (`introOp` stays 0). Only React's render clears the opacity, and only React's
  render costs the 8 s.
* Raw throughput on this probe build, `file://` benchmark: closure calls 1.87 M/s, object property chain 2.30 M/s,
  string concat 1.96 M/s, `Map` set/get 1.69 M/s, object spread 1.52 M/s, try/catch+throw 1.38 M/s, `JSON.parse` of
  181 KB 11.2 ms each. Interpreter-only, exactly the state `docs/js-jit-plan.md` describes as "today this layer is
  Brimstone's parser, bytecode generator and interpreter".

## Also true on this page, and not the cause

The stylesheet the parser rejects is separate from the stall — the reveal happens and the feed paints with all of it
dropped (`06-css-selector-rejections.log`). **482 rules** fail to parse on the home, 262 on the repo page: 235 with
`:has(`, 83 `@container` at-rules, 79 `::-webkit-*`, 5 `::-moz-selection`. None of the rejected selectors gates the
activity feed — the only feed-adjacent one is the customer logo strip's
`.LogoSuite__logobar-marquee:has(:focus-visible) …`. It costs the page hover/focus affordances and container-query
layouts, so it is a real engine gap worth its own lane, but it is not why the sweep saw an empty body.

## Classification

| # | finding | owner |
|---|---|---|
| 1 | React 19 hydrate + first client render of a 241 KB / ~2000-element tree is one 8–12 s task on the script thread | **engine fork / JS throughput** — `docs/js-jit-plan.md` layers 1 and 2. Not a lane fix. |
| 2 | `settled()` (`crates/lucinanet-ui/src/lib.rs:258`) reads "no frame for quiet ms" as done, and cannot tell a finished page from a blocked one, because a blocked script thread paints no frames. Default quiet 1500 always loses the race; quiet 8000 lost it in 1 of 5 runs | **harness**, the lead's call — changing it changes every page's cost, so it is asked for, not done here |
| 3 | no absent global, no failed upgrade, no rejected promise, no failed module | **not LucinaJS** |
| 4 | 0 fetch and 0 XHR; every asset 200/206 | **not network** |
| 5 | the signed-out home is a marketing page whose feed is server-rendered and does paint | **not login-gating** |
| 6 | the hero `<video>` is HEVC and unplayable here; the page's own handler throws on it | **media**, pre-existing and documented, and not what hides the feed |

## The ask

1. `tests/web/github-home.sh` is the measurable case. It passes today only because it is given `quiet 16000 / max
   24000`; at the sweep's default it fails. A 5× cut in script-thread JS throughput would let the default window span
   the boot. If `docs/js-jit-plan.md` layer 1 (native React, ahead of time) lands, this page stops being slow
   entirely rather than becoming less slow: it is one React tree and nothing else.
2. For the harness: a "the document is still working" signal in the settle rule would be worth more than a longer
   default window, because the failure mode is specifically that a blocked page looks quiet.

## Proof

* `home.quiet8000.blank.png` — the reported frame: nav (Products / Developers / Businesses / Resources / Pricing),
  Search, Sign in, Sign up and the gradient strip paint; the hero area is blank because its inline `opacity:0` is
  still in force; and the feed row along the bottom shows only empty grey cell placeholders, no text in any of them.
  That is the report reproduced exactly — "chrome paints, the feed area stays empty".
* `home.quiet16000.painted.png` — the same page, same binary, same profile, a window that spans the render: the
  Universe '26 Recap pill, "Software still starts with you", the e-mail field and "Sign up for GitHub", "Download
  GitHub Copilot app", the ducky, and the live activity feed painted along the bottom — "push from Kaka20040226",
  "repo forked from godswillesago", "pull request from dependabot[bot]", "repo starred by juanb…". The feed is live,
  so the cells differ between runs; what is being scored is that they have boxes at all.
* `repo-gitignore.png` — the control, painted at both windows.
* Gate output, `~/scratch/lucinanet/github-home/out/gate-final.txt`:

```text
github-home: signed-out https://github.com/ home, settle quiet 16000 ms at most 24000 ms
  home: PASS page=home ok=1 upgraded=1 heroOp=1 heroBox=1108x383 feedKids=1 feedBox=1366x109 cells=15 panelBox=184x83 mainBox=1366x7380 rootKids=3 els=2009 ready=complete
github-home: control, the repo page /github/gitignore
  repo: PASS mainKids=15 mainBox=1366x9944 els=5599 bodyBox=1366x10126
  home-short: png 81697 bytes, ghhome VERDICT page=home ok=0 upgraded=1 heroOp=0 ... mainBox=1366x7380 (not scored)
github-home: PASS -- on the home the hero is opaque and the feed painted boxes; the control painted too
```

`ok=0 upgraded=1 heroOp=0` with `mainBox=1366x7380` on the reference shot is the failure in one line: React is
registered, the document is fully laid out, and the hero is still transparent because the render had not run when
the snapshot was taken.

## What this lane changed

Nothing in the browser. `crates/lucinanet-servo/src/compat.js` and `crates/lucinanet-servo/src/engine.rs` are
untouched: the cause is clear but
it is a JS-throughput gap in the engine fork plus a settle-rule gap in the harness, and neither is the "clear and
small" fix the brief allows a lane to make. What is committed is the gate that measures it —
`tests/web/github-home.sh` and `tests/web/github-home-check.js` — and this write-up. `diffgate` is clean.
`check-darwin` is not applicable: the touched files are shell and JavaScript, no Rust, so there is no native surface
to re-check on the Mac. `verify-gate` was not queued either — `scripts/verify.sh` runs the Verus proofs over
`verification/*.rs`, and the commit adds only `tests/web/*` and `evidence/github-home/*`: no `.rs`, no `Cargo.toml`,
no proof input, so it cannot reach anything that gate checks. The lane does not merge, so it leaves the single proof
slot to the lanes that can.

## Files here

| file | what it is |
|---|---|
| `00-INDEX.txt` | the binary and its sha256, and how to read the probe timestamps |
| `01/02/03-gate-*.log` | the gate's three renders, verbatim: home PASS, repo control, short-window reference |
| `04-settle-windows.log` | bare renders at quiet 8000/12000/15000/20000 — the frame count that gives the game away |
| `05-variance.log` | five identical quiet-8000 renders: 4 painted (≈80 KB), 1 blank (15 KB) |
| `06-css-selector-rejections.log` | the 482 rejected rules, by kind, and the one feed-adjacent among them |
| `07-probe-api-surface.log` | absent globals, `CSS.supports`, `fetches=0`, the upgrade reading, the only uncaught error |
| `08-probe-reveal-timeline.log` | MessageChannel gaps + the three-stage inline-opacity flip at t=11384 |
| `09-probe-dom-api-cost.log` | wall-clock per DOM API across the boot, and `introOp` flipping 0→1 between rows |
| `10-probe-attribution.log` | the three longest-task runs, the refused `react-app` define, the stripped video |
| `home.quiet8000.blank.png` | the reported frame |
| `home.quiet16000.painted.png` | the same page with a window that spans the render |
| `repo-gitignore.png` | the control, painted |

Full logs and the ten probe scripts stay in `~/scratch/lucinanet/github-home/` (`logs/`, `harness/`, `out/`, `png/`);
the probes are deliberately not in the repo — `tests/web/github-home-check.js` is the one that is.

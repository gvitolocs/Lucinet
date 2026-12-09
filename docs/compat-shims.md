# Compat shims: web APIs the engine does not have yet

LucinaJS implements some web APIs and not others, and a page that calls a missing one at script load stops there.
`crates/lucinanet-servo/src/compat.js` is a plain script the engine injects as a user script at **document start, in
every frame, before the page's own scripts and before `LUCINANET_USER_JS` (a harness build only, `docs/harness-doors.md`)** (engine.rs, next to the user content
manager). It defines each API **only where the engine has none**, so a real implementation is never overridden; the one
member it takes over rather than fills in is `Element.prototype.animate`, and it does that behind a probe that hands
every call back to the engine as soon as the engine's own version proves it works (LN-C063, below).
`LUCINANET_COMPAT_SHIMS=0` leaves every page exactly as it was. The script is ES5-level syntax on purpose (no arrow,
`class`, template string or block scoping): LucinaJS parses the file as one script, so one construct it would reject
takes the whole shim down, and only a page run shows that.

| What | What it does | What it does not do |
|---|---|---|
| `requestIdleCallback` / `cancelIdleCallback` | The callback runs on the ordinary timer queue about 1 ms later with `{didTimeout: false, timeRemaining: () => max(0, 50 - elapsed)}`; the id it returns cancels | There is no idle period to fill: `timeout` is accepted and never needed, `didTimeout` is always false, and work a page queues for idle time runs early instead of late |
| `scheduler.postTask(fn, {delay, signal, priority})` / `scheduler.yield()` | A promise per task on the timer queue, honouring `delay` and an `AbortSignal` (aborted before the task runs: rejects with `AbortError`; after it ran: the settled promise is left alone). A task that throws rejects its promise | One queue, so `priority` is accepted and means nothing |
| `PerformanceObserver.supportedEntryTypes`, `observe()` | Where the engine has no `supportedEntryTypes` it becomes `['mark', 'measure', 'resource', 'navigation', 'paint']`, and an `observe()` for a type outside that list is dropped here instead of reaching the engine | The engine has its own list and it is kept: measured, it answers eight types (`container`, `largest-contentful-paint`, `mark`, `measure`, `navigation`, `paint`, `resource`, `visibility-state`), and the filter reads *that* list per call, so nothing it does deliver is silenced. Its own `observe()` still runs every supported type; nothing new is measured. An unsupported `observe()` threw `InvalidModificationError` and logged `Warn: No valid entry type provided to observe()`, several times on a YouTube page |
| `document.all` | **Not a shim any more.** The pinned engine carries the real `HTMLAllCollection` object, so nothing here defines it — see the next section | Nothing: the row is kept only to say where the interim shim went |
| `Element.prototype.animate` | A Web Animations fallback **behind a probe**: the first call asks the engine's own `animate` whether it changes what style computes, and if it does every call goes straight through from then on. Where it does not — the stub today — the keyframes are written onto the element's own `style`: `duration: 0, fill: "forwards"` lands the last keyframe on the spot, a timed one lands it when its `delay + duration` timer fires, and a fill that keeps nothing puts the inline style back. `getAnimations` reports what this is running | It is not a timeline. Nothing is interpolated between keyframes (an element jumps from its own style to the end keyframe), a keyframe's `offset` / `easing` / `composite` are read as metadata and never written as style, `playbackRate` is carried and ignored, `iterations` is honoured only for where the animation ends, and what comes back is a plain object, so `el.animate(…) instanceof Animation` is false. See the section below |
| `Element.prototype.getAnimations` / `Document.prototype.getAnimations` | The fallback animations this file is running for that target (an element's own, the document's whole set), plus the engine's own list where the engine has one — and `[]` while nothing animates, the answer for a page that reads animations at script load instead of getting a `TypeError` | An animation the *engine* is running is only as good as the engine's own `animate` (which is the stub the row above works around), and an element that has finished with nothing filled off it is no longer listed |
| `document.queryCommandState` / `queryCommandSupported` / `queryCommandEnabled` / `queryCommandValue` | The engine has no `execCommand` family and `www.deepl.com` calls `queryCommandState` 8× at load; here state, supported and enabled are `false` and a value is `""` | No command is reported as on or supported, so a rich-text toolbar built on these shows everything off — it stops throwing, it does not start working |
| `navigator.serviceWorker.getRegistrations` | Resolves to `Promise.resolve([])` where the container lacks the method — on `ServiceWorkerContainer.prototype`, or on the instance itself if `navigator.serviceWorker` is a plain object (`pokoin.com`, 1×) | There are no registrations to return, and no other container member (`register`, `getRegistration`, the `ready` promise) is shimmed — a page that awaits only this stops throwing |

## `document.all`: the engine has it, since this pin

The engine pinned here, LucinaNet-servo `engine-next` at `40c0ff93cec46c2b962dac7273f75fa6b2f0e7e3`, carries `HTMLAllCollection`
and the `[[IsHTMLDDA]]` object itself, so `document.all` is the real thing: falsy, `typeof` it is `"undefined"`, and never `=== undefined` on any host. (flaw fl-ca10a8e8)
The interim `compat.js` shim of it, with its `allHostSuffixes` host list, is removed; the sanitizer guard it stood in for stood down by itself the moment `document.all === undefined` stopped being true.

## Measured and dropped: `Animation` and `Element.prototype.animate`

These were shimmed, measured on youtube.com, and taken out again. Do not put them back without the numbers below.
What is added further down is *not* a reversal of this row: the row is about *naming* the API at document start, and the
name `Animation` is still not defined anywhere in the file. The new section changes what a call to the member the engine
already advertises does, which no run below tested.

With an `Animation` shim the page no longer threw `ReferenceError: Animation is not defined`
(`kevlar_base_module…:12331:612`) — it threw `ReferenceError: KeyframeEffect is not defined` (`…:3878:28`) one Web
Animations call later, because a shim that answers `typeof Animation == "function"` at document start also preempts
the page's own fallback: YouTube feature-tests `Animation` and, finding none, loads
`jsbin/web-animations-next-lite.min.vf`, which defines `Animation` and `KeyframeEffect` together. Measured with that
shim in place, the polyfill was requested in the runs without it and in none of the runs with it. Half a Web
Animations API is worse than none, and the visible result was identical either way (no result row is stamped in any
run), so the shim is gone and `Animation` and `KeyframeEffect` are left exactly as the engine has them; with the shim
removed the polyfill is back on both sides of the comparison, subject only to which end of its own race a run lands on
(table below).

A complete Web Animations shim — `Animation` plus `KeyframeEffect` plus `document.timeline`, or nothing — is the shape
that would be worth adding, and it is still not what this file does. What LN-C063 adds is the other half of the
distinction: those three names stay untouched, and the member the engine already advertises gets the behaviour it is
missing. That is the section two below, and none of the numbers here were taken with it in place.

### 2026-11-17: it is not a shim's job after all — the engine's own pref, flipped

The engine has always had the complete shape behind a preference that was off here: `dom_web_animations_enabled` gates
`Animation`, `KeyframeEffect`, `AnimationEffect` and the `animate()` member of `Animatable` together, in one place, so
they arrive together or not at all. It is now in `WEB_FEATURES` (`crates/lucinanet-servo/src/engine.rs`), the app-side
list this repo already keeps over Servo's defaults — no engine patch, and `LUCINANET_PREFS=dom_web_animations_enabled=false`
still puts any one run back the way it was.

Whether that is the row's cure is only decidable on the runs where the page's own loader loses its race, because that is
the only condition the row appears in. Eight runs each way on the search page, same binary:

| side | runs | polyfill requested | polyfill not requested | `Animation is not defined` among the not-requested | among the requested |
|---|---|---|---|---|---|
| pref off | 8 | 6 | 2 | **2 of 2** | 0 of 6 |
| pref on | 8 | 3 | 5 | **0 of 5** | 0 of 3 |

`ReferenceError: KeyframeEffect is not defined` — the failure this section is about — is in neither side's logs, and the
picture column does not move (0.33 % of the frame between the sides, against 6.6 % between two runs of one side).

One correction to the paragraph above, from the same measurement: `document.timeline` is *not* behind the pref
(`Document.webidl` declares it with no `Pref`, and it reads `object` with the pref off too), so the all-or-nothing
property belongs to the three gated names, which is precisely the three the rows are about. And what the flip buys is
the objects, not the motion: at this pin `Animation.play/pause/cancel/finish/currentTime` are commented out of the
webidl and `document.getAnimations()` does not exist, so a page that feature-tests `window.Animation` — which is all
this row ever was — is satisfied, and a page that plays an animation still gets nothing. Numbers, both probes and every
pair of PNGs: `~/scratch/lucinanet/web-animations-pref/` (`analyze.py` prints them all from the run logs).

## `Element.prototype.animate`: the feature-detected fallback (LN-C063)

The engine exposes `Element.prototype.animate` and returns an `Animation` object, but `Element::Animate`
(`LucinaNet-servo/components/script/dom/element/element.rs`) stops at `// TODO: Step 6. Run the procedure to play an
animation`: the call returns and no keyframe reaches the element. That is not merely "no animation", because a page can
use `animate` as a way of *setting a style* — and a page that does that on the strength of a feature test is exactly what
a stub breaks. Duolingo (`https://www.duolingo.com/`) detects native `Element.prototype.animate` and hides a full-screen
modal backdrop with `el.animate([{ opacity: 0 }], { duration: 0, fill: "forwards" })`; on the stub the backdrops
(`div._1ATOC._1Fnem`, `div._1ATOC._2zxQ8`) stay at `opacity: 1` and the whole page sits under a grey wash.

**The probe, which is also the retirement condition.** The first `animate` call of a document creates a hidden
`position: fixed; visibility: hidden; pointer-events: none` div under `document.body || document.documentElement`, makes
the exact Duolingo call on it through the engine's own function, reads `getComputedStyle(probe).opacity` and removes the
probe. `"0"` means Step 6 exists: `nativeAnimateWorks` becomes true and this and every later call is handed to
`origAnimate.apply(this, arguments)` — the shim has retired itself, upstream, with no change to make here. Any other
answer means it has not. There is no probe while the document has no body to put one in, and no probe without
`getComputedStyle`; either way the call goes to the engine and the question is asked again next time.

**What the fallback does instead.** It normalises both keyframe shapes (a list of keyframe objects, and the
property-indexed `{ opacity: [1, 0] }` form, a scalar being one keyframe), drops the `offset` / `easing` / `composite`
members before anything reaches `style`, reads a bare numeric `options` as `{ duration: n }`, and takes `duration`,
`delay`, `fill`, `iterations`, `direction` and `id` out of a dictionary one. It saves the element's own inline value for
every property the animation writes, works out which keyframe the animation starts and ends at for the four
`direction`s, and then: `fill: "backwards"` / `"both"` shows the start keyframe immediately, `duration: 0` (the
Duolingo case) lands the end keyframe in the same task, and anything with time left in it gets one timer for
`delay + duration` that either holds the end keyframe or restores what it saved. The returned object carries `id`,
`playState`, `playbackRate`, `currentTime`, `startTime`, `effect` (`target`, `getKeyframes`), `ready`, `finished`,
`onfinish` / `oncancel`, `play`, `pause`, `finish`, `cancel`, `reverse`, `commitStyles` and `addEventListener` /
`removeEventListener`; `finished` rejects with an `AbortError` on `cancel()` and keeps a handler of its own so a page
that never read it is not an unhandled rejection. A newer animation over a property an older one on the same element
writes retires the older one: its timer is cleared, it leaves `getAnimations()`, its `finished` resolves, and the newest
keyframe is the one standing.

**What it is not.** No interpolation, no `requestAnimationFrame` ticking, no `Animation` instance (`el.animate(…)
instanceof Animation` is false), no `Animation` / `KeyframeEffect` / `document.timeline` definitions — a page that
feature-tests those names still falls back to its own loader exactly as in the measurement above, and a page that loads
a polyfill after this file simply writes this member over, after which nothing of ours runs.

## `getAnimations`, `queryCommand*` and `serviceWorker.getRegistrations`: added from the logs

These three are the missing APIs that show up in real macOS browsing logs (`errors.jsonl`): `getAnimations` 4× on
`chatgpt.com`, `document.queryCommandState` 8× on `www.deepl.com`, `navigator.serviceWorker.getRegistrations` 1× on
`pokoin.com`. Two of them follow the rule every shim here follows — define only where the owner has none, through
`Object.defineProperty` with `writable: true, configurable: true`, never over a native function — and each answer is
the empty value the real API returns when there is nothing to report: `[]`, `false` / `""`, `Promise.resolve([])`.

`getAnimations` is the one that could read as a contradiction with the section above, so the distinction is stated
plainly: the removed shim answered `typeof Animation == "function"`, and *that* is what preempted YouTube's own Web
Animations loader. Neither that shim nor this one defines `Animation`, `KeyframeEffect` or `document.timeline`, and since
LN-C063 it is no longer a bare `[]` either: it reports the animations the fallback above is running, and where the engine
has its own `getAnimations`, that list with ours appended to it. A page that feature-tests those *names* still falls back
exactly as before; a page that merely reads `getAnimations()` at load stops throwing, and a page that reads it to ask
whether anything is animating gets the truth about what is animating here.

Like the rest of the file these are ES5-level and guarded, so `LUCINANET_COMPAT_SHIMS=0` and any engine that later
grows the real API both leave them untouched. They are added on log evidence and the same guard reasoning; the
`check_compat.js` / `index.html` proof pattern under *Proof* has **not** been extended to cover these three as of this
change, so a page run that prints PASS/FAIL for each is still open.

## Proof

Nothing in Rust can parse a script in a unit test, so the checks are a script and a page, both outside the repo:

- `~/scratch/lucinanet/compat/check_compat.js` runs the file under node as a classic script and again under
  `"use strict"`, asserts each API's behaviour (including the `delay`, `signal` and second-run cases), asserts
  `Animation` is **not** defined and that a pre-existing API is left alone, and greps out the syntax LucinaJS may not
  have. Its older `Element.prototype.animate` assertion is superseded by LN-C063: the member is wrapped from here on,
  and the naming assertions (`Animation`, `KeyframeEffect`) are the ones that keep the youtube.com row closed.
- `~/scratch/lucinanet/compat/check_waapi.js` runs the same file against a mock DOM — the engine's `animate` standing
  in as a stub (LucinaJS today), as a working Step 6, and as absent — and asserts the probe result either way: the
  Duolingo call hides the backdrop on the stub, a working engine is delegated to and nothing of ours shows up, both
  keyframe shapes and every `fill` / `direction` / `iterations` case land where they should, `cancel` restores the
  inline style and rejects `finished` without an unhandled rejection, a replaced animation leaves `getAnimations()`,
  a second run of the file does not wrap the wrapper, `iterations: Infinity` never settles and a `delay` alone is
  still waited out, an engine this file cannot probe (no `getComputedStyle`) keeps its own answer, and the file
  still loads with no `Element` at all. 108 assertions, both script modes. What it cannot show is that the engine
  repaints an inline style change — that is a page run.
- `~/scratch/lucinanet/compat/page/index.html`, rendered by the real binary with `--render`
  (`~/scratch/lucinanet/compat/run-page.sh on|off <port>`), writes PASS/FAIL lines into its own body text for each API
  and is read back from the PNG. The same page with `LUCINANET_COMPAT_SHIMS=0` must show them absent, which proves the
  guard and the injection point at once; the page also prints what `LUCINANET_USER_JS` saw, which is the ordering.
- `~/scratch/lucinanet/compat/run-yt.sh on|off <settle>` runs the YouTube search page both ways through the yt-check
  harness (read-only there), with `measure.sh` and `below.py` for the numbers.

Still open for the Web Animations fallback: a `--render` page run that a backdrop `animate`d to `opacity: 0` is painted
bright and not grey, and a duolingo.com run with and without `LUCINANET_COMPAT_SHIMS=0` for the picture this is for.
Neither was run for this change (the lane refused `cargo`, so the crate build and its suite are unverified too).

### The YouTube search page, three runs each way

Binary `sha256 693b37a879fc…` (compat.js without the Web Animations definitions), `https://www.youtube.com/results?
search_query=rust+programming`, 1366x900, quiet 6000 ms + hold 10 s, the yt-check consent-reject harness plus
`harness/70-compat-watch.js`, `LUCINANET_COMPAT_SHIMS=0` for the off runs. The polyfill column is the net log: this
build has no `GET request for` line, so it is `grep web-animations` over the `netphase … request …` lines.

| Run | Shims | console Error lines | `web-animations-next-lite` requested | `yt-video-renderer` | rows stamped | px below y=56 not background | `No valid entry type` Warn |
|---|---|---|---|---|---|---|---|
| 1 | on | 0 | yes | undefined | 0 | 2.26% (26044) | 0 |
| 1 | off | 0 | yes | undefined | 0 | 2.26% (26044) | 1 |
| 2 | on | 1 — ``ReferenceError: `Animation` is not defined``, `kevlar_base_module…:12331:612` | no | undefined | 0 | 2.26% (26044) | 0 |
| 2 | off | 1 — the same line | no | undefined | 0 | 2.26% (26044) | 1 |
| 3 | on | 1 — the same line | no | undefined | 0 | 2.26% (26044) | 0 |
| 3 | off | 0 | yes | undefined | 0 | 2.26% (26044) | 1 |

What that says: `Animation` is `undefined` at document start in all six runs, both ways, so the shim no longer stands
in front of the page's own fallback — and `KeyframeEffect` appears in none of the six logs, so the half-coverage error
is gone. Whether a run logs the `Animation` error now follows only whether YouTube's polyfill loader won its race
(requested in run 1 on, 1 off, 3 off; not in 2 on, 2 off, 3 on), which is run noise, not a shim effect. The shims'
own effect is the last column: the `Warn: No valid entry type provided to observe()` line is in every off run and in
no on run. Nothing stamps a result row either way, and the six PNGs are the same image — identical but for
`yt-off-1.png`, which differs from `yt-on-1.png` in 802 pixels with a maximum channel delta of 12, on the A/B
guide-rail line. Logs and pictures: `~/scratch/lucinanet/compat/logs/yt-{on,off}-{1,2,3}.log`,
`png/yt-{on,off}-{1,2,3}.png`.

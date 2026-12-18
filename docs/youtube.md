# YouTube in LucinaNet

Goal (2026-11-07): a YouTube video plays with sound in the full-Rust LucinaNet on Juno, at a frame rate and start time
he can use every day. YouTube's own code runs as in any browser: its player JS, its SABR streaming client and its BotGuard
challenge. Nothing is forged, replayed or bypassed.

Test page: `https://www.youtube.com/watch?v=aqz-KE-bpKQ` (Big Buck Bunny 60fps, 10:35). The page brings about 14.7 MB of JS
(kevlar_base 10.8 MB, player base.js 2.66 MB, 1.3 MB inline); streaming is SABR only: no format has a plain URL, so nothing plays
unless the player's SABR client runs (POSTs to googlevideo, UMP/protobuf responses appended to MSE).

## How to look

- `tools/youtube-probe.js` as `LUCINANET_USER_JS` with `LUCINANET_CONSOLE=1`: read-only. Logs errors and rejections, the
  player's own requests to googlevideo and youtubei with their status, every MSE `addSourceBuffer`, and the `<video>` state every
  2 s (time, buffered, size, player state).
- `tools/youtube-consent-reject.js`, concatenated before the probe for fresh profiles: clicks "Reject all" on Google's cookie
  dialog, the choice the owner makes once. YouTube pauses the video while that dialog is open.
- `lucinanet --render <url> out.png 1280x720` with `LUCINANET_RENDER_HOLD=40` keeps the page playing for 40 s.

## Blockers

| # | symptom | owner | status | evidence |
|---|---|---|---|---|
| 1 | Brimstone (full-Rust): the page UI never renders past the masthead; playback starts (t 0.49 s, buffered 20 s), stalls in buffering for 20 s, then the player rebuilds its MediaSource | lucinanet-rust-js-2 | **fixed** by 1a and 1b: plays with the full UI | before: yt/fr.log, fr.png; after: yt/fr2.log, fr2.png |
| 1a | Brimstone: `TypeError: expected a function` at kevlar_base line 6383 col ~57, the call `Ymm(w, E.substr(...))` | lucinanet-rust-js-2 | **fixed** in fork ce235b3a: page realms lacked every Annex B builtin (`substr`, `escape`, `getYear`...) | yt/fr2.log: 0 |
| 1b | Brimstone: `Unsupported structured clone data version.` 104 times (errors and rejections) from ~1 s | lucinanet-rust-js-2 | **fixed** in LucinaNet-js 5488ab1: the reader took Servo's API version (8) for its own byte format (1) | yt/fr2.log: 0 |
| 1c | Brimstone uses more memory on the watch page: RSS 684 MB against 396 MB for SpiderMonkey + media | lucinanet-rust-js-2 | in progress: parse-tree budget with idle trim (LucinaNet-js fe5e3a8, fork 4a891951) wired into the script thread (Servo `brimstone` feature, `lazy_trim_idle.rs`); trim keeps 127 KiB after load | yt/fr2.log, smm2.log |
| 1d | That build (fe5e3a8 / 4a891951) segfaults in 4 of 6 runs, 0.5-3 s after load, with or without lazy compilation and with the idle hook off | lucinanet-rust-js-2 | **fixed** in LucinaNet-js 092fd43 (post-write barriers were no-ops, so a timer callback's `Heap<*mut JSObject>` missed a nursery move): 6/6 runs clean | yt/fr-gc, gc-1..6.log |
| 2 | Builds without `--features media`: "Your browser can't play this video" (no `MediaSource`) | lucinanet / lucinanet-media | fixed by building with `media` (patches/servo 0050-0054) | the build host ~/scratch/lucinanet/yt/sm.png |
| 3 | Fresh profile: the cookie dialog pauses the video at ~3 s | none (page behaviour) | answered once by the owner; harness clicks "Reject all" | yt/smm.png vs smm2.png |
| 4 | `DataError: Provided data is inadequate.` (unhandled rejection) ~5 s after load | lucinanet | open, playback continues; which API throws it is not known yet | yt/smm2.log |
| 5 | GET 403 from a second googlevideo host (rr2---sn-q4fl6nsk) six times at 2.7-4.1 s | lucinanet | open, playback continues; looks like YouTube's own fallback probe | yt/smm2.log |
| 6 | `getVideoPlaybackQuality()` missing: no dropped-frame count from the page | lucinanet-media | in progress (fork patch 0057) | probe prints `frames=?` |
| 8 | Brimstone has no WebAssembly | lucinanet-rust-js-2 | not a playback blocker: SpiderMonkey with `js_wasm_enabled=false` plays the same (player falls back) | yt/nowasm.log |
| 7 | YouTube picks AV1 (`av01.0.04M.08`) because `isTypeSupported` says yes; Juno's Venus decodes H.264/HEVC/VP9, not AV1, so AV1 is a CPU decode there | lucinanet-media | in progress: codec caps in mime.rs (Qwen), av01 refused by default with Venus, `LUCINANET_MEDIA_CAPS` lifts them for measuring | yt/smm2.log |
| 9 | Each video frame is converted to BGRA, copied, uploaded and re-rastered (1080p drops 30-44% on the laptop) | lucinanet-media | in progress: YUV external surfaces composited by swgl (fork patches 0055, 0056) | docs/media.md laptop table |

## Results

| where | engine | result | details |
|---|---|---|---|
| the build host x86, 2026-11-07 | SpiderMonkey + media (lucinanet-media's probe build of main) | **plays** | Opus + AV1 854x480 through MSE; YouTube's SABR client fetched (POST 200) and buffered 0-75.7 s; time advanced 3.6 -> 29.6 s in 30 s; picture correct (yt/smm2.png); RSS 396 MB |
| the build host x86, 2026-11-07 | Brimstone (full-Rust, LucinaNet-js 4f9150e) | starts, stalls, no UI | blockers 1, 1a, 1b; RSS 428 MB |
| the build host x86, 2026-11-07 | **Brimstone (full-Rust, LucinaNet-js 8989334, fork ce235b3a) + media** | **plays** | full UI and picture (yt/fr2.png); time 2.64 -> 28.81 s in 26 s; buffer to 79.4 s; no engine errors; RSS 684 MB |

### x86 the build host, two engines, 2026-11-07 ~19:05 UTC

`yt/bench-x86.sh`: SpiderMonkey + media (`sm-media`) against Brimstone full-Rust + media (`fr-gc`, LucinaNet-js 092fd43, fork 4a891951),
same media code (lucinanet branch, BGRA path), profile none, 40 s hold, CPUQuota 400%, two rounds of cold/warm. First frame = the
probe's `timeupdate` with `currentTime > 0`, in ms from navigation start. "Warm" here only means the OS file cache (no HTTP cache
with profile none), so cold and warm overlap. **Every run was taken with Tctl 91-96.5 °C** (cores still at 4.7-4.9 GHz); treat them as
throttle-range numbers. No dropped-frame count: these builds have neither `getVideoPlaybackQuality` (0057) nor the media trace;
playback advanced 37.9-40.1 s in each 40 s hold.

| engine | first frame cold (ms) | first frame warm (ms) | CPU user+sys per run (s) | peak RSS (MB) | crashes |
|---|---|---|---|---|---|
| SpiderMonkey + media | 3565, 2944 | 1805, 3710 | 26.9, 23.4, 22.9, 27.7 (mean 25.2) | 553-565 | 0/4 |
| Brimstone + media | 3692, 3884 | 2424, 3702 | 27.8, 24.9, 27.6, 28.7 (mean 27.2, +8%) | 815-1037 | 0/4 |

Brimstone's first frame is 0.1-0.9 s later; its CPU is 8% higher (AV1 decode dominates both); its peak RSS is 1.5-1.9× SpiderMonkey's
(blocker 1c: the idle trim runs after load, but the peak comes before it).

Laptop numbers (Enter to first frame cold and warm, dropped frames at 720p30 and 1080p, CPU and RSS): to come. There is no Chrome-on-Debian
YouTube measurement on this laptop in the docs to compare with.

## Platform identity

The User-Agent's platform token and `navigator.platform` come from one table keyed by the build target
(`crates/lucinanet-ui/src/platform.rs`, `platform_identity(os, arch)`); the engine copies both into the preferences
(`set_platform_identity` in `crates/lucinanet-servo/src/engine.rs`; `navigator_platform` is a preference of the fork,
commit `fb24b2dd1`). Before, the Mac build sent "X11; Linux aarch64" and answered `navigator.platform` "Mac". Now:

| target | UA token | `navigator.platform` | accessKeyLabel prefix |
| --- | --- | --- | --- |
| macos aarch64 / x86_64 | `Macintosh; Intel Mac OS X 10_15_7` | `MacIntel` | `⌃⌥` |
| linux aarch64 / x86_64 | `X11; Linux <arch>` | `Linux <arch>` | `Alt+Shift+` |
| any other | `<os>; <arch>` | `<os> <arch>` | `Alt+Shift+` |

The fork has no `oscpu` and no `userAgentData`; `appVersion` ("4.0") does not embed the platform.

Behaviour that may shift after the next Mac install, to be watched (no improvement is claimed): any site that
classifies the device from the UA or `navigator.platform`, e.g. YouTube's client platform/OS/brand classification
(the `cplatform`/`cos`/`cbrand` style fields it derives from them), and any site serving a macOS-specific or
Linux-specific variant (download pages, keyboard-shortcut hints, font stacks). On Linux the UA string is unchanged.

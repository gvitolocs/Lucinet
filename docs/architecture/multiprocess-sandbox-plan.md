# A multi-process, sandboxed LucinaNet: plan and specification

Written 2026-12-05 (change CO-C065). **Status: planning only.** On 2026-12-05 the owner agreed to plan and specify
this work. Implementation waits for his confirmation, because processes cost memory and memory is LucinaNet's clearest win
over Chrome. Nothing below has been built. Facts about today's code cite `file:line`. Anything planned or estimated says so.

**Where the citations point**

- No prefix: this repository at `0285201`.
- `servo:` the Servo fork at `d39dcfa0e9`. That is the rev `crates/lucinanet-servo/Cargo.toml:61` pins. On the build host it is at
  `~/.cargo/git/checkouts/LucinaNet-servo-1d9679e1a04c73a4/d39dcfa`.
- `ipc:` crates.io ipc-channel 0.23.1 (`Cargo.lock:3447-3449`).
- `los:` LucinaOS at `bf7a783` (`Cargo.lock:864`).
- `juno:` the Juno kernel source, `los:third_party/asterinas/kernel/core/src`. This is Asterinas v0.19.0 `c4b7ed5`
  (`los:references/upstream.lock:5-9`) plus `los:kernel/patches`. None of those patches touches `security/`, credentials,
  namespaces, `clone`, `ipc/` or the Unix sockets, so the upstream lines below are what Juno runs.

## 0. Decision

The owner, 2026-12-05: "yes multi-process and sandboxed too if they are a good idea". This section answers the "if".

| Target | Verdict | In one line |
|---|---|---|
| **Linux / the build host** | **YES IN STAGES** | Every kernel piece is there today. The fork has the process code. Protection starts at the first stage that moves script out, and memory is gated at that stage. |
| **macOS, Apple silicon** | **YES IN STAGES, after Linux** | The processes work from the fork's code (not yet built or run). The sandbox is our own Seatbelt profile, because the fork's panics on arm64. |
| **Juno** | **NO for now: build it, ship it off** | Without a syscall filter, a network block, or socket passing for a process without privileges, a renderer gains crash isolation and costs memory on the machine that has the least. It becomes YES when the kernel asks in §3.3 land (1-4 at least). |

Each row stands on the facts below. "Measured" means a number in this tree or in LucinaOS's. "Estimate" means a number nobody
has measured yet. "Code reading" means read from the source, not built or run.

### 0.1 What it protects against, in practice

**Today, a page that exploits the engine owns all of LucinaNet.** All of it is one process (§1.1). A bug in the JS engine,
its binding glue (`Cargo.toml:101-102`, the class of the Ladybird RCE), layout or a decoder runs with the browser's rights.
From there it can read:

- the password vault `vault/lucina-passwords.json` (`crates/lucinanet-servo/src/vault.rs:8-9`);
- `cookie_jar.json`, `hsts_list.json` and `auth_cache.json` (`servo:components/net/resource_thread.rs:283-287`);
- the history and bookmarks files (`crates/lucinanet-servo/src/visits.rs:20`, `marks.rs:18`);
- every other open site's DOM and the in-memory cookies of every site;
- any file the user can read, and the network as the user.

On Juno that user may be root, because the launcher changes no uid (`los:crates/lucina-shell/src/apps.rs:327-366`).

What each step takes away from such a page:

| After | A compromised page can no longer | It still can |
|---|---|---|
| Network out of process (stage a) | nothing that matters: the page's code still runs where the vault and the files are | everything above |
| One renderer, **sandboxed** (stage b + the Linux part of d) | read files (vault, cookie and history files, `~`), open sockets, see or trace other processes, run programs | ask the browser for any site's cookies and data, and read the other sites open in the same renderer |
| Per-site renderers + browser-side validation (stage c) | reach another site's cookies, storage or open pages: requests outside its site lock are refused and the renderer killed (§2.3) | everything of its own site, and the kernel's whole syscall surface on Juno |

So most of the protection comes from moving **script** out and sandboxing it. Moving the network out alone protects
almost nothing against the threat that matters.

### 0.2 What it costs

| Cost | Number | Kind |
|---|---|---|
| Memory per renderer | 15-35 MiB private before page content (§4.2). Against the owner's 306 MB (his 2026-12-01 figure, not yet in the tree, WP-00): +5-11% for each extra site. Five sites: 366-446 MB, still under Chrome's 500 MB. At 25 MiB a renderer, about 7 extra renderers reach parity with Chrome. | **Estimate** |
| Anchors for that estimate | The whole engine at start on Juno is 47.7 MB RSS (`evidence/juno/servo-hn.log:4`), counting the binary's shared pages. 72 MB of 250 MB on x86 Wikipedia is the binary's mapped pages, which a re-exec'd child shares (`los:docs/research/lucinanet.md:233-235`). | **Measured** (RSS, not USS) |
| Network process | One more process's fixed cost, about the same as a renderer minus the JS runtime | **Estimate** |
| Start-up of a new site | Spawn plus exec of the same static binary (102.7 MB, `los:docs/research/lucinanet.md:255`, already in the page cache), a JS runtime, and the UA stylesheets. 20-60 ms on Juno, less on the build host. The whole engine is up in 60 ms on Juno today (`evidence/juno/servo-hn.log:4`). | **Estimate**, anchor **measured** |
| Scroll | Unchanged. Wheel scrolling is done by paint in the browser process (`servo:components/paint/webview_renderer.rs:809`), which does not wait for script, and the frame copy stays in the browser (§1.2). Today's wheel-to-frame on Wikipedia, laptop: 17-24 ms (`los:docs/research/lucinanet.md:253`). | **Code reading**; baseline **measured** |
| Input to script (keys, clicks), script to paint | One seqpacket hop and a postcard encode per message, tens of µs each way on the build host, against frames of 17 ms and more. Display lists cross as bytes, but idle animated pages build almost none since patch 0013 (7 in 30 s, `los:docs/research/lucinanet.md:308,313`). | **Estimate** |
| Engineering | 19 work packages (§7), four of them L, and patches to `components/constellation`, which carries no LucinaNet edits today | **Estimate** |

### 0.3 What the fork already offers (code reading)

- Servo's multiprocess mode, complete but not compiled: re-exec with `--content-process`, `UnprivilegedContent`, and
  `run_content_process` (`servo:components/constellation/sandboxing.rs:29-33,146-260`; `servo:components/servo/servo.rs:1487-1530`).
- Every script, net, storage, font and paint message type is already Serialize, behind channels that switch to IPC with
  one flag (§1.3).
- Event loops grouped by eTLD+1, with cross-site iframes in other event loops (`servo:components/constellation/constellation.rs:249-257`).
- Fonts and images already in shared-memory types (§1.3).
- **Not** offered: a sandbox that works on aarch64 (§3.1-3.2), process sharing across tabs, a process limit, message
  validation, or a network process.

### 0.4 Juno's missing pieces (§3.3)

- No syscall filter.
- No way to keep a process off the network (`CLONE_NEWNET` refused, and the port-0 bypass).
- No Landlock or file hooks.
- No user or PID namespace.
- `mount` is not gated by capabilities.
- Passing a seqpacket socket needs CAP_SYS_ADMIN, which stops ipc-channel as soon as a renderer drops its privileges.

Until asks 1-4 are answered, the only sandbox possible is a different uid with chroot, and only if the browser runs as root.
It does not stop the network or shrink the syscall surface. That is why Juno is NO for now.

### 0.5 The cheaper first stage, weighed: network and the decoders out of process first

What the decoders are today:

- **Images** are decoded in the script process, on the global pool (`servo:components/net/image_cache.rs:821,1133`), by Rust
  crates: `image` 0.25.10, `zune-jpeg`, `png`, `gif` and `image-webp` (`Cargo.lock:3334,10884,5430,2440,3356`).
- **Video and audio** are decoded in the browser process by the LucinaOS media stack: the Venus hardware block first, then
  rav1d, rusty_h264 and filmcraft-vp9, with symphonia for sound (`crates/lucinanet-media/src/lib.rs:5-10`).

None of this is the C stack (libwebp, ffmpeg) that has made decoders the classic browser RCE. rav1d is a port of C dav1d
that keeps `unsafe` code; that comes from its upstream description, not counted here.

**Verdict on that stage: NO, as the first stage.**

- It leaves the JS engine, the binding glue and layout, the larger and more exposed surface, in the process that holds the
  vault and the cookies (§0.1).
- An image-decoder process adds a copy of every decoded image and a hop that upstream Servo does not have. Images move out
  anyway with the renderer at stage (b).
- The network process (stage a) is worth doing, but after (b): it isolates hyper and rustls, both Rust, and it prepares
  lever C (`docs/specs/connector.md:117-148`).
- One part survives: a **sandboxed media-decoder process** is a reasonable addition to stage (b) (WP-08), with frames in a
  memfd shared with paint, so the zero-copy path (`crates/lucinanet-media/src/media_images.rs:1-12`) costs one mapping
  rather than a copy.

### 0.6 Recommended order, and the first package

This **replaces the order in §5 and §7** for Linux and macOS:

1. Stage 0 (WP-00 to WP-04).
2. Stage (b), one renderer.
3. The renderer's sandbox on Linux (WP-15, renderer only).
4. The §4.4 decision run (WP-18).
5. Stage (c), per-site renderers with validation.
6. Stage (a), the network process, with its sandbox.
7. macOS Seatbelt (WP-16).

On Juno, the same code ships switched off until the kernel asks land.

**First package: WP-02**, the `mp` feature. It compiles Servo's `multiprocess` feature into LucinaNet, adds the
`--content-process` branch to `main.rs` and the child's `set_media_backend`, and makes `force_ipc` selectable. It is size M,
written by Sonnet. WP-00 and WP-01 come with it: the 2026-12-01 benchmark committed, and a USS/PSS script (Qoder,
measurement only). Without them the gate cannot be read.

**Its measurement gate** (the build host, the 2026-12-01 page set, CPUs 4-11). The build with `force_ipc` on, still one process,
must keep, against today's build:

- the web suite green;
- USS within +5%;
- load-to-complete medians within +5%;
- wheel-to-frame and key-to-frame medians within +5%;
- all of it with `-M` loading the page set on x86_64 and aarch64 builds.

If it passes, stage (b) starts and its end runs the §4.4 decision. If `force_ipc` alone costs more than that, the fault is
in the IPC layer: find and fix it before any process is split.

## Summary

- **Most of the work is already in the Servo fork, but it is not compiled.** LucinaNet builds Servo with
  `default-features = false` and without `multiprocess` (`crates/lucinanet-servo/Cargo.toml:61`). Servo's own defaults
  include it (`servo:components/servo/Cargo.toml:21`). Without the feature, every `GenericSender` is a crossbeam channel
  (`servo:components/shared/base/generic_channel/mod.rs:42-51`), so today nothing crosses an OS boundary except a few raw
  ipc-channel body streams.
- **Servo already groups script by site and isolates cross-site iframes.** Each event loop is one script thread. The
  constellation keys event loops by eTLD+1 inside a browsing-context group
  (`servo:components/constellation/constellation.rs:249-257`). Multiprocess mode turns each event loop into a process
  (`servo:components/constellation/event_loop.rs:119-126`). The gaps are in policy: the key has no scheme, there is no
  process sharing across tabs, there is no limit, and nothing validates messages.
- **The sandbox does not work on our targets as shipped.** Servo's gaol sandbox exists only for x86_64 Linux and Intel
  macOS. On aarch64 the parent exits (`servo:components/constellation/sandboxing.rs:129-144`) and the child panics
  (`servo:components/servo/servo.rs:1572-1584`). Juno has no seccomp, no Landlock, and no user, PID or network namespaces.
  Its Unix sockets also refuse to pass a socket over `SCM_RIGHTS` without CAP_SYS_ADMIN, which blocks ipc-channel in an
  unprivileged renderer (§3.3).
- **The memory decision rests on one measurement** (§4), taken at stage (b). If the private cost of one renderer process
  is at or under 25 MiB, per-site isolation can be on by default, with same-site sharing and a memory-scaled process limit.
  If it is higher, isolation is on only for sites the user is signed in to.

## 1. Today: one process, many threads

### 1.1 The process

LucinaNet is one process. `main` hands the window to `lucinanet_ui::main(engine::start)` (`crates/lucinanet-servo/src/main.rs:93`).
It has no `--content-process` branch: neither `run_content_process` nor `content-process` appears anywhere under `crates/`.
On Juno the shell's launcher starts it with a plain `Command::new(exec)`, then `setsid` and `pidfd_open`. The launcher does
not change the uid and sets up no namespaces (`los:crates/lucina-shell/src/apps.rs:327-369`). The manifest is `manifest.app:2-6`.
The only child processes LucinaNet starts are the VPN's `ssh` (`crates/lucinanet-vpn/src/tunnel.rs:232,319`) and `tailscale`
(`crates/lucinanet-vpn/src/tailscale.rs:172`).

The server options are `servo::Opts::default()` with three fields set: `time_profiling`, `debug` and `config_dir`
(`crates/lucinanet-servo/src/engine.rs:1342-1356`). `multiprocess`, `force_ipc` and `sandbox` keep their default of false
(`servo:components/config/opts.rs:42,46,52`, defaults at `:249-254`). The engine is built at `engine.rs:1445-1449`.

Two documents already state the consequence. "LucinaNet runs Servo in one process and Juno has no seccomp, so any engine bug
already reaches the whole browser process" (`docs/js-engine-plan.md:155-157`). The 2026 Ladybird RCE named in the brief, a
stale buffer pointer in binding glue, is the kind of bug this plan contains. The same kind of glue sits between Servo and our
Rust engine: the mozjs and mozjs_sys glue pinned at `Cargo.toml:101-102` over Brimstone. A Rust engine therefore does not
remove the need for a sandbox.

### 1.2 Threads, and where each one starts

| Part | Where it runs | Started at |
|---|---|---|
| UI, window, input | the process main thread | `lucina_app::run` / `desktop::run`: `crates/lucinanet-ui/src/lib.rs:1287,1323,1387-1400` |
| Embedder + Servo + **paint/compositor + WebRender** | thread `engine` | `crates/lucinanet-servo/src/engine.rs:1281-1293`. Paint is created in `Servo::new` (`servo:components/servo/servo.rs:1039,1112`) and lives on the embedder's thread. WebRender is created in-process (`servo:components/paint/painter.rs:255`) |
| Software rasterizer (swgl) | inside `engine` | `SoftContext` (`crates/lucinanet-servo/src/soft.rs:28-170`), framebuffer `Vec<u32>` (`:31`) |
| Refresh driver | `PaintTimerThread` | `crates/lucinanet-servo/src/soft.rs:352-373` |
| Constellation | thread `Constellation` | `servo:components/constellation/constellation.rs:629,637-639` |
| Script (+ JS engine), one per event loop | `Script#{id}` | `servo:components/script/event_loop/script_thread.rs:501,512-513`, through `EventLoop::spawn` → `spawn_in_thread` (`servo:components/constellation/event_loop.rs:66,133,143`) |
| Layout, one per pipeline | **inside the script thread** | `script_thread.rs:3600,3681,3696`; `servo:components/layout/layout_impl.rs:275-276` |
| Image cache, one per pipeline | inside script; decoding on `GlobalPool#i` | `script_thread.rs:3631`; `servo:components/net/image_cache.rs:821,826,1133`; `servo:components/shared/base/threadpool.rs:72` |
| Net: core resource manager, **one thread for public and private** | `ResourceManager` + tokio pool | `servo:components/net/resource_thread.rs:90,101,130,140-151`; `servo:components/net/async_runtime.rs:40` |
| Cookie jar, HSTS, auth cache, HTTP cache | `HttpState` on the net thread | `servo:components/net/http_loader.rs:122-132`; loaded from `config_dir` at `resource_thread.rs:283-287` |
| Profile saver (LucinaNet) | `ProfileSaver`, every 30 s | `servo:components/net/resource_thread.rs:204-271` |
| TLS | rustls on graviola, roots compiled in | `servo:components/net/connector.rs:693-772` (roots `:762-772`), prewarm thread `:784,793` |
| Storage, a public and a private group | `ClientStorageThread`, `IndexedDBManager`, `WebStorageManager`, `CacheStorageThread` | `servo:components/storage/storage_thread.rs:20,48`; `client_storage.rs:1143,1164`; `indexeddb/mod.rs:40,50`; `webstorage/mod.rs:48,56`; `cache_storage.rs:207,228` |
| Profile store flush (redb, LucinaNet) | `ProfileStoreFlush` | `servo:components/profile_store/lib.rs:358,366` |
| System fonts | `SystemFontService` | `servo:components/fonts/system_font_service.rs:85,93`; spawned at `servo:components/servo/servo.rs:1400` |
| Canvas 2D | `Canvas`, created lazily **by the constellation** | `servo:components/constellation/constellation.rs:5340,6433`; `servo:components/canvas/canvas_paint_thread.rs:42,55` |
| Media | `GLPlayer`, `AudioRenderThread`; the LucinaNet backend | `servo:components/media/media-thread/media_thread.rs:35,40`; `crates/lucinanet-servo/src/engine.rs:1441` |
| Service workers | `SvcWorkerManager` | `servo:components/script/dom/serviceworker/serviceworker_manager.rs:858,893` |
| Accessibility / agent socket | `ax-socket` | `crates/lucinanet-ax/src/lib.rs:1234`; bound at `crates/lucinanet-servo/src/engine.rs:1561-1579` |
| LucinaNet's own | `errlog`, store savers, `lucinanet-tailnet`, `lucinanet-vpn`, media shutdown | `crates/lucinanet-servo/src/errlog_glue.rs:732`; `persist.rs:101`; `engine.rs:351,418`; `crates/lucinanet-media/src/lib.rs:106` |
| Not compiled in | devtools, WebGL, WebGPU, Bluetooth, WebDriver | Missing from the feature list at `crates/lucinanet-servo/Cargo.toml:61` |

On Juno this comes to 23 threads at start (`los:docs/research/lucinanet.md:40`).

**Frames.** The engine thread paints with swgl, then copies the damaged rows into `Arc<Mutex<Page>>`
(`crates/lucinanet-servo/src/engine.rs:1757-1798`, `copy_frame` at `:1838-1850`). The UI blits that `Page`
(`crates/lucinanet-ui/src/browser.rs:2253-2257`). There is no GPU process to separate, because there is no GPU. The
compositor and the copy into the window are in the same address space.

### 1.3 IPC today: what is already process-ready

`GenericSender` is either `Ipc(IpcSender)` or `Crossbeam(Sender)` (`servo:components/shared/base/generic_channel/mod.rs:90-106`).
The choice is made once, by `use_ipc()` = `multiprocess || force_ipc`, and it is always `false` without the feature (`:42-51`).
Shared memory is handled the same way: `GenericSharedMemory` is `Ipc(IpcSharedMemory)` or `InProcess(Arc<Vec<u8>>)`
(`.../generic_channel/shared_memory.rs:17-22`).

**Already Serialize, behind channels that can be IPC** (a process boundary needs no type change for these):

- `ScriptThreadMessage` (`servo:components/shared/script/lib.rs:159-160`) and `ScriptToConstellationMessage`
  (`servo:components/shared/constellation/from_script_message.rs:662-663`). The constellation routes the second at
  `constellation.rs:640-642`.
- `InitialScriptState`, everything a new script thread is handed (`servo:components/shared/script/lib.rs:476-525`).
- Net: `CoreResourceThread = GenericSender<CoreResourceMsg>` (`servo:components/shared/net/lib.rs:584`, enum at `:787`).
- Storage: four `GenericSender`s (`servo:components/shared/storage/lib.rs:21-26`).
- Fonts: `SystemFontServiceProxySender` (`servo:components/shared/fonts/system_font_service_proxy.rs:47-48`). Font bytes
  are already `FontData::SharedMemory` (`servo:components/shared/fonts/lib.rs:37,65,70-86`).
- Paint: `CrossProcessPaintApi(GenericCallback<PaintMessage>)`. Display lists travel as serialized bytes
  (`servo:components/shared/paint/lib.rs:88-89,138-146,236-237`). Images are `Arc<GenericSharedMemory>`
  (`servo:components/pixels/lib.rs:294`).
- Process bootstrap: `UnprivilegedContent::{ScriptEventLoop, ServiceWorker}` (`servo:components/constellation/sandboxing.rs:29-33`),
  a re-exec of `current_exe` with `--content-process <token>` over `IpcOneShotServer` (`:219,246-247,258-260`), and the child
  entry `run_content_process` (`servo:components/servo/servo.rs:1487-1530`).

**In-process only** (each needs work before it can cross):

- `PaintProxy.sender` is a crossbeam `Sender` plus a boxed waker (`servo:components/shared/paint/lib.rs:55-61`). This is
  fine: it stays in the browser, and the IPC callback forwards into it (`servo:components/servo/servo.rs:1345`).
- WebRender's `RenderApi` and the external-image handlers (`servo:components/paint/painter.rs:103`;
  `servo:components/shared/paint/lib.rs:645-649`). These stay in the browser as well.
- `DevtoolsControlMsg` is not Serialize (`servo:components/shared/devtools/lib.rs:61-62`), and the net thread holds a
  crossbeam devtools sender (`servo:components/net/resource_thread.rs:91`). This blocks a network process unless devtools
  stays off (it is off today).
- `ConstellationCanvasMsg` holds crossbeam senders (`servo:components/shared/canvas/lib.rs:19-25`). Canvas stays where the
  constellation is.
- Video frames. `crates/lucinanet-servo/src/media_images.rs:1-12` hands YUV planes to swgl by pointer, with no copy, which
  assumes the decoder and the compositor share one address space. The media backend is a process-global `OnceLock`
  (`servo:components/servo/servo.rs:182-197`), so a child would need its own `set_media_backend` call.

**Real OS-level ipc-channel even in one process:** request-body streams (`servo:components/shared/net/request.rs:321-323,362,1290-1291`).
ipc-channel serializes with postcard (`ipc:src/ipc.rs:323,767`). On Linux it uses `SOCK_SEQPACKET` with `SCM_RIGHTS` and
`memfd_create` (`ipc:src/platform/unix/mod.rs:112,306,1212`). On iOS and Android it falls back to an in-process backend
(`ipc:src/platform/mod.rs:48-55`). We keep a local fork for the router-death fix (the router thread exits on a `select()`
error and the next `add_route` panics with the mutex held), but it is not yet pinned (`docs/upstreams.toml:95-119`; there is
no `ipc-channel` line in `Cargo.toml`'s `[patch.crates-io]`). In a multi-process browser that bug becomes a crash of the
privileged process.

## 2. The target

### 2.1 Processes

| Process | What it holds | Trust | Count |
|---|---|---|---|
| **Browser** | UI, window, input, the embedder (`engine.rs`), constellation, paint + WebRender + swgl, system font service, canvas (for now), media player, LucinaNet's stores (history, bookmarks, passwords, zoom, errlog), the ax/agent socket | trusted | 1 |
| **Network** | `ResourceManager`, `HttpState` (cookies, HSTS, auth cache, HTTP cache), TLS, DNS, the profile saver; at first also the storage threads and the profile store | trusted for the network, but it parses the network, so it gets its own sandbox | 1 |
| **Renderer** | One or more script event loops of **one site**: script, layout, JS, image decoding, web fonts (sanitized there by lucina-fontsan), workers | **untrusted** | one per site, shared across tabs, limited (§4) |
| **Storage** | Later, only if a measurement or the network sandbox asks for it: IndexedDB, web storage, cache storage, `reg.redb` | trusted | 0, later 1 |
| GPU / compositor | **None.** Rendering is software and the compositor's output is a buffer copied in the same process (§1.2). A separate compositor would cost one full-frame copy per frame and buy little. Revisit only if a GPU path arrives. | n/a | 0 |

Why network and storage start together: both hold the profile, both are trusted, and one process instead of two saves one
process's fixed cost (§4). They split if the network sandbox needs a filesystem view narrower than storage's, or if a
storage crash should not take the network with it. LucinaOS lever C later moves DNS, TLS tickets, connections and the HTTP
cache into a system service (`docs/specs/connector.md:117-148`). The network process is the step toward that: the same seams
(`Resolver`, the session store, `OriginKey`) carried over IPC instead of in-process.

### 2.2 The site rule

**Site = scheme + registrable domain (eTLD+1).** `https://a.example.com` and `https://b.example.com` are the same site.
`http://example.com` and `https://example.com` are different sites.

- Today the key is a bare `Host`, with no scheme (`servo:components/constellation/constellation.rs:249-257`). It comes from
  `registered_domain_name` (`servo:components/shared/net/pub_domains.rs:200`). The change is to key on
  `(scheme, registrable domain)`.
- IP-address hosts are their own site (`pub_domains.rs` keeps them as-is). `file:` gets one process per directory.
  Opaque origins (`data:`, sandboxed iframes) already get a fresh event loop (`constellation.rs:913-918`) and stay that way.
  `about:blank` and `srcdoc` go to their creator (`constellation.rs:906`).
- Cross-site iframes already run in another event loop, which becomes another process. Servo's design is out-of-process
  iframes by default, and the paint side already composites pipelines from other event loops through display-list
  references.
- **Private browsing must not share a renderer with normal browsing.** Today `is_private` only chooses the resource and
  storage threads (`servo:components/constellation/event_loop.rs:77-86`). In the target, the process key is
  `(site, private?)`.
- **Same-site tabs share one process.** Today every new top-level webview gets a fresh browsing-context group
  (`constellation.rs:3476`), and each group has its own event loops. Upstream multiprocess would start one process per tab
  even for the same site. The target keeps one event loop per group, for correctness, but lets one **renderer process host
  several event loops** of the same `(site, private?)` key. That needs a new constellation-to-renderer message,
  "spawn an event loop in your process", in place of a new process per `EventLoop::spawn`
  (`servo:components/constellation/event_loop.rs:66,160-187`).

### 2.3 The IPC protocol and its trust model

The transport stays Servo's: ipc-channel, with postcard frames over `SOCK_SEQPACKET` (Linux, Juno) or Mach ports (macOS).
The message types stay Servo's (§1.3). What is new is the policy around them.

1. **The renderer is untrusted.** Every message a renderer sends is checked on the receiving, trusted side: by the
   constellation, the network process or the browser. Nothing in a message is taken as proof of who sent it.
2. **Every renderer process has a site lock.** That is its `(site, private?)` key, set once when it is spawned and recorded
   in the constellation's process table (a successor to `servo:components/constellation/process_manager.rs:12-14`). Each
   receiving channel is bound to one process, so the receiver always knows the sender's lock. The ipc-channel route is the
   identity.
3. **What is checked:**
   - A `PipelineId`, `BrowsingContextId` or `WebViewId` named in a message must belong to the sending process.
   - A URL or origin for cookies, storage, cache, Blob or `file:` access must fall inside the sender's site lock. Examples:
     `CoreResourceMsg::GetCookiesForUrl` and `SetCookieForUrl` (sent at `servo:components/shared/net/lib.rs:650,668,683`)
     carry the URL the script chose.
   - Navigations to `file:`, `about:` internal pages, or a cross-site URL are allowed only as a *request* that the browser
     decides on.
   - Sizes are bounded. postcard reads a length prefix and allocates, so a hostile frame can ask the trusted side for a
     huge allocation. Each channel gets a frame cap.
4. **On a failed check the renderer is killed, not answered.** That process's pipelines become crashed tabs
   (`News::Crashed`, `crates/lucinanet-ui/src/lib.rs:169`), and the event goes to the error log. A renderer that lies is
   compromised, and continuing to serve it only gives an exploit more chances to retry.
5. **Browser to renderer is trusted, but the browser hands out no more than the site needs.** A renderer gets only its own
   site's cookies. A password fill (`crates/lucinanet-servo/src/vault.rs:145-149`) goes only to a pipeline whose site lock
   matches the saved credential's site. The single process cannot make that guarantee today.
6. **Bootstrap.** The browser starts the renderer by re-executing its own binary with `--content-process <token>` (as
   `sandboxing.rs:258-260` does). The child connects, receives `UnprivilegedContent`, applies its sandbox **before it
   parses anything from the web**, and only then starts script (as `servo.rs:1501-1502` orders it).

## 3. The sandbox per platform

| | Renderer | Network |
|---|---|---|
| Files | none (fonts and resources arrive over IPC or as fds passed in) | the profile directory and the HTTP cache directory only |
| Network | none | outbound TCP/UDP, DNS |
| New processes | none | none (the VPN children stay with the browser) |
| Other processes | none: no ptrace, no `/proc/<other>` | none |
| Syscalls | an allowlist: memory, futex, IPC socket I/O, clocks, `exit` | a wider allowlist plus sockets |

### 3.1 Linux (the build host and other desktops)

Servo's sandbox for this target is gaol. The Linux profile allows only `/dev/urandom` and the resource files
(`servo:components/constellation/sandboxing.rs:106-127`). gaol unshares user and PID namespaces, chroots, and installs
seccomp (`gaol-0.2.1/platform/linux/namespace.rs:193`, `seccomp.rs:35-42`). It is x86_64-only in Servo's cfg (`sandboxing.rs:180-250`).

**Plan: our own small sandbox crate instead of gaol,** the same on x86_64 and aarch64. It applies these, in this order:

1. **User + PID + network + mount namespaces**, with an empty tmpfs root. The empty network namespace is the "no network"
   rule for the renderer. the build host allows this unprivileged today: `kernel.apparmor_restrict_unprivileged_userns = 0`, read
   2026-12-05. Stock Ubuntu defaults to 1, though, and grants the right per program through AppArmor profiles (the build host has
   ones for `chrome` and `chromium` in `/etc/apparmor.d`). So the packaging must ship a `lucinanet` AppArmor profile, or
   the sandbox falls back to steps 2-3 alone.
2. **Landlock** with an empty ruleset for the renderer, and the profile and cache directories for the network process.
   the build host's LSM list includes `landlock` (`/sys/kernel/security/lsm`, read 2026-12-05). Landlock needs no privilege and is
   the fallback when namespaces are refused.
3. **`PR_SET_NO_NEW_PRIVS` + seccomp-bpf**: an allowlist whose default action is `SECCOMP_RET_KILL_PROCESS`, with a
   `TRAP` mode used while the list is being built. the build host offers every action (`/proc/sys/kernel/seccomp/actions_avail`).
   The allowlist comes from running the page suite under `strace -f` in the renderer, not from guessing.

### 3.2 macOS

- gaol has a macOS profile (`sandboxing.rs:53-54`), but on Apple Silicon the parent takes the unsandboxed spawner, whose
  cfg includes `aarch64` (`:146-155`), and `create_sandbox` panics in the child
  (`servo:components/servo/servo.rs:1572-1584`).
- **Plan: Seatbelt (`sandbox_init` with our own SBPL profile) per renderer.** The profile is deny-by-default, allows reading
  the app bundle, and allows `mach-lookup` only for the font server (gaol's profile lists `com.apple.FontServer`), or none
  at all if fonts come over IPC. No network, no file writes. This is what Chromium does for its renderers.
- **App Sandbox** (entitlements) is a whole-app container, and it needs a real signing identity. Our bundle is ad-hoc
  signed on purpose (`packaging/macos/README.md:10`). It can come later, for the browser process, once a Developer ID flow
  exists. Seatbelt per child does not depend on it.
- ipc-channel on macOS uses Mach ports. Seatbelt must allow the ports the bootstrap hands over, and nothing else.

### 3.3 Juno (LucinaOS, Asterinas fork)

What the kernel offers today, read at `los:bf7a783`, and what a probe measured on Juno (`los:docs/research/juno-office.md:104-122`):

| Need | Juno today |
|---|---|
| Spawn by re-exec | Yes: `clone`, `clone3`, `execve`, and `CLONE_VM|CLONE_VFORK` for `posix_spawn` (`juno:syscall/arch/generic.rs:384-385,412`; `juno:process/clone.rs:172-178,344-357`) |
| seccomp / any syscall filter | **No.** Syscall 277 is not in the table, so it returns ENOSYS (`juno:syscall/mod.rs:342-347`). `PR_SET_SECCOMP` is not a supported prctl (`juno:syscall/prctl.rs:155-173,265-266`) |
| Landlock / file and socket LSM hooks | **No.** 444-446 return ENOSYS. The LSM layer has only `capability` and `yama` (`juno:security/lsm/modules/mod.rs:46-52`), with hooks for capability and ptrace-style access only (`juno:security/lsm/hooks/mod.rs:13-25`) |
| User namespace | **No.** `CLONE_NEWUSER` is EINVAL (`juno:process/clone.rs:809-817`); there is a single init namespace (`juno:process/namespace/user_ns.rs:16-43`) |
| PID / network namespace | **No.** Only NEWCGROUP, NEWIPC, NEWNS and NEWUTS are supported (`juno:process/namespace/nsproxy.rs:195-209`) |
| Mount namespace, chroot | Yes, as root (`juno:fs/vfs/path/mount_namespace.rs:153-156`; `juno:fs/vfs/path/resolver.rs:175-181`) |
| Another uid, `no_new_privs`, `capset` | Yes (`juno:syscall/prctl.rs:123-129`; `juno:process/credentials/credentials_.rs:632-659`; `juno:syscall/capget.rs:15`, `capset.rs:18`) |
| Keep a non-root process off the network | **No.** EACCES on `connect` happens only by accident (`check_port_privilege(0)`), and binding a port first gets round it (`juno:net/socket/util/port_privilege.rs:14-26`; `juno-office.md:118`) |
| Capabilities limit `mount` | **No.** Legacy `mount`, `umount2` and `pivot_root` have no capability check (`juno:syscall/mount.rs:17-75`, `pivot_root.rs:8-38`); the probe bound-mounted with every capability dropped |
| Unix sockets, `socketpair`, `SCM_RIGHTS` | Yes (`juno:syscall/socket.rs:34-41`, `socketpair.rs:16,41-51`, `net/socket/unix/ctrl_msg.rs:45,90-97`), **but** passing a Unix stream socket needs CAP_SYS_ADMIN (`ctrl_msg.rs:256-271`), and **`SOCK_SEQPACKET` is a `UnixStreamSocket`** (`juno:syscall/socket.rs:37-38`) |
| `memfd_create`, seals, `MAP_SHARED` | Yes (`juno:syscall/memfd_create.rs:12-47`; `fcntl.rs:43-44,242-243`; `mmap.rs:83-115`). No SysV shm (not needed) |
| futex, eventfd, epoll, pidfd | Yes (`juno:syscall/futex.rs:81-133`; `eventfd.rs:21`; `generic.rs:225-227`; `pidfd_open` 434) |

**What follows.**

1. **Stages (a)-(c) work on Juno as plain processes.** ipc-channel passes `IpcSender`s, which are seqpacket sockets, inside
   messages. Every reply channel in Servo's protocol is one. Juno lets that through only for a sender holding
   CAP_SYS_ADMIN. An unsandboxed renderer runs with the browser's credentials, so this works until stage (d).
2. **A Juno sandbox that is possible today** is weak. If the browser runs as root, the child can take a mount namespace and
   `chroot` into an empty directory, `setresuid` to a per-renderer uid, set `no_new_privs`, and drop every capability.
   That protects files and other processes. It does **not** keep the renderer off the network, does not shrink the kernel's
   attack surface (all syscalls stay reachable), does not stop `mount`, and **breaks ipc-channel** (item 1). Whether apps
   run as root today has to be checked: the launcher changes no uid (`los:crates/lucina-shell/src/apps.rs:327-366`).
3. **The asks for the Juno kernel lead**, in order of value to this plan:
   1. A syscall filter inherited over fork and exec: seccomp(2) with cBPF, or a Juno-native allowlist.
   2. Passing Unix stream and seqpacket sockets over `SCM_RIGHTS` without CAP_SYS_ADMIN (the socket-cycle GC that
      `ctrl_msg.rs:256-258` names as missing), or some other way to hand a channel to a process.
   3. Keeping a process off the network: the ~30-line "no network" prctl proposed in `juno-office.md:120`, or `CLONE_NEWNET`.
      Plus the port-0 privilege fix.
   4. A filesystem restriction that needs no root: Landlock, or file hooks in the LSM layer.
   5. Capability checks on legacy `mount`, `umount2` and `pivot_root`.
   6. Unsupported clone flags should fail instead of warning (`juno:process/clone.rs:264-286`). Also user and PID namespaces.
   7. `/proc/<pid>/smaps_rollup` or another way to read PSS/USS, for §4's measurement (not checked on Juno).
   8. Per-process ASLR and W^X: `docs/js-engine-plan.md:133-139` records that neither was seen. Without them a sandbox escape
      needs one bug fewer.

## 4. Memory budget

### 4.1 What we know

- The owner's 2026-12-01 benchmark, as the brief gives it: LucinaNet 306 MB against Chrome's 500 MB. **That run is not in
  this repository or in LucinaOS's docs.** WP-00 commits it as evidence, so that every later number is compared with the
  same pages, the same host and the same method.
- Older figures in the tree: example.com 136 / 85 MB, Wikipedia 204 / 263 MB and pokoin.com 521 MB for LucinaNet, against
  1.22-1.60 GB for Chrome summed over its processes. That is "about a sixth of Chrome's" (`los:docs/research/lucinanet.md:331-349`).
  These are one process for LucinaNet and the sum of all processes for Chrome (`:331`), so the gap closes as soon as
  LucinaNet also has several processes.
- The whole engine is 47.7 MB RSS at "engine up" on Juno (`evidence/juno/servo-hn.log:4`) and 172.7 MB after Hacker News
  has loaded (`:15`). On x86 Wikipedia, 72 MB of the 250 MB RSS is the binary's own mapped pages
  (`los:docs/research/lucinanet.md:233-235`). The binary is static, so a re-exec'd child maps the same file: those pages
  are counted in each child's RSS, but they are shared, so PSS and USS count them once.
- Allocator: jemalloc with `narenas:4` (`crates/lucinanet-servo/src/main.rs:22-27`). Every process gets its own arenas and
  its own dirty pages.

### 4.2 What one renderer adds (estimate, to be measured)

A renderer duplicates: the JS runtime and its heap; Stylo's parsed user-agent stylesheets and style caches; the font context
and glyph caches (system font *data* stays shared through memfd, §1.3); jemalloc's arenas and slack; ipc-channel's router
thread; and its own copy of the per-pipeline image cache. **Estimate: 15-35 MiB of private memory per renderer before any
page content.** Content memory (DOM, layout, images) only moves between processes; it does not grow. The decoded images of
shared resources can double if two sites use the same image, but today they already live per pipeline.

### 4.3 Keeping the win

1. **Same-site tabs share a process** (§2.2), and so do iframes of a site already open elsewhere.
2. **A process limit scaled to memory.** `max_renderers = clamp((MemAvailable − 500 MiB) / per_renderer_cost, 1, 8)`.
   It is evaluated at each new site, using the same `MemAvailable` that `LowMemory` already reads
   (`crates/lucinanet-servo/src/engine.rs:2111-2115`). Over the limit, a new site first evicts an idle background renderer
   (item 3). Only if none is idle does it share a renderer with another site, and the address bar then says the tab is
   not isolated. The fallback order is: isolate, discard idle, share.
3. **Discard idle renderers.** A background tab whose renderer has hosted nothing visible for 5 minutes (a proposal, to be
   tuned) is closed. The tab keeps its URL and session history and reloads when shown. This replaces part of today's
   low-memory ladder: under `FREE_CACHES_MIB`, discard idle renderers first. `LowMemory`'s jemalloc purge
   (`engine.rs:2222-2233`) is per process, so it becomes a broadcast.
4. **Sites the user is signed in to always isolate.** If item 2 has to share, it shares the unsigned sites first. Chrome on
   Android has the same rule.
5. **Network and storage share one process** (§2.1).

### 4.4 The measurement that decides it

Taken at **stage (b)** on the build host (pinned to CPUs 4-11, as in `los:docs/research/lucinanet.md:287`) and on the Juno laptop.
It uses **USS and PSS per process, summed** from `/proc/<pid>/smaps_rollup` (on Juno: see §3.3 ask 7), and RSS as well,
for comparison with the old tables:

- A: the 2026-12-01 page set, single-process build (the baseline).
- B: the same, stage (b) build (browser + network + 1 renderer).
- C: 5 tabs of one site (e.g. 5 Wikipedia articles), stage (c) with sharing.
- D: 5 tabs of 5 different sites, stage (c).
- E: D with the same pages in Chrome on the same host, summed over Chrome's processes.

Per-renderer cost = (B − A − network process USS) for one site, and (D − C) / 4 for each additional site.

**Decision rule** (a proposal for the owner):

- Per-renderer private cost ≤ 25 MiB and D ≤ 60% of E: per-site isolation on by default, limit as in §4.3.
- 25-50 MiB: isolation only for signed-in sites and cross-site iframes of them. Everything else shares one renderer per
  private/normal profile.
- Above 50 MiB: ship stages (a) and (b) only, with one sandboxed renderer, and find where the fixed cost goes before (c).

## 5. A staged path

Each stage ships on its own behind a build feature and a runtime switch, and each leaves the browser usable if the next one
never comes. The single-process build stays selectable until stage (d) is the default.

### Stage 0: groundwork (no user-visible change)
- Commit the 2026-12-01 benchmark and a memory script that reads USS/PSS per process (WP-00, WP-01).
- Compile Servo's `multiprocess` feature into a LucinaNet feature `mp`. Add the `--content-process` branch to `main.rs` and
  the child's `set_media_backend` (WP-02). Pin the ipc-channel fork (WP-03).
- **Test:** the web suite (`tests/web/`) passes with `force_ipc` on in one process. Every `GenericSender` is then a real
  ipc channel (`generic_channel/mod.rs:42-51`), which surfaces non-serializable messages without any process split (WP-04).
- **Measurement:** memory, page-load time and scroll latency of `force_ipc` against today, for the IPC overhead alone.

### Stage (a): network in its own process
- A new `UnprivilegedContent::NetworkService` (next to `sandboxing.rs:29-33`). The child runs `new_resource_threads`,
  `new_storage_threads` and the profile saver, and returns their `GenericSender`s. The constellation hands those out where
  it hands out the in-process ones today (`event_loop.rs:77-86`).
- `HttpState`'s embedder proxy (auth prompts, certificate errors) becomes a callback over IPC. The devtools sender
  (`resource_thread.rs:91`) is dropped while devtools is off.
- If the network process dies, the browser restarts it once and fails the pages in flight with a network error.
- **Test:** a strace run shows only the network process opening `AF_INET`/`AF_INET6` sockets (an extension of
  `tests/zero-network/`). Cookies, HSTS and logins survive a restart. Killing the network process mid-load gives a network
  error page, not a dead browser.
- **Measurement:** USS of the network process, and the load-time difference on the page set.

### Stage (b): one renderer process
- A **renderer host** process that can run several script event loops, spawned on request (§2.2). In this stage *all*
  event loops go to one host per profile (normal, private). The browser keeps the constellation, paint, canvas and media.
- Video frames from the media player stay in the browser and keep the zero-copy path (`media_images.rs:1-12`).
  `<video>` in the renderer talks to the player over IPC.
- A renderer crash shows each affected tab as crashed (`News::Crashed`), with a reload, and the browser stays up.
- **Test:** the web suite, the ax/agent tests (`docs/accessibility-tree.md`), find-in-page, zoom and password fill all pass.
  `kill -SEGV` on the renderer leaves the window responsive.
- **Measurement: §4.4 A against B. This decides the rest.**

### Stage (c): per-site renderers
- The site key becomes `(scheme, eTLD+1, private?)`. Renderer hosts are keyed by it, with sharing, the limit and discards
  (§4.3).
- **Browser-side validation is turned on here** (§2.3): site locks, ownership checks, URL checks on cookie, storage and
  Blob messages, frame caps, and kill-on-violation. Validation is not useful before there are two sites to keep apart.
- **Test:** an "evil renderer" harness. A test-only binary replaces the renderer and sends forged messages: another site's
  cookies, another process's pipeline, a 4 GiB length prefix, `file:` navigation. Each must be refused and the sender
  killed. A cross-site iframe page shows two renderer pids. Five same-site tabs show one.
- **Measurement:** §4.4 C, D and E.

### Stage (d): sandbox each
- Renderer: no files, no network, an allowlist of syscalls (§3). Network: its profile and cache directories, and sockets.
- The order is Linux first, because the build host has every primitive today, then macOS (Seatbelt). Juno gets the weak form
  (§3.3 item 2) only once ask 2 is answered, and the full form after asks 1, 3 and 4.
- **Test:** a probe run inside each sandboxed process. It must fail to `open("/etc/passwd")`, `socket(AF_INET)`, `ptrace`
  the browser and `execve`, and must still load the page suite. Seccomp first runs in `TRAP` mode with logging to build the
  allowlist, then in `KILL` mode.
- **Measurement:** start-up time of a renderer with and without the sandbox, and memory (the sandbox should add none).

## 6. Risks, and what breaks

- **Memory** (§4) is the main risk. It is decided by measurement at stage (b), before the expensive stages.
- **Agent navigation and the `juno_browser` tool.** No `juno_browser` identifier exists in this repository or in LucinaOS at
  `bf7a783`. What drives the page today is the ax socket:
  - `navigate`, `wait`, `tabs` and `find` (`crates/lucinanet-ax/src/lib.rs:803-837`; `docs/accessibility-tree.md:46-100`),
    served on the engine thread (`crates/lucinanet-servo/src/engine.rs:1706-1731`, `agent_navigate` `:988-1001`).
  - Accessibility actions go through `forward_accessibility_action` (`:1724`), and the tree arrives through
    `notify_accessibility_tree_update` (`:565`). These are embedder API calls that the constellation already routes to
    script by message, so they cross a process boundary without a new protocol. Latency grows by one IPC hop.
  - The planned `browser_*` tools (`los:docs/research/juno-lucina-tools.md:218-244`) read and act through
    `evaluate_javascript` and take screenshots from the shared `Page`. The frame stays in the browser process, so
    screenshots are unchanged. Script evaluation becomes a round trip to the renderer and can now fail because the
    renderer crashed or was discarded, so those tools need a "renderer gone" answer.
  - Agent `navigate` to a cross-site URL now changes process. "Wait for load" must follow the new pipeline, not the old one.
- **DevTools.** Not compiled in (`crates/lucinanet-servo/Cargo.toml:61`), and F12 is unwired (`crates/lucinanet-ui/src/keymap.rs:214`).
  Turning it on later in a multi-process build needs `DevtoolsControlMsg` to become Serialize
  (`servo:components/shared/devtools/lib.rs:61-62`), and the devtools server must stay in the browser, never in a renderer.
- **Extensions.** There are none. What exists is `compat.js` and the harness's user CSS/JS through `UserContentManager`
  (`crates/lucinanet-servo/src/engine.rs:1528-1548`), which is already sent to script by message. A future extension
  system has to be designed for this model: content scripts in the page's renderer, privileged parts in their own process.
- **Media.** The zero-copy YUV path assumes one address space (`media_images.rs:1-12`). The player stays in the browser (stage b).
- **Canvas** is drawn by a thread the constellation starts (`constellation.rs:6433`), so in this plan the browser parses
  canvas commands from untrusted renderers. That is a known hole, to be closed after stage (d) by drawing canvas in the
  renderer.
- **Incognito** must get its own renderers (§2.2). Otherwise private and normal same-site tabs share in-memory state.
- **ipc-channel's router** dying on a `select()` error (`docs/upstreams.toml:95-119`) becomes a browser crash caused by a
  renderer. WP-03 is a prerequisite for stage (b).
- **Untrusted deserialization.** postcard on hostile bytes returns an error rather than undefined behaviour, but it can ask
  for huge allocations, and Servo `unwrap`s many receive results. Every `recv` on a channel fed by a renderer must handle
  an error by killing that renderer, never by panicking the receiver.
- **Juno** cannot sandbox the renderer meaningfully today, and its ipc-channel transport stops working once privileges are
  dropped (§3.3). Stage (d) on Juno depends on kernel work that has not been scheduled.
- **Start-up.** A new site now pays for a process spawn, JS runtime set-up and the UA stylesheets. Spare-renderer
  pre-spawning hides this but costs memory, so it should be added only if measured load times need it.
- **Upstream drift.** The renderer host, site key and validation are changes to `servo:components/constellation`, which
  carries no LucinaNet edits today. They go in as patches under `patches/servo` and are reviewed at each Servo merge.

## 7. Work packages

Sizes are estimates: **S** is a day or less, **M** 2-5 days, **L** 1-3 weeks. "Who" follows the rule for this work:
network, cookie, TLS, IPC trust and sandbox code is **Sonnet or Opus only**, while scaffolding, scripts, UI and tests may be
**Qoder**.

| WP | What | Files | Size | Who | Check |
|---|---|---|---|---|---|
| 00 | Commit the 2026-12-01 benchmark (pages, host, method, numbers) | `evidence/memory/2026-12-01/` | S | Qoder | Numbers match the owner's 306 / 500 MB |
| 01 | Per-process memory script: USS/PSS/RSS summed over LucinaNet's process tree, and over Chrome's for E | `tests/memory/mp-budget.sh`, `crates/lucinanet-ui/src/lib.rs` (next to `rss_kib`, `:1329`) | M | Qoder | Reproduces WP-00 within 10% on today's build |
| 02 | `mp` feature: Servo `multiprocess`, the `--content-process` branch, `set_media_backend` in the child | `crates/lucinanet-servo/Cargo.toml`, `src/main.rs`, `src/engine.rs` | M | Sonnet | `cargo check --features mp` on x86_64 Linux, aarch64 musl (`scripts/build-juno.sh`) and macOS arm64; `-M` loads example.com |
| 03 | Pin the ipc-channel fork with the router-death fix | `Cargo.toml` `[patch.crates-io]`, the fork's `src/router.rs` | S | Sonnet | Fork tests; a test that kills the router's peer leaves no poisoned mutex |
| 04 | `force_ipc` conformance: run the web suite with every channel as IPC, and fix what does not serialize | `tests/web/` runner (Qoder); fixes in `patches/servo` (Sonnet) | M | Qoder + Sonnet | Suite green under `force_ipc` |
| 05 | Network process: `UnprivilegedContent::NetworkService`, resource + storage + profile saver in the child, embedder proxy over IPC | `servo:components/constellation/{sandboxing,constellation}.rs`, `servo:components/net/resource_thread.rs`, `servo:components/servo/servo.rs` → `patches/servo` | L | Opus | Stage (a) tests: strace, persistence, kill mid-load |
| 06 | Network process restart and in-flight failure | constellation, `crates/lucinanet-servo/src/engine.rs` | M | Sonnet | Kill test, 20 times in a row, no hang |
| 07 | Renderer host: one process, many event loops, "spawn an event loop here" message | `servo:components/constellation/event_loop.rs`, `process_manager.rs`, `servo:components/servo/servo.rs` (`run_content_process`) | L | Opus | Stage (b) tests; one renderer pid for all tabs |
| 08 | Media across the boundary: player in the browser, `<video>` over IPC | `crates/lucinanet-media`, `patches/servo` (media) | M | Sonnet | Video pages in the suite (`docs/youtube.md`) play; no frame copy added |
| 09 | Crashed-renderer UX: sad tab, reload, error-log entry | `crates/lucinanet-ui` (Qoder), `engine.rs` crash path `:672,930` (Sonnet) | S | Qoder + Sonnet | `kill -SEGV` test of stage (b) |
| 10 | Agent and ax across the boundary: the ax socket, `navigate` across processes, a "renderer gone" answer, password fill only to a matching site | `crates/lucinanet-ax`, `crates/lucinanet-servo/src/{engine,vault}.rs` | M | Sonnet (vault: Opus) | ax tests in `docs/accessibility-tree.md`; fill refused for a mismatched site |
| 11 | Site key `(scheme, eTLD+1, private?)`; renderer hosts keyed by it; sharing across browsing-context groups | `servo:components/constellation/constellation.rs:249-257,906-979`, `pub_domains.rs` | M | Opus | Cross-site iframe: 2 pids; 5 same-site tabs: 1 pid; private ≠ normal |
| 12 | Process limit, idle discard, low-memory broadcast | constellation, `crates/lucinanet-servo/src/engine.rs:2111-2233` | M | Sonnet | Scaled low-memory test (`LUCINANET_LOW_MEMORY_SCALE`) discards before it shares |
| 13 | Browser-side validation: site locks, ownership, URL checks on `CoreResourceMsg` and storage, frame caps, kill on violation | `servo:components/constellation`, `servo:components/net`, `servo:components/storage` | L | Opus | Evil-renderer harness (WP-14) all refused |
| 14 | Evil-renderer harness: a test binary that replaces the renderer and sends forged messages | `tests/mp/evil-renderer/` | M | Qoder (scaffold) + Opus (the cases) | Every case refused and the sender killed; none crashes the browser |
| 15 | Linux sandbox crate: namespaces, Landlock, `no_new_privs`, seccomp allowlist, and an AppArmor profile for packaging | `crates/lucinanet-sandbox/` (new), `packaging/` | L | Opus | Probe in renderer and network process; suite green in `KILL` mode |
| 16 | macOS Seatbelt profile per renderer and network process | `crates/lucinanet-sandbox/src/macos.rs`, `packaging/macos` | M | Opus | Probe on the build Mac; suite green |
| 17 | Juno: the weak sandbox (§3.3 item 2) plus the kernel asks, written up and sent to the Juno kernel lead | `crates/lucinanet-sandbox/src/juno.rs`; asks as a LucinaOS issue | M | Opus | Probe on QEMU (`los:scripts/qemu-sandbox-probe.sh`) and on the laptop |
| 18 | Memory decision run (§4.4 A-E) and the report to the owner | `evidence/memory/mp-<date>/`, this document | S | Sonnet | Owner decides per the rule in §4.4 |

**Order and gates.** 00-04 can start once the owner says go. 05-06 make stage (a). 07-10 make stage (b), and **18 runs at
the end of (b) and gates everything after it**. 11-14 make stage (c). 15-17 make stage (d). Stage (d) on Juno waits for
the kernel asks.

## Open questions

1. Do Juno apps run as root today? The launcher (`los:crates/lucina-shell/src/apps.rs:327-366`) suggests they run as
   whatever the shell runs as. The answer decides whether §3.3 item 2 is possible at all.
2. Where is the 2026-12-01 benchmark, and was Chrome's 500 MB the sum of all its processes or the largest one? The older
   tables measured both ways (`los:docs/research/lucinanet.md:287,334`).
3. Lever C (`docs/specs/connector.md:117-148`): will the network process become the Juno system network service, or sit
   beside it? The IPC answer there (a socket pair, a shared ring, an fd) should be the same one used here.
4. Feature unification: no direct dependency enables `servo-base/multiprocess` today. `cargo tree` could not resolve
   offline on the build host on 2026-12-05 (`lucina-fontsan` missing from the cache), so WP-02 confirms this on the build host.

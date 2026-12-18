<div align="center">

![Lucinet](assets/logo/lucinanet.svg)

# Lucinet

**Toward a production-grade web browser and engine in Rust—memory safe, high-performance, and agent-native.**

[![CI](https://github.com/gvitolocs/Lucinet/actions/workflows/ci.yml/badge.svg)](https://github.com/gvitolocs/Lucinet/actions/workflows/ci.yml) [![License MPL-2.0](assets/badges/license-mpl-2.0.svg)](LICENSE) [![Latest release](assets/badges/latest-release.svg)](https://github.com/gvitolocs/Lucinet/releases/latest)

</div>

**News:**

- 2026-12-08: **Pages paint on the machine's own GPU.** WebRender now rasterizes into a hardware GL context the engine
  stands up, with shaders for blur, gradient and shadow, and decoded video planes are uploaded to the device instead of
  pulled through CPU memory. Where no adapter answers, the pure-Rust software rasterizer paints the same page—and it
  needs neither a GL driver nor a display server.
- 2026-12-08: **AVIF decodes in Rust.** `rav1d`, an AV1 decoder written in Rust, is the AVIF image path—no C media or
  image library sits between a page's bytes and a frame buffer.
- 2026-12-08: **CSS grows where sites need it.** The inline layout path clamps text to a line budget (`line-clamp`, what
  sites spell `-webkit-line-clamp`), and the style engine gained container query length units, `background-clip: text`,
  `mask-image`, and `aspect-ratio`.
- 2026-12-07: **A frame keeps its pace, and a busy page cannot starve you.** Frames are scheduled against the display's
  vsync (CVDisplayLink on macOS, the monitor's own refresh rate elsewhere), occluded windows are throttled, and the
  engine's turn drains input and script evaluation before it pays for the next frame.
- 2026-12-06: **WebAssembly in LucinaJS.** The Rust JavaScript runtime decodes, instantiates, and calls a wasm module in
  the page process, with a per-instance memory cap.
- **Agentic control is a feature, not a debug port.** One Unix socket carries the page's accessibility tree and the
  browsing tools over it—read the page, inspect its style, evaluate script, click, screenshot—from `lucinet-ctl` or any
  agent, against the window on the screen or a run nobody is watching.

## Introducing Lucinet

The future of the web platform belongs to Rust—a systems programming language that delivers safety, performance, and
productivity at once. The open question is not whether browsers should move from C++ to Rust, but how we get there.

Legacy engines follow an _incremental_ path. Rust is introduced a component at a time—bindings here, a safe wrapper
there, one rewritten subsystem—into a codebase shaped by two decades of C++ interfaces, designs, and assumptions. As a
newcomer inside that codebase, Rust must compromise on safety, clarity, and ergonomics to stay compatible with the
legacy structures around it, and new Rust code cannot retroactively eliminate the memory-safety debt of the C++ it does
not touch. The class of defect that dominates browser security history stays in the build. The same compromise repeats
at the top of the stack: introspection and control reach an opaque monolith only through developer-protocol shims meant
for a human with a debugger, so **an agent gets an afterthought where it needs a first-class interface**.

Lucinet takes a _clean-slate_ path. The engine, the JavaScript runtime, the rasterizer, the decoders, and the TLS stack
are one rewritten Rust platform, and the browser around them is Rust as well. Building from the ground up liberates us
from the constraints of a legacy codebase and from preserving compatibility for designs no one is free to change.
**Languages shape our way of thinking.** Through the lens of a modern language, Lucinet rethinks what a browser engine
is allowed to be:

- **Modern architecture — LucinaEngine.** The engine is built cleanly in Rust across the whole rendering path: the DOM,
  CSS parsing, cascading, and layout on Stylo—line clamping and container query length units included—WebRender on the
  machine's GPU, a pure-Rust software rasterizer in `raster/core` as the fallback and the headless path, pure-Rust AVIF
  and AV1 decoding through `rav1d` over the same Rust media stack that serves `<video>` and WebAudio, and networking on
  `rustls` with the `graviola` crypto provider. The same code is the desktop app, the measurement run, and the page an
  agent reads.

- **Modern design — LucinaJS.** JavaScript executes on [LucinaJS](https://github.com/gvitolocs/LucinaJS), a pure-Rust
  JavaScript runtime: parser, bytecode compiler and VM, a moving garbage collector, the `Intl` built-ins, and
  WebAssembly. Where a legacy engine embeds a C++ JS engine behind a foreign-function boundary, Lucinet runs a page's
  script on Rust terms—same language, same invariants, same heap to reason about.

- **Modern code — safe by construction.** Safety is a build rule, not a review habit. The browser opens no socket and
  sends no byte until the person navigates, proved by `tests/zero-network`. An auxiliary window needs a real user
  activation, so a page cannot open one behind your back. Images, fonts, and media are decoded by Rust crates rather
  than C libraries, and the software rasterizer needs neither a GL driver nor a display server. What reaches a person is
  verified rather than assumed: the rasterizer is held against a per-pixel oracle, the page-control rules are
  machine-proved with Verus, and `tests/name/check-visible-names.sh` fails a build whose visible strings break the rule
  this page keeps—**Lucinet** for the browser, **LucinaEngine** for the engine.

- **Modern tooling — agent-native (`lucinet-ctl` / `lucina-ax`).** Lucinet speaks to an agent as fluently as to a
  screen reader. `lucinanet-ax` serves the page tree and the browsing tools on the `lucina-ax` accessibility
  protocol—a Unix socket private to the user, mode `0600`—and `lucinet-ctl` drives it from a shell, against the live
  window or a run nobody is watching: read the page (`tree`, `find`, `wait`, `tabs`), ask what a tree cannot answer
  (`inspect --at`, `--selector`, `--overlays`, each with rects and computed styles), run script (`eval`), stream the
  console, and act for real (`act`, `click-at`, `press`, `screenshot`)—every reply returning the page as it is
  afterward. A control whose own label says send, pay, or delete carries a `jev_drive` mark, and the guard still needs a
  person's OK before it is pressed.

Lucinet aims to become **a production-grade, memory-safe web browser and engine**, with performance that makes the
software path a choice rather than a limitation. It loads a page, lays it out, composites it, and decodes its media in
Rust today; the road ahead is breadth—audio and GPU surfaces on Linux, and the arm64 and mobile targets below.

## Getting Started

### Supported Platforms

Lucinet targets modern, 64-bit platforms only.

A **development platform** is where you build and test Lucinet.

| Development Platform            |
| ------------------------------- |
| macOS 15 (Apple silicon, arm64) |
| Linux x86_64                    |

A **target platform** is a platform on which Lucinet runs for a person.

| Target Platform  | Tier   |
| ---------------- | ------ |
| macOS (arm64)    | Tier 1 |
| Linux (x86_64)   | Tier 1 |
| Linux (arm64)    | Tier 2 |
| Android (arm64)  | Tier 3 |
| Windows (x86_64) | Tier 3 |

Tier definitions:

- **Tier 1:** Fully supported. CI builds and tests the browser on macOS arm64 and Linux x86_64 on every push and pull
  request, and the release workflow packages a file for each. macOS composites on the GPU and plays sound through
  CoreAudio; on Linux the same media stack is in place and the ALSA output is its next step.
- **Tier 2:** Actively developed. The static aarch64 musl build exists and is how the engine reaches arm boards, but it
  is not yet covered by CI or a published artifact.
- **Tier 3:** Early-stage or experimental. Dedicated probe workflows build these targets weekly and on the pushes that
  touch them, name their blockers in the job summary rather than break the branch, and attach no file yet.

### For End Users

Each release on [GitHub Releases](https://github.com/gvitolocs/Lucinet/releases) attaches an app bundle for Apple
silicon macOS and a tarball for Linux x86_64, with the size and `sha256` of every file in the release notes and a build
provenance attestation alongside them.

- **macOS.** Unzip and open the app. Builds are ad-hoc signed and not yet notarized, so the first launch needs
  System Settings → Privacy & Security → **Open Anyway**; after that it opens by double-click.
- **Linux.** Extract the tarball and run the executable in `bin/`. It needs glibc 2.35 or newer and opens its window on
  X11, so a Wayland session runs it through XWayland.
- **Fonts.** Lucinet uses no fontconfig: it searches the system font directories, or the ones `LUCINANET_FONT_DIRS`
  names. The Linux tarball carries its own faces under `share/`, so it draws text on a bare machine—keep that folder
  where the tar puts it.

```bash
open Lucinet.app                # macOS
bin/lucinanet                   # Linux, from the extracted tarball
```

### For Browser & Engine Developers

You need a C and C++ toolchain (`clang` and `clang++`), `make` and a POSIX shell for the allocator's own build,
`python3` for the codegen scripts, and the Rust toolchain pinned in `rust-toolchain.toml` (1.99.1). Point the build at
your compilers, then:

```bash
git clone https://github.com/gvitolocs/Lucinet
cd Lucinet
cargo build --release -p lucinanet-servo --features desktop,media
```

`desktop` pulls in the window toolkit—without it there is no window—and `media` installs the Rust backend that plays a
page's video and audio. `--release` is the profile that ships; CI and the scripts use the faster `--profile probe`.

```bash
target/release/lucinanet-servo --desktop https://example.com
```

Rendering a page without opening one is a measurement door: add the `harness` feature to that build and
`--render https://example.com out.png 1280x800` paints the PNG with no window and no display server. A shipped binary
carries no such door (`docs/harness-doors.md`), and a picture of a page that is already open needs none of it:
`lucinet-ctl screenshot out.png`.

Then drive it as an agent would. `lucinet-ctl` is the one binary of the `lucinanet-ax` crate
(`cargo run -p lucinanet-ax --bin lucinet-ctl -- <command>`), and it finds the running window's socket on its own:

```bash
lucinet-ctl status
lucinet-ctl navigate https://news.ycombinator.com --wait load
lucinet-ctl tree
lucinet-ctl inspect --selector 'a' --limit 5
lucinet-ctl eval 'document.querySelectorAll("a").length'
lucinet-ctl click-at 860 120
lucinet-ctl console --limit 20
```

It prints the page a screen at a time, exits non-zero when the browser refuses so a script can branch on the answer, and
takes `--json` when a human line would have to leave something out.

## Architecture & Documentation

One repository holds the workspace: `crates/` is the browser—the window and its chrome, the address bar, session
history, bookmarks, settings, permissions, the media backend, the accessibility bridge, and the embedder that binds them
to the engine—while the engine, WebRender, the glyph rasterizer, the JavaScript runtime, the style engine, and the AV1
decoder are vendored and pinned so the tree is reproducible. `docs/upstreams.toml` names every upstream, the commit it
is based on, and what we changed, so any directory can be diffed against its origin.

- [The page's accessibility tree, with actions](docs/accessibility-tree.md) — the socket, its protocol, and every `lucinet-ctl` command.
- [Frame scheduling](docs/design/frame-scheduling.md) — vsync pacing, urgent frames, and the priority loop.
- [Media in Rust](docs/media.md) — demuxers, decoders, MSE, WebAudio, and the sound sinks.
- [Privacy](docs/privacy.md) and [zero-network startup](tests/zero-network/README.md) — what the browser does before you ask it to do anything.
- [Harness doors](docs/harness-doors.md) — which measurement and automation doors exist only in a test build.
- [Visible names](tests/name/README.md) — the gate that keeps the browser and the engine called by their real names everywhere a person reads.

## License

Lucinet's own code is licensed under the [Mozilla Public License, version 2.0](https://www.mozilla.org/en-US/MPL/2.0/),
declared in `Cargo.toml` and reproduced in [LICENSE](LICENSE); MPL-2.0 keeps file-level copyleft while letting upstream
terms stay with upstream code. [NOTICE](NOTICE) names every upstream project, the commit it came from, what we changed,
and its license. The logo files under `assets/logo/` are MIT.

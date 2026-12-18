# Frame scheduling in LucinaEngine: vsync-driven, the way Chromium and Firefox do it

Status: implemented on 2026-12-07 (engine `ln-vsync-frames`, LucinaNet `ln-vsync-frames`). This replaces the
script thread's fixed fallback timers: 500 ms, then 33 ms, for an animation turn that built no display list, plus
20 ms and 16 ms for rendering updates.

## Why the old scheme froze

The renderer ticked animations only from inside a paint (`BaseRefreshDriver::notify_will_paint`, which ran in
`Painter::render`). A requestAnimationFrame callback that changed nothing visible built no display list, so no
paint happened and no tick came. Script then fell back to its own timer (500 ms in LucinaNet), which caused the
500-620 ms freezes on Duolingo's Lottie owl. The 33 ms value from earlier tonight only shortened that timer. Real
browsers have no such timer: the frame clock runs on vsync while anything wants frames, damage or not.

## How Chromium does it

* **The frame clock** is a `viz::BeginFrameSource` (`components/viz/common/frame_sinks/begin_frame_source.{h,cc}`)
  with `BeginFrameObserver`s. On macOS it is driven by the display link
  (`components/viz/service/frame_sinks/external_begin_frame_source_mac.cc`, over `ui/display/mac/display_link_mac.*`).
  When no hardware source exists, `DelayBasedBeginFrameSource` provides a timer at the display interval.
  `BackToBackBeginFrameSource` serves the uncapped and test modes.
* **Subscribing.** `cc::Scheduler` (`cc/scheduler/scheduler.cc`) subscribes to BeginFrames while
  `SchedulerStateMachine::ShouldSubscribeToBeginFrames()` holds (`cc/scheduler/scheduler_state_machine.cc`, ~l.1166):
  `visible_ && (BeginFrameRequiredForAction() || BeginFrameNeededForVideo() || ProactiveBeginFrameWanted())`.
  `BeginFrameRequiredForAction()` includes `needs_begin_main_frame_`, with no damage required. A rAF loop therefore
  receives a BeginFrame every vsync even when its callback changes nothing. Drawing is decided separately
  (`needs_redraw_`).
* **rAF.** `ScriptedAnimationController::ScheduleAnimationIfNeeded(kRAF)`
  (`third_party/blink/renderer/core/dom/scripted_animation_controller.cc`) asks the compositor for a main frame
  (`LayerTreeHost::SetNeedsAnimate`, `cc/trees/layer_tree_host.cc`). The next BeginFrame becomes a `BeginMainFrame`
  (`cc/trees/proxy_main.cc`), which runs animations and rAF (`PageAnimator::ServiceScriptedAnimations`). Callbacks
  that request another frame re-arm `needs_begin_main_frame_`, so the loop follows vsync.
* **Throttling.** A hidden page sets `visible_ = false` (`RenderWidgetHostImpl::WasHidden`), so it stops subscribing
  and rAF stops. On macOS and Windows, fully occluded windows are treated as hidden (occlusion tracking:
  `Visibility::OCCLUDED` in `content/browser/web_contents/web_contents_impl.cc`).
  `--disable-backgrounding-occluded-windows` turns this off. Off-screen and hidden cross-origin iframes get their
  rendering throttled (`LocalFrameView::ShouldThrottleRendering`, `UpdateRenderThrottlingStatus`, in
  `third_party/blink/renderer/core/frame/local_frame_view.cc`).

## How Firefox does it

* `nsRefreshDriver` (`layout/base/nsRefreshDriver.cpp`) ticks its observers: rAF, style flush, animations, paint.
  It is driven by a `VsyncRefreshDriverTimer` (~l.439) from the platform `VsyncSource`. On macOS that is
  `OSXVsyncSource` on `CVDisplayLinkCreateWithActiveCGDisplays` (`gfx/thebes/gfxPlatformMac.cpp`, ~l.724-800).
* The timer stops when no refresh driver has observers, and starts again when something is added.
* Throttled documents (hidden tabs, off-screen iframes) move to an `InactiveRefreshDriverTimer` (~l.1049,
  `ChooseTimer` ~l.1388). It runs at `layout.throttled_frame_rate` (1 Hz) and backs off further for long-inactive
  tabs.

## What LucinaEngine does now

1. **One frame clock in the renderer** (`components/paint/refresh_driver.rs`, `BaseRefreshDriver`).
   * Observers (rAF and animation ticks, script's one-frame requests, fling) keep frames coming. While any exist,
     the next frame start is requested from the embedder's `RefreshDriver`.
   * Each frame start runs `begin_frame()` on the next engine-loop turn (`Painter::perform_updates`) and ticks
     every observer whether or not anything painted: Chromium's `needs_begin_main_frame_`.
   * Paints are folded into frames: one paint per frame start while frames run.
   * When the last observer goes, no more frames are requested.
2. **Script never times frames** (`components/script/event_loop/script_thread.rs`).
   * While animations or rAF callbacks run, the refresh driver ticks the thread every frame.
   * Otherwise a document that needs a rendering update, or has input pending, sends
     `PaintMessage::RequestRenderingUpdate`. That is one frame at the next vsync, like Chromium's
     `SetNeedsBeginMainFrame` or Firefox's `ScheduleViewManagerFlush`.
   * Throttled (hidden), render-blocked and canvas-waiting documents request nothing.
   * The one remaining timer is a 100 ms lost-frame watchdog. It is cancelled by every rendering update, never
     fires while vsync ticks, and only bounds a frame that never comes.
3. **The vsync source** (LucinaNet `crates/lucinanet-servo/src/vsync.rs`, used by `soft.rs`'s
   `PacedRefreshDriver`).
   * On macOS it is a `CVDisplayLink`. It starts with the first frame request and stops 250 ms after the last,
     like Chromium's DisplayLinkMac. A page that animates nothing costs no vsync wakeups.
   * Frames start on the first vsync at or after the paced start, minus half a refresh, so a one-refresh interval
     means every vsync (16.7 ms at 60 Hz, 8.3 ms at 120 Hz).
   * Elsewhere, or when the link cannot be created (`LUCINANET_NO_DISPLAY_LINK=1`), a timer runs at the monitor's
     refresh rate as winit reports it (`lucinanet_ui::display`). The engine's own `TimerRefreshDriver`, used only
     by an embedder without a driver, is a 60 Hz timer.
   * The software-paint pacer still holds frames to at most half the time painting, and to a playing video's rate.
     Input still starts a frame at once.
4. **Throttling.**
   * Hidden webviews (background tabs) already throttle their pipelines (constellation `send_throttle_messages`),
     which takes them out of `animating()`, so they stop ticking.
   * New: a window that winit reports as `Occluded` (fully covered, minimized, other Space) hides its shown tab the
     same way, and shows it again when it is seen. `LUCINANET_DISABLE_BACKGROUNDING_OCCLUDED_WINDOWS=1` opts out,
     as Chromium's flag does.

Not done yet:
* A display link that follows the window to another monitor (`CVDisplayLinkSetCurrentCGDisplay`).
* Firefox's 1 Hz throttled timer: throttled documents tick not at all, which is Chromium's choice.
* Throttling of off-screen cross-origin iframes.

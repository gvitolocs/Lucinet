// LucinaNet compat shims (docs/compat-shims.md): the web APIs LucinaJS does not implement that real pages call
// without feature-testing. The engine injects this as a user script at document start, in every frame, before the
// page's own scripts and before a harness build's user script (docs/harness-doors.md); `LUCINANET_COMPAT_SHIMS=0` turns it off.
// Every definition is guarded, so an API the engine does have is left exactly as it is.
// Everything below stays at ES5 level syntax (var, function expressions, no arrow, no class, no template string,
// no block scoping) on purpose: LucinaJS parses this file as one script, so a single construct it does not accept
// would take the whole shim down, and only a page run would show it.
(function (global) {
  if (!global) { return; }

  // --- requestIdleCallback / cancelIdleCallback ---
  // There is no idle scheduler, so a queued callback is handed to the ordinary timer queue about a millisecond later
  // and is never reported as having timed out; the `timeout` option is accepted and never needed.
  var idleTimers = {};
  var idleNext = 1;
  if (typeof global.requestIdleCallback === "undefined") {
    global.requestIdleCallback = function (callback, options) {
      var id = idleNext++;
      var start = Date.now();
      idleTimers[id] = setTimeout(function () {
        delete idleTimers[id];
        if (typeof callback !== "function") { return; }
        callback({
          didTimeout: false,
          timeRemaining: function () { return Math.max(0, 50 - (Date.now() - start)); }
        });
      }, 1);
      return id;
    };
  }
  if (typeof global.cancelIdleCallback === "undefined") {
    global.cancelIdleCallback = function (id) {
      var timer = idleTimers[id];
      if (timer) { clearTimeout(timer); delete idleTimers[id]; }
    };
  }

  // --- scheduler.postTask / scheduler.yield ---
  // Tasks run on the timer queue, honouring `delay` and an AbortSignal; `priority` is accepted and has no meaning
  // with one queue. A task that throws rejects its promise, as the API does.
  if (typeof global.scheduler === "undefined") {
    var queued = function (run, options) {
      return new Promise(function (resolve, reject) {
        var delay = options && typeof options.delay === "number" && options.delay > 0 ? options.delay : 0;
        var signal = options ? options.signal : null;
        var timer = null;
        var onAbort = null;
        var settled = false;
        var detach = function () {
          if (signal && onAbort && signal.removeEventListener) { signal.removeEventListener("abort", onAbort); }
        };
        var abort = function () {
          if (settled) { return; }
          settled = true;
          if (timer) { clearTimeout(timer); timer = null; }
          detach();
          // The API rejects with an AbortError DOMException; an Error carrying the name is the closest this reaches.
          var error = new Error("The user aborted a request.");
          error.name = "AbortError";
          reject(error);
        };
        if (signal && signal.aborted) { abort(); return; }
        timer = setTimeout(function () {
          timer = null;
          if (settled) { return; }
          settled = true;
          detach();
          if (!run) { resolve(undefined); return; }
          try { resolve(run()); } catch (error) { reject(error); }
        }, delay);
        if (signal && signal.addEventListener) {
          onAbort = abort;
          signal.addEventListener("abort", onAbort);
        }
      });
    };
    global.scheduler = {
      postTask: function (callback, options) {
        return queued(function () {
          return typeof callback === "function" ? callback() : callback;
        }, options);
      },
      yield: function (options) { return queued(null, options); }
    };
  }

  // --- FontFaceSet.prototype.check ---
  // The engine's FontFaceSet has add/delete/load/ready/status and no `check`. Duolingo's signed-in app calls
  // `document.fonts.check(...)` during its first render; the TypeError reaches its RedirectingErrorBoundary, which
  // unmounts and reloads the app, and the third reload in a minute lands on /errors/500.html. CSS Font Loading
  // §find-the-matching-font-faces: `check` is true when no face in the set matches the families of `font`, or every
  // matching face has status "loaded"; false when one of them is still unloaded, loading or errored. A `font` that
  // has no family list is answered true rather than with the spec's SyntaxError: a throw is exactly what broke the page.
  (function () {
    var FFS = global.FontFaceSet;
    var proto = FFS && FFS.prototype;
    if (!proto || typeof proto.check === "function") { return; }
    function families(font) {
      var s = String(font == null ? "" : font).trim();
      // The family list follows the size (`12px`, `1.2em`, `100%`, optionally `/line-height`).
      var m = /(?:^|\s)(?:[\d.]+(?:[a-z]+|%)|xx-small|x-small|small|medium|large|x-large|xx-large|smaller|larger)(?:\s*\/\s*\S+)?\s+(.+)$/i.exec(s);
      if (!m) { return []; }
      return m[1].split(",").map(function (f) { return f.trim().replace(/^["']|["']$/g, "").toLowerCase(); })
        .filter(function (f) { return f.length > 0; });
    }
    Object.defineProperty(proto, "check", {
      configurable: true, writable: true, enumerable: false,
      value: function check(font, text) {
        var want = families(font);
        if (!want.length) { return true; }
        var ok = true;
        try {
          this.forEach(function (face) {
            var fam = String(face.family || "").trim().replace(/^["']|["']$/g, "").toLowerCase();
            if (want.indexOf(fam) !== -1 && face.status !== "loaded") { ok = false; }
          });
        } catch (e) { return true; }
        return ok;
      }
    });
  })();

  // --- Element.prototype.animate: the feature-detected Web Animations fallback ---
  // What stays out of this file is the *naming* of Web Animations: no `Animation`, no `KeyframeEffect`, no
  // `document.timeline`. Measured on youtube.com, a document-start `Animation` is what preempted the page's own
  // fallback loader (it feature-tests `Animation`, finds one, and never fetches jsbin/web-animations-next-lite,
  // which is the thing that would have defined `KeyframeEffect` alongside it), and the page died on
  // `KeyframeEffect is not defined` instead. Half a Web Animations API is worse than none; docs/compat-shims.md.
  //
  // What goes in is the *behaviour* of the member the engine already advertises. `Element::Animate`
  // (LucinaNet-servo components/script/dom/element/element.rs) stops before Step 6, the procedure that plays the
  // animation: it returns an `Animation` and applies no keyframe at all. Duolingo detects native
  // `Element.prototype.animate` and hides a full-screen backdrop with
  // `el.animate([{ opacity: 0 }], { duration: 0, fill: "forwards" })`, so on the stub `div._1ATOC._1Fnem` and
  // `div._1ATOC._2zxQ8 stay at opacity 1 and the whole page dims grey.
  //
  // The first call to `animate` probes the engine's own version with the exact call above on a hidden element and
  // reads back what style computes. If the engine paints, `nativeAnimateWorks` turns true and this wrapper delegates
  // forever after, so the shim retires itself the moment Step 6 lands upstream without a change here; if it does not,
  // the fallback below answers, and it answers the same way for an engine that has no `animate` at all.
  var waapiProto = (typeof global.Element === "function" && global.Element.prototype) ? global.Element.prototype : null;
  // The animations this file is running, with the element each one writes and the properties it writes. Kept outside
  // the wrap guard below because `getAnimations` has to read it whether or not this frame wrapped anything.
  var waapiRunning = [];
  var origAnimate = (waapiProto && typeof waapiProto.animate === "function") ? waapiProto.animate : null;
  var nativeAnimateWorks = null;
  var WAAPI_META = ["offset", "easing", "composite"];

  var waapiIsArray = function (value) { return Object.prototype.toString.call(value) === "[object Array]"; };
  // A property name with a dash in it is either a custom property (`--brand`) or the kebab-case spelling of an
  // ordinary one; both only reach `style` through setProperty. CamelCase is what a keyframe object normally carries
  // and goes straight onto the declaration.
  var waapiDashed = function (name) { return name.indexOf("-") >= 0; };
  var waapiHas = function (list, name) {
    for (var i = 0; i < list.length; i++) { if (list[i] === name) { return true; } }
    return false;
  };
  var waapiWrite = function (el, name, value) {
    if (!el || !el.style) { return; }
    try {
      if (value === "" || value === null || value === undefined) {
        if (waapiDashed(name) && el.style.removeProperty) { el.style.removeProperty(name); }
        else { el.style[name] = ""; }
      } else if (waapiDashed(name) && el.style.setProperty) {
        el.style.setProperty(name, String(value));
      } else {
        el.style[name] = String(value);
      }
    } catch (ignored) {}
  };
  var waapiApply = function (el, frame) {
    if (!el || !frame) { return; }
    for (var name in frame) {
      if (!Object.prototype.hasOwnProperty.call(frame, name) || waapiHas(WAAPI_META, name)) { continue; }
      waapiWrite(el, name, frame[name]);
    }
  };
  var waapiSnapshot = function (el, names) {
    var saved = {};
    for (var i = 0; i < names.length; i++) {
      var name = names[i];
      var value = "";
      try {
        if (waapiDashed(name)) {
          value = (el.style && el.style.getPropertyValue) ? String(el.style.getPropertyValue(name)) : "";
        } else if (el.style && el.style[name] !== undefined && el.style[name] !== null) {
          value = String(el.style[name]);
        }
      } catch (ignored) {}
      saved[name] = value;
    }
    return saved;
  };
  var waapiRestore = function (el, saved) {
    for (var name in saved) {
      if (!Object.prototype.hasOwnProperty.call(saved, name)) { continue; }
      waapiWrite(el, name, saved[name]);
    }
  };
  // Both keyframe shapes the spec allows arrive: the list of per-keyframe objects, and the property-indexed
  // `{ opacity: [1, 0], transform: "scale(1)" }` form, where a scalar is one keyframe and a list is one per entry.
  var waapiFrames = function (keyframes) {
    var frames = [];
    var i, j, name;
    if (waapiIsArray(keyframes)) {
      for (i = 0; i < keyframes.length; i++) {
        if (keyframes[i] && typeof keyframes[i] === "object") { frames.push(keyframes[i]); }
      }
      return frames;
    }
    if (!keyframes || typeof keyframes !== "object") { return frames; }
    var props = [];
    var longest = 0;
    for (name in keyframes) {
      if (!Object.prototype.hasOwnProperty.call(keyframes, name)) { continue; }
      var values = waapiIsArray(keyframes[name]) ? keyframes[name] : [keyframes[name]];
      props.push({ name: name, values: values });
      if (values.length > longest) { longest = values.length; }
    }
    for (i = 0; i < longest; i++) {
      var frame = {};
      for (j = 0; j < props.length; j++) {
        // A property with fewer values than the others stops contributing after its own last one.
        if (i < props[j].values.length) { frame[props[j].name] = props[j].values[i]; }
      }
      frames.push(frame);
    }
    return frames;
  };
  var waapiPropertyNames = function (frames) {
    var names = [];
    for (var i = 0; i < frames.length; i++) {
      for (var name in frames[i]) {
        if (!Object.prototype.hasOwnProperty.call(frames[i], name)) { continue; }
        if (waapiHas(WAAPI_META, name) || frames[i][name] === undefined || waapiHas(names, name)) { continue; }
        names.push(name);
      }
    }
    return names;
  };
  // `duration` as a bare number is the shorthand a page passes when it has nothing else to say.
  var waapiTiming = function (options) {
    var timing = { duration: 0, delay: 0, fill: "none", iterations: 1, direction: "normal", id: "" };
    if (typeof options === "number") {
      timing.duration = (isFinite(options) && options > 0) ? options : 0;
      return timing;
    }
    if (!options || typeof options !== "object") { return timing; }
    var positive = function (value, dflt) {
      return (typeof value === "number" && isFinite(value) && value >= 0) ? value : dflt;
    };
    timing.duration = positive(options.duration, 0);
    timing.delay = positive(options.delay, 0);
    if (typeof options.iterations === "number" && options.iterations >= 0) {
      // Infinity is a legal count and means the animation never settles on its own.
      timing.iterations = options.iterations;
    }
    var fills = ["none", "forwards", "backwards", "both"];
    if (typeof options.fill === "string" && waapiHas(fills, options.fill)) { timing.fill = options.fill; }
    var directions = ["normal", "reverse", "alternate", "alternate-reverse"];
    if (typeof options.direction === "string" && waapiHas(directions, options.direction)) {
      timing.direction = options.direction;
    }
    if (typeof options.id === "string") { timing.id = options.id; }
    return timing;
  };
  // The animations the fallback is running for one element (`all` for the document's whole set).
  var waapiActiveFor = function (target, all) {
    var out = [];
    for (var i = 0; i < waapiRunning.length; i++) {
      if (all || waapiRunning[i].target === target) { out.push(waapiRunning[i].anim); }
    }
    return out;
  };

  if (waapiProto && !(origAnimate && origAnimate.__lucinaWaapiWrapped === 1)) {
    // Does the engine's animate actually change what style computes? One probe, on the first call, because at
    // document start there is no body to probe into yet and no telling whether the engine grows the answer later.
    var waapiProbe = function () {
      var doc = global.document;
      if (!origAnimate || !doc || !doc.createElement || !global.getComputedStyle) { return null; }
      var host = doc.body || doc.documentElement;
      if (!host || !host.appendChild) { return null; }
      var probe = null;
      var works = false;
      try {
        probe = doc.createElement("div");
        if (probe.style) {
          probe.style.position = "fixed";
          probe.style.visibility = "hidden";
          probe.style.pointerEvents = "none";
          probe.style.opacity = "1";
        }
        host.appendChild(probe);
        origAnimate.call(probe, [{ opacity: 0 }], { duration: 0, fill: "forwards" });
        var computed = global.getComputedStyle(probe);
        var opacity = "";
        if (computed) {
          opacity = (computed.opacity !== undefined && computed.opacity !== null)
            ? String(computed.opacity)
            : (computed.getPropertyValue ? String(computed.getPropertyValue("opacity")) : "");
        }
        works = opacity === "0";
      } catch (ignored) {
        // An `animate` that throws is not a working one either.
        works = false;
      }
      try {
        if (probe && probe.parentNode && probe.parentNode.removeChild) { probe.parentNode.removeChild(probe); }
      } catch (alsoIgnored) {}
      return works;
    };

    var waapiAnimate = function (el, keyframes, options) {
      var frames = waapiFrames(keyframes);
      var timing = waapiTiming(options);
      var names = waapiPropertyNames(frames);
      var saved = waapiSnapshot(el, names);
      var listeners = {};
      var timer = null;
      var total = Math.max(0, timing.delay + timing.duration);
      var left = total;
      var startedAt = 0;
      var forever = !isFinite(timing.iterations);
      var firstFrame = null;
      var finalFrame = null;
      var resolveFinished = null;
      var rejectFinished = null;

      // Which end of the keyframe list the animation starts and ends at. `alternate` runs its first iteration
      // forwards, `alternate-reverse` its first backwards, so only a finite even/odd count moves the end.
      var pickFrames = function () {
        if (!frames.length) { return; }
        var last = frames[frames.length - 1];
        var finite = isFinite(timing.iterations);
        var count = finite ? Math.floor(timing.iterations) : 1;
        var startBackwards = timing.direction === "reverse" || timing.direction === "alternate-reverse";
        var endBackwards = timing.direction === "reverse" ||
          (timing.direction === "alternate" && finite && count % 2 === 0) ||
          (timing.direction === "alternate-reverse" && finite && count % 2 === 1);
        firstFrame = startBackwards ? last : frames[0];
        finalFrame = endBackwards ? frames[0] : last;
      };
      pickFrames();

      var anim = {
        id: timing.id,
        playState: "idle",
        playbackRate: 1,
        currentTime: 0,
        startTime: 0,
        pending: false,
        replaceState: "active",
        effect: {
          target: el,
          getKeyframes: function () { return frames; },
          getTarget: function () { return el; }
        },
        onfinish: null,
        oncancel: null
      };
      anim.ready = Promise.resolve(anim);
      anim.finished = new Promise(function (resolve, reject) {
        resolveFinished = resolve;
        rejectFinished = reject;
      });
      // The shim's own handler is what keeps a `cancel()` nobody awaited from arriving as an unhandled rejection;
      // a page that reads `finished` still gets its AbortError.
      anim.finished.then(null, function () {});

      var emit = function (type) {
        var event = { type: type, target: anim, currentTime: anim.currentTime };
        var list = listeners[type] ? listeners[type].concat() : [];
        Promise.resolve().then(function () {
          var handler = type === "finish" ? anim.onfinish : (type === "cancel" ? anim.oncancel : null);
          if (typeof handler === "function") { try { handler.call(anim, event); } catch (ignored) {} }
          for (var i = 0; i < list.length; i++) {
            if (typeof list[i] === "function") { try { list[i].call(anim, event); } catch (alsoIgnored) {} }
          }
        });
      };

      var stop = function () {
        if (timer !== null) { clearTimeout(timer); timer = null; }
      };
      var settle = function () {
        stop();
        anim.playState = "finished";
        anim.currentTime = total;
        if (timing.fill === "forwards" || timing.fill === "both") {
          // A filled animation keeps its last keyframe and stays in getAnimations until it is cancelled or replaced.
          waapiApply(el, finalFrame);
        } else {
          waapiRestore(el, saved);
          waapiDrop(anim);
        }
        resolveFinished(anim);
        emit("finish");
      };
      var start = function () {
        startedAt = Date.now();
        anim.startTime = startedAt;
        anim.playState = "running";
        waapiAdd(el, anim, names);
        if (forever) { return; }
        if (left <= 0) { settle(); return; }
        timer = setTimeout(function () { timer = null; settle(); }, left);
      };
      // Retired by a newer animation over the same property: it stops, resolves what was waiting on it and leaves
      // the inline style alone, so the newest keyframe is the one that stands.
      var retire = function () {
        if (anim.playState === "idle") { return; }
        stop();
        anim.playState = "finished";
        anim.replaceState = "removed";
        waapiDrop(anim);
        resolveFinished(anim);
      };

      anim.play = function () {
        if (anim.playState === "running") { return; }
        if (anim.playState === "finished" || anim.playState === "idle") {
          left = total;
          waapiRestore(el, saved);
          anim.currentTime = 0;
        }
        start();
      };
      anim.pause = function () {
        if (anim.playState !== "running") { return; }
        stop();
        left = Math.max(0, left - (Date.now() - startedAt));
        anim.currentTime = Math.max(0, total - left);
        anim.playState = "paused";
      };
      anim.finish = function () {
        if (anim.playState === "idle") { return; }
        settle();
      };
      anim.cancel = function () {
        if (anim.playState === "idle") { return; }
        stop();
        waapiRestore(el, saved);
        waapiDrop(anim);
        anim.playState = "idle";
        anim.currentTime = 0;
        var error = new Error("The user aborted a request.");
        error.name = "AbortError";
        rejectFinished(error);
        emit("cancel");
      };
      anim.reverse = function () {
        timing.direction = timing.direction === "normal" ? "reverse"
          : timing.direction === "reverse" ? "normal"
          : timing.direction === "alternate" ? "alternate-reverse" : "alternate";
        pickFrames();
        retire();
        left = total;
        waapiRestore(el, saved);
        if (timing.fill === "backwards" || timing.fill === "both") { waapiApply(el, firstFrame); }
        start();
      };
      anim.commitStyles = function () { waapiApply(el, finalFrame); };
      anim.addEventListener = function (type, fn) {
        if (typeof type !== "string" || typeof fn !== "function") { return; }
        if (!Object.prototype.hasOwnProperty.call(listeners, type)) { listeners[type] = []; }
        listeners[type].push(fn);
      };
      anim.removeEventListener = function (type, fn) {
        var list = (typeof type === "string" && Object.prototype.hasOwnProperty.call(listeners, type))
          ? listeners[type] : null;
        if (!list) { return; }
        for (var i = list.length - 1; i >= 0; i--) { if (list[i] === fn) { list.splice(i, 1); } }
      };
      anim.__lucinaWaapiFallback = 1;
      anim.__lucinaWaapiRetire = retire;

      if (!frames.length || (!forever && Math.floor(timing.iterations) <= 0)) {
        // Nothing to apply: the real API still finishes, on the next task, with no style touched.
        anim.playState = "finished";
        resolveFinished(anim);
        emit("finish");
        return anim;
      }
      // The newest animation wins the properties it shares with an older one on this element.
      var active = waapiActiveFor(el, false);
      for (var a = 0; a < active.length; a++) {
        var older = active[a];
        if (older === anim || typeof older.__lucinaWaapiRetire !== "function") { continue; }
        var mine = older.__lucinaWaapiProps;
        var overlaps = false;
        for (var n = 0; n < mine.length; n++) { if (waapiHas(names, mine[n])) { overlaps = true; break; } }
        if (overlaps) { older.__lucinaWaapiRetire(); }
      }
      anim.__lucinaWaapiProps = names;
      if ((timing.fill === "backwards" || timing.fill === "both") && firstFrame) { waapiApply(el, firstFrame); }
      if (total <= 0) {
        if (timing.fill === "forwards" || timing.fill === "both") {
          waapiApply(el, finalFrame);
          // The zero-duration case is the one a page uses to park a style, and it reads back as filled: listed
          // until it is cancelled or replaced, exactly as a finished-with-fill animation is.
          waapiAdd(el, anim, names);
        }
        anim.playState = "finished";
        anim.currentTime = 0;
        resolveFinished(anim);
        emit("finish");
        return anim;
      }
      start();
      return anim;
    };

    var waapiAdd = function (target, anim, names) {
      for (var i = 0; i < waapiRunning.length; i++) { if (waapiRunning[i].anim === anim) { return; } }
      waapiRunning.push({ target: target, anim: anim, names: names });
    };
    var waapiDrop = function (anim) {
      for (var i = waapiRunning.length - 1; i >= 0; i--) {
        if (waapiRunning[i].anim === anim) { waapiRunning.splice(i, 1); }
      }
    };

    var waapiAnimateMember = function (keyframes, options) {
      if (nativeAnimateWorks === null && origAnimate) { nativeAnimateWorks = waapiProbe(); }
      if (origAnimate && nativeAnimateWorks !== false) { return origAnimate.apply(this, arguments); }
      var el = this;
      if (!el || !el.style) { return origAnimate ? origAnimate.apply(el, arguments) : null; }
      try {
        return waapiAnimate(el, keyframes, options);
      } catch (ignored) {
        // The shim's own failure must never be the reason a page's animate() throws.
        return origAnimate ? origAnimate.apply(el, arguments) : null;
      }
    };
    // The marker is what keeps a second run of this file, in the same frame, from wrapping the wrapper. A page that
    // loads its own Web Animations polyfill after us simply writes over this member, which is the better outcome of
    // the two: its implementation is the complete one, and nothing of ours runs or is probed afterwards.
    waapiAnimateMember.__lucinaWaapiWrapped = 1;
    waapiProto.animate = waapiAnimateMember;
  }

  // The getAnimations a page reads has to answer for both worlds: the engine's own animations where the engine has
  // them, and the fallback animations this file is running. An owner with no native method gets ours, which is `[]`
  // until something animates; an owner with one keeps it and is handed the concatenation.
  var wrapGetAnimations = function (owner, all) {
    if (!owner) { return; }
    if (owner.getAnimations && owner.getAnimations.__lucinaWaapiListed === 1) { return; }
    var native = typeof owner.getAnimations === "function" ? owner.getAnimations : null;
    var listed = function () {
      var out = waapiActiveFor(this, all);
      if (!native) { return out; }
      var mine = null;
      try { mine = native.apply(this, arguments); } catch (ignored) {}
      if (!mine || typeof mine.length !== "number") { return out; }
      for (var i = 0; i < mine.length; i++) { out.push(mine[i]); }
      return out;
    };
    listed.__lucinaWaapiListed = 1;
    try {
      owner.getAnimations = listed;
    } catch (ignored) {
      try {
        Object.defineProperty(owner, "getAnimations", { value: listed, writable: true, configurable: true });
      } catch (alsoIgnored) {}
    }
  };

  // --- PerformanceObserver ---
  // An observe() for an entry type the engine does not have logs `Warn: No valid entry type provided to observe()`
  // and throws InvalidModificationError, which is what a page sees as an error line on every such call. Here the
  // types outside the engine's own list are dropped first, so the call never reaches it; inside the list the
  // engine's own observe is what runs. The list is read per call because it is the engine's, not ours.
  if (typeof global.PerformanceObserver === "function" && global.PerformanceObserver.prototype) {
    var FALLBACK = ["mark", "measure", "resource", "navigation", "paint"];
    var observer = global.PerformanceObserver;
    var realObserve = observer.prototype.observe;
    if (typeof observer.supportedEntryTypes === "undefined") {
      try {
        Object.defineProperty(observer, "supportedEntryTypes", {
          get: function () { return FALLBACK.concat(); },
          configurable: true
        });
      } catch (ignored) {
        try { observer.supportedEntryTypes = FALLBACK.concat(); } catch (alsoIgnored) {}
      }
    }
    if (typeof realObserve === "function" && realObserve.__lucinaFiltered !== 1) {
      var filteredObserve = function (options) {
        var isKnown = function (name) {
          var supported = observer.supportedEntryTypes || FALLBACK;
          for (var s = 0; s < supported.length; s++) {
            if (supported[s] === name) { return true; }
          }
          return false;
        };
        var list = options && typeof options.entryTypes === "object" && typeof options.entryTypes.length === "number"
          ? options.entryTypes : null;
        var call = options;
        if (list) {
          var kept = [];
          for (var i = 0; i < list.length; i++) {
            if (isKnown(list[i])) { kept.push(list[i]); }
          }
          if (kept.length === 0) { return; }
          // A copy of the dictionary, so the page's own array and object stay untouched.
          call = { entryTypes: kept };
          if (options.buffered !== undefined) { call.buffered = options.buffered; }
        } else if (options && options.type && !isKnown(options.type)) {
          return;
        }
        try {
          return call === options ? realObserve.apply(this, arguments) : realObserve.call(this, call);
        } catch (ignored) {}
      };
      // The marker on the function is what keeps a second run of this file from wrapping the wrapper.
      filteredObserve.__lucinaFiltered = 1;
      observer.prototype.observe = filteredObserve;
    }
  }

  // --- getAnimations / queryCommand* / serviceWorker.getRegistrations ---
  // Three more APIs real macOS pages call without feature-testing (the errors.jsonl hits behind docs/compat-shims.md):
  // getAnimations on chatgpt.com, document.queryCommandState on www.deepl.com, navigator.serviceWorker.getRegistrations
  // on pokoin.com. The helper defines a method only where its owner has none, through Object.defineProperty at ES5
  // level (writable and configurable, so the engine can still take the name later), and leaves a native one untouched;
  // the outer typeof guard skips an owner the engine does not expose at all.
  var defineMissing = function (owner, name, value) {
    if (!owner || typeof owner[name] === "function") { return; }
    try {
      Object.defineProperty(owner, name, { value: value, writable: true, configurable: true });
    } catch (ignored) {
      try { owner[name] = value; } catch (alsoIgnored) {}
    }
  };
  // getAnimations is `[]` for a page with nothing running and the fallback list for one with something: it answers the
  // call that would otherwise throw at script load without making `typeof Animation == "function"`, so it cannot
  // preempt a page's own Web Animations fallback loader (docs/compat-shims.md), and it reports what this file's
  // `animate` fallback is actually running rather than an empty list that would tell a page nothing is animating.
  if (typeof global.Element === "function" && global.Element.prototype) {
    wrapGetAnimations(global.Element.prototype, false);
  }
  if (typeof global.Document === "function" && global.Document.prototype) {
    wrapGetAnimations(global.Document.prototype, true);
    // The document.queryCommand* family: the engine has no execCommand model here, and deepl.com calls queryCommandState
    // at load. Every one reports "nothing supported" — state, supported and enabled are false, a value is the empty string.
    defineMissing(global.Document.prototype, "queryCommandState", function () { return false; });
    defineMissing(global.Document.prototype, "queryCommandSupported", function () { return false; });
    defineMissing(global.Document.prototype, "queryCommandEnabled", function () { return false; });
    defineMissing(global.Document.prototype, "queryCommandValue", function () { return ""; });
  }
  // serviceWorker.getRegistrations resolves to no registrations, the answer when nothing is registered. It goes on the
  // container prototype where the engine has one; where navigator.serviceWorker is a plain object with no getRegistrations
  // it goes on that object itself, since its prototype is not ours to name and Object.prototype is not where this belongs.
  if (typeof global.ServiceWorkerContainer === "function" && global.ServiceWorkerContainer.prototype) {
    defineMissing(global.ServiceWorkerContainer.prototype, "getRegistrations", function () { return Promise.resolve([]); });
  }
  if (global.navigator && global.navigator.serviceWorker &&
      typeof global.navigator.serviceWorker.getRegistrations !== "function") {
    defineMissing(global.navigator.serviceWorker, "getRegistrations", function () { return Promise.resolve([]); });
  }

  // --- CacheStorage / Cache (in-memory) ---
  // The engine has `window.caches`, but the Cache `caches.open()` resolves with has no `match`, `put` or `delete`. Duolingo's
  // lesson player keeps its character animations (Lottie JSON, Rive files) in a cache named lottie-v<hash>: it does
  // `await (await caches.open(name)).match(url)`, the TypeError rejects the query, the character resource never resolves and
  // the lesson shows no character beside the speech bubble (and every preload fails silently). This replaces the whole
  // storage with one that lives for the page's lifetime, only when the engine's Cache lacks `match`: a later engine that
  // implements Cache is left exactly as it is. Keys are absolute URLs; `match` hands back a clone so a body can be read twice.
  (function () {
    var NativeCache = global.Cache;
    if (NativeCache && NativeCache.prototype && typeof NativeCache.prototype.match === "function") { return; }
    if (typeof global.Response !== "function") { return; }
    var stores = {};
    var order = [];
    function urlOf(req) {
      var u = (typeof req === "string") ? req : (req && typeof req.url === "string" ? req.url : String(req));
      try { u = new URL(u, global.location && global.location.href).href; } catch (e) {}
      return u;
    }
    function stripSearch(u) { var i = u.indexOf("?"); if (i !== -1) { u = u.slice(0, i); } var h = u.indexOf("#"); return h === -1 ? u : u.slice(0, h); }
    function copy(res) { try { return res.clone(); } catch (e) { return res; } }
    function MemCache(name) { this._name = name; this._urls = []; this._res = {}; }
    if (NativeCache && NativeCache.prototype) { MemCache.prototype = Object.create(NativeCache.prototype); MemCache.prototype.constructor = MemCache; }
    function find(self, req, opts) {
      var u = urlOf(req);
      if (Object.prototype.hasOwnProperty.call(self._res, u)) { return [u]; }
      if (opts && opts.ignoreSearch) {
        var base = stripSearch(u);
        return self._urls.filter(function (k) { return stripSearch(k) === base; });
      }
      return [];
    }
    function def(name, fn) { Object.defineProperty(MemCache.prototype, name, { value: fn, writable: true, configurable: true, enumerable: false }); }
    def("match", function match(req, opts) {
      var hit = find(this, req, opts);
      return Promise.resolve(hit.length ? copy(this._res[hit[0]]) : undefined);
    });
    def("matchAll", function matchAll(req, opts) {
      var self = this;
      if (req === undefined) { return Promise.resolve(self._urls.map(function (k) { return copy(self._res[k]); })); }
      return Promise.resolve(find(self, req, opts).map(function (k) { return copy(self._res[k]); }));
    });
    def("put", function put(req, res) {
      var u = urlOf(req);
      if (!Object.prototype.hasOwnProperty.call(this._res, u)) { this._urls.push(u); }
      this._res[u] = copy(res);
      return Promise.resolve(undefined);
    });
    def("add", function add(req) { return this.addAll([req]); });
    def("addAll", function addAll(reqs) {
      var self = this;
      return Promise.all(Array.prototype.map.call(reqs, function (r) {
        return global.fetch(r).then(function (res) {
          if (!res.ok) { throw new TypeError("Cache.addAll: bad response status " + res.status); }
          return self.put(r, res);
        });
      })).then(function () { return undefined; });
    });
    def("delete", function del(req, opts) {
      var self = this;
      var hit = find(self, req, opts);
      hit.forEach(function (k) { delete self._res[k]; self._urls.splice(self._urls.indexOf(k), 1); });
      return Promise.resolve(hit.length > 0);
    });
    def("keys", function keys(req, opts) {
      var self = this;
      var list = req === undefined ? self._urls.slice() : find(self, req, opts);
      return Promise.resolve(list.map(function (k) { return new global.Request(k); }));
    });
    var storage = {};
    function sdef(name, fn) { Object.defineProperty(storage, name, { value: fn, writable: true, configurable: true, enumerable: false }); }
    sdef("open", function open(name) {
      name = String(name);
      if (!Object.prototype.hasOwnProperty.call(stores, name)) { stores[name] = new MemCache(name); order.push(name); }
      return Promise.resolve(stores[name]);
    });
    sdef("has", function has(name) { return Promise.resolve(Object.prototype.hasOwnProperty.call(stores, String(name))); });
    sdef("delete", function del(name) {
      name = String(name);
      if (!Object.prototype.hasOwnProperty.call(stores, name)) { return Promise.resolve(false); }
      delete stores[name]; order.splice(order.indexOf(name), 1);
      return Promise.resolve(true);
    });
    sdef("keys", function keys() { return Promise.resolve(order.slice()); });
    sdef("match", function match(req, opts) {
      var i = 0;
      function next() {
        if (i >= order.length) { return Promise.resolve(undefined); }
        return stores[order[i++]].match(req, opts).then(function (r) { return r === undefined ? next() : r; });
      }
      return next();
    });
    try {
      Object.defineProperty(global, "caches", { value: storage, writable: true, configurable: true, enumerable: true });
    } catch (e) { try { global.caches = storage; } catch (alsoIgnored) {} }
  })();
})(typeof window !== "undefined" ? window : (typeof globalThis !== "undefined" ? globalThis : this));

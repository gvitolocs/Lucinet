# Unsafe Rust Audit: LucinaNet Servo patch series (`patches/servo/*.patch`, unsafe added or changed by our patches)

## Verdict table

| id | item (file:line) | verdict | scope | TCB | one-line reason |
|---|---|---|---|---|---|
| F1 | `servo/components/fonts/shapers/harfrust.rs:120,139-140,166,195,212,320` (patch 0008): `Shaper.font: *const Font`, deref in `baseline()` and `Advances::glyph_h_advance`, `unsafe impl Send/Sync for Shaper` | **UNSOUND** | safe public API of the `fonts` crate (`Font::new` + `Font::baseline`/`Font::shape_text`), any target | T-RUST, T-HARFRUST | The shaper stores `self`'s address inside `Font`'s own `OnceLock`; a `Font` is a movable value, so after a safe move the pointer dangles and `baseline()` makes `&*dangling`. Pattern copied from upstream's `harfbuzz.rs`. |
| F1-bin | same items, restricted to the Servo binary's own call paths | UNPROVED | every `Font` made by Servo in-tree (`font_context.rs:370`, `platform/macos/font.rs:495`) | T-RUST | Every in-tree `Font` goes straight into `Arc` and is never moved out (no `try_unwrap`/`into_inner`/`get_mut` found), but no type enforces this; I checked by grep and have no proof. |
| F2 | `servo/components/script/dom/document/accessibility_actions.rs:77` (patch 0015): `from_untrusted_node_address(request.target)` inside the action loop | **UNSOUND** | Servo with accessibility on, a page's JS, an assistive-technology client that sends ≥2 actions handled in one reflow | T-RUST, T-SM-GC, T-SERVO-FIN | Addresses are turned into `DomRoot`s one at a time. Action *i* (click/focus) runs page JS, which can remove target *i+1* and let GC free it, and then action *i+1* derefs freed memory. The SAFETY comment ("still in the document") holds only for the first action. |
| F2a | same line, first action of a batch | UNPROVED | as F2 | T-LAYOUT-A11Y | Relies on the layout invariant that `id_to_opaque_node` holds only nodes still in the DOM at reflow time (`accessibility_tree.rs:768`). I did not trace it to its producer. |
| G1 | `servo/components/net/connector.rs` `lookup_host` (patch 0012, patch lines 102-146): `mem::zeroed::<addrinfo>()` | PROVED | all targets where `libc::addrinfo` is ints + raw pointers (Linux glibc/musl, Android, macOS, FreeBSD) | T-RUST, T-LIBC-LAYOUT | All-zero bytes are valid for integer and raw-pointer fields, and POSIX takes zeroed hints as AF_UNSPEC / no flags. |
| G2 | `lookup_host` → `getaddrinfo(name.as_ptr(), null, &hints, &mut found)` | PROVED | as G1 | T-POSIX-GAI | `CString::new` rejects interior NUL (it returns an error, no panic). `name` and `hints` outlive the call, `found` is a valid out pointer, and a NULL service is allowed when a node is given. |
| G3 | `lookup_host` list walk: `&*next`, `&*(ai_addr as *const sockaddr_in / sockaddr_in6)` | PROVED (conditional on T-POSIX-GAI-ADDR) | as G1 | T-POSIX-GAI, T-POSIX-GAI-ADDR | Each node comes from a successful `getaddrinfo`, the walk stops at the NULL `ai_next`, and the cast type is chosen by `ai_family`. That `ai_addr` is non-null, aligned and at least `sizeof(sockaddr_in[6])` bytes is a recorded libc premise, not checked against `ai_addrlen`. |
| G4 | `lookup_host` `freeaddrinfo(found)` | PROVED | as G1 | T-POSIX-GAI | Freed once on the success path. On error nothing is allocated (POSIX), so not freeing is correct. Nothing between the call and the free can panic in practice (push only aborts on OOM), and a panic would only leak, which is not UB. |
| M1 | `servo/components/fonts/platform/freetype/font_list.rs:78` (patch 0002): `unsafe { Mmap::map(&file) }` over `LUCINANET_FONT_DIRS` | UNPROVED | Linux/Android/FreeBSD builds | T-MEMMAP2, T-LINUX-MMAP | No SAFETY comment. memmap2's contract requires that nothing modifies or truncates the file while the map exists. Nothing in the source rules that out; it is a deployment assumption that is not recorded. |
| H1 | `servo/components/fonts/shapers/harfbuzz.rs` (patch 0009: ~20 unsafe sites, `unsafe impl Send/Sync for Shaper/FontFuncs`) | PROVED (vacuous: not compiled) | shipped artifact | T-RUST (module/cfg semantics) | `shapers/mod.rs` declares only `mod harfrust;`, there is no `#[path]`/`include!`, and `harfbuzz-sys` is no longer a dependency of `fonts`. The file is dead (patch 0009 re-added it by accident, under an unrelated subject). It should be deleted. |
| S1 | `0015` `FT_HAS_MULTIPLE_MASTERS`, `JS_GetElement`, `GetWellKnownSymbol`, `JS_DefineProperties` lines | out of scope | — | — | Only cargo fmt reformatted these upstream lines (operator moved). There is no new unsafe. |
| S2 | `0015:8180` `request.unsafe_request`, `0015:8782` `unsafe_name`, `0015:19454` `unsafe_self` | out of scope | — | — | Identifiers that merely contain "unsafe". No unsafe operation. |
| L1 | `fonts/lib.rs:12` `#[expect(unsafe_code)] pub mod platform` and `#![expect(unsafe_code)]` at `harfrust.rs:8` | lint finding (not a verdict) | — | — | The whole `platform` tree is exempt, so M1 compiled without any local opt-in or review signal. Prefer per-item `#[expect(unsafe_code)]` with a SAFETY comment. |
| NR | `0031` `FontBacking::Local(Arc<Mmap>, u32)` consumers, `platform/freetype/font.rs:107` mmap | NOT REVIEWED | — | — | That mmap line is upstream context in 0031, not one of our `+` lines. It has the same issue as M1 and should get the same treatment. |

**Combined result for the claim:** UNSOUND (F1 at library scope, F2 at binary scope with accessibility on). The remaining in-scope items are PROVED (G1-G4, H1) or UNPROVED (F1-bin, F2a, M1).

---

## Claims and Verdicts

| Claim ID | Exact theorem | Domain | Verdict | Findings | TCB |
|---|---|---|---|---|---|
| CLAIM-SOUND-LIB | Every well-typed safe use of the public items of `fonts`, `net` and `script` that reaches unsafe code added or changed by patches 0001-0036 is free of Rust UB | DOMAIN-1 | **UNSOUND** | F1 | T-RUST, T-HARFRUST |
| CLAIM-SOUND-BIN | Every execution of the Servo-based LucinaNet binary (any page content, any embedder/AT input) is free of UB in that unsafe code | DOMAIN-1 × page/AT inputs | **UNSOUND** | F2; F1-bin, F2a, M1 UNPROVED | T-RUST, T-POSIX-GAI*, T-SM-GC, T-SERVO-FIN, T-MEMMAP2 |
| CLAIM-POST | Documented postconditions of the new unsafe APIs | — | n/a | Our patches add no `unsafe fn` with a documented postcondition. | — |

## Audited Snapshot

- **Source:** `/home/user/scratch/unsafe-audit/snap/lucinanet-servo-patches`, `servo/` at `75bc36e50be371949f3e6745f37987fb203e688c` (snapshot commit, Servo fork `lucinanet` branch = upstream + series). Clean tree.
- **Patches:** `patches/0001…0036`. Hashes (sha256 prefix): 0002 `355800bf4f41c0ac`, 0008 `5b5edeb9f8f7481b`, 0009 `c0b5c417c31e88b2`, 0012 `c35955d53de4bf9e`, 0015 `005731501c8eca68`.
- **Toolchain seen:** rustc 1.99.0 (2026-09-28). No servo build was run. A scratch probe crate (`/home/user/scratch/unsafe-audit/target-servo-patches/probe`, harfrust =0.15.0) confirmed that `harfrust::Font`, `harfrust::ShapePlan` and `RwLock<HashMap<_, Arc<ShapePlan>>>` are `Send + Sync`.
- **Dependencies:** `harfrust 0.15.0` (`components/fonts/Cargo.toml:33`), `memmap2 0.9.10`, `libc` (workspace).
- **Auditor/date:** Claude (Opus 5.5), 2026-11-05. Read-only. No files changed outside `audit-out/`.

## Scope and inventory

`rg -n "^\+.*unsafe" patches/*.patch` gives 49 hits. Their disposition:

| patch | hits | disposition |
|---|---|---|
| 0012 | 102,107,112,122,146 | G1-G4 |
| 0009 | 25…482 (20 hits) | H1 (dead file) |
| 0008 | 64,170,171,176,195,196,320 | F1 (`Advances` impls covered within F1) |
| 0002 | 37 | M1 |
| 0015 | 1488, 10167/8, 25064, 25161, 25170 | S1 (fmt only, a `-` twin exists) |
| 0015 | 8180, 8782, 19454-19466 | S2 (identifiers) |
| 0015 | 10385, 10394 | F2 / F2a |

Patches 0035/0036 (accessibility follow-ups) add no `+` lines containing `unsafe`. I did not re-check whether they change the code that `accessibility_actions.rs` depends on. The final tree is what I audited.

## Required domain (DOMAIN-1)

Linux, Android and FreeBSD (the freetype platform, M1). Any target with `libc::addrinfo` (G*). All targets (F1, F2). Rust semantics per the Reference for the toolchain above. No cfg-dependent alternative implementations of the reviewed functions exist: `lookup_host` has no cfg, and `harfrust.rs` is the only compiled shaper (`shapers/mod.rs:5`).

---

## F1: `Shaper` keeps a raw pointer to its own movable owner (UNSOUND)

**Artifact facts.**
- `font.rs:279-289`: `pub struct Font { …, shaper: OnceLock<Shaper>, … }`. `Font` is re-exported (`lib.rs:19`).
- `font.rs:351`: `pub fn new(...) -> Result<Font, &'static str>` returns `Font` by value.
- `font.rs:685-687`: `pub fn baseline(&self) -> Option<FontBaseline> { self.shaper.get_or_init(|| Shaper::new(self)).baseline() }`. `font.rs:548` (`pub fn shape_text`) does the same.
- `harfrust.rs:166-171`: `Shaper::new(font: &Font)` stores `font` (coerced to `*const Font`).
- `harfrust.rs:318-320`: `baseline()` does `let font = unsafe { &*self.font };`.
- `harfrust.rs:211-216,173-177`: `Advances(self.font)`, then `(*self.0).glyph_h_advance(..)` in the HarfRust callback.

**False proposition.** The SAFETY text "the `Font` owns the `Shaper`" is meant to give "`self.font` points to the live `Font` that contains `self`". It is false after the `Font` is moved. Moving a `Font` moves its `OnceLock<Shaper>` (and so the stored pointer value) bitwise to a new place, but the pointer still holds the old place's address.

**Valid use (safe code only, outside the crate, as in `components/fonts/tests/font.rs:27-50`):**

```rust
// components/fonts/tests/font.rs style; all items used are pub
fn make_and_measure(path: PathBuf) -> Font {
    let font = make_font(path);   // Font::new(FontTemplateRef::new(t), descriptor, Some(data), None).unwrap()
    let _ = font.baseline();      // OnceLock initialised: shaper.font = &font (local of this frame)
    font                          // moved out; this frame's local `font` is deallocated on return
}

#[test]
fn shaper_font_pointer_survives_a_move() {
    let font = Box::new(make_and_measure(dejavu_sans_path()));
    let _ = font.baseline();      // get_or_init returns the old Shaper; &*self.font is &*dangling
}
```

**UB.** Rust Reference, *Behavior considered undefined*: "Accessing (loading from or storing to) a place that is dangling or based on a misaligned pointer", and producing an invalid value, where a reference must be dereferenceable ("A reference … must not be dangling"). `&*self.font` creates a reference to the storage of a local whose frame has returned. Then `font.table_for_tag(BASE)` loads through it. (The quotes are from the Reference §behavior-considered-undefined for the 1.99 toolchain. They are not re-verified online here; TCB T-RUST.)

**Reproducer.** Put the test above in `components/fonts/tests/font.rs` and run `cargo +nightly miri test -p fonts --test font shaper_font_pointer_survives_a_move`. After 0031 the platform font is read-fonts/skrifa, so this may be Miri-runnable. Otherwise run it under ASan with `-Zsanitizer=address`. Miri should report "dangling reference" / use-after-free at `harfrust.rs:320`.

**Binary reachability (F1-bin, UNPROVED).** In-tree, `Font::new` is called only at `font_context.rs:370` (`FontRef(Arc::new(Font::new(..)?))`), at `platform/macos/font.rs:495` (same), and in tests. `FontRef` holds `pub(crate) Arc<Font>`, and I found no `Arc::try_unwrap`/`into_inner`/`get_mut` on it. So in the binary the `Font` does not move after its shaper exists. This is a grep result over the current tree, not a type-enforced invariant, so it stays UNPROVED. Missing proposition: "no `Font` is moved after `Font::shaper` is initialised".

**`unsafe impl Send/Sync` (harfrust.rs:114-115, 139-140).**
- `FontFuncs` (harfrust 0.15, `shaper_font.rs:300`) has no `Send`/`Sync` supertrait. `Advances` never leaves `shaped_glyph_data`'s stack frame, so its impls are not consumed and should be deleted.
- For `Shaper`, the probe shows every other field is `Send + Sync`, so the impls assert only something about `*const Font`. `Sync` is sound iff (`Font: Sync`) ∧ (pointer valid). `Send` additionally lets a `Font` be moved to another thread, which is the F1 move. Residual (UNPROVED): that `Font: Sync` holds without relying on these impls (the auto-trait cycle `Font → OnceLock<Shaper> → Shaper`). That needs a compile-time `assert_impl_all!(PlatformFont: Sync, …)` over `Font`'s other fields.

**Fix (proposed, not applied).** Do not store the pointer. Pass `&Font` on every call.

```diff
--- a/components/fonts/shapers/harfrust.rs
+++ b/components/fonts/shapers/harfrust.rs
@@
-/// What HarfRust calls back for: the advances `Font` already knows, so that they agree with its metrics.
-struct Advances(*const Font);
-
-// `Font` is thread safe, and this only lives as long as one shaping call.
-unsafe impl Sync for Advances {}
-unsafe impl Send for Advances {}
+/// What HarfRust calls back for: the advances `Font` already knows, so that they agree with its metrics.
+struct Advances<'a>(&'a Font);
 
-impl FontFuncs for Advances {
+impl FontFuncs for Advances<'_> {
     fn glyph_h_advance(&self, _: &ShaperFont, glyph: harfrust::GlyphId) -> i32 {
-        // SAFETY: the `Font` owns the `Shaper`, which is what is calling.
-        let advance = unsafe { (*self.0).glyph_h_advance(glyph.to_u32() as GlyphId) };
+        let advance = self.0.glyph_h_advance(glyph.to_u32() as GlyphId);
         Shaper::float_to_fixed(advance)
     }
 }
 
 pub(crate) struct Shaper {
-    font: *const Font,
     shaping_font: Option<harfrust::Font>,
     scale: i32,
     plans: RwLock<FxHashMap<PlanKey, Arc<ShapePlan>>>,
 }
-
-// `Font` is thread safe and owns this, and the rest is read only or locked.
-unsafe impl Sync for Shaper {}
-unsafe impl Send for Shaper {}
@@
-    fn shaped_glyph_data(&self, text: &str, options: &ShapingOptions, font_features: &[(Tag, u32)])
+    fn shaped_glyph_data(&self, font: &Font, text: &str, options: &ShapingOptions, font_features: &[(Tag, u32)])
@@
-        let advances = Advances(self.font);
+        let advances = Advances(font);
@@
-    pub(crate) fn baseline(&self) -> Option<FontBaseline> {
-        // SAFETY: the `Font` owns the `Shaper`.
-        let font = unsafe { &*self.font };
+    pub(crate) fn baseline(&self, font: &Font) -> Option<FontBaseline> {
--- a/components/fonts/font.rs
+++ b/components/fonts/font.rs
@@
-            self.shaper.get_or_init(|| Shaper::new(self)).shape_text(
+            self.shaper.get_or_init(|| Shaper::new(self)).shape_text(
+                self,
                 text,
@@
-        self.shaper.get_or_init(|| Shaper::new(self)).baseline()
+        self.shaper.get_or_init(|| Shaper::new(self)).baseline(self)
```

`shape_text` gains the same `font: &Font` parameter. `Shaper::new` already reads only from `font` and keeps nothing. After this, `harfrust.rs` needs no `#![expect(unsafe_code)]`, and `Shaper` is `Send + Sync` automatically (probe). The same fix would close upstream's `harfbuzz.rs`, which has the same pattern. Report it upstream as a draft only, with the owner's OK.

---

## F2: accessibility actions resolve node addresses after running page JS (UNSOUND)

**Artifact facts.**
- `layout/accessibility/accessibility_tree.rs:763-777`: during one reflow, every queued AT `ActionRequest` whose node is in `id_to_opaque_node` becomes an `AccessibilityActionRequest { target: opaque, .. }` pushed to `pending_actions`. There can be several per reflow (a `Vec`, fed from `layout_impl.rs:1084`).
- `layout_impl.rs:1113`: they are returned in the same reflow's result. `window.rs:2866-2870`: script calls `handle_accessibility_actions(reflow_result.pending_accessibility_actions, cx)` right after `reflow`.
- `accessibility_actions.rs:73-77`: `for request in actions { let node = unsafe { from_untrusted_node_address(request.target.into()) }; … }`. The conversion is **inside** the loop.
- `accessibility_actions.rs:112-120,165-185`: `Act::Click` → `run_the_focusing_steps` + `fire_synthetic_pointer_event(click)`, `Act::Focus` → focusing steps, `Act::Blur` → `Blur`, `Act::SetValue` → input events. All of these dispatch DOM events and so run page JS.
- `node.rs:3487-3506`: contract of `Node::from_untrusted_node_address`: "Callers should ensure they pass an UntrustedNodeAddress that points to a valid [`JSObject`] in memory that represents a [`Node`]". It does `&*(private_from_object(object) as *const Node)`.
- `script_bindings/finalize.rs:34-40`: `finalize_common` does `Box::from_raw(this)` and drops it. The Rust `Node` is freed when SpiderMonkey finalizes its reflector.

**False proposition.** The SAFETY comment's "Layout only resolves actions on nodes which are still in its tree, and so still in the document" is about the reflow. It does not hold at iteration *i ≥ 2*, because iterations 1…*i-1* ran arbitrary page JS after the reflow. The obligation consumed is "`request.target` points to a live JSObject representing a Node". It is false once page JS has removed that node, dropped all references to it, and a GC has finalized it.

**Valid execution.**
1. Page: `<button id=a>A</button><button id=b>B</button>` with
   `a.onclick = () => { document.getElementById('b').remove(); let j = []; for (let k = 0; k < 5e6; k++) j.push({k}); j = null; /* allocation pressure → major GC */ };`.
   No JS variable keeps `b` alive after the handler returns its scope. The DOM no longer roots it, and layout holds only untrusted addresses.
2. The AT (AccessKit adapter via the embedder API) sends `Click` on A and `Focus` on B before the next reflow. Both resolve in that reflow because both nodes are in the tree.
3. Iteration 1 clicks A. The handler removes B, and allocation triggers a GC that finalizes B's reflector (TCB T-SM-GC: an unreachable DOM reflector may be collected and finalized in a GC triggered by allocation during script execution; T-SERVO-FIN: finalization frees the `Node`).
4. Iteration 2: `from_untrusted_node_address(B)` reads the freed JSObject's reserved slot, then makes `&Node` to freed memory. Then `DomRoot::from_ref` and `downcast` load through it.

**UB.** Rust Reference: dereferencing a dangling pointer / producing a dangling reference ("Accessing … a place that is dangling"). With the GC premises this is a use-after-free on attacker-influenced memory, so it is security-relevant: page JS controls what is reallocated there.

**Reproducer sketch.** In a debug `mozjs` build, set `js_mem_gc_zeal_level=2` (or `14`) with a small frequency so GC runs deterministically on allocation. Load the page above, then inject two actions in one batch, e.g. a `components/servo/tests` webview test that calls the accessibility action API twice before spinning the event loop. Under ASan you get heap-use-after-free in `Node::from_untrusted_node_address`. A cheaper first check, with no GC needed: assert in iteration ≥ 2 that `node.is_connected()`. The page above makes that assertion fail, which shows the comment's premise is false.

**Fix (proposed, not applied).** Root every target before any action runs, while the reflow's invariant still holds. Then skip targets that page JS disconnected in the meantime.

```diff
--- a/components/script/dom/document/accessibility_actions.rs
+++ b/components/script/dom/document/accessibility_actions.rs
@@ pub(crate) fn perform_actions(
-    for request in actions {
-        // Layout only resolves actions on nodes which are still in its tree, and so still in the
-        // document; see `AccessibilityTree::update_tree()`.
-        let node = unsafe { from_untrusted_node_address(request.target.into()) };
+    // Root every target before any action runs: an action runs page script, which can remove a
+    // later target from the document and let the GC free it.
+    let requests: Vec<_> = actions
+        .into_iter()
+        .map(|request| {
+            // SAFETY: no script has run since the reflow that resolved these addresses, and layout
+            // resolves actions only on nodes still in its tree, so still in the document and so
+            // reachable from the rooted `Document`; see `AccessibilityTree::update_tree()`.
+            let node = unsafe { from_untrusted_node_address(request.target.into()) };
+            (node, request)
+        })
+        .collect();
+    for (node, request) in requests {
+        // An earlier action's script may have taken this node out of the document.
+        if !node.is_connected() {
+            continue;
+        }
```

(The `.collect()` must finish before the first action. No GC can happen inside `map`, because `from_untrusted_node_address` and `DomRoot::from_ref` do not allocate JS objects.) This makes F2a the only premise left.

**F2a (UNPROVED).** Smallest missing proposition: "at the end of `update_tree` in reflow *R*, every value of `tree.id_to_opaque_node` is the `OpaqueNode` of a node in the document being reflowed". Check that `update_tree` removes map entries for every node removed from the DOM since the previous accessibility update, including when `handle_accessibility_tree_update` returns early (`layout_impl.rs:1053-1060`). Note that line 846 forces an update when actions are pending. Proposed SAFETY text, if that holds: the text in the diff above.

---

## G1-G4: `lookup_host` (patch 0012) — PROVED under the TCB

Kernel:

- **G1 (`mem::zeroed::<libc::addrinfo>()`).** Artifact: on Linux and the BSDs, `libc::addrinfo` has `c_int`/`socklen_t` fields plus `*mut sockaddr`, `*mut c_char` and `*mut addrinfo` (T-LIBC-LAYOUT). Rust: integers and raw pointers have no invalid all-zero values (std `mem::zeroed` docs: UB only "if the all-zero byte-pattern is not a valid value" for `T`). Zero raw pointers are null, which is valid. POSIX: zeroed hints mean `ai_family = AF_UNSPEC (0)`, protocol 0. Proved.
- **G2 (`getaddrinfo`).** `name: CString` lives until function end, so `as_ptr` is NUL-terminated and valid. `CString::new` returns `Err` on interior NUL, which maps to `InvalidInput` without a panic. POSIX permits `servname == NULL` when `nodename != NULL`. `&hints` and `&mut found` are valid for the call. POSIX `getaddrinfo` is thread-safe, and it runs on a `spawn_blocking` thread. Proved under T-POSIX-GAI.
- **G3 (walk).** It loops while `next` is non-null. POSIX: on success `*res` points to a linked list ending in `ai_next == NULL`, valid until `freeaddrinfo`. `&*next` is a shared reference to a libc-owned, initialised `addrinfo` that nobody else mutates during the walk. For `AF_INET`/`AF_INET6` it casts `ai_addr` to `sockaddr_in`/`sockaddr_in6` and reads fields. **Premise T-POSIX-GAI-ADDR (recorded, not proved from POSIX text):** for a returned node with family `AF_INET` (`AF_INET6`), `ai_addr` is non-null, suitably aligned for `sockaddr_in` (`sockaddr_in6`), and points to at least `sizeof` that many initialised bytes. glibc and musl allocate the sockaddr inline in the same `malloc` block as the `addrinfo`, but that is implementation behaviour. A cheap hardening that removes the size half of the premise: `if (info.ai_addrlen as usize) < size_of::<sockaddr_in>() { continue }` (and the same for v6), plus `if info.ai_addr.is_null() { continue }`. Using `ptr::read_unaligned` instead of `&*` removes the alignment half. Proposed SAFETY text: `// SAFETY: \`next\` is a non-null node of the list getaddrinfo returned, not yet freed; POSIX: ai_addr points to an address of family ai_family, whose length ai_addrlen was checked above to cover the struct read; read_unaligned needs no alignment.`
- **G4 (`freeaddrinfo`).** Called exactly once, on the only path after a successful call, with the original head `found` (not `next`). On `result != 0` the function returns before the walk, and POSIX gives no list in that case. Nothing between `getaddrinfo` and `freeaddrinfo` panics: `Vec::push` only aborts on OOM, `Ipv4Addr::from`/`SocketAddrV6::new` cannot panic, and a hypothetical unwind would leak, which is not UB. Proved.

Consumer check: `AddrConfigResolver::call` → `spawn_blocking(lookup_host)`. Every `Name` from hyper is a `&str`. Covered.

## M1: mmap in `scan_directory` (patch 0002) — UNPROVED

- Contract (memmap2 0.9 `Mmap::map`, T-MEMMAP2): unsafe "because of the potential for Undefined Behavior (UB) using the map, caused by other code, or other processes, modifying the underlying file or truncating it".
- Use: `read_faces(&data, …)` borrows `&[u8]` from the map for the rest of the loop iteration, and the map is dropped at the end of the iteration. `read_face`/`table` index with `get(..)`, so lengths are checked against the mapped length at map time.
- Smallest missing proposition: "while `scan_directory` maps a file under `LUCINANET_FONT_DIRS`, no process writes to that file in place or truncates it". Atomic replacement (write-new + rename, which is how package managers update) keeps the old inode and is fine. An in-place write or `truncate` during the scan is not: a write changes memory behind `&[u8]` (UB), and truncation makes later reads raise SIGBUS.
- To close it: record it as a deployment assumption (font dirs root-owned and read-only on Juno, updated only by rename), or use `std::fs::read` for directories outside a trusted list.
- Proposed SAFETY text: `// SAFETY: font directories are read-only to this process and are replaced only by rename, never written or truncated in place (deployment assumption, see docs/…); the map lives only for this iteration.`

## H1: `shapers/harfbuzz.rs` (patch 0009) — dead code

`shapers/mod.rs` has `mod harfrust;` and no `mod harfbuzz`. `rg '#\[path'` finds nothing in `fonts`. `harfbuzz-sys` appears only in the root `Cargo.toml` `[workspace.dependencies]`, not in `components/fonts/Cargo.toml`. Rust Reference (modules): a source file is part of a crate only if a `mod` declaration or `#[path]` loads it. So none of its unsafe is compiled or reachable, and the claim holds vacuously. Recommendation: delete the file. Patch 0009's subject ("paint: Clear the frame again") does not mention it, so it is almost certainly an accidental `git add`. If it were re-enabled, it would bring back F1's pattern at `harfbuzz.rs:169`.

## Close / lint / challenge

- Challenged F1: I looked for an enforced pin (`Pin<Arc<Font>>`, `!Unpin`, or a private constructor). There is none. `Font::new` is `pub` and returns `Font`. `Font: Unpin` is irrelevant because nothing pins it.
- Challenged F2: I looked for a scheduling barrier that would prevent GC between actions. `cx: &mut JSContext` is passed to each action, and the actions run JS that can allocate. `no_gc()` is used only for `facts_for_element`/`is_focusable_area`, not around the loop. I looked for something keeping the target alive: `DomRoot` for action *i+1* is created only in iteration *i+1*. None found.
- G3's alignment and size premise is recorded in the TCB, not hidden.
- `#![expect(unsafe_code)]` scopes: `harfrust.rs` (whole module, but it holds only the F1 sites); `platform` (whole tree, crate `lib.rs:12`) silently covers M1; `lookup_host` uses a function-scoped `#[allow(unsafe_code)]` (good, but prefer `expect`); `perform_actions` has `#[expect]` on the function (good).

## Process note

The owner's global instructions ask for work to be handed to Qwen/Vibe. I did not offload any part. This audit is read-only proof work under a 40-minute budget, and none of it was a mechanical or spec-closed change. The one tool check (the `Send`/`Sync` probe crate) I ran myself.

# Unsafe-Rust audit of our Servo patches, 2026-11-05

The audit used Google's experimental unsafe-Rust review skill (google/rust-skills `unsafe_rust_review_experimental` at
4b4f8b25, Apache-2.0), with only its runtime package installed. The scope was only the unsafe code that our
`patches/servo` series adds, on fork `lucinanet` fe07773fa. The reviewer was the Claude CLI lane. The coordinator session
checked F1 and F2 in the source and reviewed the fixes. The report is [servo-patches.md](servo-patches.md), with its TCB log.

| id | item | verdict | fix: fork `lucinanet` (fast-forwarded to e7fbbcdc9) and patch |
|---|---|---|---|
| F1 | patch 0008 `fonts/shapers/harfrust.rs`: `Shaper { font: *const Font }` and `Advances(*const Font)` point at the movable `Font` that owns the shaper | **UNSOUND** (safe API of `servo-fonts`) | e599f208f / 0040: no pointer is kept; `Advances<'a>(&'a Font)` lives for one shaping call; no unsafe left in the shaper. Test `test_font_shapes_after_it_moved` |
| F2 | patch 0015 `script/dom/document/accessibility_actions.rs`: each target was turned into a node only at its own turn, after earlier actions had run page JS | **UNSOUND** (accessibility on, two or more actions in one reflow) | 532727208 / 0041: every target is rooted before any action runs, and a node that left the document is skipped. The test checks the behaviour, but cannot force a GC between the actions |
| F2a | the first action of a batch: layout's tree holds only nodes still in the document | UNPROVED | not traced to its producer; stated in the SAFETY comment |
| M1 | patch 0002 `fonts/platform/freetype/font_list.rs` `Mmap::map` (and `font.rs:107`): no SAFETY comment, and an unrecorded premise | UNPROVED | 2db44763e / 0042: one helper, `font_file_bytes`. It reads the file into memory if this process could write to it, and otherwise maps it under a stated premise (read-only system fonts, replaced only by rename) |
| H1 | patch 0009 re-added `shapers/harfbuzz.rs`, which is dead | PROVED (vacuous) | 26bfd5c91 / 0043: deleted |
| L1 | `#[expect(unsafe_code)] pub mod platform` exempts the whole tree | lint | e7fbbcdc9 / 0044: per module and item |
| G1-G4 | patch 0012 `getaddrinfo` lookup | PROVED | none |

Upstream Servo's `harfbuzz.rs` has the same movable-`Font` pointer, and worse: the face and the font-funcs data also hold it.
A draft issue is in `docs/upstream-drafts/servo-harfbuzz-shaper-pointer.md`. It is not filed yet and needs the owner's OK.

Checks:
- `cargo test -p servo-fonts`: all pass.
- Accessibility suite, one test per process: 44/44, with the new test.
- `cargo check -p servo-script`: ok.
- diffgate: ok.

Not compiled: the macOS and Windows targets, where L1 only moves the expect attribute.

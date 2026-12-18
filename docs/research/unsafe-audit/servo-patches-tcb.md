# TCB log: servo-patches audit (2026-11-05)

Artifact: `servo/` at `75bc36e50be371949f3e6745f37987fb203e688c` plus `patches/0001…0036`. Report: `audit-out/servo-patches.md`.

| ID | Proposition trusted | Source / authority | Applicability | Consumed by | Status |
|---|---|---|---|---|---|
| T-RUST | Rust Reference, "Behavior considered undefined": accessing a dangling place is UB, and a reference must be dereferenceable. Also std `mem::zeroed` (UB only if all-zero is not a valid `T`), and module loading (a file is in the crate only through `mod`/`#[path]`). | Rust Reference / std docs for rustc 1.99.0. Wording paraphrased in the report, not re-quoted from the live page in this session. | all targets | F1, F2, G1, H1 | accepted (re-quote before publishing) |
| T-LIBC-LAYOUT | `libc::addrinfo` on the supported targets consists only of integer and raw-pointer fields. | `libc` crate definitions (unix/linux_like, bsd) | Linux glibc/musl, Android, macOS, FreeBSD | G1 | accepted |
| T-POSIX-GAI | POSIX `getaddrinfo`/`freeaddrinfo`: thread-safe. NULL servname allowed when nodename is given. On success, a NULL-terminated list valid until `freeaddrinfo`. On error, no list. `freeaddrinfo` frees the whole list from its head. | POSIX.1-2017 XSH getaddrinfo | as above | G2-G4 | accepted (user-stated TCB) |
| T-POSIX-GAI-ADDR | For a node with `ai_family == AF_INET` / `AF_INET6`, `ai_addr` is non-null, aligned for and at least `sizeof(sockaddr_in)` / `sizeof(sockaddr_in6)` initialised bytes. | POSIX states that ai_addr is the address with length ai_addrlen. Alignment and minimum size are glibc/musl implementation behaviour (inline allocation). | glibc, musl, bionic, BSD libc | G3 | **explicit extra premise.** Removable by the `ai_addrlen` check plus `read_unaligned` proposed in the report. |
| T-HARFRUST | harfrust 0.15.0 calls `FontFuncs::glyph_h_advance` only during `shape()`, on the calling thread. `harfrust::Font` and `ShapePlan` are `Send + Sync` (checked with a probe crate compiled against 0.15.0). | harfrust 0.15.0 source (`shaper_font.rs:108,300`), probe at `/home/user/scratch/unsafe-audit/target-servo-patches/probe` | all | F1 | accepted |
| T-SM-GC | SpiderMonkey may run a major GC, triggered by allocation during script execution, that finalizes a DOM reflector no longer reachable from any root. | SpiderMonkey GC design (implementation behaviour, mozjs as pinned in Cargo.lock) | all | F2 (existential) | explicit implementation premise |
| T-SERVO-FIN | Finalizing a Servo DOM reflector frees its Rust object. | `components/script_bindings/finalize.rs:34-40` (`Box::from_raw` + drop). Artifact fact plus Rust `Box` drop semantics. | all | F2 | accepted |
| T-LAYOUT-A11Y | `AccessibilityTree::id_to_opaque_node` contains only nodes in the document at the end of `update_tree` in the current reflow. | Layout code, not traced | all | F2a (first action) | **not established** (UNPROVED) |
| T-MEMMAP2 | `Mmap::map` is sound iff the file is not modified or truncated while the map is alive. | memmap2 0.9.10 docs | unix | M1 | accepted as the contract. The obligation it creates is **not discharged**. |
| T-LINUX-MMAP | With `MAP_SHARED`, file writes show up in the mapping, and access past EOF after truncation raises SIGBUS. | mmap(2) | Linux | M1 | accepted |

Excluded: all upstream Servo unsafe that our `+` lines do not touch (including `platform/freetype/font.rs:107`), and lines that 0015 only reformatted.

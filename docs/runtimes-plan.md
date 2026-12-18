# C and C++ runtimes in the Juno binary: what is left, and a plan for libgcc and musl (2026-11-04)

## Measured

Binary: `probe/lucinanet` (aarch64 musl, static, 2026-11-02, symbols kept). Each runtime's share is the binary's defined symbols that the runtime
archive in the Alpine sysroot defines, by `llvm-nm -S` (`~/scratch/rust-store/runtimes/`). Of 67.0 MB of symbol bytes:

| Runtime | Symbols | Bytes | Goes when |
|---|---|---|---|
| libstdc++ (+ libsupc++) | 4825 | 817 KB | the last C++ is gone |
| musl libc | 1087 | 221 KB | a Rust libc (below) |
| unwinder (libunwind from `wrap/lib`, same names as libgcc_eh) | 84 | 27 KB | a Rust unwinder |
| libgcc (builtins, outline atomics) | 73 | 5 KB | Rust's compiler-builtins has them |

musl's part: printf/scanf family and float formatting (`fmt_fp`, `__floatscan`), libm (39 functions, with tables), threads (31), malloc (mallocng,
alongside jemalloc), the DNS resolver (`getaddrinfo`, used by Rust's std and our patch 0012).

## What still pulls in libstdc++

`cargo tree` for the Juno target, crates that compile C or C++ into the binary (glslopt is a build tool only):

| Crate | Language | Links libstdc++ | Session that removes it |
|---|---|---|---|
| `mozjs_sys` | C++ | yes | lucinanet-rust-js |
| `swgl` | C++ | yes | lucinanet-rust-raster |
| `fontsan` (OTS, with lz4) | C++ and C | yes | lucinanet-rust-fonts |
| `freetype-sys` (with libpng) | C | no | lucinanet-rust-fonts |
| `libz-sys` (zlib) | C | no | goes with fontsan, freetype-sys **and** mozjs_sys, its only users; not in the research table before today |
| `tikv-jemalloc-sys` | C | no | the allocator item of the research doc |
| `libsqlite3-sys` | C | no | this work (rust-store) |
| `zstd-sys` | C | no | this work (rust-store) |

So libstdc++ has exactly three users, all in other port sessions. When they land, drop `-C link-arg=-lstdc++` from `scripts/build-juno.sh` and
check with `llvm-nm` that no `std::` / `__cxa_` symbol is left. Nothing in this work adds C++.

## Plan for libgcc and musl

Together they are 253 KB, 0.4 % of the binary. Size is not a reason to replace them. Reasons that could be:
fewer C lines in the trusted base, and the same code on Juno, Diana and Minerva. The costs: Juno's kernel must answer every syscall the new libc
makes, and std's behaviour for DNS, time zones and threads must stay what it is.

1. **Now: nothing.** Keep musl and libgcc. They cost no extra work on Juno today.
2. **libgcc: free once the C++ is gone.** Rust's `compiler_builtins` carries the aarch64 outline atomics and integer builtins. The unwinder
   is needed because Servo catches panics in its threads (`profile.juno` keeps unwinding). Test first: link without libgcc and with the pure-Rust
   `unwinding` crate as the unwinder, then run the panic tests of `servo-base` and one page load on the laptop. Measure the size, and check
   that a panic in a script thread is still caught.
3. **musl: only through Eyra (origin + c-scape), and only when:**
   - it runs on stable Rust. The Eyra docs still say it needs nightly (checked 2026-11-04), and LucinaNet pins stable 1.99.1;
   - no C is left in the binary. c-scape covers what Rust's std and common crates call, not what libzstd or SQLite call.

   Then build one Eyra binary behind a feature and compare it with the musl one on the laptop:
   - binary size and start time;
   - RSS after 20 page loads (the test of "Memory and lag on Juno");
   - DNS answers against musl's for the parity site list (Eyra resolves in Rust);
   - the syscalls Juno has to answer (`strace` on the build host, Juno's syscall log on the laptop).

   Adopt it only if every result matches or is better. Otherwise record it as a reference and stay on musl.
4. **relibc** (Redox's C library in Rust): reference only. Its Linux target is less used than Redox, and it would bring a C ABI we no longer need.

Current state: musl and libgcc stay, by measurement. Nothing is scheduled before the JS, raster and fonts sessions land.

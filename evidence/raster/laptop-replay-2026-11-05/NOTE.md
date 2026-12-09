# Offline trace replay on the laptop, 2026-11-05 10:29 UTC

gltrace built for aarch64-unknown-linux-musl with SWGL_STRICT_FP=1 from rust-raster, replaying the recorded traces on
strict swgl (`--backend cxx`) and the Rust rasterizer (`--backend rust`, 1 and 8 threads), with LUCINANET_SWGL_PROFILE on.
Frames are hashed (`*.md5`).

| page | Rust 1 thread vs strict swgl | Rust 8 threads vs strict swgl | replay ms: swgl / Rust 1 / Rust 8 |
|---|---|---|---|
| paint page | 4/4 frames identical | 4/4 identical | 323 / 393 / 335 |
| Wikipedia | 70/70 identical | 70/70 identical | 1926 / 2383 / 2527 |
| Pokoin | the laptop reset during this replay (no crash report) | not run | 10 s / - / - |

The reset: `--backend rust`, 1 thread, Pokoin trace, started 10:29:53; the laptop was back at 10:50. The C++ replay of the
same trace just before it completed. Reported to juno-crash-recovery with the command. Not rerun until they ask: this run
had no memory sampler.

## Rerun at 10:52 UTC (juno-crash-recovery asked)

The same Pokoin replay, `--backend rust`, 1 thread, with a memory sampler: it completed in 12 s, no reset. All 26 frames
identical to strict swgl. Replay time: swgl 8173 ms, Rust 9119 ms (1.12x). MemAvailable never below 2,917,832 kB; replay
VmRSS peaked at 194,064 kB. `lucina-crash list` showed unexplained resets at boots 62, 65, 77, 78, 79, 82 and 83 (boot 84
at the time), so the 10:30 reset was most likely not caused by the replay.

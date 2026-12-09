# Laptop runs, 2026-11-05 09:47-09:48 UTC

Binary from rust-raster at 3e3a8ef (dynamic stripe claiming, NEON lane ops and R8 sampler, speed rounds 3-6), 1920x1080.
The laptop had rebooted under the previous lock holder just before (up 0 min at the start), so the runs follow a boot.

| | swgl | Rust, 1 thread | Rust, 8 threads |
|---|---|---|---|
| Pokoin paint per frame, median | 404 / 473 ms | 746 ms | 484 / 478 ms |
| Wikipedia paint per frame, median | 37 ms | 53 ms | 68 ms |
| Wikipedia scroll to frame, median | 102 ms | 199 ms | 115 ms |

freq.txt: the Cortex-A55 CPUs ran at 1804.8 MHz while busy (the governor works; the earlier 283 MHz reading was idle).
Per key on AArch64, Pokoin, Rust 1 thread over swgl time: box_shadow 2.02, repeat 2.35, mask_FAST_PATH 1.83,
cs_blur 1.75, gradient 1.68, brush_opacity 1.50, text_run 1.4-1.5, textured 0.87-1.02.
Not met yet: 8 threads beating swgl on the laptop. The gap is one-thread code quality on AArch64.

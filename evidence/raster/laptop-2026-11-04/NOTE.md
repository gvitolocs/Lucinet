# First laptop runs of the Rust rasterizer (2026-11-04, 23:18-23:20 UTC)

Binary from rust-raster at d2ab5ed (exact 8-thread path and memory fix; no speed rounds 3-5, no NEON), 1920x1080, the
laptop booted about 3 minutes before (load 4.9).

| | swgl | Rust, 1 thread | Rust, 8 threads |
|---|---|---|---|
| Pokoin paint per frame, median | 420 ms | 710 ms | 486-538 ms |
| Wikipedia paint per frame, median | 48 ms | 83 ms | 77 ms |
| Wikipedia scroll to frame, median | 126 ms | 106 ms | 93 ms |

Correction to the commit message of 71d0c00: the "about 283 MHz" reading of the Cortex-A55 cores came from
/proc/lucina-cpu read after the renders ended, when they were idle (300 MHz is their idle step, not a load floor:
juno-power). What stands: 2 Cortex-A76 and 6 Cortex-A55, the A55s several times slower even at 1.8 GHz, and stripes
split evenly. The next run samples cpufreq per CPU once a second during the renders.

AArch64 oracle: every test binary passes except oracle_ext texture_yuv (2-plane YUV, 16-bit planes, 1 level on a few bytes).
MemAvailable never went below 2,615,744 kB (mem.txt); no reset.

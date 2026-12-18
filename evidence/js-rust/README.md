# LucinaNet on the Rust JavaScript engine (Brimstone): evidence

## example.com, 2026-11-05, the build host x86-64 (Tctl ~96 °C, other builds running)

`lucinanet-servo --render https://example.com <png> 1920x1000 <dump>`, probe profile, branch js-rust (Servo worktree js-engine at
241903ace, LucinaNet-js 885ad34 + values draft, Brimstone fork combined 3de3cb9).

| Engine | Render (3 runs) | RSS | Binary |
|---|---|---|---|
| SpiderMonkey (main build) | 1204, 1039, 997 ms | 119-121 MB | 152 MB |
| Brimstone | 1103, 1033, 1011 ms | 126-127 MB | 123 MB |

The dumps (title, text, element boxes) are byte-identical. example.com runs almost no JavaScript, so this says nothing about
script speed: it shows the engine boots Servo, builds the Window and its DOM interfaces, runs scripts, DOM calls and
promise jobs, and that pages render the same. Screenshot: example-com-brimstone.png.

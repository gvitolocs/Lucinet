# The Mac tree, and how it is assembled

`~/scratch/lucinanet-ci/mono-mac` is the single repository the Mac build is made from. `bin/refresh-mac.sh`
 rebuilds it: it reads the revisions LucinaNet's own `Cargo.lock` and `Cargo.toml` pin, extracts each repository
 at that revision out of its git objects (nothing is fetched, nothing is checked out), rewrites the git and
 absolute-path dependencies to relative paths, and stops unless the result resolves with
 `cargo metadata --offline --locked`. A failed run leaves the previous tree in place, so a bad pin never reaches
 the Mac. `MANIFEST.txt` in the tree records the revision it was built from, every component pin, the in-tree
 path of every LucinaOS crate, and the time and script that made it.

## Build on the Mac

```
cargo build --release -p lucinanet-servo --features desktop,media
```

Run in the assembled tree: `refresh-mac.sh` has rewritten the git and absolute-path dependencies to relative
ones, so this is the tree where the crate and both features resolve with nothing fetched. `desktop` and `media`
are `lucinanet-servo`'s own feature names (`crates/lucinanet-servo/Cargo.toml:12` and `:14`), so they are one
comma-separated list on that `-p` — the same list `scripts/build-desktop.sh` now passes for the Linux desktop
build.

`media` is what makes sound and picture exist at all. `servo::set_media_backend(lucinanet_media::backend)` sits
behind `#[cfg(feature = "media")]` (`crates/lucinanet-servo/src/engine.rs:945-946`), so a build without it
installs no backend and servo-media keeps its dummy one (`docs/media.md:3` says the same of the Juno build before
this crate): `<video>` and `<audio>` never play and there is no `MediaSource` (`docs/youtube.md:29` has the same
failure on the laptop builds). The owner's Mac app was built with `--features desktop` alone and YouTube answered
*"Din browser kan ikke afspille denne video"*; rebuilt with `--features desktop,media` it plays. The graph says
the same before building: `cargo tree --offline -p lucinanet-servo --features desktop,media` lists
`lucinanet-media`, and `--features desktop` alone does not.

No check on this host proves that build: `media` puts `rav1d` into the `aarch64-apple-darwin` tree, which
`scripts/check-darwin` cannot compile from Linux, so media on the Mac is proven by a Mac build and by nothing
else (`docs/darwin-check.md`).

## Where a LucinaOS crate comes from

A crate pinned to LucinaOS is extracted from the LucinaOS repository at the revision the lock names. Its location
in that repository is not part of the lock, and it is not `crates/<name>` for every crate: pin 5bd41b051d keeps
`c-gull`, `c-scape`, `eyra` and `origin` under `third_party/eyra-stack/`. So the crate is looked up by the name its
own `Cargo.toml` declares in its `[package]` table — `git ls-tree` for the manifests that revision has, `git grep`
to narrow to the ones that mention the name, `git show` to read the `[package] name` line back and confirm it. When
several declare it, `crates/<name>` wins, else the shallowest path wins, and the choice is printed. A package that
no manifest declares stops the run with exit 2 and names the package and the revision before anything is extracted.

A crate under `third_party/` is staged with the stack around it — the whole `third_party/eyra-stack`, not `c-gull`
alone — because it reaches its neighbours by relative path (`c-gull` depends on `../c-scape`, which depends on
`../origin`), and those paths have to exist in the assembled tree. That subtree is excluded from the workspace, as
LucinaOS excludes it itself: those crates' dev-dependencies are not in LucinaNet's lock and cannot resolve offline.

## The two copies of the tool, and the check

`scripts/refresh-mac.sh` and `scripts/convert-manifests.pl` are the version-controlled copies of the CI tools; the
live ones are in `~/scratch/lucinanet-ci/bin`, and the two must stay identical. `bin/assemble-proto.sh` runs only
from there, so `refresh-mac.sh` never patches that file: it patches a copy in a temporary directory, and both run
modes use that patched copy, which is why the LucinaOS lookup is the same in each. `--check-lucinaos` needs no
assembler and runs from the repository copy.

`scripts/check-mac-tree` is what keeps a pin honest on Linux:

- it fails if the live and the versioned `refresh-mac.sh` differ;
- it resolves every LucinaOS package of the current lock (or of `--rev <lucinanet rev>`) and prints the directory
  each was found in — under a second, no writes, `mono-mac` never opened;
- with `--assemble` it also runs the real staging and resolve check into a scratch tree under
  `~/scratch/lucinanet-ci/mac-tree-check` and deletes it again, about ten seconds.

Before this, a pin that moved a crate surfaced as `fatal: pathspec 'crates/c-gull' did not match any files` inside
the assembler, followed by `tar: This does not look like a tar archive`, on the build host.

## Is Eyra in the macOS graph?

No, and it never was. `c-gull` and `c-scape` reach LucinaNet through one edge only:

```
lucinanet-ui -> lucina-app -> eyra -> c-gull -> c-scape -> origin
                                       -> lucina-resolv, lucina-netlink
```

The `lucina-app -> eyra` edge is target-gated, at LucinaOS `crates/lucina-app/Cargo.toml:31-32`:

```toml
[target.'cfg(all(target_os = "linux", target_env = "gnu", target_arch = "aarch64"))'.dependencies]
eyra = { path = "../../third_party/eyra-stack/eyra" }
```

`cargo metadata --filter-platform aarch64-apple-darwin --offline --format-version 1` over this repository returns a
resolve graph with none of `eyra`, `c-gull`, `c-scape`, `origin`, `lucina-resolv` or `lucina-netlink` in it. A
`Cargo.lock` is platform-independent, so those packages are in the lock anyway and are therefore staged — but the
Mac compiles none of them, which is why `lucinaos/third_party` can sit excluded in the tree. They appeared with the
pin that put `lucina-app` into `lucinanet-ui` (see `docs/darwin-check.md`), not because anything on the Mac path
wants a Rust libc. Nothing in LucinaOS needs re-gating.

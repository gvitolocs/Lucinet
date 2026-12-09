/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! CO-C074 (b): the source commit, stamped into the binary while it is built.
//!
//! A log line and an About page that say `0.1.0` answer nothing when every build of the week is `0.1.0`:
//! the owner could not say which commit the Mac was running, and the answer had to be inferred from the
//! binary's mtime and its strings (`LOG-ISSUES.md`, "Installed build"). So the commit goes in at compile
//! time, and a run says it first thing.
//!
//! Two names reach the program:
//!
//! - `LUCINANET_GIT_COMMIT` — the full 40-hex revision, or `unknown` when this is not a git tree.
//! - `LUCINANET_GIT_STAMP` — the same revision in the twelve characters `git describe` prints, with the
//!   `-dirty` suffix for a tree holding uncommitted changes. This is what a line carries.
//!
//! `-dirty` is the reason to ask git rather than trust a label: `tools/release/package-macos.sh` refuses to
//! *claim* a branch for an executable it did not verify, and a stamp naming a clean commit while the tree
//! carried local edits would make the same claim in a smaller font. Untracked files do not dirty it — they
//! are not compiled in.
//!
//! `LUCINANET_SOURCE_COMMIT` is the packager's door: set it and nothing is asked of git, so a build from a
//! tarball or a checkout without the tool records the revision whoever made the tarball says it is. That is
//! a claim the builder owns, exactly as the packager's `--source` is.
//!
//! The stamp is re-read when this crate's sources change and on any clean build, which covers a release: the
//! packager builds from nothing, so what it writes is the commit it checked out. `HEAD` and the loose ref of
//! the branch it points at are asked for as rules too, and a host whose git directory sits outside the crate
//! may not honour them — where that is so, an incremental rebuild after a commit that touched no source here
//! keeps the stamp of the build it reuses, which says what *that* binary was built from and no more.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn main() {
    println!("cargo:rerun-if-env-changed=LUCINANET_SOURCE_COMMIT");
    // The crate's own sources are always a rule: a listed path is the whole of the file watch, and without it
    // a stamp that resolved to no git path would never be asked for a second time.
    println!("cargo:rerun-if-changed=src");
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_owned());

    if let Some(claim) = std::env::var("LUCINANET_SOURCE_COMMIT")
        .ok()
        .filter(|c| !c.trim().is_empty())
    {
        let claim = claim.trim();
        emit(claim, &short(claim));
        return;
    }

    let Some(revision) = git(&root, &["rev-parse", "HEAD"]) else {
        emit("unknown", "unknown");
        return;
    };
    let dirty =
        git(&root, &["status", "--porcelain", "-uno"]).is_some_and(|lines| !lines.is_empty());
    let suffix = if dirty { "-dirty" } else { "" };
    emit(
        &format!("{revision}{suffix}"),
        &format!("{}{suffix}", short(&revision)),
    );

    for ref_path in watched(&root) {
        println!("cargo:rerun-if-changed={}", ref_path.display());
    }
}

/// The two names the program reads.
fn emit(full: &str, stamp: &str) {
    println!("cargo:rustc-env=LUCINANET_GIT_COMMIT={full}");
    println!("cargo:rustc-env=LUCINANET_GIT_STAMP={stamp}");
}

/// A revision in the twelve characters a log line can carry.
fn short(revision: &str) -> String {
    revision.chars().take(12).collect()
}

/// The files whose movement means the stamp has changed: `HEAD`, and the loose ref of the branch it points at.
/// Both are asked of git rather than spelled here, because a linked worktree keeps `HEAD` in its own
/// directory and its branches in the common one.
fn watched(root: &str) -> Vec<PathBuf> {
    let mut paths =
        vec![git(root, &["rev-parse", "--git-path", "HEAD"]).and_then(|p| existing(root, &p))];
    if let Some(branch) = git(root, &["symbolic-ref", "-q", "HEAD"]) {
        paths.push(
            git(root, &["rev-parse", "--git-path", &branch]).and_then(|p| existing(root, &p)),
        );
    }
    paths.into_iter().flatten().collect()
}

/// `git` in the crate's own directory, or `None` for no git, no repository, and anything it refuses to say.
fn git(root: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(())?;
    Some(String::from_utf8(out.stdout).ok()?.trim().to_owned())
}

/// A path git printed, made absolute and kept only while it exists: a rule for a missing file says nothing,
/// and a detached `HEAD` names no ref.
fn existing(root: &str, printed: &str) -> Option<PathBuf> {
    let path = Path::new(printed);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(root).join(path)
    };
    if absolute.try_exists().unwrap_or(false) {
        Some(absolute)
    } else {
        None
    }
}

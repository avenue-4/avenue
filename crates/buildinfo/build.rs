//! This exists only in Avenue and has no counterpart in the original game. It records the git build
//! number (commit count), the short commit hash, a dirty mark and the commit date, so the window
//! title tells which fixes a running game has. Only this small crate reruns on a new commit, not
//! avenue.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    // HEAD's reflog moves on every commit, checkout and merge; the index on every staged edit (the
    // dirty mark). A worktree has its own git dir, so ask git for it.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        for f in ["HEAD", "logs/HEAD", "index"] {
            println!("cargo:rerun-if-changed={dir}/{f}");
        }
    }
    let number = git(&["rev-list", "--count", "HEAD"]).unwrap_or_else(|| "?".into());
    let hash = git(&["rev-parse", "--short=8", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let date = git(&["log", "-1", "--format=%cd", "--date=format:%Y-%m-%d %H:%M"]).unwrap_or_default();
    let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    println!("cargo:rustc-env=AVENUE_BUILD_NUMBER={number}");
    println!("cargo:rustc-env=AVENUE_BUILD_HASH={hash}{}", if dirty { "+modified" } else { "" });
    println!("cargo:rustc-env=AVENUE_BUILD_DATE={date}");
}

//! This module exists only in Avenue, with no counterpart in the original game: the build number, commit and date
//! a binary was built from, so a report can tell which commit, and so which fixes, a running game has.

/// Commits on HEAD when the game was built (`git rev-list --count HEAD`).
pub const NUMBER: &str = env!("AVENUE_BUILD_NUMBER");
/// Short commit hash, with "+modified" when the tree had uncommitted changes.
pub const HASH: &str = env!("AVENUE_BUILD_HASH");
/// Commit date, "YYYY-MM-DD HH:MM".
pub const DATE: &str = env!("AVENUE_BUILD_DATE");

/// "build 1499 · 633710e1 · 2026-11-19 07:10".
pub fn label() -> String {
    format!("build {NUMBER} · {HASH} · {DATE}")
}

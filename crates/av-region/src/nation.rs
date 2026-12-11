//! The nation type lives in `crate::region::nation`.

/// Static initialiser for this module. Shared constants (percentages, zero and one, luminance and colour values) would get per-module copies, and the two region directory strings would start empty and be cleaned up at exit.
/// In Rust the constants are `const`s from their own crates, and the two region directories are state held by the nation type in `crate::region::nation`, so there is nothing to run at startup.
pub fn nation_static_init() {}

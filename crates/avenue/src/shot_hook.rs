//! Exists only in Avenue: a test hook where the window's frame tick asks for a pending screenshot.
//! sc4game sets it to the `sc4test.shot` of the Lua table, so a golden scenario writes its PNGs
//! from the real window too. Kept out of test_hooks.rs (the mayor robot's file).

use std::sync::Mutex;

/// Produces the path of a pending screenshot, if any.
type ShotSource = fn() -> Option<std::path::PathBuf>;

static SHOT: Mutex<Option<ShotSource>> = Mutex::new(None);

/// Sets the pending-screenshot source.
pub fn set_shot_source(f: fn() -> Option<std::path::PathBuf>) {
    *SHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(f);
}

/// The screenshot asked for since the last frame, if a source is set and it has one.
pub fn take_shot() -> Option<std::path::PathBuf> {
    let f = *SHOT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    f.and_then(|f| f())
}

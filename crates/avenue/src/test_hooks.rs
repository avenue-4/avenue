//! Test-only, off by default: the one hook a test build of the game binary uses to put the test kernel's `sc4test` Lua table into the real game window (crates/av-test/src/bin/sc4game.rs, `tools/sc4 game --sc4test` / `--watch`). The plain `avenue` binary never sets it, so a normal game run is unchanged.
//! `src/bin/avenue/main.rs` calls [`run_after_init`] once, after framework initialisation. The `-LuaScript:` scripts are started at that point and first resumed by the framework's first tick, so the table is in place before any script line runs.

use std::rc::Rc;
use std::sync::Mutex;

/// What the hook gets: the framework, the window's event queue and a sender into it (the
/// synthetic player input of the sc4test UI entries goes there), the canvas size.
pub struct AfterInit<'a> {
    pub fw: &'a Rc<av_base::Framework>,
    pub queue: &'a Rc<av_win::platform::WinEventQueue>,
    pub sender: &'a av_win::platform::CanvasEventSender,
    pub size: (u32, u32),
}

static HOOK: Mutex<Option<fn(&AfterInit)>> = Mutex::new(None);

/// Sets the hook (before the game thread starts).
pub fn set_after_init(f: fn(&AfterInit)) {
    *HOOK.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}

/// Runs the hook if one is set (the game thread, after sInit).
pub fn run_after_init(ctx: &AfterInit) {
    let f = *HOOK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = f {
        f(ctx);
    }
}

//! The real game window with the `sc4test` Lua table (the same entries the headless
//! kernel installs, crate `av_test::lua`, minus `save_reload_same`), so a `-LuaScript:` scenario
//! run in the window gets the same sensors, actuators and synthetic player input
//! (scenarios/lua/mayor.lua: watch mode, `input:ui`). This exists only in the test build:
//! `tools/sc4 game
//! --sc4test` (and `--watch`) runs it instead of `avenue`; the plain game binary never has the
//! table. It is avenue's own `main.rs`, compiled here, plus one hook
//! (`avenue::test_hooks`, run after sInit).

#[path = "../../../avenue/src/bin/avenue/main.rs"]
mod game;

use std::rc::Rc;

/// After sInit: the table, the synthetic input on the window's queue (released per pump turn,
/// before the queue's own turn, as the kernel's pump does), the dumps next to the user data.
fn after_init(ctx: &avenue::test_hooks::AfterInit) {
    let dumps = std::env::var_os("SC4TEST_DUMPS")
        .map_or_else(|| std::env::temp_dir().join("sc4game-dumps"), std::path::PathBuf::from);
    if let Err(e) = av_test::lua::install_window(&dumps) {
        eprintln!("sc4game: sc4test table not installed: {e}");
        return;
    }
    let _ = av_test::ui::install_input(ctx.sender.clone(), ctx.size.0, ctx.size.1);
    let q = Rc::downgrade(ctx.queue);
    ctx.fw.set_event_pump(move |_fw| {
        av_test::ui::on_pump();
        if let Some(q) = q.upgrade() {
            q.pump_turn();
        }
        true
    });
    eprintln!("sc4game: sc4test table installed (dumps in {})", dumps.display());
}

fn main() {
    avenue::test_hooks::set_after_init(after_init);
    avenue::shot_hook::set_shot_source(av_test::lua::take_pending_shot);
    game::main();
}

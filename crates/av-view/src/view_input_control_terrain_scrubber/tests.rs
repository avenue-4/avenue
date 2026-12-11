//! Dragging the terrain brush (Raise/Lower) applies at most one segment per animation tick. The mouse-move handler sets a per-tick applied flag, which the tick and mouse-up clear. The free flag set by the constructor is only read by delayed-action processing and mouse-down. A drag never turns it on, so every applied segment keeps charging funds.

use super::*;
use ::av_networks::fakes::{
    FakeBudgetSimulatorInterface, FakeRenderPropertiesInterface, FakeTerrainInterface, FakeTerrainViewInterface,
    FakeView3DWinInterface,
};

/// Cost of one brush application the fake terrain reports (`GetCostPerBrushApplication`).
const COST: u64 = 7;

struct Drag {
    scrubber: Rc<ViewInputControlTerrainScrubber>,
    terrain: Rc<FakeTerrainInterface>,
    budget: Rc<FakeBudgetSimulatorInterface>,
}

/// A scrubber in the middle of a drag, over fakes: the terrain applies and costs `COST`,
/// the view picks terrain, the budget accepts every withdrawal.
fn dragging(brush: u32) -> Drag {
    // WM() with its cursor manager (SetCursorByID of the echo asks it).
    let wm = av_win::mgr::WindowManager::new();
    wm.init();
    av_win::services::set_wm(Some(wm));
    let terrain = FakeTerrainInterface::new("ter");
    terrain.ret("GetCostPerBrushApplication", COST);
    terrain.ret("ApplyBrush", 1u64);
    let view = FakeView3DWinInterface::new("v3d");
    view.ret("PickTerrain", 1u64);
    let budget = FakeBudgetSimulatorInterface::new("budget");
    budget.ret("WithdrawFunds", 1u64);
    ctx().set_budget_sim(Some(budget.clone() as Rc<dyn BudgetSimulatorInterface>));
    let scrubber = ViewInputControlTerrainScrubber::new_rc(brush, false);
    *scrubber.terrain.borrow_mut() = Some(terrain.clone() as Rc<dyn TerrainInterface>);
    *scrubber.base.view3d.borrow_mut() = Some(view as Rc<dyn View3DWinInterface>);
    scrubber.put_applying_brush(1);
    Drag { scrubber, terrain, budget }
}

fn teardown() {
    ctx().set_budget_sim(None);
    av_win::services::set_wm(None);
}

/// Several ticks of a Raise and of a Lower drag: each tick lets one more move through, so the
/// terrain keeps changing and each application withdraws its cost. An earlier port got this
/// wrong: after the first move every later one was dropped and the stroke became free.
#[test]
fn every_tick_applies_one_more_charged_segment() {
    for brush in [0u32, 1] {
        let d = dragging(brush);
        for pass in 1..=5u32 {
            assert!(d.scrubber.on_mouse_move(10 * pass.cast_signed(), 20, 0));
            assert_eq!(d.scrubber.moved_since_tick(), 1, "brush {brush} pass {pass}: +0xd8 set");
            assert!(!d.scrubber.free_of_charge(), "brush {brush} pass {pass}: +0xe0 untouched");
            assert_eq!(d.terrain.count("ApplyBrush"), pass, "brush {brush} pass {pass}");
            assert_eq!(d.budget.count("WithdrawFunds"), pass, "brush {brush} pass {pass}");
            // The amount after the first touch scales with the time since the last application (`min(2, ms / 1e6 * kBrushStrengthIncreaseRate)`), which is ~0 here. Only the first touch's full cost is fixed.
            assert!(d.scrubber.accumulated_cost() >= COST.cast_signed());
            assert!(d.scrubber.do_message_impl(MSG_TERRAIN_SCRUBBER_TICK));
            assert_eq!(d.scrubber.moved_since_tick(), 0, "brush {brush} pass {pass}: the tick clears +0xd8");
        }
        drop(d);
        teardown();
    }
}

/// Within one tick only the first move applies. The remaining moves are dropped without touching the terrain or the funds.
#[test]
fn moves_within_one_tick_apply_once() {
    let d = dragging(0);
    for _ in 0..4 {
        assert!(d.scrubber.on_mouse_move(5, 5, 0));
    }
    assert_eq!(d.terrain.count("ApplyBrush"), 1);
    assert_eq!(d.budget.count("WithdrawFunds"), 1);
    drop(d);
    teardown();
}

/// Mouse-up clears the per-tick applied flag, so the next stroke's first move applies.
#[test]
fn mouse_up_clears_the_move_flag() {
    let d = dragging(0);
    assert!(d.scrubber.on_mouse_move(5, 5, 0));
    // Render property 17 off (the fake answers 0): SetCursorEchoState creates no echo.
    ctx().set_render_properties(Some(FakeRenderPropertiesInterface::new("rp") as Rc<dyn RenderPropertiesInterface>));
    let view = FakeTerrainViewInterface::new("view");
    *d.scrubber.view.borrow_mut() = Some(view as Rc<dyn TerrainViewInterface>);
    assert!(d.scrubber.on_mouse_up_l(5, 5, 0));
    assert_eq!(d.scrubber.moved_since_tick(), 0);
    assert!(!d.scrubber.free_of_charge());
    drop(d);
    ctx().set_render_properties(None);
    teardown();
}

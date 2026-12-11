//! What the terrain brush charges: the cost of one application, when the money is taken and what
//! a refused withdrawal or empty funds do. Expected values worked out by hand from the original's
//! `cSC4ViewInputControlTerrainScrubber::ProcessDelayedActions` and `OnMouseDownL`.

use super::*;
use ::av_networks::fakes::{
    FakeBudgetSimulatorInterface, FakeRenderPropertiesInterface, FakeTerrainInterface, FakeTerrainViewInterface,
    FakeView3DWinInterface, log_take,
};

struct Brush {
    scrubber: Rc<ViewInputControlTerrainScrubber>,
    terrain: Rc<FakeTerrainInterface>,
    budget: Rc<FakeBudgetSimulatorInterface>,
}

impl Drop for Brush {
    fn drop(&mut self) {
        ctx().set_budget_sim(None);
        ctx().set_terrain(None);
        ctx().set_render_properties(None);
        av_win::services::set_wm(None);
    }
}

/// A Raise brush over fakes: the terrain costs `cost` per application, the view picks terrain, the
/// city has `funds` and the budget accepts withdrawals when `pays`.
fn brush(cost: u64, funds: i64, pays: bool) -> Brush {
    let wm = av_win::mgr::WindowManager::new();
    wm.init();
    av_win::services::set_wm(Some(wm));
    let terrain = FakeTerrainInterface::new("ter");
    terrain.ret("GetCostPerBrushApplication", cost);
    terrain.ret("ApplyBrush", 1u64);
    let view3d = FakeView3DWinInterface::new("v3d");
    view3d.ret("PickTerrain", 1u64);
    let budget = FakeBudgetSimulatorInterface::new("budget");
    budget.ret("WithdrawFunds", u64::from(pays));
    budget.ret("GetTotalFunds", funds.cast_unsigned());
    ctx().set_budget_sim(Some(budget.clone() as Rc<dyn BudgetSimulatorInterface>));
    ctx().set_terrain(Some(terrain.clone() as Rc<dyn TerrainInterface>));
    ctx().set_render_properties(Some(FakeRenderPropertiesInterface::new("rp") as Rc<dyn RenderPropertiesInterface>));
    let scrubber = ViewInputControlTerrainScrubber::new_rc(0, false);
    *scrubber.terrain.borrow_mut() = Some(terrain.clone() as Rc<dyn TerrainInterface>);
    *scrubber.base.view3d.borrow_mut() = Some(view3d as Rc<dyn View3DWinInterface>);
    *scrubber.view.borrow_mut() = Some(FakeTerrainViewInterface::new("view") as Rc<dyn TerrainViewInterface>);
    Brush { scrubber, terrain, budget }
}

/// One queued application at the first touch (no time scaling), with the strength `strength` and
/// `spent` already charged in this stroke. Returns the charging calls in the order they were made.
fn apply_once(b: &Brush, strength: f32, spent: i64) -> Vec<String> {
    let s = &b.scrubber;
    s.put_first_touch(1);
    s.put_strength_multiplier(strength);
    s.put_accumulated_cost(spent);
    let p = GridPoint { x: 5.0, y: 5.0 };
    s.push_delayed_action_at(0, &p, &p);
    log_take();
    s.process_delayed_actions(true);
    log_take()
        .lines()
        .filter(|l| l.contains("WithdrawFunds") || l.contains("ApplyBrush") || l.contains("SetCostIndicator"))
        .map(str::to_owned)
        .collect()
}

/// Behaviour: an application costs the brush cost times the strength, rounded up (7 * 1.25 = 8.75
/// gives 9, and 7 * 1 stays 7). The running total and the cost are shown, the cost is withdrawn,
/// and only then is the brush applied; the strength set for the stroke is kept.
/// Why: `ProcessDelayedActions` rounds with `(x + 0.5) + 1.5 * 2^23` and takes one less when x is
/// that integer, calls `SetCostIndicator(total + cost, cost)`, then `WithdrawFunds(cost)`, and only
/// on success adds the cost to the stroke total and calls `ApplyBrush`.
#[test]
fn the_rounded_cost_is_withdrawn_before_the_brush_is_applied() {
    let b = brush(7, 1000, true);
    let calls = apply_once(&b, 1.25, 10);
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert!(calls[0].starts_with("v3d.SetCostIndicator_2(0x13,0x9"), "{calls:?}");
    assert!(calls[1].starts_with("budget.WithdrawFunds(0x9)"), "{calls:?}");
    assert!(calls[2].starts_with("ter.ApplyBrush("), "{calls:?}");
    assert_eq!(b.scrubber.accumulated_cost(), 19);
    assert_eq!(b.scrubber.strength_multiplier(), 1.25);

    let calls = apply_once(&b, 1.0, 0);
    assert!(calls[1].starts_with("budget.WithdrawFunds(0x7)"), "{calls:?}");
    assert_eq!(b.scrubber.accumulated_cost(), 7);
    assert_eq!(b.terrain.count("ApplyBrush"), 2);
}

/// Behaviour: when the withdrawal is refused the cost is still shown, but the terrain is not
/// touched and the stroke total does not grow.
/// Why: `ProcessDelayedActions` calls `ApplyBrush` and adds to the total only when `WithdrawFunds`
/// returns true.
#[test]
fn a_refused_withdrawal_leaves_the_terrain_alone() {
    let b = brush(7, 1000, false);
    let calls = apply_once(&b, 1.25, 10);
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[0].starts_with("v3d.SetCostIndicator_2(0x13,0x9"), "{calls:?}");
    assert!(calls[1].starts_with("budget.WithdrawFunds(0x9)"), "{calls:?}");
    assert_eq!(b.terrain.count("ApplyBrush"), 0);
    assert_eq!(b.scrubber.accumulated_cost(), 10);
}

/// Behaviour: a free brush applies without showing or taking any cost.
/// Why: `ProcessDelayedActions` goes straight to `ApplyBrush` when the free flag is set.
#[test]
fn a_free_brush_takes_no_money() {
    let b = brush(7, 1000, true);
    b.scrubber.put_free_of_charge(true);
    let calls = apply_once(&b, 1.25, 10);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].starts_with("ter.ApplyBrush("), "{calls:?}");
    assert_eq!(b.budget.count("WithdrawFunds"), 0);
    assert_eq!(b.scrubber.accumulated_cost(), 10);
}

/// Behaviour: pressing a paid brush with funds of 0 or less is refused (the press is handled, no
/// stroke starts); with 1 in the bank, with a brush that costs nothing, or with a free brush, the
/// stroke starts.
/// Why: `OnMouseDownL` returns true before `BeginBrushScrub` when the free flag is clear, the cost
/// per application is above 0 and `GetTotalFunds` is 0 or less.
#[test]
fn a_paid_press_is_refused_without_funds() {
    let started = |cost: u64, funds: i64, free: bool| {
        let b = brush(cost, funds, true);
        b.scrubber.put_free_of_charge(free);
        assert!(b.scrubber.on_mouse_down_l(10, 20, 0));
        let began = b.terrain.count("BeginBrushScrub");
        assert_eq!(b.scrubber.applying_brush(), u8::from(began == 1));
        began == 1
    };
    assert!(!started(7, 0, false));
    assert!(!started(7, -5, false));
    assert!(started(7, 1, false));
    assert!(started(0, 0, false));
    assert!(started(7, 0, true));
}

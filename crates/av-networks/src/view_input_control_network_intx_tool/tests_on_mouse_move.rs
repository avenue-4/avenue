//! Tests the mouse-move handler with a logging highway tool, using generated fakes for the view, terrain view, city, budget, terrain and effects, plus an effects-manager double. Also checks [`floor_to_int`] against `floor`.
use super::*;
use crate::fakes::Val;
use crate::fakes::{
    FakeBudgetSimulatorInterface, FakeCityInterface, FakeNetworkManagerInterface, FakeTerrainInterface,
    FakeTerrainViewInterface, FakeView3DWinInterface, FakeVisualEffectInterface,
};
use crate::intersection_tool::doubles::*;
use crate::network_intersections::IntPiece;
use av_iface::prelude::ctx;
use std::cell::RefCell;

/// The inlined float-to-int is floor for exact and half values of both signs.
#[test]
fn floor_to_int_is_floor() {
    for v in [0.0f32, 0.5, 2.5, 3.0, 3.5, 4.0, 2.999, 5.5, -0.5, -1.0, -2.5, -0.25, 100.0, 1023.9375] {
        assert_eq!(floor_to_int(v), v.floor().trunc_sat::<i32>(), "{v}");
    }
}

struct W {
    t: Rc<ViewInputControlNetworkIntxTool>,
    outline: Rc<FakeVisualEffectInterface>,
    preview: Rc<FakeVisualEffectInterface>,
    texts: Rc<RefCell<Vec<String>>>,
    outline_t: Rc<RefCell<Vec<Transform>>>,
    preview_t: Rc<RefCell<Vec<Transform>>>,
}

/// The world: `PickTerrain` answers `hit` with (40, 5, 24) (cell width 16, so cell (2, 1)).
fn world(hit: bool, funds: i64) -> W {
    // WM() with its cursor manager (SetCursorByID asks it; no cursor 0x417ee36b there).
    let wm = av_win::WindowManager::new();
    wm.init();
    av_win::services::set_wm(Some(wm));
    let view = FakeView3DWinInterface::new("view");
    view.ret("PickTerrain", u64::from(hit));
    view.on("PickTerrain", |c| {
        // SAFETY: argument 2 is the address of the live `[f32; 3]` OnMouseMove passes.
        unsafe { *(c.int(2) as *mut [f32; 3]) = [40.0, 5.0, 24.0] };
    });
    let texts: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let t2 = texts.clone();
    view.on("SetCursorText", move |c| {
        t2.borrow_mut().push(c.any::<EngineString>(3).expect("text").as_str().to_string())
    });
    let tv = FakeTerrainViewInterface::new("tv");
    let city = FakeCityInterface::new("city");
    city.ret("CellCountX", 64).ret("CellCountZ", 64);
    let budget = FakeBudgetSimulatorInterface::new("budget");
    budget.ret("GetTotalFunds", funds);
    city.ret("GetBudgetSimulator", Val::obj(budget as Rc<dyn BudgetSimulatorInterface>));
    let nm = FakeNetworkManagerInterface::new("nm");
    city.ret("GetNetworkManager", Val::obj(nm as Rc<dyn NetworkManagerInterface>));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let terrain = FakeTerrainInterface::new("terrain");
    terrain.ret("CellCountX", 64).ret("CellCountZ", 64).ret("GetAltitude", 7.0f32);
    ctx().set_terrain(Some(terrain as Rc<dyn TerrainInterface>));
    let outline = FakeVisualEffectInterface::new("outline");
    let outline_t: Rc<RefCell<Vec<Transform>>> = Rc::new(RefCell::new(Vec::new()));
    let o2 = outline_t.clone();
    outline.on("SetSourceTransform", move |c| o2.borrow_mut().push(c.any::<Transform>(0).expect("t").clone()));
    let preview = FakeVisualEffectInterface::new("preview");
    let preview_t: Rc<RefCell<Vec<Transform>>> = Rc::new(RefCell::new(Vec::new()));
    let p2 = preview_t.clone();
    preview.on("SetEffectTransform", move |c| p2.borrow_mut().push(c.any::<Transform>(0).expect("t").clone()));
    let em = Effects { fx: RefCell::new(Some(preview.clone() as Rc<dyn VisualEffectInterface>)) };
    ctx().set_effects_manager(Some(Rc::new(em) as Rc<dyn EffectsManagerInterface>));
    let t = ViewInputControlNetworkIntxTool::new(7);
    *t.base.view3d.borrow_mut() = Some(view.clone() as Rc<dyn View3DWinInterface>);
    *t.terrain_view.borrow_mut() = Some(tv as Rc<dyn TerrainViewInterface>);
    *t.tile_outline.borrow_mut() = Some(outline.clone() as Rc<dyn VisualEffectInterface>);
    t.cell_width_set(16.0);
    // The ring 7 -> 8 -> 7; rule 8 has its origin at (1, 0).
    let p = IntPiece { piece_id: 0, rotation: 0, flipped: 0, offset_x: 2.0, offset_y: 3.0 };
    let mut r7 = rule(7, 0, 0x77, "fx_7", Some(p));
    r7.ring_next = 8;
    let mut r8 = rule(8, 0, 0x88, "fx_8", Some(p));
    r8.ring_next = 7;
    r8.point_100 = GridPoint { x: 1, y: 0 };
    set_rules(vec![r7, r8]);
    let _ = take();
    let _ = crate::fakes::log_take();
    W { t, outline, preview, texts, outline_t, preview_t }
}

fn mv(w: &W, tool: &Rc<Tool>) -> bool {
    let t2 = tool.clone();
    w.t.on_mouse_move_with(1, 2, &move |_nm| t2.clone() as Rc<dyn IntersectionTool>)
}

fn try_rule(l: &mut Vec<String>, rule: u32, x: i32, z: i32, r78: u32) {
    l.push("tool.Reset".into());
    l.push(format!("tool.DoAutoComplete({rule},{x},{z})"));
    l.push(format!("tool.Insert({x},{z},{r78},false)"));
}

/// Found at the second search cell with rule 8: the ring walked as the original does,
/// the shifted cell, the cost, the placement text and the preview "`fx_8`" at the piece.
#[test]
fn mouse_move_finds_a_rule_and_previews_it() {
    let w = world(true, 1000);
    let mut tool = Tool::default();
    tool.insert.insert((8, 2, 1), true);
    tool.cost.set(250);
    let tool = Rc::new(tool);
    assert!(!mv(&w, &tool));
    let mut e = vec!["tool.Init".to_string()];
    try_rule(&mut e, 7, 2, 1, 7);
    e.push("tool.Reset".into());
    try_rule(&mut e, 8, 1, 1, 8);
    e.push("tool.Reset".into());
    try_rule(&mut e, 7, 3, 1, 7);
    e.push("tool.Reset".into());
    try_rule(&mut e, 8, 2, 1, 8);
    e.push("tool.GetCostOfSolution".into());
    e.push("tool.Reset".into());
    e.push("tool.Shutdown".into());
    e.push("em.CreateVisualEffect(fx_8)".into());
    assert_eq!(take(), e);
    assert!(w.t.can_place_get());
    assert_eq!((w.t.cell_x_get(), w.t.cell_z_get()), (2, 1));
    assert_eq!(w.t.rule_id_get(), 8, "+0x78 stays at the placed rule");
    assert_eq!(w.t.last_rule_get(), Some(8));
    assert_eq!(w.t.cost_88_get(), 250);
    assert_eq!(w.t.last_pos_get(), [40.0, 5.0, 24.0]);
    assert_eq!(*w.texts.borrow(), vec![PLACEMENT_STRING_MISSING.to_string()]);
    let log = crate::fakes::log_take();
    assert!(log.contains("view.SetCostIndicator(0xfa)"), "{log}");
    assert_eq!(w.t.str_b8.borrow().as_str(), "fx_8");
    assert_eq!(w.preview.count("Start"), 1);
    let o = w.outline_t.borrow();
    assert_eq!((o[0].generation, o[0].flags, o[0].trans_scale), (2, 3, [40.0, 5.0, 24.0, 16.0]));
    let p = w.preview_t.borrow();
    assert_eq!((p[0].generation, p[0].flags), (2, 5));
    assert_eq!(p[0].trans_scale, [(2.0 + 0.5) * 16.0 + 2.0, 7.5, (1.0 + 0.5) * 16.0 + 3.0, 1.0]);
    assert_eq!(w.outline.count("Start"), 1, "the outline was not started");
}

/// Nothing placeable: the failure string is asked from the second time the first rule tried
/// fails, it becomes the cursor text, the cursor and cost indicator are cleared, and the
/// preview for rule 7 (no shift) is the red one. The ring ends back at rule 7.
#[test]
fn mouse_move_without_a_rule_shows_the_failure_and_the_red_preview() {
    let w = world(true, 1000);
    let tool = Tool::default();
    tool.reason.set(5);
    *tool.reason_text.borrow_mut() = "too steep".into();
    let tool = Rc::new(tool);
    mv(&w, &tool);
    let l = take();
    assert_eq!(l.iter().filter(|s| s.starts_with("tool.GetFailureReasonString(5)")).count(), 4, "{l:?}");
    assert_eq!(l.iter().filter(|s| s.starts_with("tool.Insert")).count(), 10);
    assert_eq!(l.last().map(String::as_str), Some("em.CreateVisualEffect(fx_7_red)"));
    assert!(!w.t.can_place_get());
    assert_eq!(w.t.rule_id_get(), 7);
    assert_eq!(w.t.last_rule_get(), Some(7));
    assert_eq!(*w.texts.borrow(), vec!["too steep".to_string()]);
    let log = crate::fakes::log_take();
    assert!(log.contains("view.ClearCostIndicator(0x0)"), "{log}");
    assert_eq!(w.t.str_b8.borrow().as_str(), "fx_7_red");
}

/// Funds below the cost: the find is cleared after the search, and the preview uses the rule 7
/// preview with the cell moved back by its origin (rule 8 at (1, 0): (2, 1) -> (1, 1)), red.
#[test]
fn mouse_move_short_of_funds_clears_the_find() {
    let w = world(true, 10);
    let mut tool = Tool::default();
    tool.insert.insert((8, 2, 1), true);
    tool.cost.set(250);
    let tool = Rc::new(tool);
    mv(&w, &tool);
    assert!(!w.t.can_place_get());
    assert_eq!((w.t.cell_x_get(), w.t.cell_z_get()), (1, 1));
    let l = take();
    assert_eq!(l.last().map(String::as_str), Some("em.CreateVisualEffect(fx_8_red)"));
    let p = w.preview_t.borrow();
    assert_eq!(p[0].trans_scale[0], (1.0 + 0.5) * 16.0 + 2.0);
    let _ = crate::fakes::log_take();
}

/// No terrain hit: the preview stopped and released with its entry erased, the started outline
/// stopped, no search. The same point again without a hit changes nothing else.
#[test]
fn mouse_move_without_hit_hides_everything() {
    let w = world(false, 0);
    *w.t.preview_effect.borrow_mut() = Some(w.preview.clone() as Rc<dyn VisualEffectInterface>);
    *w.t.str_b8.borrow_mut() = EngineString::from_str("fx_7");
    w.outline.ret("IsStarted", 1);
    let tool = Rc::new(Tool::default());
    assert!(!mv(&w, &tool));
    assert!(take().is_empty());
    assert!(w.t.preview_effect.borrow().is_none());
    assert_eq!(w.t.str_b8.borrow().as_str(), "");
    assert_eq!(w.preview.count("Stop"), 1);
    assert_eq!(w.outline.count("Stop"), 1);
    assert_eq!(w.t.last_pos_get(), [40.0, 5.0, 24.0], "the picked point is stored even without a hit");
    let _ = crate::fakes::log_take();
}

/// A hit on the same point (within 1e-4 on every axis): no update, no search.
#[test]
fn mouse_move_same_point_does_nothing() {
    let w = world(true, 1000);
    w.t.last_pos_set([40.0, 5.00005, 24.0]);
    let tool = Rc::new(Tool::default());
    mv(&w, &tool);
    assert!(take().is_empty());
    assert_eq!(w.outline.count("SetSourceTransform"), 0);
    let _ = crate::fakes::log_take();
}

/// B0403 (community fix, owner-approved): a puzzle piece hovering a transit-enabled lot. The
/// original's ring walk has no bound; a rule ring whose next link is missing from the intersection
/// rule table (7 -> 9, no 9) never comes back to the starting rule 7 and spins forever. The port
/// stops the walk, so every search cell tries rule 7 once, nothing is placed and the cursor shows
/// the red "cannot place" preview of rule 7 instead of hanging.
#[test]
fn mouse_move_with_a_broken_rule_ring_rejects_instead_of_looping() {
    let w = world(true, 1000);
    let p = IntPiece { piece_id: 0, rotation: 0, flipped: 0, offset_x: 2.0, offset_y: 3.0 };
    let mut r7 = rule(7, 0, 0x77, "fx_7", Some(p));
    r7.ring_next = 9;
    set_rules(vec![r7]);
    let _ = take();
    let tool = Rc::new(Tool::default());
    assert!(!mv(&w, &tool));
    let l = take();
    assert_eq!(l.iter().filter(|s| s.starts_with("tool.DoAutoComplete(7,")).count(), K_SEARCH_PATTERN.len(), "{l:?}");
    assert!(!w.t.can_place_get());
    assert_eq!(w.t.last_rule_get(), Some(7));
    assert_eq!(l.last().map(String::as_str), Some("em.CreateVisualEffect(fx_7_red)"));
}

//! Covers the query-user-for-potential-intersections flow using a logging highway tool, generated fakes for the city, budget, effect and terrain, and small doubles for the effects manager, sound system and confirmation dialog.
//! Checks [`piece_rotation`] against the expected rotation arithmetic.
use super::doubles::*;
use super::*;
use crate::fakes::Val;
use crate::fakes::{FakeBudgetSimulatorInterface, FakeCityInterface, FakeTerrainInterface, FakeVisualEffectInterface};
use crate::network_intersections::IntPiece;
use av_iface::prelude::ctx;

/// Rotation 0: the identity with +0.0 off the diagonal; flipped, m00 = -1, m01 = m02 = -0.0.
/// Rotation 1 (-pi/2 through the x86 sincosf): m00 = m22 = cos, m02 = sin + cos*0, m20 = cos*0 - sin.
#[test]
fn piece_rotation_matches_the_inlined_arithmetic() {
    let m = piece_rotation(0, false);
    let b = |v: f32| v.to_bits();
    assert_eq!([b(m.rows[0].x), b(m.rows[0].y), b(m.rows[0].z)], [b(1.0), 0, 0]);
    assert_eq!([b(m.rows[1].x), b(m.rows[1].y), b(m.rows[1].z)], [0, b(1.0), 0]);
    assert_eq!([b(m.rows[2].x), b(m.rows[2].y), b(m.rows[2].z)], [0, 0, b(1.0)]);
    let f = piece_rotation(0, true);
    assert_eq!([b(f.rows[0].x), b(f.rows[0].y), b(f.rows[0].z)], [b(-1.0), 0x8000_0000, 0x8000_0000]);
    let (s, c) = framework::x86_libm::sincosf(QUARTER_TURN);
    let r = piece_rotation(1, false);
    assert_eq!(b(r.rows[0].x), b(c - s * 0.0));
    assert_eq!(b(r.rows[0].z), b(s + c * 0.0));
    assert_eq!(b(r.rows[1].x), b(c * 0.0 - s * 0.0));
    assert_eq!(b(r.rows[1].z), b(c * 0.0 + s * 0.0));
    assert_eq!(b(r.rows[2].x), b(c * 0.0 - s));
    assert_eq!(b(r.rows[2].z), b(s * 0.0 + c));
    assert_eq!(r.rows[2].x, 1.0);
    assert_eq!(r.rows[0].z, -1.0);
}

struct World {
    budget: Rc<FakeBudgetSimulatorInterface>,
    fx: Rc<FakeVisualEffectInterface>,
    terrain: Rc<FakeTerrainInterface>,
    nt: NetworkTool,
    transforms: Rc<RefCell<Vec<Transform>>>,
}

fn world(funds: i64, with_fx: bool) -> World {
    let city = FakeCityInterface::new("city");
    let budget = FakeBudgetSimulatorInterface::new("budget");
    budget.ret("GetTotalFunds", funds);
    city.ret("GetBudgetSimulator", Val::obj(budget.clone() as Rc<dyn BudgetSimulatorInterface>));
    ctx().set_city(Some(city as Rc<dyn CityInterface>));
    let fx = FakeVisualEffectInterface::new("fx");
    let transforms: Rc<RefCell<Vec<Transform>>> = Rc::new(RefCell::new(Vec::new()));
    let tr = transforms.clone();
    fx.on("SetEffectTransform", move |c| tr.borrow_mut().push(c.any::<Transform>(0).expect("transform").clone()));
    let em = Effects { fx: RefCell::new(with_fx.then(|| fx.clone() as Rc<dyn VisualEffectInterface>)) };
    ctx().set_effects_manager(Some(Rc::new(em) as Rc<dyn EffectsManagerInterface>));
    ctx().set_ss(Some(Rc::new(Ss) as Rc<dyn sl::SndSysInterface>));
    let terrain = FakeTerrainInterface::new("terrain");
    terrain.ret("GetAltitude", 42.0f32);
    let nt = NetworkTool::blank();
    *nt.terrain.borrow_mut() = Some(terrain.clone() as Rc<dyn TerrainInterface>);
    nt.potential_intersections.borrow_mut().push(PotentialIntersection { x: 5, z: 6, network_type: 2 });
    let _ = take();
    World { budget, fx, terrain, nt, transforms }
}

fn rules() {
    let p = IntPiece { piece_id: 0, rotation: 1, flipped: 0, offset_x: 2.0, offset_y: 3.0 };
    set_rules(vec![
        rule(10, 0, 0, "skip", Some(p)),
        rule(20, 0x55, 0, "fails", Some(p)),
        rule(30, 0x66, 0, "fx_a", Some(p)),
    ]);
}

fn tool(insert_ok: bool, cost: u32) -> Rc<Tool> {
    let mut t = Tool::default();
    t.test.insert(20, 1);
    t.test.insert(30, 0);
    t.insert.insert((30, 5, 6), insert_ok);
    t.cost.set(cost);
    Rc::new(t)
}

fn run(w: &World, t: &Rc<Tool>) -> Vec<String> {
    let t2 = t.clone();
    w.nt.query_user_for_potential_intersections_with(&move || t2.clone() as Rc<dyn IntersectionTool>);
    let mut l = take();
    // Rule 20 may or may not be tested before 30 (depends on the standard library's order); rule 10
    // is never tested because its flag is 0.
    assert!(!l.iter().any(|s| s.starts_with("tool.Test(10")), "{l:?}");
    l.retain(|s| s != "tool.Test(20,5,6)");
    l
}

/// Confirmed: the effect placed at the piece's point, the dialog with an empty title and the
/// missing-string text, then the build, WithdrawFunds(cost), the sound and Stop(0).
#[test]
fn query_user_confirmed_places_and_pays() {
    rules();
    let w = world(1000, true);
    let seen: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let s2 = seen.clone();
    install_dialog_double(Some(Box::new(move |a, b| {
        s2.borrow_mut().push((a.as_str().into(), b.as_str().into()));
        true
    })));
    let t = tool(true, 100);
    let l = run(&w, &t);
    install_dialog_double(None);
    assert_eq!(
        l,
        vec![
            "tool.Init",
            "tool.Test(30,5,6)",
            "tool.Insert(5,6,30,false)",
            "tool.GetCostOfSolution",
            "em.CreateVisualEffect(fx_a)",
            "tool.Insert(5,6,30,true)",
            "ss.PostEvent(1,0xea5ec59f,0,0,0)",
            "tool.Shutdown",
        ]
    );
    assert_eq!(*seen.borrow(), vec![(String::new(), QUERY_STRING_MISSING.to_string())]);
    assert_eq!(w.budget.count("WithdrawFunds"), 1);
    let fl = crate::fakes::log_take();
    assert!(fl.contains("budget.WithdrawFunds(0x64)"), "{fl}");
    assert!(fl.contains("terrain.GetAltitude(5,6)"), "the cell coordinates go to GetAltitude: {fl}");
    assert_eq!(w.fx.count("Start"), 1);
    assert_eq!(w.fx.count("Stop"), 1);
    let tr = w.transforms.borrow();
    assert_eq!(tr.len(), 1);
    assert_eq!((tr[0].generation, tr[0].flags), (2, 5));
    assert_eq!(tr[0].trans_scale, [(5.0 + 0.5) * 16.0 + 2.0, 42.0, (6.0 + 0.5) * 16.0 + 3.0, 1.0]);
    let r = piece_rotation(1, false);
    assert_eq!(tr[0].rot.rows[0].x.to_bits(), r.rows[0].x.to_bits());
    assert_eq!(tr[0].rot.rows[2].z.to_bits(), r.rows[2].z.to_bits());
    let _ = &w.terrain;
}

/// Declined: no build, no withdrawal, no sound; the effect still stopped.
#[test]
fn query_user_declined_only_stops_the_effect() {
    rules();
    let w = world(1000, true);
    install_dialog_double(Some(Box::new(|_, _| false)));
    let l = run(&w, &tool(true, 100));
    install_dialog_double(None);
    assert_eq!(
        l,
        vec![
            "tool.Init",
            "tool.Test(30,5,6)",
            "tool.Insert(5,6,30,false)",
            "tool.GetCostOfSolution",
            "em.CreateVisualEffect(fx_a)",
            "tool.Shutdown"
        ]
    );
    assert_eq!(w.budget.count("WithdrawFunds"), 0);
    assert_eq!((w.fx.count("Start"), w.fx.count("Stop")), (1, 1));
    let _ = crate::fakes::log_take();
}

/// Funds below the cost (signed compare) and a failed placement both end the rule walk with
/// no effect and no dialog; an effect that is not created means no transform and no Stop.
#[test]
fn query_user_short_of_funds_or_failed_insert_or_no_effect() {
    rules();
    let w = world(99, true);
    install_dialog_double(Some(Box::new(|_, _| panic!("no dialog"))));
    let l = run(&w, &tool(true, 100));
    assert_eq!(
        l,
        vec!["tool.Init", "tool.Test(30,5,6)", "tool.Insert(5,6,30,false)", "tool.GetCostOfSolution", "tool.Shutdown"]
    );
    let l = run(&w, &tool(false, 100));
    assert_eq!(l, vec!["tool.Init", "tool.Test(30,5,6)", "tool.Insert(5,6,30,false)", "tool.Shutdown"]);
    assert_eq!(w.budget.count("WithdrawFunds"), 0);
    assert_eq!(w.fx.count("Start"), 0);

    let w = world(100, false);
    install_dialog_double(Some(Box::new(|_, _| false)));
    let l = run(&w, &tool(true, 100));
    install_dialog_double(None);
    assert!(l.contains(&"em.CreateVisualEffect(fx_a)".to_string()), "{l:?}");
    assert_eq!((w.fx.count("SetEffectTransform"), w.fx.count("Stop")), (0, 0));
    let _ = crate::fakes::log_take();
}

/// Two potential intersections: a tool each (Init/Shutdown twice), the world cache cleared.
#[test]
fn query_user_one_tool_per_potential_intersection() {
    set_rules(vec![rule(40, 0x1, 0, "", None)]);
    let w = world(0, false);
    w.nt.potential_intersections.borrow_mut().push(PotentialIntersection { x: -1, z: 9, network_type: 2 });
    let t = Rc::new(Tool::default());
    let t2 = t.clone();
    w.nt.query_user_for_potential_intersections_with(&move || t2.clone() as Rc<dyn IntersectionTool>);
    assert_eq!(
        take(),
        vec!["tool.Init", "tool.Test(40,5,6)", "tool.Shutdown", "tool.Init", "tool.Test(40,-1,9)", "tool.Shutdown"]
    );
    let _ = crate::fakes::log_take();
}

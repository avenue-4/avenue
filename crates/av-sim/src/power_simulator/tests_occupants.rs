//! Occupants entering and leaving the city, wire marking and the messages that drive them.
use super::tests_support::*;
use super::*;
use av_testkit::Msg;

/// Behaviour: a new pole serves the square around it and costs upkeep. Why: the expanded cell is wired, the pole joins the list and its cost joins the infrastructure total.
#[test]
fn inserted_pole_wires_its_neighborhood() {
    let r = Rig::new();
    let (o, _p) = pole(10, 10, 30, false);
    r.sim.do_occupant_inserted(Some(&o.dynamic()));
    assert!(r.wired(8, 8) && r.wired(12, 12));
    assert!(!r.wired(13, 10) && !r.wired(7, 10));
    assert_eq!(PowerSimulatorInterface::get_power_pole_count(&*r.sim), 1);
    assert_eq!(r.sim.infrastructure_cost(), 30);
    assert_eq!(r.sim.needs_restart(), 1);
}

/// Behaviour: a pole being dragged for placement changes nothing. Why: previews are skipped.
#[test]
fn preview_pole_and_line_are_ignored() {
    let r = Rig::new();
    r.sim.do_occupant_inserted(Some(&pole(10, 10, 30, true).0.dynamic()));
    r.sim.do_occupant_inserted(Some(&power_line(20, 20, true).dynamic()));
    assert!(!r.wired(10, 10) && !r.wired(20, 20));
    assert_eq!((r.sim.power_pole_count(), r.sim.needs_restart()), (0, 0));
}

/// Behaviour: occupants are ignored until the simulator is initialized. Why: both occupant handlers return at once.
#[test]
fn uninitialized_simulator_ignores_occupants() {
    let r = Rig::new();
    r.sim.set_initialized(false);
    r.sim.do_occupant_inserted(Some(&power_line(20, 20, false).dynamic()));
    assert!(!r.wired(20, 20));
}

/// Behaviour: a conducting network wires only its own cell, unless it carries the exclusion flag. Why: networks need flag 0x40000 without 0x80000000 and are not widened by the radius.
#[test]
fn network_conduction_flags() {
    let r = Rig::new();
    r.sim.do_occupant_inserted(Some(&network(5, 5, NETWORK_FLAG_CONDUCTS).dynamic()));
    r.sim.do_occupant_inserted(Some(&network(30, 30, NETWORK_FLAG_CONDUCTS | NETWORK_FLAG_EXCLUDED).dynamic()));
    r.sim.do_occupant_inserted(Some(&network(40, 40, 0).dynamic()));
    assert!(r.wired(5, 5) && !r.wired(6, 5));
    assert!(!r.wired(30, 30) && !r.wired(40, 40));
}

/// Behaviour: a consuming building adds its demand at its cell. Why: consumption goes into the map and the totals, and no new cycle is requested for a consumer.
#[test]
fn consumer_is_added_to_the_demand() {
    let r = Rig::new();
    r.sim.do_occupant_inserted(Some(&building(10, 12, 45, 0).dynamic()));
    assert_eq!(PowerSimulatorInterface::get_monthly_consumption_at(&*r.sim, 10, 12), 45);
    assert_eq!(r.sim.consumer_count(), 1);
    assert_eq!(PowerSimulatorInterface::get_monthly_requirement(&*r.sim), 45);
    assert!(r.wired(8, 10) && r.wired(12, 14));
    assert_eq!(r.sim.needs_restart(), 0);
}

/// Behaviour: a building placed on a powered cell lights up at once. Why: a consumer on a powered centre cell sets its lot as powered.
#[test]
fn consumer_on_powered_cell_gets_power() {
    let r = Rig::new();
    let lot = Rc::new(Lot::default());
    *r.lots.lot.borrow_mut() = Some(lot.clone());
    r.set_powered(10, 12);
    r.sim.do_occupant_inserted(Some(&building(10, 12, 45, 0).dynamic()));
    assert!(lot.has_power.get());
}

/// Behaviour: demolishing a consumer takes its demand away without going negative. Why: the map loses the amount and both totals stop at zero.
#[test]
fn removed_consumer_is_subtracted() {
    let r = Rig::new();
    let b = building(10, 12, 45, 0).dynamic();
    r.sim.do_occupant_inserted(Some(&b));
    r.sim.set_monthly_requirement(20);
    r.sim.do_occupant_removed(Some(&b));
    assert_eq!(r.sim.st.borrow().consumption_map[10][12], 0);
    assert_eq!((r.sim.consumer_count(), r.sim.monthly_requirement()), (0, 0));
    assert_eq!(r.sim.dirty_rect_valid(), 1);
}

/// Behaviour: a new plant joins the plant statistics and gets a budget line. Why: it is listed and counted by type, asks for a new cycle, and a missing line is created, shown, and counted.
#[test]
fn inserted_plant_is_listed_and_budgeted() {
    let r = Rig::new();
    r.budget.line_id.set(0);
    r.budget.cost.set(500);
    let p = plant(20, 20, 1000, 3);
    r.sim.do_occupant_inserted(Some(&p.dynamic()));
    assert_eq!(PowerSimulatorInterface::get_power_plant_count(&*r.sim), 1);
    assert_eq!(PowerSimulatorInterface::get_power_plant_count_by_type(&*r.sim, PowerSimulator_PowerSourceType(3)), 1);
    assert_eq!(*r.budget.changed_lines.borrow(), vec![0x77]);
    let line = r.dept.line(0x77).expect("a line for the building type");
    assert_eq!(*line.display.borrow(), vec![(2, true)]);
    assert_eq!(line.secondary.get(), 1);
    assert_eq!(r.dept.funded.get(), 1);
    assert_eq!(p.read_i64(PROP_BUDGET_ITEM_COST), Some(500));
    assert_eq!(r.sim.needs_restart(), 1);
}

/// Behaviour: demolishing a plant undoes its listing and budget entry. Why: the plant leaves the list, its counts drop and the object leaves the department.
#[test]
fn removed_plant_leaves_the_statistics() {
    let r = Rig::new();
    let p = plant(20, 20, 1000, 3).dynamic();
    r.sim.do_occupant_inserted(Some(&p));
    r.sim.do_occupant_removed(Some(&p));
    assert_eq!(r.sim.power_plant_count(), 0);
    assert_eq!(r.sim.st.borrow().plant_count_by_type[3], 0);
    assert!(r.sim.power_plants.borrow().is_empty());
    assert_eq!((r.dept.funded.get(), r.line.secondary.get()), (0, 0));
}

/// Behaviour: removing a pole frees its upkeep and schedules a wire rebuild. Why: it leaves the list, its cost is subtracted and its square becomes dirty.
#[test]
fn removed_pole_releases_cost() {
    let r = Rig::new();
    let (o, _p) = pole(10, 10, 30, false);
    let o = o.dynamic();
    r.sim.do_occupant_inserted(Some(&o));
    r.sim.do_occupant_removed(Some(&o));
    assert_eq!((r.sim.power_pole_count(), r.sim.infrastructure_cost()), (0, 0));
    assert_eq!(r.sim.rect_3b4(), GridRect { x1: 8, y1: 8, x2: 12, y2: 12 });
}

/// Behaviour: several removals rebuild one enclosing area. Why: the dirty rectangle is the union of all of them.
#[test]
fn dirty_areas_are_merged() {
    let r = Rig::new();
    r.sim.do_occupant_removed(Some(&network(30, 5, NETWORK_FLAG_CONDUCTS).dynamic()));
    r.sim.do_occupant_removed(Some(&power_line(10, 40, false).dynamic()));
    assert_eq!(r.sim.rect_3b4(), GridRect { x1: 8, y1: 5, x2: 30, y2: 42 });
    assert_eq!(r.sim.needs_restart(), 1);
}

/// Behaviour: zoned land conducts, unzoned land does not. Why: a changed cell is wired only when its zone type is non-zero, and is always marked dirty.
#[test]
fn zone_change_wires_zoned_cells_only() {
    let r = Rig::new();
    r.zones.zoned.borrow_mut().push((10, 10));
    assert!(r.sim.cell_changed(10, 10, 10, 10));
    assert!(r.sim.cell_changed(40, 40, 40, 40));
    assert!(r.wired(8, 8) && r.wired(12, 12));
    assert!(!r.wired(40, 40));
    assert_eq!(r.sim.dirty_rect_valid(), 1);
}

/// Behaviour: the idle step rebuilds wires in a dirty area from what is still there. Why: the area is cleared and re-marked from poles and zones, and the powered grid shows unlit wires as 1.
#[test]
fn dirty_area_is_rebuilt() {
    let r = Rig::new();
    r.sim.set_idle_state(4);
    r.wire_row(0, 30, 20);
    let (o, _p) = pole(10, 20, 0, false);
    r.om.seed(o.dynamic());
    r.sim.set_rect_3b4(GridRect { x1: 8, y1: 18, x2: 25, y2: 22 });
    r.sim.set_dirty_rect_valid(1);
    r.sim.do_idle(0);
    assert!(r.wired(10, 20));
    assert!(!r.wired(20, 20));
    assert_eq!((r.tile(10, 20), r.tile(20, 20)), (1, 0));
    assert_eq!(r.sim.dirty_rect_valid(), 0);
}

/// Behaviour: terraforming knocks down the poles in the edited area only. Why: poles inside the rectangle break their connections quietly and are removed.
#[test]
fn terrain_edit_removes_poles_inside() {
    let r = Rig::new();
    let (inside, p1) = pole(12, 12, 0, false);
    let (outside, p2) = pole(13, 12, 0, false);
    r.om.seed(inside.dynamic());
    r.om.seed(outside.dynamic());
    r.sim.do_terrain_heights_changed(&[9, 9], &[12, 12]);
    assert_eq!(*p1.broken.borrow(), vec![true]);
    assert!(p2.broken.borrow().is_empty());
    assert_eq!(r.om.removed.borrow().len(), 1);
}

/// Behaviour: the terrain message widens the area by one cell on its low side. Why: the packed corners give (x-1, z-1) to (x, z); flag values 4 and 5 are ignored.
#[test]
fn terrain_message_unpacks_the_rectangle() {
    let r = Rig::new();
    let (o, p) = pole(9, 9, 0, false);
    r.om.seed(o.dynamic());
    let span = (0xa_u64 << 16) | 0xc;
    let id = <msg::TerrainEditA as MessageId>::ID;
    r.sim.do_message(&Msg::new().data(1, span).data(2, span).data(3, 0).data(4, 4).message(id));
    assert!(p.broken.borrow().is_empty());
    r.sim.do_message(&Msg::new().data(1, span).data(2, span).data(3, 0).data(4, 0).message(id));
    assert_eq!(p.broken.borrow().len(), 1);
}

/// Behaviour: a changed power deal restarts the cycle. Why: only status 0 with a power deal type sets the state to resting with a restart pending.
#[test]
fn power_deal_change_restarts_the_cycle() {
    let r = Rig::new();
    let id = <msg::UtilityStatus as MessageId>::ID;
    for (status, kind, restarts) in [
        (1, DEAL_TYPE_POWER_IN, false),
        (0, 0x1234, false),
        (0, DEAL_TYPE_POWER_IN, true),
        (0, DEAL_TYPE_POWER_OUT, true),
    ] {
        r.sim.set_idle_state(2);
        r.sim.set_needs_restart(0);
        let deal = Deal::of(0, 0);
        deal.kind.set(kind.cast_signed());
        let deal: Rc<dyn NeighborDealInterface> = deal;
        framework::concrete_slot::publish_role(&deal);
        r.sim.do_message(&Msg::new().data(1, status).unknown(deal.clone()).message(id));
        assert_eq!(r.sim.needs_restart() == 1, restarts, "status {status} kind {kind}");
        assert_eq!(r.sim.idle_state(), if restarts { 4 } else { 2 });
    }
}

/// Behaviour: loading a city drops dead poles and fixes the upkeep total. Why: poles whose occupant is not in the city are erased, the cost is re-summed, and a change asks for a new cycle.
#[test]
fn city_post_init_prunes_poles() {
    let r = Rig::new();
    let (live, p1) = pole(1, 1, 30, false);
    let (dead, p2) = pole(2, 2, 50, false);
    live.flags.set(1);
    dead.flags.set(0);
    r.sim.power_poles.borrow_mut().push(Some(p1));
    r.sim.power_poles.borrow_mut().push(Some(p2));
    r.sim.set_power_pole_count(2);
    r.sim.set_infrastructure_cost(80);
    r.sim.do_message(&Msg::new().message(<msg::CityPostInit as MessageId>::ID));
    assert_eq!((r.sim.power_pole_count(), r.sim.infrastructure_cost()), (1, 30));
    assert_eq!(r.sim.needs_restart(), 1);
    assert!(!r.sim.recompute_infrastructure_costs(), "a second sum changes nothing");
}

/// Behaviour: a lot that becomes occupied on a powered spot gets electricity. Why: for state 1 the lot at the rectangle's centre is marked powered.
#[test]
fn occupied_lot_on_powered_center_gets_power() {
    let r = Rig::new();
    let lot = Rc::new(Lot::default());
    lot.state.set(1);
    lot.rect.set(GridRect { x1: 10, y1: 20, x2: 13, y2: 23 });
    *r.lots.lot.borrow_mut() = Some(lot.clone());
    let face: Rc<dyn LotInterface> = lot.clone();
    framework::concrete_slot::publish_role(&face);
    let m = Msg::new().unknown(face.clone()).message(<msg::LotStateChanged as MessageId>::ID);
    r.sim.do_message(&m);
    assert!(!lot.has_power.get());
    r.set_powered(11, 21);
    r.sim.do_message(&m);
    assert!(lot.has_power.get());
}

/// Behaviour: the monthly and activation messages drive the simulator. Why: the symmetric-connections message activates it and the monthly message runs the monthly update.
#[test]
fn activation_and_monthly_messages() {
    let r = Rig::new();
    r.sim.set_active(0);
    r.sim.do_message(&Msg::new().message(<msg::SymmetricConnectionsDone as MessageId>::ID));
    assert_eq!(r.sim.active(), 1);
    r.sim.do_message(&Msg::new().message(<msg::GraphsView as MessageId>::ID));
    assert_eq!((r.sim.month_index(), r.sim.needs_aging()), (1, 1));
}

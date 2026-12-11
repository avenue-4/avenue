//! The monthly water cycle run by the idle state machine: flooding the pipes from a source,
//! sharing the water, marking buildings and closing the month.
use super::tests_support::*;
use super::*;

/// Behaviour: a disabled simulator does nothing. Why: the original returns true before looking at
/// the state.
#[test]
fn disabled_simulator_stays_put() {
    let r = rig();
    r.s.set_enabled(0);
    r.s.set_dirty_flag(1);
    assert!(r.s.do_idle(5));
    assert_eq!(r.s.idle_state(), 9);
}

/// Behaviour: the simulator waits until something changed, then opens a new month. Why: state 9
/// only leaves when the dirty flag is set and falls into state 0.
#[test]
fn waiting_state_opens_a_cycle_when_dirty() {
    let r = rig();
    assert!(r.s.do_idle(5));
    assert_eq!(r.s.idle_state(), 9);
    r.s.set_dirty_flag(1);
    r.s.set_cycle_consumed(9);
    r.s.set_cycle_buildings(9);
    assert!(r.s.do_idle(5));
    assert_eq!((r.s.idle_state(), r.s.dirty_flag(), r.s.cycle_count()), (1, 0, 1));
    assert_eq!((r.s.cycle_consumed(), r.s.cycle_buildings()), (0, 0));
}

/// Behaviour: a new month resets the use of both water deals and frees the connections. Why: the
/// original clears amount used and the visited flag.
#[test]
fn new_cycle_resets_deals_and_connections() {
    let r = rig();
    let a = deal(DEAL_WATER_IMPORT, 100, 60);
    let b = deal(DEAL_WATER_EXPORT, 100, 70);
    r.neighbors.deals.borrow_mut().extend([a.clone(), b.clone()]);
    let c = conn(0, 0);
    c.visited.set(true);
    r.neighbors.conns.borrow_mut().push(c.clone());
    r.ordinances.0.set(0.75);
    r.s.set_idle_state(0);
    r.s.do_idle(5);
    assert_eq!((a.used.get(), b.used.get(), c.visited.get()), (0, 0, false));
    assert_eq!(r.s.ordinance_water_factor(), 0.75);
}

/// Behaviour: the pipe layer of the grid shows only pipe cells. Why: the original writes the map's
/// pipe bit shifted down to 8 and clears the producers' progress flags.
#[test]
fn pipes_are_copied_to_the_grid() {
    let r = rig();
    r.set_cell(0, 0, 0x10);
    r.set_cell(31, 31, 0x7f);
    r.set_cell(3, 3, 0x60);
    r.s.grid58().set_tract_value(3, 3, 3);
    let (_, wp) = r.producer(5, 5, 1);
    wp.borrow_mut().reached = 1;
    wp.borrow_mut().water_delivered = 1;
    r.s.set_idle_state(2);
    r.s.do_idle(5);
    assert_eq!((r.grid_value(0, 0), r.grid_value(31, 31), r.grid_value(3, 3)), (8, 8, 0));
    assert_eq!((wp.borrow().reached, wp.borrow().water_delivered), (0, 0));
    assert_eq!(r.s.idle_state(), 3);
}

fn flood_points(r: &Rig) -> Vec<(u16, u16)> {
    r.s.st.borrow().queue_98.iter().map(|p| (p.x, p.z)).collect()
}

/// Behaviour: water flows along connected pipes from a source. Why: the flood follows a side only
/// when the cell has that side's bit and the neighbour has a pipe.
#[test]
fn flood_follows_connected_pipes() {
    let r = rig();
    r.set_cell(5, 5, 0x30 | 4);
    r.set_cell(6, 5, 0x10 | 1 | 4);
    r.set_cell(7, 5, 0x10 | 1);
    r.set_cell(5, 6, 0x10);
    let (_, wp) = r.producer(5, 5, 100);
    wp.borrow_mut().production = 100;
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert_eq!(flood_points(&r), vec![(5, 5), (6, 5), (7, 5)]);
    assert_eq!(r.s.source_water(), 100);
    assert_eq!((r.s.idle_state(), r.s.ring_remaining(), r.s.ring_count()), (4, 3, 0));
}

/// Behaviour: sources on the same pipe network pool their water. Why: a source cell met by the
/// flood adds its production once and is marked reached.
#[test]
fn connected_sources_pool_water() {
    let r = rig();
    r.set_cell(5, 5, 0x30 | 4);
    r.set_cell(6, 5, 0x30 | 1);
    let (_, a) = r.producer(5, 5, 100);
    let (_, b) = r.producer(6, 5, 100);
    a.borrow_mut().production = 100;
    b.borrow_mut().production = 40;
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert_eq!(r.s.source_water(), 140);
    assert_eq!(b.borrow().reached, 1);
}

/// Behaviour: a pipe never leaks off the map edge. Why: the original checks the edge before every
/// side.
#[test]
fn flood_stops_at_map_edges() {
    let r = rig();
    r.set_cell(0, 0, 0x30 | 1 | 2);
    let (_, wp) = r.producer(0, 0, 10);
    wp.borrow_mut().production = 10;
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert_eq!(flood_points(&r), vec![(0, 0)]);
}

/// Behaviour: with no deals and no unvisited source the water stage ends. Why: the original resets
/// the iterator and moves to state 5.
#[test]
fn no_source_moves_to_marking() {
    let r = rig();
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert_eq!(r.s.idle_state(), 5);
}

/// Behaviour: imported water enters at the connection with what is left of the deal. Why: the
/// source amount is the deal amount minus the amount used, and the connection is marked visited.
#[test]
fn import_deal_is_a_source() {
    let r = rig();
    r.neighbors.deals.borrow_mut().push(deal(DEAL_WATER_IMPORT, 500, 100));
    let c = conn(0, 5);
    r.neighbors.conns.borrow_mut().push(c.clone());
    let other = conn(63, 5);
    other.active.set(true);
    *r.neighbors.other.borrow_mut() = Some(other);
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert!(c.visited.get());
    assert_eq!((r.s.source_water(), r.s.import_surplus()), (400, 400));
    assert_eq!(flood_points(&r), vec![(0, 5)]);
}

/// Behaviour: no water comes through a connection that is dry on the other side. Why: the far
/// connection must be active.
#[test]
fn dry_far_side_gives_no_import() {
    let r = rig();
    r.neighbors.deals.borrow_mut().push(deal(DEAL_WATER_IMPORT, 500, 0));
    r.neighbors.conns.borrow_mut().push(conn(0, 5));
    *r.neighbors.other.borrow_mut() = Some(conn(63, 5));
    r.s.set_idle_state(3);
    r.s.do_idle(5);
    assert_eq!(r.s.idle_state(), 5);
}

/// Prepares a distribution from one point with `source` water.
fn distribution(r: &Rig, x: u16, z: u16, source: u64) {
    r.s.st.borrow_mut().queue_98.push_back(QueuePoint { x, z });
    assert!(r.s.bitmap_claim(x, z));
    r.s.set_ring_remaining(1);
    r.s.set_ring_count(0);
    r.s.set_source_water(source);
    r.s.set_ordinance_water_factor(1.0);
    r.s.set_idle_state(4);
}

fn consumer(r: &Rig, x: i32, z: i32, use_: u32) {
    let o = building(x, z);
    set_u32(&o.holder, PROP_WATER_CONSUMPTION, use_);
    r.occupants.0.borrow_mut().push(o);
    r.set_cell(x, z, 0x40);
}

/// Behaviour: a pipe waters a square of three cells around it, extended by three straight steps.
/// Why: seven rings are walked and diagonals are only used in the first three.
#[test]
fn water_reaches_the_flood_radius() {
    let r = rig();
    distribution(&r, 16, 16, 1000);
    r.s.do_idle(5);
    for (dx, dz, wet) in
        [(0, 0, 1), (6, 0, 1), (7, 0, 0), (0, -6, 1), (3, 3, 1), (4, 4, 1), (5, 5, 0), (6, 3, 1), (6, 4, 0)]
    {
        assert_eq!(r.grid_value(16 + dx, 16 + dz) & 1, wet, "offset ({dx}, {dz})");
    }
    assert_eq!(r.s.idle_state(), 3);
}

/// Behaviour: without water nothing is watered. Why: the rings are only walked when there is
/// source or exported water.
#[test]
fn empty_source_waters_nothing() {
    let r = rig();
    distribution(&r, 16, 16, 0);
    r.s.do_idle(5);
    assert_eq!(r.grid_value(16, 16), 0);
    assert!(r.s.st.borrow().queue_98.is_empty());
}

/// Behaviour: buildings drink until the source runs dry. Why: consumption is capped at the source
/// amount and the walk stops at the first building that would exceed it.
#[test]
fn consumption_is_capped_by_supply() {
    let r = rig();
    consumer(&r, 16, 16, 30);
    consumer(&r, 15, 16, 30);
    distribution(&r, 16, 16, 50);
    r.s.do_idle(5);
    assert_eq!(r.s.cycle_consumed(), 50);
    assert_eq!(r.s.cycle_capacity(), 50);
    assert_eq!((r.grid_value(16, 16) & 1, r.grid_value(15, 16) & 1), (1, 0));
}

/// Behaviour: a conservation ordinance lowers consumption. Why: each building's use is multiplied
/// by the ordinance factor and truncated.
#[test]
fn ordinance_factor_scales_consumption() {
    let r = rig();
    consumer(&r, 16, 16, 31);
    distribution(&r, 16, 16, 100);
    r.s.set_ordinance_water_factor(0.5);
    r.s.do_idle(5);
    assert_eq!(r.s.cycle_consumed(), 15);
}

/// Behaviour: each source is credited with its share of the water that was used. Why: delivered =
/// production x used / supplied, stored on the building.
#[test]
fn sources_are_credited_with_delivered_water() {
    let r = rig();
    consumer(&r, 16, 16, 250);
    let (o, wp) = r.producer(16, 16, 1000);
    wp.borrow_mut().production = 1000;
    wp.borrow_mut().reached = 1;
    distribution(&r, 16, 16, 1000);
    r.s.do_idle(5);
    assert_eq!(get_u32(&o.holder, PROP_WATER_DELIVERED), Some(250));
    assert_eq!(wp.borrow().water_delivered, 1);
}

/// Behaviour: water is exported over a connected pipe first and counts as used. Why: the export
/// deal takes up to its remaining amount from the source before the buildings.
#[test]
fn export_deal_takes_water_from_connected_network() {
    let r = rig();
    let d = deal(DEAL_WATER_EXPORT, 200, 0);
    r.neighbors.deals.borrow_mut().push(d.clone());
    r.neighbors.conns.borrow_mut().push(conn(16, 16));
    distribution(&r, 16, 16, 1000);
    r.s.do_idle(5);
    assert_eq!((d.used.get(), r.s.cycle_exported()), (200, 200));
    assert_eq!(r.s.source_water(), 800);
    assert_eq!(r.s.water_used_by_flood(), 200);
}

/// Behaviour: an export deal not on this network is flagged and gets no water. Why: the original
/// sets deal flag 8.
#[test]
fn unconnected_export_deal_is_flagged() {
    let r = rig();
    let d = deal(DEAL_WATER_EXPORT, 200, 0);
    r.neighbors.deals.borrow_mut().push(d.clone());
    r.neighbors.conns.borrow_mut().push(conn(0, 0));
    distribution(&r, 16, 16, 1000);
    r.s.do_idle(5);
    assert_eq!((d.used.get(), d.flags.get(), r.s.cycle_exported()), (0, 8, 0));
}

/// Behaviour: imported water is billed only for what the city used, and is not city capacity. Why:
/// capacity excludes the import surplus and the used water is taken from the import deals.
#[test]
fn import_is_billed_for_used_water() {
    let r = rig();
    let d = deal(DEAL_WATER_IMPORT, 400, 0);
    r.neighbors.deals.borrow_mut().push(d.clone());
    r.neighbors.conns.borrow_mut().push(conn(16, 16));
    consumer(&r, 16, 16, 30);
    distribution(&r, 16, 16, 400);
    r.s.set_import_surplus(400);
    r.s.do_idle(5);
    assert_eq!((d.used.get(), r.s.cycle_imported(), r.s.cycle_capacity()), (30, 30, 0));
}

/// Behaviour: connection cells outside the map are pulled to the border. Why: the original clamps
/// both coordinates to the cell range.
#[test]
fn connection_cell_is_clamped() {
    let r = rig();
    let c: Rc<dyn NeighborConnectionInterface> = conn(-4, SIDE + 3);
    let (mut x, mut z) = (7, 7);
    r.s.get_connection_cell(Some(&c), &mut x, &mut z);
    assert_eq!((x, z), (0, SIDE - 1));
    r.s.get_connection_cell(None, &mut x, &mut z);
    assert_eq!((x, z), (0, SIDE - 1));
}

/// Behaviour: a connection shows water when its cell is watered. Why: state 5 copies grid bit 1 to
/// the connection's active flag and goes on to mark buildings.
#[test]
fn watered_connections_become_active() {
    let r = rig();
    let a = conn(0, 0);
    let b = conn(31, 31);
    b.active.set(true);
    r.neighbors.conns.borrow_mut().extend([a.clone(), b.clone()]);
    r.s.grid58().set_tract_value(0, 0, 1);
    r.s.idle_mark_pipes_and_connections();
    assert_eq!((a.active.get(), b.active.get(), r.s.idle_state()), (true, false, 6));
}

fn run_while(r: &Rig, state: i32) {
    for _ in 0..100_000 {
        if r.s.idle_state() != state {
            return;
        }
        r.s.do_idle(1000);
    }
    panic!("state {state} never finished");
}

/// Behaviour: buildings are counted as watered or dry and painted on the new water layer. Why: a
/// consumer gets bit 2 plus the wet bit, another water building 6, then the grids are swapped.
#[test]
fn buildings_are_marked_and_counted() {
    let r = rig();
    consumer(&r, 4, 4, 10);
    consumer(&r, 8, 8, 10);
    let source = building(12, 12);
    r.occupants.0.borrow_mut().push(source);
    r.set_cell(12, 12, 0x20);
    r.s.grid58().set_tract_value(4, 4, 1);
    r.s.set_idle_state(6);
    run_while(&r, 6);
    assert_eq!(r.s.idle_state(), 7);
    assert_eq!((r.s.cycle_buildings(), r.s.cycle_watered_buildings()), (2, 1));
    let s = &*r.s;
    assert!(PlumbingSimulatorInterface::are_watered_buildings_in_cell(s, 4, 4));
    assert!(!PlumbingSimulatorInterface::are_watered_buildings_in_cell(s, 8, 8));
    assert_eq!(PlumbingSimulatorInterface::get_supply_value(s, 12, 12), 6);
    assert!(PlumbingSimulatorInterface::is_cell_watered(s, 4, 4));
    assert!(!PlumbingSimulatorInterface::is_cell_watered(s, 8, 8));
    let b = dyn_occ(&building(4, 4));
    assert!(PlumbingSimulatorInterface::is_building_watered(s, Some(&b)));
}

/// Behaviour: only the area whose water changed is redrawn. Why: the original grows a rectangle of
/// the differing cells and redisplays it.
#[test]
fn changed_water_area_is_redrawn() {
    let r = rig();
    r.s.grid58().set_tract_value(3, 20, 1);
    r.s.grid58().set_tract_value(9, 5, 1);
    r.s.set_idle_state(7);
    run_while(&r, 7);
    assert_eq!(r.s.idle_state(), 8);
    let rects = r.terrain.redisplayed.borrow();
    let x1 = rects.iter().map(|r| r.0).min();
    let z1 = rects.iter().map(|r| r.1).min();
    let x2 = rects.iter().map(|r| r.2).max();
    let z2 = rects.iter().map(|r| r.3).max();
    assert_eq!((x1, z1, x2, z2), (Some(3), Some(5), Some(9), Some(20)));
}

/// Behaviour: nothing is redrawn when no water changed. Why: an empty rectangle is skipped.
#[test]
fn unchanged_water_is_not_redrawn() {
    let r = rig();
    r.s.set_idle_state(7);
    run_while(&r, 7);
    assert!(r.terrain.redisplayed.borrow().is_empty());
}

/// Behaviour: closing the month publishes the totals to the panels and graphs, tells the deals and
/// waits for the next change. Why: state 8 copies the cycle totals, records eight history series,
/// flags unfinished export deals with 32, posts the cycle-done message with 8 and goes to 9.
#[test]
fn end_of_cycle_publishes_totals() {
    let r = rig();
    let d = deal(DEAL_WATER_EXPORT, 100, 40);
    let full = deal(DEAL_WATER_EXPORT, 100, 100);
    r.neighbors.deals.borrow_mut().extend([d.clone(), full.clone()]);
    r.s.set_cycle_capacity(900);
    r.s.set_cycle_consumed(500);
    r.s.set_cycle_imported(20);
    r.s.set_cycle_exported(40);
    r.s.set_cycle_buildings(10);
    r.s.set_cycle_watered_buildings(7);
    r.s.set_idle_state(8);
    assert!(r.s.do_idle(5));
    let s = &*r.s;
    assert_eq!(PlumbingSimulatorInterface::get_water_production_capacity(s), 900);
    assert_eq!(PlumbingSimulatorInterface::get_water_consumed(s), 500);
    assert_eq!(PlumbingSimulatorInterface::get_water_imported(s), 20);
    assert_eq!(PlumbingSimulatorInterface::get_water_exported(s), 40);
    assert_eq!(PlumbingSimulatorInterface::get_num_watered_buildings(s), 7);
    assert_eq!(PlumbingSimulatorInterface::get_num_unwatered_buildings(s), 3);
    let values: Vec<i32> = r.history.0.borrow().iter().map(|e| e.1).collect();
    let keys: Vec<u32> = r.history.0.borrow().iter().map(|e| e.0).collect();
    assert_eq!(keys, HISTORY_IDS.to_vec());
    assert_eq!(values, vec![900, 500, 20, 40, 0, 0, 7, 3]);
    assert_eq!((d.flags.get(), full.flags.get()), (32, 0));
    assert_eq!(r.neighbors.marked_dirty.get(), 1);
    assert_eq!(r.s.idle_state(), 9);
    assert!(r.w.sent().iter().any(|m| m.id == MSG_WATER_UPDATED));
    assert!(r.w.sent().iter().any(|m| m.id == MSG_PLUMBING_CYCLE_DONE && m.data(1) == 8));
}

/// Behaviour: source upkeep follows the delivered water and old sources cost more in the budget.
/// Why: the total is delivered x unit cost; the building's cost times its age curve replaces the
/// budget item's cost when different.
#[test]
fn end_of_cycle_updates_upkeep() {
    let r = rig();
    let (o, _) = r.producer(4, 4, 100);
    set_f32(&o.holder, PROP_UPKEEP_PER_UNIT, 0.5);
    set_u32(&o.holder, PROP_WATER_DELIVERED, 301);
    set_i64(&o.holder, PROP_UPKEEP_COST, 200);
    set_f32(&o.holder, PROP_AGE, 10.0);
    set_curve(&o.holder, PROP_UPKEEP_CURVE, &[0.0, 1.0, 10.0, 1.5]);
    *r.budget.item.borrow_mut() = Some((LINE_ITEM_ID, 200, 1.0));
    r.s.set_idle_state(8);
    r.s.do_idle(5);
    assert_eq!(r.s.upkeep_total(), 150);
    assert_eq!(*r.budget.cost_changes.borrow(), vec![300]);
    assert_eq!(r.dept.lines.borrow()[&LINE_ITEM_ID].full.get(), 100);
}

/// Behaviour: sources only age on the month the funding message arrived. Why: state 8 ages them
/// when the flag is set and clears it.
#[test]
fn end_of_cycle_ages_sources_once() {
    let r = rig();
    let (o, _) = r.producer(4, 4, 100);
    set_f32(&o.holder, PROP_AGE_RATE, 3.0);
    set_f32(&o.holder, PROP_AGE, 1.0);
    r.s.set_age_producers_flag(1);
    r.s.set_idle_state(8);
    r.s.do_idle(5);
    r.s.set_idle_state(8);
    r.s.do_idle(5);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(4.0));
}

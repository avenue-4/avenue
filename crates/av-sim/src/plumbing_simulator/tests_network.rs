//! Pipes, buildings and messages: how the cell map, the counters and the budget follow the city,
//! and how pipe funding wears pipes out.
use super::tests_support::*;
use super::*;
use av_testkit::Msg;

/// Behaviour: a new pipe marks its cell with the pipe bit and a bit per connected side. Why: the
/// original maps sides 0, 1, 2, 3 to bits 1, 2, 4, 8 over the pipe bit 0x10.
#[test]
fn inserted_pipe_marks_cell_and_connections() {
    let r = rig();
    r.s.do_pipe_changed(&dyn_pipe(&pipe(4, 5, &[0, 2])), true);
    assert_eq!(r.cell(4, 5), 0x10 | 1 | 4);
    r.s.do_pipe_changed(&dyn_pipe(&pipe(6, 5, &[1, 3])), true);
    assert_eq!(r.cell(6, 5), 0x10 | 2 | 8);
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 2);
    assert_eq!(r.s.dirty_flag(), 1);
}

/// Behaviour: removing a pipe clears its bits but keeps the building bits of the cell. Why: the
/// original masks the cell with 0xe0.
#[test]
fn removed_pipe_keeps_building_bits() {
    let r = rig();
    let p = dyn_pipe(&pipe(4, 5, &[0, 1, 2, 3]));
    r.set_cell(4, 5, 0x60);
    r.s.do_pipe_changed(&p, true);
    r.s.do_pipe_changed(&p, false);
    assert_eq!(r.cell(4, 5), 0x60);
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 0);
}

/// Behaviour: the same pipe is only counted once, and removing an unknown pipe changes no count.
/// Why: the original searches its pipe list before adding or removing.
#[test]
fn pipe_list_has_no_duplicates() {
    let r = rig();
    let p = dyn_pipe(&pipe(4, 5, &[]));
    r.s.do_pipe_changed(&p, true);
    r.s.do_pipe_changed(&p, true);
    r.s.do_pipe_changed(&dyn_pipe(&pipe(8, 8, &[])), false);
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 1);
}

/// Behaviour: removing a damaged pipe lowers the distressed and burst counts. Why: the original
/// reads both flags of the pipe being removed.
#[test]
fn removing_a_damaged_pipe_lowers_damage_counts() {
    let r = rig();
    let p = pipe(4, 5, &[]);
    let d = dyn_pipe(&p);
    r.s.do_pipe_changed(&d, true);
    p.flags.set(PIPE_FLAG_DISTRESSED | PIPE_FLAG_BURST);
    r.s.set_num_distressed_pipes(1);
    r.s.set_num_burst_pipes(1);
    r.s.do_pipe_changed(&d, false);
    assert_eq!(PlumbingSimulatorInterface::get_num_distressed_pipes(&*r.s), 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_burst_pipes(&*r.s), 0);
}

/// Behaviour: pipe upkeep in the budget is pipes x cost per pipe, rounded to the nearest whole
/// simolean with ties to even. Why: the original rounds with the float mantissa trick.
#[test]
fn pipe_upkeep_goes_to_budget_line_two() {
    let r = rig();
    r.s.set_pipe_upkeep_cost(2.5);
    let line = r.dept.lines.borrow()[&LINE_ITEM_ID].clone();
    r.s.do_pipe_changed(&dyn_pipe(&pipe(1, 1, &[])), true);
    assert_eq!(line.full.get(), 2);
    r.s.do_pipe_changed(&dyn_pipe(&pipe(2, 1, &[])), true);
    assert_eq!(line.full.get(), 5);
    r.s.do_pipe_changed(&dyn_pipe(&pipe(3, 1, &[])), true);
    assert_eq!(line.full.get(), 8);
}

/// Behaviour: a pipe on the last cell of the map is handled. Why: the original indexes the cell
/// map with z times the width plus x.
#[test]
fn pipe_on_map_corner() {
    let r = rig();
    r.s.do_pipe_changed(&dyn_pipe(&pipe(SIDE - 1, SIDE - 1, &[])), true);
    assert_eq!(r.cell(SIDE - 1, SIDE - 1), 0x10);
    assert_eq!(r.cell(0, 0), 0);
}

/// Behaviour: a new building with water use marks its cell and adds to the demand; demolishing
/// it takes both back. Why: the original sets and clears bit 0x40 and the demand total.
#[test]
fn consumer_building_adds_and_removes_demand() {
    let r = rig();
    let o = building(7, 8);
    set_u32(&o.holder, PROP_WATER_CONSUMPTION, 45);
    let occ = dyn_occ(&o);
    r.s.do_occupant_inserted(&occ);
    assert_eq!(r.cell(7, 8), 0x40);
    assert_eq!(PlumbingSimulatorInterface::get_water_demand(&*r.s), 45);
    r.set_cell(7, 8, 0x40 | 0x10);
    r.s.do_occupant_removed(&occ);
    assert_eq!(r.cell(7, 8), 0x10);
    assert_eq!(PlumbingSimulatorInterface::get_water_demand(&*r.s), 0);
}

/// Behaviour: an ordinary consumer does not by itself schedule a recomputation. Why: only a
/// building with the producer property reaches the end of the original's handler.
#[test]
fn consumer_alone_does_not_set_the_dirty_flag() {
    let r = rig();
    let o = building(7, 8);
    set_u32(&o.holder, PROP_WATER_CONSUMPTION, 45);
    r.s.do_building_changed(&dyn_occ(&o), true);
    assert_eq!(r.s.dirty_flag(), 0);
}

/// Behaviour: a new water building is listed first, covers its lot with source bits, starts at
/// age 0 and takes the capacity from its property. Why: the original pushes it to the front of
/// the list and ORs 0x20 over the lot rectangle.
#[test]
fn new_water_building_becomes_a_producer() {
    let r = rig();
    r.producer(1, 1, 5);
    r.lots.0.borrow_mut().push(lot(10, 12, 11, 13));
    let o = building(10, 12);
    set_u32(&o.holder, PROP_WATER_PRODUCER, 2400);
    set_f32(&o.holder, PROP_AGE, 9.0);
    r.s.do_building_changed(&dyn_occ(&o), true);
    let first = r.s.producers.borrow()[0].borrow().clone();
    assert_eq!((first.x, first.z, first.capacity), (10, 12, 2400));
    for (x, z) in [(10, 12), (11, 12), (10, 13), (11, 13)] {
        assert_eq!(r.cell(x, z), 0x20, "({x}, {z})");
    }
    assert_eq!(r.cell(12, 12), 0);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(0.0));
    assert_eq!(r.s.dirty_flag(), 1);
}

/// Behaviour: a water building without a lot is not listed. Why: the original returns when no lot
/// is found.
#[test]
fn water_building_without_lot_is_ignored() {
    let r = rig();
    let o = building(10, 12);
    set_u32(&o.holder, PROP_WATER_PRODUCER, 100);
    r.s.do_building_changed(&dyn_occ(&o), true);
    assert_eq!(PlumbingSimulatorInterface::get_num_water_sources(&*r.s), 0);
}

/// Behaviour: demolishing a water building removes it and its source bits and forgets it as the
/// current source. Why: the original clears 0x20, resets the current producer and erases it.
#[test]
fn demolished_water_building_leaves_the_list() {
    let r = rig();
    r.lots.0.borrow_mut().push(lot(10, 12, 11, 13));
    let o = building(10, 12);
    set_u32(&o.holder, PROP_WATER_PRODUCER, 100);
    let occ = dyn_occ(&o);
    r.s.do_building_changed(&occ, true);
    r.set_cell(11, 13, 0x20 | 0x40);
    *r.s.current_producer.borrow_mut() = Some(r.s.producers.borrow()[0].clone());
    r.s.do_building_changed(&occ, false);
    assert_eq!(PlumbingSimulatorInterface::get_num_water_sources(&*r.s), 0);
    assert!(r.s.current_producer.borrow().is_none());
    assert_eq!(r.cell(10, 12), 0);
    assert_eq!(r.cell(11, 13), 0x40);
}

/// Behaviour: a building with a water budget item adds its cost and count to its line, and takes
/// them back when removed. Why: the original adds or subtracts the cost, moves the secondary count
/// by one and records the cost on the building.
#[test]
fn budget_line_follows_water_buildings() {
    let r = rig();
    *r.budget.item.borrow_mut() = Some((5, 300, 1.0));
    let o = building(3, 3);
    let occ = dyn_occ(&o);
    r.s.do_building_changed(&occ, true);
    let line = r.dept.lines.borrow()[&5].clone();
    assert_eq!((line.full.get(), line.secondary.get(), line.display.get()), (300, 1, 2));
    assert_eq!(get_i64(&o.holder, PROP_UPKEEP_COST), Some(300));
    r.s.do_building_changed(&occ, false);
    assert_eq!((line.full.get(), line.secondary.get()), (0, 0));
}

/// Behaviour: a budget item without a line is filed under the building type. Why: the original
/// assigns the building type as line number and tells the budget simulator.
#[test]
fn item_without_line_uses_the_building_type() {
    let r = rig();
    *r.budget.item.borrow_mut() = Some((0, 40, 1.0));
    r.s.do_building_changed(&dyn_occ(&building(3, 3)), true);
    assert_eq!(*r.budget.line_changes.borrow(), vec![7]);
    assert_eq!(r.dept.lines.borrow()[&7].full.get(), 40);
}

/// Behaviour: pipes flagged to be skipped never enter the network. Why: the original tests the
/// pipe flag 0x80000000 before handling it.
#[test]
fn skipped_pipes_are_ignored() {
    let r = rig();
    for (flags, count) in [(PIPE_SKIP_FLAG, 0), (0, 1)] {
        let p = pipe(4, 4, &[]);
        p.flags.set(flags);
        let o = Rc::new(Occ {
            ty: NETWORK_OCCUPANT_TYPE,
            x: 4,
            z: 4,
            holder: holder(),
            building_type: None,
            pipe: RefCell::new(Some(dyn_pipe(&p))),
        });
        r.s.do_occupant_inserted(&dyn_occ(&o));
        assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), count);
    }
}

/// Behaviour: occupant messages reach the simulator unless the building opts out. Why: the
/// original returns early for a holder with the skip property.
#[test]
fn occupant_message_honours_the_skip_property() {
    let r = rig();
    for (skip, demand) in [(true, 0), (false, 12)] {
        let o = building(7, 8);
        set_u32(&o.holder, PROP_WATER_CONSUMPTION, 12);
        if skip {
            set_u32(&o.holder, PROP_SKIP_OCCUPANT_MESSAGE, 1);
        }
        dyn_occ(&o);
        let m = Msg::new().unknown(o.clone() as Rc<dyn Object>).message(MSG_OCCUPANT_INSERTED);
        assert!(MessageTarget2Interface::do_message(&*r.s, &m));
        assert_eq!(PlumbingSimulatorInterface::get_water_demand(&*r.s), demand);
    }
}

/// Behaviour: a burst-pipe message strips the pipe from that cell and schedules a recomputation.
/// Why: the original keeps only the top three bits of the cell.
#[test]
fn burst_message_cuts_the_cell() {
    let r = rig();
    r.set_cell(3, 4, 0x7f);
    let m = Msg::new().data(1, 3).data(2, 4).message(MSG_CELL_CHANGED);
    assert!(MessageTarget2Interface::do_message(&*r.s, &m));
    assert_eq!(r.cell(3, 4), 0x60);
    assert_eq!(r.s.dirty_flag(), 1);
}

/// Behaviour: a changed water deal restarts the cycle wait; other deals do not. Why: only the two
/// water deal types reset the state to 9 and set the flag.
#[test]
fn water_deal_message_schedules_a_cycle() {
    for (ty, hit) in [(DEAL_WATER_IMPORT, true), (DEAL_WATER_EXPORT, true), (0x4773_ffe0, false)] {
        let r = rig();
        r.s.set_idle_state(3);
        let d = deal(ty, 1, 0);
        let face: Rc<dyn NeighborDealInterface> = d.clone();
        framework::concrete_slot::publish_role(&face);
        let m = Msg::new().unknown(d as Rc<dyn Object>).message(MSG_PLUMBING_CYCLE_DONE);
        assert!(MessageTarget2Interface::do_message(&*r.s, &m));
        assert_eq!(r.s.idle_state() == 9, hit, "{ty:#x}");
        assert_eq!(r.s.dirty_flag() == 1, hit, "{ty:#x}");
    }
}

/// Behaviour: the monthly funding message schedules aging and a recomputation. Why: the original
/// sets both flags and applies pipe funding.
#[test]
fn funding_message_sets_both_flags() {
    let r = rig();
    let m = Msg::new().message(MSG_PIPE_FUNDING);
    assert!(MessageTarget2Interface::do_message(&*r.s, &m));
    assert_eq!((r.s.dirty_flag(), r.s.age_producers_flag()), (1, 1));
}

fn pipes(r: &Rig, n: i32) -> Vec<Rc<Pipe>> {
    (0..n)
        .map(|i| {
            let p = pipe(i % SIDE, i / SIDE, &[]);
            r.s.do_pipe_changed(&dyn_pipe(&p), true);
            p
        })
        .collect()
}

fn distressed(v: &[Rc<Pipe>]) -> usize {
    v.iter().filter(|p| p.flags.get() & PIPE_FLAG_DISTRESSED != 0).count()
}

/// Behaviour: with no funding two pipes in a hundred become distressed each month. Why: the
/// danger fraction grows by 0.02 and the target is the pipe count times it.
#[test]
fn unfunded_pipes_become_distressed() {
    let r = rig();
    r.s.set_burst_factor(0.0);
    let v = pipes(&r, 100);
    r.s.apply_pipe_funding(&Percentage(0.0));
    assert_eq!(PlumbingSimulatorInterface::get_num_distressed_pipes(&*r.s), 2);
    assert_eq!(distressed(&v), 2);
    assert_eq!(PlumbingSimulatorInterface::get_num_burst_pipes(&*r.s), 0);
}

/// Behaviour: funding repairs distressed pipes once the danger is gone. Why: above the target the
/// original clears flags until the count matches.
#[test]
fn funded_pipes_are_repaired() {
    let r = rig();
    r.s.set_burst_factor(0.0);
    let v = pipes(&r, 10);
    for p in &v[..4] {
        p.flags.set(PIPE_FLAG_DISTRESSED);
    }
    r.s.set_num_distressed_pipes(4);
    r.s.apply_pipe_funding(&Percentage(1.0));
    assert_eq!(r.s.pipe_danger_fraction(), 0.0);
    assert_eq!(distressed(&v), 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_distressed_pipes(&*r.s), 0);
}

/// Behaviour: the danger fraction never exceeds 1 nor drops below 0. Why: the original clamps it.
#[test]
fn danger_fraction_is_clamped() {
    let r = rig();
    r.s.set_burst_factor(0.0);
    pipes(&r, 4);
    r.s.set_pipe_danger_fraction(0.995);
    r.s.apply_pipe_funding(&Percentage(0.0));
    assert_eq!(r.s.pipe_danger_fraction(), 1.0);
    assert_eq!(PlumbingSimulatorInterface::get_num_distressed_pipes(&*r.s), 4);
    r.s.set_pipe_danger_fraction(0.001);
    r.s.apply_pipe_funding(&Percentage(1.2));
    assert_eq!(r.s.pipe_danger_fraction(), 0.0);
}

/// Behaviour: a city without pipes keeps no danger. Why: with a zero pipe count the original
/// forces the fraction to 0.
#[test]
fn no_pipes_means_no_danger() {
    let r = rig();
    r.s.apply_pipe_funding(&Percentage(0.0));
    assert_eq!(r.s.pipe_danger_fraction(), 0.0);
}

/// Behaviour: only distressed pipes burst, each one starting a pipe-burst disaster at its cell.
/// Why: the original walks the shuffled list and asks the disaster layer for every burst.
#[test]
fn distressed_pipes_burst() {
    let r = rig();
    r.s.set_burst_factor(1000.0);
    let v = pipes(&r, 100);
    r.s.apply_pipe_funding(&Percentage(0.0));
    let burst: Vec<(i32, i32)> =
        v.iter().filter(|p| p.flags.get() & PIPE_FLAG_BURST != 0).map(|p| (p.x, p.z)).collect();
    assert_eq!(burst.len(), 2);
    assert_eq!(PlumbingSimulatorInterface::get_num_burst_pipes(&*r.s), 2);
    let mut started = r.bursts.0.borrow().clone();
    started.sort_unstable();
    let mut expected = burst;
    expected.sort_unstable();
    assert_eq!(started, expected);
}

/// Behaviour: shutting the simulator down leaves no pipe, damage or pollution counts. Why: the
/// original zeroes the pipe count together with the distressed count, the burst count and the
/// polluted sources.
#[test]
fn shutdown_resets_every_pipe_counter() {
    let r = rig();
    r.s.set_initialized(true);
    r.s.set_num_pipes(5);
    r.s.set_num_distressed_pipes(3);
    r.s.set_num_burst_pipes(2);
    r.s.set_num_polluted_water_sources(1);
    assert!(PlumbingSimulatorInterface::shutdown(&*r.s));
    assert_eq!(PlumbingSimulatorInterface::get_num_pipes(&*r.s), 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_distressed_pipes(&*r.s), 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_burst_pipes(&*r.s), 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_polluted_water_sources(&*r.s), 0);
}

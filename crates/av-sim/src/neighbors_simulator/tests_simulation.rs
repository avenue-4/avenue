//! The monthly deal pass, commodity statistics, deal proposals, messages, start and shutdown.

use super::tests_support::*;
use super::*;
use ::av_lib::response_curve::CurveControlPoint;
use av_testkit::Msg;

const GRACE: f32 = 30.0;
const EXTRA: f32 = 15.0;
const TERM_PROP: u32 = (-1_438_215_349_i32).cast_unsigned();

/// A city with a power connection to the west neighbour and the suspension tuning.
fn power_world() -> (World, Rc<RegionCity>) {
    let w = World::new();
    let west = w.west();
    w.link_west(&west, 4);
    w.tuning.set(PROP_DEAL_GRACE_DAYS, V::F(GRACE));
    w.tuning.set(PROP_DEAL_SUSPENSION_DAYS, V::F(EXTRA));
    (w, west)
}

/// A city whose power link to the west neighbour is missing.
fn unlinked_world() -> World {
    let w = World::new();
    w.west();
    w.tuning.set(PROP_DEAL_GRACE_DAYS, V::F(GRACE));
    w.tuning.set(PROP_DEAL_SUSPENSION_DAYS, V::F(EXTRA));
    w
}

fn departments(w: &World) {
    w.budget.department(DEPT_POWER);
    w.budget.department(DEPT_WATER);
    w.budget.department(DEPT_GARBAGE);
}

fn stats(w: &World) {
    let city: Rc<dyn CityInterface> = w.city.clone();
    w.sim.update_commodity_stats(Some(&city));
}

fn stat(m: &RefCell<std::collections::BTreeMap<i32, f64>>, k: i32) -> f64 {
    m.borrow()[&k]
}

/// Behaviour: a proposed deal with a working connection starts today, is reported as started and marks imports and exports dirty. Why: the first month activates accepted deals.
#[test]
fn a_proposed_deal_starts() {
    let (w, _west) = power_world();
    let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_PROPOSED);
    w.sim.simulate_deal_list();
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE);
    assert_eq!(d.current_date.get(), TODAY);
    assert_eq!(w.messages.statuses(), vec![1]);
    assert_eq!(w.sim.import_export_dirty(), 1);
}

/// Behaviour: a cancelled deal is reported (status 2), emptied and removed, while other deals stay. Why: the pass queues ended deals and erases them after the loop.
#[test]
fn cancelled_deals_are_removed() {
    let (w, _west) = power_world();
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_CANCELLED).amount.set(0);
    let keep = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    keep.expiration_date.set(TODAY + 100);
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_CANCELLED);
    w.sim.set_local_deals_dirty(0);
    w.sim.simulate_deal_list();
    assert_eq!(w.sim.deals.borrow().len(), 1);
    assert_eq!(w.messages.statuses(), vec![2, 2]);
    assert_eq!(w.sim.local_deals_dirty(), 1);
}

/// Behaviour: an empty deal list changes nothing. Why: a city without agreements has nothing to end.
#[test]
fn an_empty_deal_list_stays_clean() {
    let w = World::new();
    w.sim.set_local_deals_dirty(0);
    w.sim.simulate_deal_list();
    assert_eq!(w.sim.local_deals_dirty(), 0);
    assert!(w.messages.statuses().is_empty());
}

/// Behaviour: a deal that loses its connection first enters the grace stage dated today, without ending. Why: the player gets time to repair the line.
#[test]
fn a_broken_deal_gets_a_grace_period() {
    let w = unlinked_world();
    let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    w.sim.simulate_deal_list();
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE | 256);
    assert_eq!(d.suspension_date.get(), TODAY);
    assert_eq!(w.sim.deals.borrow().len(), 1);
}

/// Behaviour: the grace stage lasts the tuned number of days and then becomes the second stage. Why: the original compares today with suspension day plus grace.
#[test]
fn the_grace_stage_expires_into_the_second_stage() {
    for (age, flags) in [(29, DEAL_FLAG_ACTIVE | 256), (30, DEAL_FLAG_ACTIVE | 512)] {
        let w = unlinked_world();
        let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 256);
        d.suspension_date.set(TODAY - age);
        w.sim.simulate_deal_list();
        assert_eq!(d.get_flags(), flags, "{age} days");
    }
}

/// Behaviour: still broken in the second stage, the deal ends with the status naming the problem. Why: 3 is no connection, and the deal is removed.
#[test]
fn a_deal_still_broken_in_the_second_stage_ends() {
    let w = unlinked_world();
    let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 512);
    d.amount.set(9);
    w.sim.simulate_deal_list();
    assert!(w.sim.deals.borrow().is_empty());
    assert_eq!(w.messages.statuses(), vec![3]);
    assert_eq!(d.get_amount(), 9, "a suspended deal keeps its amount");
}

/// Behaviour: a repaired deal leaves the second stage once grace plus the extra days have passed. Why: the suspension ends only after the full waiting time.
#[test]
fn a_repaired_deal_recovers_after_both_waits() {
    for (age, flags) in [(44, DEAL_FLAG_ACTIVE | 512), (45, DEAL_FLAG_ACTIVE)] {
        let (w, _west) = power_world();
        let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 512);
        d.suspension_date.set(TODAY - age);
        w.sim.simulate_deal_list();
        assert_eq!(d.get_flags(), flags, "{age} days");
    }
}

/// Behaviour: a deal reaching its expiration day is flagged for renewal and reported (status 6); before that day nothing happens. Why: the renewal is decided the following month.
#[test]
fn an_expiring_deal_is_flagged_for_renewal() {
    for (expiry, flags, statuses) in [(TODAY + 1, DEAL_FLAG_ACTIVE, vec![]), (TODAY, DEAL_FLAG_ACTIVE | 64, vec![6])] {
        let (w, _west) = power_world();
        let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
        d.expiration_date.set(expiry);
        w.sim.simulate_deal_list();
        assert_eq!(d.get_flags(), flags);
        assert_eq!(w.messages.statuses(), statuses);
        assert_eq!(d.current_date.get(), TODAY);
    }
}

/// Behaviour: renewal restarts the same term from today when the payer can afford it (status 7). Why: for an import-type deal the partner pays.
#[test]
fn an_affordable_deal_renews_for_the_same_term() {
    let (w, west) = power_world();
    west.budget.set(100.0);
    let d = w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 64);
    d.start_date.set(4000);
    d.expiration_date.set(4900);
    w.sim.simulate_deal_list();
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE);
    assert_eq!((d.start_date.get(), d.expiration_date.get()), (TODAY, TODAY + 900));
    assert_eq!(w.messages.statuses(), vec![7]);
}

/// Behaviour: a renewal the payer cannot afford flags the deal as unaffordable, charging the export type to this city. Why: whoever pays must have the money.
#[test]
fn an_unaffordable_renewal_is_flagged() {
    let (w, west) = power_world();
    west.budget.set(1_000_000.0);
    w.here.budget.set(0.0);
    let d = w.add_west_deal(EXPORT_POWER, DEAL_FLAG_ACTIVE | 64);
    d.start_date.set(4000);
    d.expiration_date.set(4900);
    w.sim.simulate_deal_list();
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE | 16);
    assert_eq!(d.start_date.get(), 4000);
}

/// Behaviour: a paid deal costing more than the city's funds starts the suspension; with enough funds it goes on. Why: the state check runs before the monthly step.
#[test]
fn a_deal_dearer_than_the_funds_is_suspended() {
    for (funds, flags) in [(499.0, DEAL_FLAG_ACTIVE | 256), (500.0, DEAL_FLAG_ACTIVE)] {
        let (w, _west) = power_world();
        w.here.budget.set(funds);
        let d = w.add_west_deal(EXPORT_POWER, DEAL_FLAG_ACTIVE);
        d.cost.set(500);
        d.expiration_date.set(TODAY + 100);
        w.sim.simulate_deal_list();
        assert_eq!(d.get_flags(), flags, "funds {funds}");
    }
}

/// Behaviour: garbage taken in beyond what landfill space and handling allow suspends the import deal; within the limit it runs. Why: reserve space counts spread over the tuned months.
#[test]
fn garbage_beyond_capacity_suspends_the_deal() {
    for (surplus, flags) in [(1099.0, DEAL_FLAG_ACTIVE), (1101.0, DEAL_FLAG_ACTIVE | 256)] {
        let w = World::new();
        let west = w.west();
        w.link_west(&west, 3);
        w.tuning.set(PROP_DEAL_MONTHS, V::F(1.0));
        w.landfill.total.set(1500);
        w.landfill.used.set(300);
        w.here.exported.borrow_mut().insert(GARBAGE, surplus);
        let d = w.add_west_deal(IMPORT_GARBAGE, DEAL_FLAG_ACTIVE);
        d.expiration_date.set(TODAY + 100);
        w.sim.simulate_deal_list();
        assert_eq!(d.get_flags(), flags, "exported {surplus}");
    }
}

/// Behaviour: each suspended garbage deal lowers the remaining surplus, so only as many deals stop as needed. Why: the pass subtracts the deal's amount before checking the next.
#[test]
fn only_enough_garbage_deals_are_suspended() {
    let w = World::new();
    let west = w.west();
    w.link_west(&west, 3);
    w.tuning.set(PROP_DEAL_MONTHS, V::F(1.0));
    w.here.exported.borrow_mut().insert(GARBAGE, 1000.0);
    w.here.produced.borrow_mut().insert(GARBAGE, 500.0);
    let first = w.add_west_deal(IMPORT_GARBAGE, DEAL_FLAG_ACTIVE);
    first.amount.set(600);
    first.expiration_date.set(TODAY + 100);
    let second = w.add_west_deal(IMPORT_GARBAGE, DEAL_FLAG_ACTIVE);
    second.amount.set(600);
    second.expiration_date.set(TODAY + 100);
    w.sim.simulate_deal_list();
    assert_eq!(first.get_flags(), DEAL_FLAG_ACTIVE | 256);
    assert_eq!(second.get_flags(), DEAL_FLAG_ACTIVE);
}

/// Behaviour: the deal pass does nothing before the region is ready (simulator off), and a re-entered pass only asks to be run again (status 8). Why: the original guards both cases first.
#[test]
fn the_monthly_pass_is_guarded() {
    let w = World::new();
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_CANCELLED);
    w.sim.simulate_deals();
    assert!(w.messages.log.borrow().is_empty());
    w.sim.set_enabled(1);
    w.sim.set_in_simulate_deals(1);
    w.sim.simulate_deals();
    assert_eq!(w.messages.statuses(), vec![8]);
    assert_eq!(w.sim.deals.borrow().len(), 1);
}

/// Behaviour: the monthly pass ends deals, unless the window that disables deals is up, and clears its busy mark. Why: while the player edits deals nothing may expire.
#[test]
fn the_monthly_pass_respects_the_ui_lock() {
    for (locked, left) in [(true, 1), (false, 0)] {
        let (w, _west) = power_world();
        departments(&w);
        w.sim.set_enabled(1);
        w.sim.set_ui_disable_flag(locked);
        w.add_west_deal(IMPORT_POWER, DEAL_FLAG_CANCELLED);
        w.sim.simulate_deals();
        assert_eq!(w.sim.deals.borrow().len(), left, "locked {locked}");
        assert_eq!(w.sim.in_simulate_deals(), 0);
        assert_eq!(w.here.budget.get(), 0.0);
    }
}

/// Behaviour: the commodity update copies the city's funds and income into the region record. Why: neighbours judge affordability from those.
#[test]
fn the_statistics_copy_funds_and_income() {
    let w = World::new();
    departments(&w);
    w.budget.funds.set(12_345);
    w.budget.income.set(-67);
    stats(&w);
    assert_eq!((w.here.budget.get(), w.here.income.get()), (12_345.0, -67.0));
}

/// Behaviour: statistics are only taken from the city being played. Why: the original ignores any other city pointer, including none.
#[test]
fn statistics_ignore_other_cities() {
    let w = World::new();
    w.budget.funds.set(5);
    let other: Rc<dyn CityInterface> = Rc::new(City::default());
    w.sim.update_commodity_stats(Some(&other));
    w.sim.update_commodity_stats(None);
    assert_eq!(w.here.budget.get(), 0.0);
    assert!(w.history.records.borrow().is_empty());
}

/// Behaviour: power and water cost per unit is deal expenses plus department expenses over production plus imports plus one. Why: the price of a unit reflects what the city really spends.
#[test]
fn utility_cost_per_unit_includes_deals_and_department() {
    let w = World::new();
    departments(&w);
    w.power.production.set(89);
    w.power.requirement.set(60);
    w.plumbing.capacity.set(39);
    w.plumbing.demand.set(20);
    w.budget.department(DEPT_POWER).expenses.set(150);
    w.budget.department(DEPT_WATER).expenses.set(40);
    w.here.imported.borrow_mut().insert(POWER, 10.0);
    w.here.exported.borrow_mut().insert(POWER, 7.9);
    w.add_west_deal(EXPORT_POWER, DEAL_FLAG_ACTIVE).cost.set(50);
    w.add_west_deal(EXPORT_WATER, DEAL_FLAG_ACTIVE).cost.set(20);
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE).cost.set(10_000);
    stats(&w);
    assert_eq!(stat(&w.here.produced, POWER), 89.0);
    assert_eq!(stat(&w.here.demanded, POWER), 60.0);
    assert_eq!(stat(&w.here.cost_per_unit, POWER), 2.0);
    assert_eq!(stat(&w.here.produced, WATER), 39.0);
    assert_eq!(stat(&w.here.demanded, WATER), 20.0);
    assert_eq!(stat(&w.here.cost_per_unit, WATER), 1.5);
    let h = w.history.records.borrow();
    assert_eq!(h[&(-1_441_662_921_i32).cast_unsigned()], 10, "power imported");
    assert_eq!(h[&(-1_441_662_918_i32).cast_unsigned()], 7, "power exported, truncated");
}

/// Behaviour: without a water or garbage department the unit cost is the tiny default 0.00001. Why: an unbuilt department must not give a zero price.
#[test]
fn missing_departments_give_the_default_unit_cost() {
    let w = World::new();
    w.budget.department(DEPT_POWER);
    stats(&w);
    let tiny = f64::from(1e-5_f32);
    assert_eq!(stat(&w.here.cost_per_unit, WATER), tiny);
    assert_eq!(stat(&w.here.cost_per_unit, GARBAGE), tiny);
    assert_eq!(stat(&w.here.cost_per_unit, POWER), 0.0);
}

/// Behaviour: garbage handling is free landfill over the reserve months plus incinerators, waste-to-energy, recycling and abductions, and the demand is last month's garbage. Why: that is the capacity the city can offer a partner.
#[test]
fn garbage_capacity_adds_every_way_of_handling_it() {
    let w = World::new();
    departments(&w);
    w.tuning.set(PROP_DEAL_MONTHS, V::F(2.0));
    w.landfill.total.set(3000);
    w.landfill.used.set(600);
    w.pollution.incinerators.set(11);
    w.pollution.waste_to_energy.set(22);
    w.pollution.recycled.set(33);
    w.pollution.abducted.set(44);
    w.pollution.garbage.set(555);
    stats(&w);
    assert_eq!(stat(&w.here.produced, GARBAGE), 210.0, "2400 / 24 + 11 + 22 + 33 + 44");
    assert_eq!(stat(&w.here.demanded, GARBAGE), 555.0);
    let h = w.history.records.borrow();
    assert_eq!(h[&1_263_858_483], 210);
    assert_eq!(h[&(-346_754_258_i32).cast_unsigned()], 555);
}

/// Behaviour: the garbage unit cost is the response curve read at garbage deal costs, department and power line expenses over capacity plus one. Why: garbage prices follow the tuned curve instead of a plain ratio.
#[test]
fn the_garbage_unit_cost_comes_from_the_curve() {
    let w = World::new();
    departments(&w);
    assert!(
        w.sim
            .st
            .borrow_mut()
            .curve
            .set_data(&[CurveControlPoint { x: 0.0, y: 0.0 }, CurveControlPoint { x: 100.0, y: 1000.0 }])
    );
    w.tuning.set(PROP_DEAL_MONTHS, V::F(1.0));
    w.pollution.incinerators.set(99);
    w.budget.department(DEPT_GARBAGE).expenses.set(200);
    w.budget.department(DEPT_POWER).line.set(Some(70));
    w.add_west_deal(EXPORT_GARBAGE, DEAL_FLAG_ACTIVE).cost.set(30);
    stats(&w);
    // (30 + 200 + 70) / (99 + 1) = 3, and the curve multiplies by ten.
    assert!((stat(&w.here.cost_per_unit, GARBAGE) - 30.0).abs() < 1e-4);
}

/// Behaviour: the garbage unit cost reads its response curve from the tuning exemplar's property 0x4b61ffc9 each
/// month, replacing the deal curve loaded at init; a curve (0, 0) -> (100, 1000) at an input of 3 gives 30.
/// Why: `NeighborsSimulator::UpdateCommodityStats` calls `GetProperty(0x4b61ffc9)` on the tuning holder before
/// `SetResponseCurveData` and `GetOutputValue`; the original's own save of the big city stores a garbage unit cost of
/// 0.0088 that only that curve gives (the port, reading another id, kept the deal curve and stored 0.82).
#[test]
fn the_garbage_unit_cost_reads_the_tuned_garbage_curve() {
    let w = World::new();
    departments(&w);
    assert!(
        w.sim
            .st
            .borrow_mut()
            .curve
            .set_data(&[CurveControlPoint { x: 0.0, y: 0.0 }, CurveControlPoint { x: 100.0, y: 100.0 }])
    );
    w.tuning.set(PROP_GARBAGE_COST_CURVE, V::Fs(vec![0.0, 0.0, 100.0, 1000.0]));
    w.tuning.set(PROP_DEAL_MONTHS, V::F(1.0));
    w.pollution.incinerators.set(99);
    w.budget.department(DEPT_GARBAGE).expenses.set(200);
    w.budget.department(DEPT_POWER).line.set(Some(70));
    w.add_west_deal(EXPORT_GARBAGE, DEAL_FLAG_ACTIVE).cost.set(30);
    stats(&w);
    // (30 + 200 + 70) / (99 + 1) = 3 on the tuned curve.
    assert!((stat(&w.here.cost_per_unit, GARBAGE) - 30.0).abs() < 1e-4);
}

fn proposal_world(funds: i64) -> (World, Rc<RegionCity>) {
    let w = World::new();
    let west = w.west();
    w.link_west(&west, 4);
    departments(&w);
    w.sim.set_enabled(1);
    w.tuning.set(PROP_POWER_DEAL_UNIT, V::F(10.0));
    w.tuning.set(TERM_PROP, V::F(2.0));
    w.tuning.set(PROP_DEAL_MONTHS, V::F(2.0));
    w.budget.funds.set(funds);
    w.power.requirement.set(100);
    west.produced.borrow_mut().insert(POWER, 1000.0);
    west.cost_per_unit.borrow_mut().insert(POWER, 1.0);
    (w, west)
}

/// Behaviour: a short city with money is offered one power deal with the neighbour that has spare power, with zero amount and listed as new. Why: the other direction fails because the neighbour needs nothing.
#[test]
fn a_shortage_produces_one_offer() {
    let (w, _west) = proposal_world(1000);
    let mut out = Vec::new();
    assert!(w.sim.propose_deals(&mut out, true));
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].get_type().cast_unsigned(), out[0].get_amount()), (EXPORT_POWER, 0));
    assert_eq!(w.sim.deals.borrow().len(), 1);
    assert!(w.sim.propose_deals(&mut out, true));
    assert!(out.is_empty(), "a deal of that type with that city already exists");
}

/// Behaviour: no offer is made when the funds do not exceed the cost of the minimum batch (10 units at price 2). Why: the original requires the budget to be strictly greater.
#[test]
fn offers_need_funds_above_the_batch_cost() {
    for (funds, offers) in [(20, 0), (21, 1)] {
        let (w, _west) = proposal_world(funds);
        let mut out = Vec::new();
        w.sim.propose_deals(&mut out, false);
        assert_eq!(out.len(), offers, "funds {funds}");
        assert!(w.sim.deals.borrow().is_empty(), "not stored when not asked");
    }
}

/// Behaviour: proposals do nothing before the simulator is enabled. Why: the neighbours are not loaded yet.
#[test]
fn proposals_wait_for_the_simulator() {
    let (w, _west) = proposal_world(1000);
    w.sim.set_enabled(0);
    let mut out = Vec::new();
    assert!(w.sim.propose_deals(&mut out, true));
    assert!(out.is_empty());
    assert!(w.history.records.borrow().is_empty());
}

/// Behaviour: the region is refreshed only for the dirty kinds, and the matching mark is cleared. Why: updating neighbours is expensive.
#[test]
fn the_region_refresh_follows_the_dirty_marks() {
    for id in [<msg::Daily as MessageId>::ID, <msg::Idle as MessageId>::ID] {
        let w = World::new();
        let west = w.west();
        w.sim.set_local_deals_dirty(0);
        w.sim.set_import_export_dirty(0);
        w.sim.do_message(&Msg::new().message(id));
        assert_eq!(west.import_export_updates.get(), 0);
        assert!(west.local_deals_set.borrow().is_empty());
        w.sim.set_import_export_dirty(1);
        w.sim.do_message(&Msg::new().message(id));
        assert_eq!((west.import_export_updates.get(), w.here.import_export_updates.get()), (1, 1));
        assert!(west.local_deals_set.borrow().is_empty());
        w.sim.set_local_deals_dirty(1);
        w.sim.do_message(&Msg::new().message(id));
        assert_eq!(*w.here.local_deals_set.borrow(), vec![0]);
        assert_eq!((w.sim.local_deals_dirty(), w.sim.import_export_dirty()), (0, 0));
    }
}

/// Behaviour: a deal status message with status 0 or 8 marks imports and exports dirty, any other marks the deal list. Why: only list changes need the deals copied to neighbours.
#[test]
fn status_messages_mark_what_changed() {
    for (status, local, import_export) in [(0, 0, 1), (8, 0, 1), (1, 1, 0), (5, 1, 0)] {
        let w = World::new();
        w.sim.set_local_deals_dirty(0);
        w.sim.do_message(&Msg::new().data(1, status).message(MSG_NEIGHBOR_DEAL_STATUS));
        assert_eq!((w.sim.local_deals_dirty(), w.sim.import_export_dirty()), (local, import_export), "{status}");
    }
}

/// Behaviour: the symmetric-connections message switches the simulator on. Why: deals may only run once both sides of every crossing exist.
#[test]
fn the_connections_ready_message_enables_the_simulator() {
    let w = World::new();
    w.sim.do_message(&Msg::new().message(<msg::SymmetricConnectionsDone as MessageId>::ID));
    assert_eq!(w.sim.enabled(), 1);
}

/// Behaviour: starting to seed or the other reset message drops every deal and refreshes the region. Why: the agreements no longer describe the city.
#[test]
fn reset_messages_drop_all_deals() {
    for id in [<msg::SeedingOn as MessageId>::ID, <msg::AdvisorSystemB as MessageId>::ID] {
        let w = World::new();
        let west = w.west();
        w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
        w.sim.do_message(&Msg::new().message(id));
        assert!(w.sim.deals.borrow().is_empty());
        assert_eq!(*west.local_deals_set.borrow(), vec![0]);
        assert_eq!(west.import_export_updates.get(), 1);
    }
}

/// Behaviour: starting registers the monthly agents and seven notifications once, repairs the connections and takes the neighbours' deals, mirrored and moved to today's date. Why: deals are stored by the partner while this city is closed.
#[test]
fn starting_loads_and_redates_the_neighbours_deals() {
    let w = World::new();
    let west = w.west();
    let c = w.connect(1, (-1, 10), (0, 0));
    let theirs = NeighborDeal::new();
    theirs.type_.set(EXPORT_POWER.cast_signed());
    theirs.city_cell.set((3, 4));
    theirs.other_cell.set((4, 4));
    theirs.flags.set(DEAL_FLAG_ACTIVE);
    theirs.start_date.set(900);
    theirs.current_date.set(1000);
    theirs.expiration_date.set(2000);
    theirs.suspension_date.set(950);
    west.local_deals.borrow_mut().push(theirs.clone() as Rc<dyn NeighborDealInterface>);

    assert!(w.sim.init());
    assert!(w.sim.init(), "a second start does nothing");
    assert_eq!(*w.clock.agents.borrow(), vec![6, 4, 10]);
    assert_eq!(w.messages.subscribed.borrow().len(), 7);
    assert_eq!(c.region_cell.get(), (3, 4));
    assert_eq!(w.region.reloads.get(), 1);
    let deals = w.sim.deals.borrow().clone();
    assert_eq!(deals.len(), 1);
    let d = &deals[0];
    assert_eq!(d.get_type().cast_unsigned(), IMPORT_POWER);
    assert!(!d.check_flags_or(DEAL_FLAG_NO_REPORT));
    let (s, cur, e, sus) = (SharedDate::new(0), SharedDate::new(0), SharedDate::new(0), SharedDate::new(0));
    d.get_start_date(&s);
    d.get_current_date(&cur);
    d.get_expiration_date(&e);
    d.get_suspension_date(&sus);
    assert_eq!(
        (s.day_number(), cur.day_number(), e.day_number(), sus.day_number()),
        (TODAY - 100, TODAY, TODAY + 1000, TODAY - 50)
    );
    assert_eq!(theirs.current_date.get(), 1000, "the partner's own deal is untouched");
}

/// Behaviour: shutdown unsubscribes, removes the agents and empties the lists, once. Why: the next city must start clean.
#[test]
fn shutdown_releases_everything() {
    let w = World::new();
    assert!(w.sim.init());
    w.connect(1, (-1, 10), (3, 4));
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    assert!(w.sim.shutdown());
    assert!(w.sim.shutdown());
    assert_eq!(w.messages.unsubscribed.borrow().len(), 7);
    assert_eq!(w.clock.agents_removed.get(), 1);
    assert!(w.sim.connections.borrow().is_empty() && w.sim.deals.borrow().is_empty());
    assert!(w.sim.tuning_exemplar.borrow().is_none() && w.sim.city.borrow().is_none());
}

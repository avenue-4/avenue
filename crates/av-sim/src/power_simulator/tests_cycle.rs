//! The power cycle: spreading power along wires, supply and demand, neighbor deals and idle steps.
use super::tests_support::*;
use super::*;

/// Behaviour: a plant powers a consumer joined to it by wires. Why: supply is the production plus 10%, the powered consumer's demand is taken from it, and only the demanded part counts as consumed.
#[test]
fn plant_powers_a_wired_consumer() {
    let r = Rig::new();
    let p = r.plant_and_consumer(1000, 300);
    r.sim.update_power_grid(4, 4);
    assert!(r.supplied(10, 4));
    assert_eq!(r.sim.grid_production(), 1000);
    assert_eq!(r.sim.grid_demand(), 300);
    assert_eq!(r.sim.grid_consumption(), 300);
    assert_eq!(r.sim.powered_consumer_count(), 1);
    assert_eq!(p.read_i32(PROP_CURRENT_POWER_PRODUCED), Some(300), "the plant only produces what is used");
    assert_eq!(r.sim.power_plants.borrow()[0].state, 2);
    assert_eq!(r.sim.st.borrow().monthly_production_by_type[0][3], 300);
}

/// Behaviour: a consumer beyond a gap in the wires gets nothing. Why: power only spreads to cells that touch the wire bitmap.
#[test]
fn consumer_across_a_wire_gap_is_not_reached() {
    let r = Rig::new();
    r.plant_and_consumer(1000, 300);
    r.sim.st.borrow_mut().consumption_map[40][4] = 200;
    r.wire_row(30, 45, 4);
    r.sim.update_power_grid(4, 4);
    assert!(!r.supplied(40, 4));
    assert_eq!(r.sim.grid_demand(), 300);
}

/// Behaviour: a block that needs more than the supply stays dark and the plant runs flat out. Why: with a shortfall nothing is left over, so the whole supply (production plus 10%) counts as consumed.
#[test]
fn demand_above_supply_leaves_the_block_unpowered() {
    let r = Rig::new();
    let p = r.plant_and_consumer(1000, 2000);
    r.sim.update_power_grid(4, 4);
    assert!(!r.supplied(10, 4));
    assert_eq!(r.sim.powered_consumer_count(), 0);
    assert_eq!(r.sim.grid_demand(), 2000);
    assert_eq!(r.sim.grid_consumption(), 1100);
    assert_eq!(p.read_i32(PROP_CURRENT_POWER_PRODUCED), Some(1000));
}

/// Behaviour: demand exactly equal to the supply is still served. Why: a block is refused only when it needs more than what is left.
#[test]
fn demand_equal_to_supply_is_served() {
    let r = Rig::new();
    r.plant_and_consumer(1000, 1100);
    r.sim.update_power_grid(4, 4);
    assert!(r.supplied(10, 4));
    assert_eq!(r.sim.grid_consumption(), 1100);
}

/// Behaviour: a conservation factor below 1 stretches the supply. Why: the available amount is the supply divided by the ordinance factor, and the unused part is converted back by the same factor.
#[test]
fn conservation_factor_stretches_the_supply() {
    let r = Rig::new();
    r.sim.set_ordinance_factor(0.5);
    r.plant_and_consumer(1000, 2000);
    r.sim.update_power_grid(4, 4);
    assert!(r.supplied(10, 4));
    // Available 2200, 200 left over, 1100 - 100 consumed.
    assert_eq!(r.sim.grid_consumption(), 1000);
}

/// Behaviour: a city without plants powers nothing. Why: with no supply every block with demand is refused.
#[test]
fn no_plant_means_no_power() {
    let r = Rig::new();
    r.wire_row(3, 20, 4);
    r.sim.st.borrow_mut().consumption_map[10][4] = 50;
    r.sim.update_power_grid(4, 4);
    assert!(!r.supplied(10, 4));
    assert_eq!((r.sim.grid_production(), r.sim.grid_consumption()), (0, 0));
}

/// Behaviour: a plant starved of funding produces nothing. Why: efficiency follows the funding curve, which gives 0 at 0% funding.
#[test]
fn unfunded_plant_produces_nothing() {
    let r = Rig::new();
    r.budget.local_funding.set(0.0);
    r.plant_and_consumer(1000, 300);
    r.sim.update_power_grid(4, 4);
    assert_eq!(r.sim.grid_production(), 0);
    assert!(!r.supplied(10, 4));
}

/// Behaviour: a plant already counted in this cycle is not counted again. Why: only plants still waiting add their production to a grid.
#[test]
fn visited_plant_is_not_counted_twice() {
    let r = Rig::new();
    r.plant_and_consumer(1000, 300);
    r.sim.update_power_grid(4, 4);
    r.sim.update_power_grid(4, 4);
    assert_eq!(r.sim.grid_production(), 1000);
}

/// Behaviour: power bought from a neighbor supplies the city without a local plant. Why: the unused part of a connected incoming deal is supply, and only the part consumed is booked on the deal.
#[test]
fn incoming_deal_supplies_a_connected_grid() {
    let r = Rig::new();
    r.wire_row(0, 20, 4);
    r.sim.st.borrow_mut().consumption_map[10][4] = 300;
    let conn = Conn::at(0, 4);
    r.neighbors.conns.borrow_mut().push(conn.clone());
    let deal = Deal::of(500, 0);
    r.neighbors.deals_in.borrow_mut().push(deal.clone());
    r.sim.update_power_grid(0, 4);
    assert!(r.supplied(10, 4));
    assert_eq!(r.sim.grid_import(), 300);
    assert_eq!(deal.used.get(), 300);
    assert!(conn.visited.get(), "the connection that fed the grid is consumed");
}

/// Behaviour: an incoming deal does not feed a grid that does not touch the connection. Why: the connection cell must be in the current grid.
#[test]
fn incoming_deal_needs_a_connection_on_the_grid() {
    let r = Rig::new();
    r.wire_row(3, 20, 4);
    r.sim.st.borrow_mut().consumption_map[10][4] = 300;
    r.neighbors.conns.borrow_mut().push(Conn::at(40, 40));
    let deal = Deal::of(500, 0);
    r.neighbors.deals_in.borrow_mut().push(deal.clone());
    r.sim.update_power_grid(4, 4);
    assert!(!r.supplied(10, 4));
    assert_eq!(deal.used.get(), 0);
}

/// Behaviour: power sold to a neighbor is taken before local consumers. Why: outgoing deals are served first from the available amount, and what they take counts as consumed.
#[test]
fn outgoing_deal_is_served_before_consumers() {
    let r = Rig::new();
    r.plant_and_consumer(1000, 300);
    r.neighbors.conns.borrow_mut().push(Conn::at(20, 4));
    let deal = Deal::of(400, 0);
    r.neighbors.deals_out.borrow_mut().push(deal.clone());
    r.sim.update_power_grid(4, 4);
    assert_eq!(deal.used.get(), 400);
    assert_eq!(r.sim.grid_export(), 400);
    assert_eq!(r.sim.grid_consumption(), 700);
}

/// Behaviour: an outgoing deal with nothing to send is flagged. Why: a connected deal that receives nothing gets the unserved flag (0x20).
#[test]
fn outgoing_deal_without_supply_is_flagged() {
    let r = Rig::new();
    r.wire_row(3, 20, 4);
    r.neighbors.conns.borrow_mut().push(Conn::at(20, 4));
    let deal = Deal::of(400, 0);
    r.neighbors.deals_out.borrow_mut().push(deal.clone());
    r.sim.update_power_grid(4, 4);
    assert_eq!(deal.used.get(), 0);
    assert_eq!(*deal.flags.borrow(), vec![(DEAL_FLAG_UNSERVED, true)]);
}

/// Behaviour: connection cells outside the city are pulled to the border. Why: the connection cell is clamped to 0..n-1 on both axes.
#[test]
fn connection_cells_are_clamped_to_the_map() {
    let r = Rig::new();
    let (mut x, mut z) = (7, 7);
    let c: Rc<dyn NeighborConnectionInterface> = Conn::at(-1, 64);
    r.sim.get_connection_cell(Some(&c), &mut x, &mut z);
    assert_eq!((x, z), (0, 63));
    r.sim.get_connection_cell(None, &mut x, &mut z);
    assert_eq!((x, z), (0, 63), "no connection leaves the outputs alone");
}

/// Behaviour: a new cycle starts from zeroed counters. Why: the first idle step advances the month, drops that month's old line from the year total, and resets deals, connections, plants and running totals.
#[test]
fn idle_reset_starts_a_new_cycle() {
    let r = Rig::new();
    r.sim.set_idle_state(0);
    r.sim.set_month_index(2);
    r.sim.st.borrow_mut().monthly_production_by_type[3][1] = 20;
    r.sim.st.borrow_mut().annual_consumption_by_type[1] = 50;
    r.sim.set_grid_production(5);
    r.sim.set_grid_consumption(6);
    r.sim.set_grid_demand(7);
    let deal = Deal::of(10, 4);
    r.neighbors.deals_in.borrow_mut().push(deal.clone());
    let conn = Conn::at(0, 0);
    conn.visited.set(true);
    r.neighbors.conns.borrow_mut().push(conn.clone());
    r.add_plant(&plant(4, 4, 100, 1), 2);
    r.sim.do_idle(0);
    assert_eq!(r.sim.month_index(), 3);
    assert_eq!(r.sim.st.borrow().monthly_production_by_type[3][1], 0);
    assert_eq!(r.sim.st.borrow().annual_consumption_by_type[1], 30);
    assert_eq!((r.sim.grid_production(), r.sim.grid_consumption(), r.sim.grid_demand()), (0, 0, 0));
    assert_eq!(deal.used.get(), 0);
    assert!(!conn.visited.get());
    assert_eq!(r.sim.power_plants.borrow()[0].state, 0);
    assert_eq!(r.sim.idle_state(), 1);
}

/// Behaviour: the resting cycle only restarts when something changed. Why: state 4 waits for the restart flag and clears it.
#[test]
fn idle_rests_until_a_change() {
    let r = Rig::new();
    r.sim.set_idle_state(4);
    r.sim.do_idle(0);
    assert_eq!(r.sim.idle_state(), 4);
    r.sim.set_needs_restart(1);
    r.sim.do_idle(0);
    assert_eq!((r.sim.idle_state(), r.sim.needs_restart()), (0, 0));
}

/// Behaviour: nothing runs before the simulator is activated. Why: the idle step returns at once while inactive.
#[test]
fn inactive_simulator_ignores_idle() {
    let r = Rig::new();
    r.sim.set_active(0);
    r.sim.set_idle_state(4);
    r.sim.set_needs_restart(1);
    r.sim.do_idle(0);
    assert_eq!((r.sim.idle_state(), r.sim.needs_restart()), (4, 1));
}

/// Behaviour: the department's power expenses are pole upkeep plus what the plants generate. Why: line item 1 receives the infrastructure cost plus current production times the unit cost of each plant.
#[test]
fn idle_plant_step_charges_generation_and_poles() {
    let r = Rig::new();
    r.sim.set_idle_state(1);
    r.sim.set_infrastructure_cost(100);
    let p = plant(4, 4, 1000, 1);
    p.f32(PROP_PLANT_COST_PER_UNIT, 0.5);
    p.i32(PROP_CURRENT_POWER_PRODUCED, 300);
    r.add_plant(&p, 2);
    r.sim.do_idle(0);
    assert_eq!(r.line.full_expenses.get(), 250);
    assert_eq!(r.sim.idle_state(), 2);
}

/// Behaviour: an older plant costs more to maintain. Why: the maintenance curve at the plant's age scales the budget item's cost, and a changed cost is pushed to the budget.
#[test]
fn maintenance_curve_rescales_the_budget_item() {
    let r = Rig::new();
    r.sim.set_idle_state(1);
    r.budget.cost.set(1000);
    let p = plant(4, 4, 1000, 1);
    p.i64(PROP_BUDGET_ITEM_COST, 1000);
    p.floats(PROP_PLANT_MAINTENANCE_CURVE, &[0.0, 2.0, 1.0, 2.0]);
    r.add_plant(&p, 2);
    r.sim.do_idle(0);
    assert_eq!(*r.dept.full_funding.borrow(), vec![2000]);
    assert_eq!(*r.budget.changed_costs.borrow(), vec![2000]);
}

/// Behaviour: the end of a cycle publishes the month's figures to the graphs. Why: the history step records production, trade, consumption and demand scaled by the ordinance factor, balance, average cost and the share of unpowered consumers.
#[test]
fn idle_history_step_records_the_month() {
    let r = Rig::new();
    r.sim.set_idle_state(3);
    r.sim.set_ordinance_factor(0.5);
    r.sim.set_grid_production(1000);
    r.sim.set_grid_consumption(600);
    r.sim.set_grid_import(10);
    r.sim.set_grid_export(100);
    r.sim.set_grid_demand(800);
    r.sim.set_consumer_count(10);
    r.sim.set_powered_consumer_count(7);
    r.budget.funding.set(3000);
    r.sim.st.borrow_mut().monthly_production_by_type[0][1] = 11;
    r.sim.st.borrow_mut().monthly_production_by_type[0][9] = 99;
    let lit = Conn::at(5, 5);
    let dark = Conn::at(6, 6);
    dark.active.set(true);
    r.neighbors.conns.borrow_mut().extend([lit.clone(), dark.clone()]);
    r.set_powered(5, 5);
    r.sim.do_idle(0);
    assert!(lit.active.get() && !dark.active.get(), "connections are active where powered");
    let expected = [1000, 10, 100, 250, 400, 400];
    for (id, v) in HIST_IDS_A.iter().zip(expected) {
        assert_eq!(r.history.value(*id), Some(v), "history {id}");
    }
    assert_eq!(r.history.value(HIST_COST), Some(5));
    assert_eq!(r.history.value(HIST_UNPOWERED_PERCENT), Some(30));
    assert_eq!(r.history.value(HIST_BY_TYPE[0]), Some(11));
    assert_eq!(r.history.value(HIST_BY_TYPE[8]), Some(99));
    assert_eq!(r.sim.st.borrow().annual_consumption_by_type[9], 99);
    assert_eq!(r.sim.unpowered_consumer_count(), 3);
    assert_eq!(PowerSimulatorInterface::get_monthly_production(&*r.sim), 1000);
    assert_eq!(PowerSimulatorInterface::get_monthly_demand(&*r.sim), 800);
    assert_eq!(r.neighbors.dirty.get(), 1);
    assert_eq!(r.sim.idle_state(), 4);
    assert!(r.world.sent().iter().any(|m| m.id == MSG_POWER_CYCLE && m.data(1) == 8));
}

/// Behaviour: an empty city records no average cost and 0% unpowered. Why: both divisions are skipped when consumption and the consumer count are zero.
#[test]
fn idle_history_step_in_an_empty_city() {
    let r = Rig::new();
    r.sim.set_idle_state(3);
    r.sim.do_idle(0);
    assert_eq!(r.history.value(HIST_COST), None);
    assert_eq!(r.history.value(HIST_UNPOWERED_PERCENT), Some(0));
    assert_eq!(r.sim.unpowered_consumer_count(), 0);
}

/// Behaviour: a whole cycle lights the grid and tells the views. Why: the reset, plant, neighbor and history steps run in order, the powered grid holds 2 for a lit wire, and changed blocks are announced.
#[test]
fn full_idle_cycle_lights_the_grid() {
    let r = Rig::new();
    r.plant_and_consumer(1000, 300);
    r.sim.set_idle_state(4);
    r.sim.set_needs_restart(1);
    for _ in 0..5 {
        r.sim.do_idle(0);
    }
    assert_eq!(r.sim.idle_state(), 4);
    assert!(PowerSimulatorInterface::is_powered(&*r.sim, 10, 4));
    assert_eq!(r.tile(10, 4), 2);
    assert_eq!(r.tile(10, 5), 0);
    assert_eq!(PowerSimulatorInterface::get_monthly_consumption(&*r.sim), 300);
    let sent = r.world.sent();
    assert!(sent.iter().any(|m| m.id == MSG_POWERED_LOTS_CHANGED));
    assert!(sent.iter().any(|m| m.id == MSG_POWER_GRID_CHANGED));
}

/// Behaviour: an unchanged grid redraws nothing. Why: the old and new bitmaps are `XORed`, so equal bitmaps leave no changed block and the changed flag stays clear.
#[test]
fn unchanged_power_announces_nothing() {
    let r = Rig::new();
    r.wire_row(9, 12, 17);
    r.set_powered(9, 17);
    ::av_lib::su_bitmaps::bit1_pixel_set(r.sim.st.borrow_mut().bits_340.as_mut().unwrap(), SIDE, 9, 17);
    r.sim.update_powered_lots();
    assert_eq!(r.sim.powered_lots_changed(), 0);
    assert!(r.world.sent().iter().all(|m| m.id != MSG_POWERED_LOTS_CHANGED));
}

/// Behaviour: a cell that loses power drops back to an unlit wire. Why: the previous bitmap differs from the new one, so the cell is rewritten as wired and unpowered.
#[test]
fn lost_power_rewrites_the_cell() {
    let r = Rig::new();
    r.wire_row(9, 12, 17);
    ::av_lib::su_bitmaps::bit1_pixel_set(r.sim.st.borrow_mut().bits_340.as_mut().unwrap(), SIDE, 9, 17);
    r.sim.update_powered_lots();
    assert_eq!(r.tile(9, 17), 1);
    assert_eq!(r.sim.powered_lots_changed(), 1);
    let blocks: Vec<_> = r.world.sent().into_iter().filter(|m| m.id == MSG_POWERED_LOTS_CHANGED).collect();
    assert_eq!(blocks.len(), 1);
    assert_eq!((blocks[0].data(1), blocks[0].data(2), blocks[0].data(3), blocks[0].data(4)), (8, 16, 15, 23));
}

/// Behaviour: a mod's `RemoveLineItem` of the power department's own line item (empty, and no building type of
/// that id stands, so it looks like a phantom) is refused, and the next plant pass still charges the line.
/// Why: the plant pass reads line item 1 on every cycle and never creates it again; removing it made the pass panic
/// ("line item null") in the Big City Tutorial. A mod's command may be refused, but may never crash the city.
#[test]
fn a_mod_cannot_remove_the_line_item_the_plant_pass_charges() {
    use crate::department_budget::{DepartmentBudget, remove_line_item_for_mod};
    let r = Rig::new();
    // The department as the simulator's init makes it: line item 1, named after the power plants.
    let dept = DepartmentBudget::new();
    dept.init();
    let line = dept.create_line_item(LINE_ITEM_ID, false).expect("a line item");
    line.set_name(LINE_ITEM_NAME.0, LINE_ITEM_NAME.1);
    *r.sim.department.borrow_mut() = Some(dept.clone());
    let removal = remove_line_item_for_mod(&*dept, LINE_ITEM_ID);
    r.sim.set_idle_state(1);
    r.sim.set_infrastructure_cost(100);
    r.sim.do_idle(0);
    assert_eq!(removal, Err(avenue_mod_api::support::SIMULATOR_LINE));
    let charged = dept.get_line_item(LINE_ITEM_ID).expect("the line item stays").get_full_expenses();
    assert_eq!(charged, 100, "the pass charged the pole upkeep to the line");
    assert_eq!(r.sim.idle_state(), 2);
}

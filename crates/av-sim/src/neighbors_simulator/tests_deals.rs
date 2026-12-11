//! Neighbor deals: flags, amounts, cost and maximum amount, cloning, the save record, the monthly
//! totals and the deal lookups.

use super::tests_support::*;
use super::*;
use ::av_lib::response_curve::CurveControlPoint;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_NEIGHBOR_DEAL, 0, 1);
const PROP_PRICE_HIGH: u32 = 0xca46_9346;
const PROP_PRICE_LOW: u32 = 0x6a46_9342;

fn curve(w: &World, points: &[(f32, f32)]) {
    let p: Vec<CurveControlPoint> = points.iter().map(|&(x, y)| CurveControlPoint { x, y }).collect();
    assert!(w.sim.st.borrow_mut().curve.set_data(&p));
}

/// The two values have the same bits: no tolerance, so a single- or double-precision step done at the wrong width shows.
fn exact(got: f64, want: f64) {
    assert_eq!(got.to_bits(), want.to_bits(), "{got} != {want}");
}

/// Behaviour: a new deal is proposed and silent (flags 1 and 128) with no amounts. Why: the original constructor sets exactly those flags so nothing is reported before the deal is added.
#[test]
fn a_new_deal_is_proposed_and_silent() {
    let d = NeighborDeal::new();
    assert_eq!(d.get_flags(), 129);
    assert_eq!((d.get_amount(), d.get_cost(), d.get_type()), (0, 0, 0));
}

/// Behaviour: only a proposed deal without a blocking flag activates, which sets active and clears proposed and cancelled. Why: a deal that failed a check (8, 16, 32) must not start.
#[test]
fn activation_needs_a_clean_proposed_deal() {
    let _w = World::new();
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_PROPOSED | DEAL_FLAG_CANCELLED);
    assert!(d.activate());
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE);
    assert!(!d.activate(), "no longer proposed");
    for blocker in [8, 16, 32] {
        let d = west_deal(IMPORT_POWER, DEAL_FLAG_PROPOSED | blocker);
        assert!(!d.activate(), "flag {blocker}");
        assert_eq!(d.get_flags(), DEAL_FLAG_PROPOSED | blocker);
    }
}

/// Behaviour: while a deal is in its first suspension stage (256), the problem flags 8, 16 and 32 cannot be set. Why: the original masks them off so the grace period is not restarted.
#[test]
fn problem_flags_are_ignored_during_the_grace_stage() {
    let _w = World::new();
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 256);
    d.set_flags(8, true);
    d.set_flags(16 | 64, true);
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE | 256 | 64);
    d.set_flags(256, false);
    d.set_flags(8, true);
    assert_eq!(d.get_flags(), DEAL_FLAG_ACTIVE | 64 | 8);
}

/// Behaviour: a flag change reports the deal's status once; an unchanged or silent (128) deal reports nothing. Why: the advisors only hear about real changes.
#[test]
fn flag_changes_are_reported_once() {
    let w = World::new();
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    assert!(d.set_flags(64, true));
    assert!(d.set_flags(64, true));
    assert_eq!(w.messages.of(MSG_NEIGHBOR_DEAL_STATUS).len(), 1);
    let silent = west_deal(IMPORT_POWER, DEAL_FLAG_NO_REPORT);
    silent.set_flags(64, true);
    assert_eq!(w.messages.of(MSG_NEIGHBOR_DEAL_STATUS).len(), 1);
}

/// Behaviour: the flag checks distinguish "all bits" from "any bit". Why: income sums skip deals with any of several flags.
#[test]
fn flag_checks_all_or_any() {
    let d = west_deal(IMPORT_POWER, 2 | 64);
    assert!(d.check_flags_and(2 | 64) && !d.check_flags_and(2 | 4));
    assert!(d.check_flags_or(2 | 4) && !d.check_flags_or(4 | 8));
}

/// Behaviour: cancelling sets cancelled, clears active and zeroes the amount, leaving a minimum cost of 1. Why: the original writes a zero amount and never stores a zero cost.
#[test]
fn cancelling_zeroes_the_amount() {
    let w = World::new();
    w.west();
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    d.amount.set(500);
    d.cancel();
    assert_eq!(d.get_flags(), DEAL_FLAG_CANCELLED);
    assert_eq!((d.get_amount(), d.get_cost()), (0, 1));
}

/// Behaviour: the amount of a suspended deal (256 or 512) cannot be changed. Why: a deal in its grace period keeps its terms.
#[test]
fn a_suspended_deal_keeps_its_amount() {
    let _w = World::new();
    for stage in [256, 512] {
        let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | stage);
        d.amount.set(40);
        d.cost.set(77);
        d.set_amount(5);
        d.update_cost();
        assert_eq!((d.get_amount(), d.get_cost()), (40, 77), "stage {stage}");
    }
}

/// Behaviour: setting an amount recomputes the monthly cost as amount times the unit price, truncated. Why: with a flat price floor of twice the cost per unit, the cost follows the amount.
#[test]
fn setting_the_amount_recomputes_the_cost() {
    let w = World::new();
    w.west();
    w.here.cost_per_unit.borrow_mut().insert(POWER, 0.375);
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    d.set_amount(10);
    assert_eq!((d.get_amount(), d.get_cost()), (10, 7), "10 x (2 x 0.375) = 7.5, truncated");
    assert!(!w.messages.of(MSG_NEIGHBOR_DEAL_STATUS).is_empty());
}

/// Behaviour: an amount below 1e-8 costs nothing. Why: the original returns before pricing, so even a missing partner city is fine.
#[test]
fn a_zero_amount_costs_nothing() {
    let w = World::new();
    assert_eq!(w.sim.get_deal_cost(IMPORT_POWER.cast_signed(), 0.0, None), 0.0);
}

/// Behaviour: the price is interpolated between low and high bounds (cost per unit times 1 + the two tuning values) by the response curve, and clamped to them. Why: scarcity raises the price only within the tuned band.
#[test]
fn the_unit_price_stays_between_the_tuned_bounds() {
    for (output, price) in [(-1.0_f32, 3.0), (0.0, 3.0), (0.5, 5.5), (1.0, 8.0), (3.0, 8.0)] {
        let w = World::new();
        let west = w.west();
        w.tuning.set(PROP_PRICE_LOW, V::D(0.5));
        w.tuning.set(PROP_PRICE_HIGH, V::D(3.0));
        w.here.cost_per_unit.borrow_mut().insert(POWER, 2.0);
        curve(&w, &[(0.0, output)]);
        exact(w.sim.get_deal_cost(IMPORT_POWER.cast_signed(), 10.0, Some(&as_city(&west))), price * 10.0);
    }
}

/// Behaviour: the curve is read for the partner's shortage and the other side's spare share, and the two outputs are averaged. Why: both ends of the trade move the price.
/// The balances are computed in double precision, but the curve takes and returns single precision: with the identity curve
/// (-100, -100)-(100, 100), 0.9 comes back as 0.9000015258789062 (`(0.9f + 100) - 100` in single precision). With a partner
/// demand of 5 the partner side's -0.4 comes back as -0.40000152587890625 and the errors cancel (mean 0.25, cost 50); with 6 it
/// is -0.5, exact, so the mean is 0.20000076293945312 and the cost (8 - 4) * mean + 4, times 10, is 48.000030517578125.
#[test]
fn the_price_averages_the_two_balances() {
    for (partner_demand, cost) in [(5.0, 50.0), (6.0, 48.000_030_517_578_125)] {
        let w = World::new();
        let west = w.west();
        curve(&w, &[(-100.0, -100.0), (100.0, 100.0)]);
        w.tuning.set(PROP_PRICE_LOW, V::D(1.0));
        w.tuning.set(PROP_PRICE_HIGH, V::D(3.0));
        w.here.cost_per_unit.borrow_mut().insert(POWER, 2.0);
        w.here.produced.borrow_mut().insert(POWER, 100.0);
        west.demanded.borrow_mut().insert(POWER, partner_demand);
        // Partner: (1 - (demand - 0)) / 10. Ours: (100 - 10 - 0) / 100 = 0.9. Bounds 2 x 2 = 4 and 2 x 4 = 8.
        exact(w.sim.get_deal_cost(IMPORT_POWER.cast_signed(), 10.0, Some(&as_city(&west))), cost);
    }
}

/// Behaviour: for the export types the unit price comes from the partner's cost per unit. Why: the side that supplies sets the price.
#[test]
fn export_types_price_from_the_partner() {
    let w = World::new();
    let west = w.west();
    w.here.cost_per_unit.borrow_mut().insert(WATER, 100.0);
    west.cost_per_unit.borrow_mut().insert(WATER, 3.0);
    exact(w.sim.get_deal_cost(EXPORT_WATER.cast_signed(), 10.0, Some(&as_city(&west))), 60.0);
    exact(w.sim.get_deal_cost(IMPORT_WATER.cast_signed(), 10.0, Some(&as_city(&west))), 2000.0);
}

/// Behaviour: the largest import is the smaller of what the taker still lacks and what the giver can spare, never negative. Why: a deal cannot move more than either side has.
#[test]
fn the_maximum_amount_is_limited_by_both_sides() {
    for (here_produced, expected) in [(500.0, 70.0), (120.0, 20.0), (50.0, 0.0)] {
        let w = World::new();
        let west = w.west();
        west.demanded.borrow_mut().insert(POWER, 100.0);
        west.produced.borrow_mut().insert(POWER, 30.0);
        w.here.demanded.borrow_mut().insert(POWER, 100.0);
        w.here.produced.borrow_mut().insert(POWER, here_produced);
        exact(w.sim.get_deal_max_amount(IMPORT_POWER.cast_signed(), Some(&as_city(&west))), expected);
    }
}

/// Behaviour: an existing deal with the same partner and type counts on both sides of the maximum. Why: re-negotiating must not count the current amount against itself.
#[test]
fn the_current_deal_amount_counts_towards_the_maximum() {
    let w = World::new();
    let west = w.west();
    west.demanded.borrow_mut().insert(POWER, 100.0);
    west.produced.borrow_mut().insert(POWER, 30.0);
    w.here.produced.borrow_mut().insert(POWER, 500.0);
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE).amount.set(15);
    exact(w.sim.get_deal_max_amount(IMPORT_POWER.cast_signed(), Some(&as_city(&west))), 85.0);
}

/// Behaviour: each utility uses its own commodity and tuned unit: the unit sets a floor on need, scaled. Why: a nearly idle partner can still take one batch.
#[test]
fn the_unit_sets_a_minimum_need_per_commodity() {
    for (ty, commodity, unit) in [
        (IMPORT_POWER, POWER, PROP_POWER_DEAL_UNIT),
        (IMPORT_WATER, WATER, PROP_WATER_DEAL_UNIT),
        (IMPORT_GARBAGE, GARBAGE, PROP_GARBAGE_DEAL_UNIT),
    ] {
        let w = World::new();
        let west = w.west();
        w.tuning.set(PROP_DEAL_SCALE, V::F(2.0));
        w.tuning.set(unit, V::F(4.0));
        w.here.produced.borrow_mut().insert(commodity, 1000.0);
        west.demanded.borrow_mut().insert(commodity, 1.0);
        west.produced.borrow_mut().insert(commodity, 1.0);
        // Ratio 4 / 2 + 1 = 3; take = 2 x 3 - 1 = 5.
        exact(w.sim.get_deal_max_amount(ty.cast_signed(), Some(&as_city(&west))), 5.0);
    }
}

/// Behaviour: the minimum need ratio is computed in single precision: with scale 3 and unit 1 the ratio is 1.3333334f, so the maximum is 3.0000001192092896, not 3.
/// Why: the original computes `unit / scale + 1.0f` in single precision and widens it to double only for `max(ratio, need) * scale - (produced + imported - current)`: 1.3333333730697632 * 3 - 1.
#[test]
fn the_minimum_need_ratio_is_single_precision() {
    let w = World::new();
    let west = w.west();
    w.tuning.set(PROP_DEAL_SCALE, V::F(3.0));
    w.tuning.set(PROP_POWER_DEAL_UNIT, V::F(1.0));
    w.here.produced.borrow_mut().insert(POWER, 1000.0);
    west.demanded.borrow_mut().insert(POWER, 1.0);
    west.produced.borrow_mut().insert(POWER, 1.0);
    exact(w.sim.get_deal_max_amount(IMPORT_POWER.cast_signed(), Some(&as_city(&west))), 3.000_000_119_209_289_6);
}

/// Behaviour: without a partner city the maximum is zero. Why: nothing can be traded with nobody.
#[test]
fn no_partner_means_no_amount() {
    let w = World::new();
    assert_eq!(w.sim.get_deal_max_amount(IMPORT_POWER.cast_signed(), None), 0.0);
}

/// Behaviour: a clone made in the city that owns the deal keeps cells and type. Why: only the other city needs the mirrored view.
#[test]
fn cloning_from_the_owning_city_keeps_the_view() {
    let w = World::new();
    w.west();
    let d = west_deal(IMPORT_WATER, DEAL_FLAG_ACTIVE);
    d.amount.set(12);
    d.cost.set(34);
    let c = NeighborDealInterface::clone(&*d, false).unwrap();
    let (mut x, mut z) = (0, 0);
    c.get_region_cell_on_other_side_of_connection(&mut x, &mut z);
    assert_eq!((x, z, c.get_type().cast_unsigned()), (3, 4, IMPORT_WATER));
    assert_eq!((c.get_amount(), c.get_cost(), c.get_flags()), (12, 34, DEAL_FLAG_ACTIVE));
}

/// Behaviour: seen from the partner, the cells are swapped and each export type becomes the matching import type. Why: one city's sale is the other's purchase.
#[test]
fn cloning_from_the_partner_mirrors_cells_and_type() {
    for (from, to) in [
        (EXPORT_POWER, IMPORT_POWER),
        (IMPORT_POWER, EXPORT_POWER),
        (EXPORT_WATER, IMPORT_WATER),
        (IMPORT_WATER, EXPORT_WATER),
        (EXPORT_GARBAGE, IMPORT_GARBAGE),
        (IMPORT_GARBAGE, EXPORT_GARBAGE),
    ] {
        let w = World::new();
        w.west();
        let d = west_deal(from, DEAL_FLAG_ACTIVE);
        d.city_cell.set((3, 4));
        d.other_cell.set((4, 4));
        let c = NeighborDealInterface::clone(&*d, false).unwrap();
        let (mut cx, mut cz, mut ox, mut oz) = (0, 0, 0, 0);
        c.get_region_cell_on_city_side_of_connection(&mut cx, &mut cz);
        c.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
        assert_eq!(((cx, cz), (ox, oz)), ((4, 4), (3, 4)));
        assert_eq!(c.get_type().cast_unsigned(), to);
    }
}

/// Behaviour: a clone whose city on either side no longer exists is cancelled, and the silent flag follows the request. Why: a deleted neighbour ends its deals.
#[test]
fn cloning_a_deal_with_a_missing_city_cancels_it() {
    let _w = World::new();
    let d = west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE);
    let c = NeighborDealInterface::clone(&*d, true).unwrap();
    assert!(c.check_flags_and(DEAL_FLAG_CANCELLED | DEAL_FLAG_NO_REPORT | DEAL_FLAG_ACTIVE));
}

/// Behaviour: a deal saves version 5 with every field in the original order, suspension day last, and reloads them. Why: saved deals must stay readable by the original game.
#[test]
fn a_deal_saves_and_reloads() {
    let _w = World::new();
    let a = west_deal(EXPORT_GARBAGE, 2 | 64);
    a.amount.set(100);
    a.amount_used.set(55);
    a.cost.set(0x1_0000_0002);
    a.inc_amount.set(9);
    a.last_amount.set(8);
    a.inc_amount2.set(111);
    a.last_inc_amount.set(222);
    a.start_date.set(10);
    a.expiration_date.set(20);
    a.current_date.set(30);
    a.suspension_date.set(40);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &5u16.to_le_bytes());
    assert_eq!(&rec[2..6], &EXPORT_GARBAGE.to_le_bytes());
    assert_eq!(&rec[6..10], &3i32.to_le_bytes(), "other cell first");
    assert_eq!(&rec[14..18], &100i32.to_le_bytes());
    assert_eq!(&rec[18..22], &55i32.to_le_bytes());
    assert_eq!(&rec[22..30], &0x1_0000_0002i64.to_le_bytes());
    assert_eq!(&rec[30..34], &66i32.to_le_bytes());
    assert_eq!(&rec[34..38], &4i32.to_le_bytes(), "then the city cell");
    assert_eq!(&rec[54..58], &30u32.to_le_bytes(), "current, start, expiration days");
    assert_eq!(&rec[58..62], &10u32.to_le_bytes());
    assert_eq!(&rec[62..66], &20u32.to_le_bytes());
    assert_eq!(&rec[rec.len() - 4..], &40u32.to_le_bytes());

    let b = NeighborDeal::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!((b.type_.get(), b.other_cell.get(), b.city_cell.get()), (a.type_.get(), (3, 4), (4, 4)));
    assert_eq!((b.amount.get(), b.amount_used.get(), b.cost.get(), b.flags.get()), (100, 55, 0x1_0000_0002, 66));
    assert_eq!((b.inc_amount.get(), b.last_amount.get()), (9, 8));
    assert_eq!(
        (b.start_date.get(), b.expiration_date.get(), b.current_date.get(), b.suspension_date.get()),
        (10, 20, 30, 40)
    );
    assert_eq!((b.inc_amount2.get(), b.last_inc_amount.get()), (0, 0), "not saved");
}

/// Behaviour: a record older than version 5 has no suspension day and leaves the one in memory. Why: old saves stop before that field.
#[test]
fn an_old_deal_record_has_no_suspension_day() {
    let _w = World::new();
    let a = west_deal(IMPORT_POWER, 2);
    a.suspension_date.set(40);
    let seg = RamSegment::new();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let mut rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    rec[0] = 4;
    rec.truncate(rec.len() - 4);
    seg.set_record(KEY.0, KEY.1, KEY.2, rec);
    let b = NeighborDeal::new();
    b.suspension_date.set(77);
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(b.suspension_date.get(), 77);
    assert_eq!(b.flags.get(), 2);
}

/// Behaviour: copying a deal takes its terms, dates and cells. Why: the region keeps copies of each city's deals.
#[test]
fn copying_a_deal_takes_its_terms() {
    let a = west_deal(IMPORT_GARBAGE, 2 | 64);
    a.amount.set(5);
    a.amount_used.set(4);
    a.cost.set(3);
    a.inc_amount.set(2);
    a.last_amount.set(1);
    a.start_date.set(10);
    a.expiration_date.set(20);
    a.current_date.set(30);
    a.suspension_date.set(40);
    let b = NeighborDeal::new();
    b.copy(&*a);
    assert_eq!((b.amount.get(), b.amount_used.get(), b.cost.get()), (5, 4, 3));
    assert_eq!((b.inc_amount.get(), b.last_amount.get(), b.flags.get()), (2, 1, 66));
    assert_eq!((b.other_cell.get(), b.city_cell.get()), ((3, 4), (4, 4)));
    assert_eq!(
        (b.start_date.get(), b.expiration_date.get(), b.current_date.get(), b.suspension_date.get()),
        (10, 20, 30, 40)
    );
}

/// Behaviour: monthly neighbor income sums the active import types e1, e3, e5 and the expense sums e0, e2, e4. Why: the budget shows one line for each direction.
#[test]
fn income_and_expense_split_by_type() {
    let w = World::new();
    for (i, ty) in
        [EXPORT_POWER, IMPORT_POWER, EXPORT_WATER, IMPORT_WATER, EXPORT_GARBAGE, IMPORT_GARBAGE].into_iter().enumerate()
    {
        w.add_west_deal(ty, DEAL_FLAG_ACTIVE).cost.set(1 << i);
    }
    w.add_west_deal(0x4773_ffe6, DEAL_FLAG_ACTIVE).cost.set(1000);
    assert_eq!(w.sim.get_total_monthly_neighbor_deal_income(), 2 + 8 + 32);
    assert_eq!(w.sim.get_total_monthly_neighbor_deal_expense(), 1 + 4 + 16);
}

/// Behaviour: proposed, cancelled and troubled deals (flags 1, 4, 8, 16, 32) pay nothing; a suspended or expiring one still pays. Why: only running deals reach the budget.
#[test]
fn only_running_deals_reach_the_budget() {
    let w = World::new();
    for flag in [1, 4, 8, 16, 32] {
        w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | flag).cost.set(100);
    }
    assert_eq!(w.sim.get_total_monthly_neighbor_deal_income(), 0);
    w.add_west_deal(IMPORT_POWER, DEAL_FLAG_ACTIVE | 64 | 256).cost.set(7);
    assert_eq!(w.sim.get_total_monthly_neighbor_deal_income(), 7);
    assert_eq!(w.sim.get_total_monthly_neighbor_deal_expense(), 0);
}

/// Behaviour: deals are listed by type, optionally narrowed to one partner. Why: the deal window shows one utility per neighbour.
#[test]
fn deals_are_found_by_type_and_partner() {
    let w = World::new();
    let west = w.west();
    let east = w.add_city((5, 4), (1, 1), true);
    w.add_west_deal(IMPORT_POWER, 2);
    w.add_west_deal(IMPORT_WATER, 2);
    w.add_west_deal(IMPORT_POWER, 2).other_cell.set((5, 4));
    let mut out = Vec::new();
    w.sim.find_deals_all(&mut out);
    assert_eq!(out.len(), 3);
    w.sim.find_deals_of_type(deal_type(IMPORT_POWER), &mut out);
    assert_eq!(out.len(), 2);
    w.sim.find_deals_of_type_to_city(deal_type(IMPORT_POWER), Some(&as_city(&east)), &mut out);
    assert_eq!(out.len(), 1);
    w.sim.find_deals_of_type_to_city(deal_type(IMPORT_WATER), Some(&as_city(&west)), &mut out);
    assert_eq!(out.len(), 1);
    w.sim.find_deals_of_type(deal_type(EXPORT_POWER), &mut out);
    assert!(out.is_empty());
}

/// Behaviour: a power or water deal needs a connection whose supplying side is active: ours for the types e1 and e3, the partner's for e0 and e2. Why: a dead line carries nothing.
#[test]
fn utility_deals_need_an_active_supplying_side() {
    for (ty, connection, ours_counts) in
        [(IMPORT_POWER, 4, true), (EXPORT_POWER, 4, false), (IMPORT_WATER, 5, true), (EXPORT_WATER, 5, false)]
    {
        for (ours, theirs) in [(true, false), (false, true)] {
            let w = World::new();
            let west = w.west();
            w.link_west(&west, connection).set_is_active(ours);
            west.far.borrow()[0].active.set(theirs);
            let found = w.sim.find_connection_suitable_for_deal(deal_type(ty), Some(&as_city(&west))).is_some();
            assert_eq!(found, if ours_counts { ours } else { theirs }, "type {ty:#x} ours {ours} theirs {theirs}");
        }
    }
}

/// Behaviour: a utility deal skips unusable connections and takes the next good one. Why: the original pops candidates until one qualifies.
#[test]
fn a_utility_deal_takes_the_next_good_connection() {
    let w = World::new();
    let west = w.west();
    w.link_west(&west, 4).set_is_active(false);
    west.far_connection(4, (64, 20), true);
    w.connect(4, (-1, 20), (3, 4));
    let c = w.sim.find_connection_suitable_for_deal(deal_type(IMPORT_POWER), Some(&as_city(&west))).unwrap();
    let (mut x, mut z) = (0, 0);
    c.get_connection_cell(&mut x, &mut z);
    assert_eq!((x, z), (-1, 20));
}

/// Behaviour: garbage deals travel by road, then rail-like types in the order 3, 12, 8, 2, 10, even when inactive; other kinds do not count. Why: trucks need a transport crossing, not a utility line.
#[test]
fn garbage_deals_prefer_connection_types_in_order() {
    let w = World::new();
    let west = w.west();
    let city = as_city(&west);
    let find = |w: &World| {
        w.sim.find_connection_suitable_for_deal(deal_type(EXPORT_GARBAGE), Some(&city)).map(|c| c.get_type())
    };
    for ty in [1, 4, 5, 6, 7, 9, 11] {
        w.connect(ty, (-1, ty), (3, 4));
    }
    assert_eq!(find(&w), None);
    for ty in [10, 2, 8, 12, 3] {
        w.connect(ty, (-1, 20 + ty), (3, 4)).set_is_active(false);
        assert_eq!(find(&w), Some(ty), "the earlier type wins");
    }
    let found = w.sim.find_connection_suitable_for_deal(deal_type(IMPORT_GARBAGE), Some(&city));
    assert_eq!(found.map(|c| c.get_type()), Some(3));
    assert!(w.sim.find_connection_suitable_for_deal(deal_type(0x4773_ffe6), Some(&city)).is_none());
}

/// Behaviour: proposing a deal fills partner, own region cell, type and a zero amount; without a connection nothing is proposed. Why: the offer must point at the crossing it uses.
#[test]
fn proposing_a_deal_uses_the_connection() {
    let w = World::new();
    let west = w.west();
    let city = as_city(&west);
    let mut out = None;
    assert!(!w.sim.propose_deal(deal_type(IMPORT_POWER), Some(&city), &mut out));
    assert!(out.is_none());
    w.link_west(&west, 4);
    assert!(w.sim.propose_deal(deal_type(IMPORT_POWER), Some(&city), &mut out));
    let d = out.unwrap();
    let (mut cx, mut cz, mut ox, mut oz) = (0, 0, 0, 0);
    d.get_region_cell_on_city_side_of_connection(&mut cx, &mut cz);
    d.get_region_cell_on_other_side_of_connection(&mut ox, &mut oz);
    assert_eq!(((cx, cz), (ox, oz)), ((4, 4), (3, 4)));
    assert_eq!((d.get_type().cast_unsigned(), d.get_amount()), (IMPORT_POWER, 0));
}

/// Behaviour: a proposition runs a whole number of years of 365 days from today, and joins the deal list only when asked. Why: the term is drawn between the tuned limits and floored to years.
#[test]
fn a_proposition_runs_whole_years_from_today() {
    for add in [false, true] {
        let w = World::new();
        let west = w.west();
        w.link_west(&west, 4);
        w.tuning.set((-1_438_215_349_i32).cast_unsigned(), V::F(3.0));
        w.tuning.set(PROP_DEAL_MONTHS, V::F(3.0));
        let mut out = Vec::new();
        assert!(w.sim.create_deal_proposition(deal_type(IMPORT_POWER), 0, Some(&as_city(&west)), &mut out, add));
        assert_eq!(out.len(), 1);
        assert_eq!(w.sim.deals.borrow().len(), usize::from(add));
        let (s, c, e) = (SharedDate::new(0), SharedDate::new(0), SharedDate::new(0));
        out[0].get_start_date(&s);
        out[0].get_current_date(&c);
        out[0].get_expiration_date(&e);
        assert_eq!((s.day_number(), c.day_number(), e.day_number()), (TODAY, TODAY, TODAY + 3 * 365));
        assert_eq!(out[0].check_flags_or(DEAL_FLAG_NO_REPORT), !add);
    }
}

/// Behaviour: adding a deal makes it reportable, appends it and refreshes the region. Why: the partner city must see the new agreement at once.
#[test]
fn adding_a_deal_refreshes_the_region() {
    let w = World::new();
    let west = w.west();
    let d: Rc<dyn NeighborDealInterface> = west_deal(IMPORT_POWER, 129);
    assert!(w.sim.add_deal(Some(&d)));
    assert!(!d.check_flags_or(DEAL_FLAG_NO_REPORT));
    assert_eq!(w.sim.deals.borrow().len(), 1);
    for c in [&west, &w.here] {
        assert_eq!(*c.local_deals_set.borrow(), vec![1]);
        assert_eq!(c.import_export_updates.get(), 1);
    }
}

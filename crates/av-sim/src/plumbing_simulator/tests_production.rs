//! Water source output, nearest-water search, producer aging and the producer queries.
use super::tests_support::*;
use super::*;

/// Behaviour: with default tunables the flood reaches 7 rings, ground water is searched 2 cells
/// away, surface pumps 1 cell away, far water gives 20% and pollution above 100 stops a source.
/// Why: the original's constructor stores these values before any tuning file is read.
#[test]
fn constructor_sets_the_default_tunables() {
    let s = PlumbingSimulator::new();
    assert_eq!(s.max_flood_rings(), 7);
    assert_eq!(s.nearest_water_range(), 2);
    assert_eq!(s.source_water_range(), 1);
    assert_eq!(s.far_water_percent(), 20);
    assert_eq!(s.pollution_threshold(), 100);
    assert_eq!(s.burst_factor(), 0.3);
    assert_eq!(s.max_funding().0, 1.2);
    assert_eq!(s.idle_state(), 9);
}

/// Behaviour: without a tuning file the aging curves are flat 1 and the pipe danger curve goes
/// from -0.02 at no funding to 0.01 at 120%. Why: the original sets these points before looking
/// for the exemplar and returns 0 when it is missing.
#[test]
fn tunables_without_exemplar_keep_default_curves() {
    let r = rig();
    assert_eq!(r.s.read_simulator_tunable_values(), 0);
    assert_eq!(curve_output(&r.s.st.borrow().curve_1c0, 0.3), 1.0);
    assert_eq!(curve_output(&r.s.st.borrow().curve_1e0, 7.0), 1.0);
    assert_eq!(curve_output(&r.s.st.borrow().curve_268, 0.0), -0.02);
    assert_eq!(curve_output(&r.s.st.borrow().curve_268, 120.0), 0.01);
}

/// Behaviour: the nearest water distance counts square rings around the source. Why: the original
/// walks a spiral and answers the ring of the first wet cell.
#[test]
fn nearest_water_answers_the_ring_number() {
    for (wx, wz, ring) in [(10, 10, 0), (11, 10, 1), (9, 9, 1), (12, 9, 2), (8, 10, 2)] {
        let r = nearest_water_in(10, 10, 3, SIDE, SIDE, |x, z| (x, z) == (wx, wz));
        assert_eq!(r, ring, "water at ({wx}, {wz})");
    }
}

/// Behaviour: water outside the search range is not seen. Why: the spiral is limited to the
/// square of the range and answers -1 when it leaves it.
#[test]
fn nearest_water_outside_range_is_not_found() {
    assert_eq!(nearest_water_in(10, 10, 2, SIDE, SIDE, |x, z| (x, z) == (13, 10)), -1);
    assert_eq!(nearest_water_in(10, 10, 2, SIDE, SIDE, |_, _| false), -1);
}

/// Behaviour: a search at a map corner never asks for a cell outside the map. Why: the original
/// clamps the square to the map before walking it.
#[test]
fn nearest_water_stays_inside_the_map() {
    for (x, z) in [(0, 0), (SIDE - 1, SIDE - 1), (0, SIDE - 1)] {
        let r = nearest_water_in(x, z, 2, SIDE, SIDE, |cx, cz| {
            assert!(cx < SIDE.cast_unsigned() && cz < SIDE.cast_unsigned(), "({cx}, {cz})");
            false
        });
        assert_eq!(r, -1);
    }
}

/// Behaviour: a source type of 2 needs no water search. Why: the original answers 0 for that type
/// without reading the terrain.
#[test]
fn nearest_water_type_two_answers_zero() {
    let r = rig();
    assert_eq!(r.s.nearest_water(5, 5, 2, 2), 0);
}

/// Behaviour: a water tower next to water pumps its full capacity at full funding. Why: with no
/// source type the original searches water and a ring below 2 keeps the capacity.
#[test]
fn producer_next_to_water_pumps_full_capacity() {
    let r = rig();
    let (_, wp) = r.producer(10, 10, 1000);
    r.water(11, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 1000);
    assert_eq!(wp.borrow().efficiency, 1.0);
}

/// Behaviour: water two cells away gives a fifth of the capacity. Why: a ring of 2 or more
/// multiplies by the far-water percentage (20).
#[test]
fn producer_with_far_water_pumps_twenty_percent() {
    let r = rig();
    let (_, wp) = r.producer(10, 10, 1000);
    r.water(12, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 200);
}

/// Behaviour: with no water within two cells nothing is pumped. Why: a failed search gives 0.
#[test]
fn producer_without_water_pumps_nothing() {
    let r = rig();
    let (_, wp) = r.producer(10, 10, 1000);
    r.water(13, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 0);
}

/// Behaviour: a surface pump (type 1) needs water within one cell and never gets a partial rate.
/// Why: the original searches with the source range and keeps the capacity or gives 0.
#[test]
fn surface_pump_needs_adjacent_water() {
    let r = rig();
    let (o, wp) = r.producer(10, 10, 800);
    set_u8(&o.holder, PROP_WATER_SOURCE_TYPE, 1);
    r.water(12, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 0);
    r.water(11, 11);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 800);
}

/// Behaviour: other source types pump their capacity anywhere. Why: any type other than 0 and 1
/// takes the capacity without a water search.
#[test]
fn other_source_types_ignore_water() {
    let r = rig();
    let (o, wp) = r.producer(10, 10, 700);
    set_u8(&o.holder, PROP_WATER_SOURCE_TYPE, 3);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 700);
}

/// Behaviour: half funding halves a source's output. Why: the funding curve at funding x 100,
/// times 0.01, is the efficiency that multiplies the capacity.
#[test]
fn funding_scales_production() {
    let r = rig();
    r.dept.funding.set(0.5);
    let (_, wp) = r.producer(10, 10, 1000);
    r.water(10, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 500);
}

/// Behaviour: zero funding stops all output. Why: the efficiency from the funding curve is 0.
#[test]
fn zero_funding_pumps_nothing() {
    let r = rig();
    r.dept.funding.set(0.0);
    let (_, wp) = r.producer(10, 10, 1000);
    r.water(10, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 0);
}

/// Behaviour: fractional output is dropped. Why: production is the truncated product.
#[test]
fn production_is_truncated() {
    let r = rig();
    r.dept.funding.set(0.5);
    let (_, wp) = r.producer(10, 10, 3);
    r.water(10, 10);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 1);
}

/// Behaviour: water pollution above 100 shuts a source down and counts it; exactly 100 does not.
/// Why: the original compares strictly greater than the threshold.
#[test]
fn polluted_water_stops_a_source_above_the_threshold() {
    let r = rig();
    let (_, a) = r.producer(5, 5, 1000);
    let (_, b) = r.producer(20, 20, 1000);
    r.water(5, 5);
    r.water(20, 20);
    r.pollution.0.borrow_mut().insert((5, 5), 101);
    r.pollution.0.borrow_mut().insert((20, 20), 100);
    r.s.update_water_production();
    assert_eq!((a.borrow().production, a.borrow().polluted), (0, 1));
    assert_eq!((b.borrow().production, b.borrow().polluted), (1000, 0));
    assert_eq!(PlumbingSimulatorInterface::get_num_polluted_water_sources(&*r.s), 1);
}

/// Behaviour: a source with no capacity is never reported as polluted. Why: the pollution test
/// only runs for a positive capacity.
#[test]
fn source_without_capacity_is_not_counted_polluted() {
    let r = rig();
    let (_, wp) = r.producer(5, 5, 0);
    r.water(5, 5);
    r.pollution.0.borrow_mut().insert((5, 5), 250);
    r.s.update_water_production();
    assert_eq!(wp.borrow().polluted, 0);
    assert_eq!(PlumbingSimulatorInterface::get_num_polluted_water_sources(&*r.s), 0);
}

/// Behaviour: the average pollution at the sources is an integer mean. Why: the original sums the
/// values and divides unsigned by the number of producers.
#[test]
fn average_pollution_is_the_integer_mean() {
    let r = rig();
    r.producer(5, 5, 10);
    r.producer(20, 20, 10);
    r.pollution.0.borrow_mut().insert((5, 5), 10);
    r.pollution.0.borrow_mut().insert((20, 20), 15);
    r.s.update_water_production();
    assert_eq!(r.s.average_pollution(), 12);
}

/// Behaviour: a city with no sources has no pollution figures left over. Why: the original clears
/// both counters before looking at the list.
#[test]
fn empty_city_clears_pollution_figures() {
    let r = rig();
    r.s.set_average_pollution(55);
    r.s.set_num_polluted_water_sources(3);
    r.s.update_water_production();
    assert_eq!(r.s.average_pollution(), 0);
    assert_eq!(r.s.num_polluted_water_sources(), 0);
}

/// Behaviour: a pump on a lot that needs power and has none pumps nothing, and works again once
/// powered. Why: the original skips the whole computation for an unpowered lot.
#[test]
fn unpowered_source_pumps_nothing() {
    let r = rig();
    let (_, wp) = r.producer(10, 10, 600);
    r.water(10, 10);
    let l = lot(10, 10, 10, 10);
    l.needs_power.set(true);
    r.lots.0.borrow_mut().push(l.clone());
    r.s.update_water_production();
    assert_eq!((wp.borrow().production, wp.borrow().efficiency), (0, 0.0));
    l.has_power.set(true);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 600);
}

/// Behaviour: an old source pumps less. Why: its own age curve at its age multiplies the
/// efficiency.
#[test]
fn age_curve_reduces_output() {
    let r = rig();
    let (o, wp) = r.producer(10, 10, 1000);
    r.water(10, 10);
    set_curve(&o.holder, PROP_PRODUCTION_CURVE, &[0.0, 1.0, 100.0, 0.5]);
    set_f32(&o.holder, PROP_AGE, 100.0);
    r.s.update_water_production();
    assert_eq!(wp.borrow().production, 500);
    assert_eq!(wp.borrow().efficiency, 0.5);
}

fn aged(r: &Rig, delivered: u32, production: u32) -> (Rc<Occ>, WaterProducer) {
    let (o, wp) = r.producer(10, 10, 1000);
    set_u32(&o.holder, PROP_AGE_CAPACITY, delivered);
    set_f32(&o.holder, PROP_AGE_RATE, 2.0);
    set_f32(&o.holder, PROP_AGE, 10.0);
    wp.borrow_mut().production = production;
    let w = wp.borrow().clone();
    (o, w)
}

/// Behaviour: each cycle a source gets older by its aging rate times the load and funding
/// factors. Why: new age = load curve x funding curve x rate + old age, stored on the building.
#[test]
fn aging_adds_the_rate_to_the_age() {
    let r = rig();
    let (o, wp) = aged(&r, 500, 1000);
    r.s.age_water_producer(&wp);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(12.0));
}

/// Behaviour: the aging load is the delivered water over the production. Why: the original divides
/// the two and looks the ratio up in the load curve.
#[test]
fn aging_load_is_delivered_over_production() {
    let r = rig();
    r.s.st.borrow_mut().curve_1e0.set_response_curve_data(&[pt(0.0, 0.0), pt(1.0, 4.0)]);
    let (o, wp) = aged(&r, 500, 1000);
    r.s.age_water_producer(&wp);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(14.0));
}

/// Behaviour: a source that produced nothing has zero load. Why: the ratio is only taken when both
/// numbers are positive.
#[test]
fn aging_without_production_uses_zero_load() {
    let r = rig();
    r.s.st.borrow_mut().curve_1e0.set_response_curve_data(&[pt(0.0, 0.5), pt(1.0, 4.0)]);
    let (o, wp) = aged(&r, 500, 0);
    r.s.age_water_producer(&wp);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(11.0));
}

/// Behaviour: the funding curve of aging is read at the funding fraction. Why: unlike the
/// production curve, the original passes the percentage without multiplying by 100.
#[test]
fn aging_funding_curve_takes_the_fraction() {
    let r = rig();
    r.dept.funding.set(0.5);
    r.s.st.borrow_mut().curve_1c0.set_response_curve_data(&[pt(0.0, 0.0), pt(1.0, 2.0)]);
    let (o, wp) = aged(&r, 500, 1000);
    r.s.age_water_producer(&wp);
    assert_eq!(get_f32(&o.holder, PROP_AGE), Some(12.0));
}

/// Behaviour: reaching the warning age marks the lot with condition 2 and the failure age with
/// condition 4; younger sources are left alone. Why: the original tests failure first, then the
/// warning level, with "greater or equal".
#[test]
fn aging_sets_lot_condition_at_the_thresholds() {
    for (warn, fail, expected) in [(13.0, 20.0, None), (12.0, 20.0, Some(2)), (11.0, 12.0, Some(4))] {
        let r = rig();
        let l = lot(10, 10, 10, 10);
        r.lots.0.borrow_mut().push(l.clone());
        let (o, wp) = aged(&r, 500, 1000);
        set_f32(&o.holder, PROP_AGE_WARN, warn);
        set_f32(&o.holder, PROP_AGE_FAIL, fail);
        r.s.age_water_producer(&wp);
        assert_eq!(l.condition.get(), expected, "warn {warn} fail {fail}");
    }
}

/// Behaviour: the query tool reads output, capacity, efficiency, pollution and delivered water of
/// a source; an unknown building gives false. Why: the original walks the producer list for the
/// occupant and fills each requested value.
#[test]
fn producer_info_reports_the_matching_source() {
    let r = rig();
    let (o, wp) = r.producer(10, 10, 900);
    set_u32(&o.holder, PROP_AGE_CAPACITY, 321);
    {
        let mut w = wp.borrow_mut();
        w.production = 450;
        w.efficiency = 0.5;
        w.polluted = 1;
    }
    let (mut p, mut c, mut e, mut poll, mut d) = (0u32, 0u32, Percentage(0.0), false, 0u32);
    let occ = dyn_occ(&o);
    assert!(PlumbingSimulatorInterface::get_water_producer_info(
        &*r.s,
        Some(&occ),
        Some(&mut p),
        Some(&mut c),
        Some(&mut e),
        Some(&mut poll),
        Some(&mut d),
    ));
    assert_eq!((p, c, e.0, poll, d), (450, 900, 0.5, true, 321));
    assert_eq!(PlumbingSimulatorInterface::get_water_production(&*r.s, Some(&occ)), 450);
    let other = dyn_occ(&building(1, 1));
    assert!(!PlumbingSimulatorInterface::get_water_producer_info(&*r.s, Some(&other), None, None, None, None, None));
    assert_eq!(PlumbingSimulatorInterface::get_water_production(&*r.s, Some(&other)), 0);
}

/// Behaviour: a source's condition is its age curve at its age, and is unavailable without age or
/// curve. Why: both properties are required by the original.
#[test]
fn condition_percent_needs_age_and_curve() {
    let r = rig();
    let o = building(3, 3);
    let occ = dyn_occ(&o);
    let mut pct = Percentage(-1.0);
    assert!(!PlumbingSimulatorInterface::get_water_producer_condition_percent(&*r.s, Some(&occ), &mut pct));
    set_f32(&o.holder, PROP_AGE, 50.0);
    assert!(!PlumbingSimulatorInterface::get_water_producer_condition_percent(&*r.s, Some(&occ), &mut pct));
    set_curve(&o.holder, PROP_PRODUCTION_CURVE, &[0.0, 1.0, 100.0, 0.0]);
    assert!(PlumbingSimulatorInterface::get_water_producer_condition_percent(&*r.s, Some(&occ), &mut pct));
    assert_eq!(pct.0, 0.5);
}

/// Behaviour: the monthly upkeep of a building is the cost of its water budget item, unchanged
/// output without one. Why: the original returns false and leaves the value when there is none.
#[test]
fn monthly_upkeep_comes_from_the_budget_item() {
    let r = rig();
    let occ = dyn_occ(&building(3, 3));
    let mut cost = -7i64;
    assert!(!PlumbingSimulatorInterface::get_occupant_monthly_upkeep_cost(&*r.s, Some(&occ), &mut cost));
    assert_eq!(cost, -7);
    *r.budget.item.borrow_mut() = Some((5, 250, 1.0));
    assert!(PlumbingSimulatorInterface::get_occupant_monthly_upkeep_cost(&*r.s, Some(&occ), &mut cost));
    assert_eq!(cost, 250);
}

/// Behaviour: the advisor gets the source closest to wearing out, with its wear in percent of the
/// larger threshold. Why: ratio = age / max(warning, failure), the largest wins and is shown x 100.
#[test]
fn find_water_buildings_reports_the_most_worn_source() {
    let r = rig();
    let mut occs = Vec::new();
    for (x, age) in [(2, 10.0), (4, 60.0), (6, 30.0)] {
        let (o, _) = r.producer(x, 2, 10);
        set_f32(&o.holder, PROP_AGE, age);
        set_f32(&o.holder, PROP_AGE_WARN, 50.0);
        set_f32(&o.holder, PROP_AGE_FAIL, 80.0);
        occs.push(o);
    }
    let (mut fo, mut f, mut ao, mut pct) = (None, Percentage(9.0), None, -1);
    PlumbingSimulatorInterface::find_water_buildings(&*r.s, &mut fo, &mut f, &mut ao, &mut pct);
    assert_eq!(pct, 75);
    assert!(same_obj(&ao.expect("a worn source"), &dyn_occ(&occs[1])));
    assert!(fo.is_none(), "no budget item: no underfunded source");
    assert_eq!(f.0, 9.0);
}

/// Behaviour: a locally underfunded source is reported with its funding. Why: only sources with a
/// water budget item that the department funds locally compete for the lowest funding.
#[test]
fn find_water_buildings_reports_the_locally_underfunded_source() {
    let r = rig();
    let (o, _) = r.producer(2, 2, 10);
    *r.budget.item.borrow_mut() = Some((5, 250, 0.25));
    let (mut fo, mut f, mut ao, mut pct) = (None, Percentage(9.0), None, -1);
    PlumbingSimulatorInterface::find_water_buildings(&*r.s, &mut fo, &mut f, &mut ao, &mut pct);
    assert!(fo.is_none(), "not locally funded");
    r.dept.local.set(true);
    PlumbingSimulatorInterface::find_water_buildings(&*r.s, &mut fo, &mut f, &mut ao, &mut pct);
    assert!(same_obj(&fo.expect("underfunded"), &dyn_occ(&o)));
    assert_eq!(f.0, 0.25);
    assert_eq!(pct, -1, "an age of zero never wins");
}

/// Behaviour: the source list holds every producer building. Why: the original appends each one.
#[test]
fn water_producers_lists_every_source() {
    let r = rig();
    r.producer(2, 2, 1);
    r.producer(3, 3, 1);
    let mut out = Vec::new();
    PlumbingSimulatorInterface::get_water_producers(&*r.s, &mut out);
    assert_eq!(out.len(), 2);
    assert_eq!(PlumbingSimulatorInterface::get_num_water_sources(&*r.s), 2);
}

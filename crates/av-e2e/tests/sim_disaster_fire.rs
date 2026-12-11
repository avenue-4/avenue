//! Fire disasters on the Basic city: what a started fire reports, how it ends, what it costs and
//! how far it reaches. The start is a dice roll against the fire protection (the torch is a
//! player's click; the harness uses the fire manager's own start at a cell), so each test tries the
//! built residential lots in turn until one catches. Every read of the layer is a relation that
//! holds whatever the dice do.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Btn, Game, Menu, Template, e2e_test, original};

/// The whole map as a cell area.
fn whole(g: &Game) -> Result<Area, String> {
    let (w, h) = g.city().size_cells()?;
    let w = i32::try_from(w).map_err(|e| e.to_string())?;
    let h = i32::try_from(h).map_err(|e| e.to_string())?;
    Ok(Area::new(0, 0, w - 1, h - 1))
}

/// Lots with a building, as `(x, z, building type)`, in the city's order.
fn buildings(g: &Game) -> Result<Vec<(i32, i32, i32)>, String> {
    let lots = g.city().lots_in(whole(g)?)?;
    Ok(lots.iter().filter_map(|l| l.building.as_ref().map(|b| (l.x, l.z, b.building_type))).collect())
}

/// The built residential lots of the city.
fn built_residential(g: &Game) -> Result<Vec<LotInfo>, String> {
    let lots = g.city().lots_in(whole(g)?)?;
    Ok(lots
        .into_iter()
        .filter(|l| matches!(l.zone, Zone::ResLow | Zone::ResMedium | Zone::ResHigh) && l.building.is_some())
        .collect())
}

/// Resumes the paused sim and starts a fire on the first built residential lot that catches.
fn ignite(g: &Game) -> Result<(i32, i32), String> {
    let res = built_residential(g)?;
    if res.is_empty() {
        return g.err("the Basic city has no built residential lot");
    }
    // The load leaves the sim paused, and ignition refuses a paused sim unless forced.
    g.resume();
    g.frames(5);
    for l in res.iter().take(60) {
        g.setup().start_disaster(DisasterKind::Fire, l.x, l.z)?;
        if g.city().disaster_ongoing()? {
            g.note(format!("fire caught at ({}, {})", l.x, l.z));
            return Ok((l.x, l.z));
        }
    }
    g.err(format!("no fire caught after igniting {} residential lots", res.len().min(60)))
}

/// Runs day by day until no disaster is ongoing, at most `max` days; returns the days run.
fn run_until_over(g: &Game, max: i64) -> Result<i64, String> {
    for d in 1..=max {
        g.run_days(1)?;
        if !g.city().disaster_ongoing()? {
            return Ok(d);
        }
    }
    Ok(max)
}

e2e_test!(
    /// Behaviour: a freshly loaded city reports no disaster, no active fire and no disaster cost.
    /// Why: the disaster layer is runtime-only state; a started fire is not part of the saved city.
    fn a_loaded_city_has_no_disaster(g) {
        let o = original!("cSC4DisasterLayer::IsADisasterOngoing", "false while no disaster manager holds an active instance");
        g.basic_city()?;
        let d = g.city().disasters()?;
        g.note(format!("{d:?}"));
        g.ensure(!d.ongoing, format!("{o}: a disaster is ongoing right after the load: {d:?}"))?;
        g.ensure(g.city().active_disasters(DisasterKind::Fire)? == 0, format!("{o}: an active fire after the load: {d:?}"))?;
        g.ensure(d.cost_count == 0 && d.cost_total == 0, format!("{o}: disaster cost after the load: {d:?}"))?;
        g.ensure(d.locations == 0, format!("{o}: {} disaster locations after the load", d.locations))
    }
);

e2e_test!(
    /// Behaviour: while a fire is ongoing the fire manager holds at least one active instance and
    /// the layer lists at least one disaster location.
    /// Why: the layer answers "is a disaster ongoing" from its managers' active instances.
    fn an_ongoing_fire_has_an_active_instance_and_a_location(g) {
        let o = original!("cSC4DisasterLayer::IsADisasterOngoing", "true when any manager has an active instance");
        g.basic_city()?;
        ignite(g)?;
        let active = g.city().active_disasters(DisasterKind::Fire)?;
        let locations = g.city().disaster_location_count()?;
        g.ensure(active > 0, format!("{o}: ongoing but {active} active fire instances"))?;
        g.ensure(locations > 0, format!("{o}: ongoing but {locations} disaster locations"))
    }
);

e2e_test!(
    /// Behaviour: a sim that is paused refuses to ignite a fire on a built lot.
    /// Why: the fire manager only starts a fire while the sim runs (or in an emergency).
    fn a_paused_sim_does_not_ignite(g) {
        let o = original!("cSC4DisasterManagerFire::AttemptDisasterStart(int,int)", "an unforced start is refused while the simulator is paused");
        g.basic_city()?;
        g.pause();
        g.frames(5);
        let res = built_residential(g)?;
        g.ensure(!res.is_empty(), "no built residential lot")?;
        for l in res.iter().take(30) {
            g.setup().start_disaster(DisasterKind::Fire, l.x, l.z)?;
        }
        g.ensure(!g.city().disaster_ongoing()?, format!("{o}: a fire is ongoing after 30 starts on a paused sim"))
    }
);

e2e_test!(
    /// Behaviour: a fire dies out; within ninety days no disaster is ongoing and the fire manager
    /// holds no active instance.
    /// Why: a fire burns its cells down or is put out, and the instance ends with its last burning cell.
    fn a_fire_ends(g) {
        let o = original!("cSC4DisasterInstanceFire::BurnDownFire", "a burning cell burns down after its burn time, so the fire ends when no cell burns");
        g.basic_city()?;
        ignite(g)?;
        let days = run_until_over(g, 90)?;
        let active = g.city().active_disasters(DisasterKind::Fire)?;
        g.note(format!("fire over after {days} days, active {active}"));
        g.ensure(!g.city().disaster_ongoing()?, format!("{o}: still ongoing after {days} days"))?;
        g.ensure(active == 0, format!("{o}: {active} active instances after the fire ended"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the cost of disasters (occupants removed, money) never decreases while a fire
    /// burns and is never negative.
    /// Why: the layer adds each destroyed occupant to a running total.
    fn disaster_cost_only_grows(g) {
        let o = original!("cSC4DisasterLayer::GetDisasterCost", "the running count and total of the occupants disasters removed");
        g.basic_city()?;
        ignite(g)?;
        let (mut c0, mut t0) = g.city().disaster_cost()?;
        for day in 1..=30 {
            g.run_days(1)?;
            let (c, t) = g.city().disaster_cost()?;
            g.ensure(c >= c0 && c >= 0, format!("{o}: day {day}: count {c0} -> {c}"))?;
            g.ensure(t >= 0, format!("{o}: day {day}: total {t0} -> {t}"))?;
            (c0, t0) = (c, t);
            if !g.city().disaster_ongoing()? {
                break;
            }
        }
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: when a building that stood before a fire is gone after it, the layer counted at
    /// least one removed occupant.
    /// Why: a building that burned down is an occupant the disaster removed, so it is in the cost.
    fn a_burned_building_is_in_the_cost(g) {
        let o = original!("cSC4DisasterLayer::AddDisasterCost", "each occupant a disaster destroys is added to the count and total");
        g.basic_city()?;
        let before = buildings(g)?;
        ignite(g)?;
        run_until_over(g, 90)?;
        let after = buildings(g)?;
        let gone: Vec<_> = before.iter().filter(|b| !after.iter().any(|a| a.0 == b.0 && a.1 == b.1 && a.2 == b.2)).collect();
        let (count, total) = g.city().disaster_cost()?;
        g.note(format!("{} buildings gone, cost {count} / {total}", gone.len()));
        if !gone.is_empty() {
            g.ensure(count > 0, format!("{o}: {} buildings gone but cost count {count}", gone.len()))?;
        }
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: a fire that has burned nothing down leaves the cost count at zero.
    /// Why: the cost is the occupants removed; none removed means none counted.
    fn no_loss_means_no_cost(g) {
        let o = original!("cSC4DisasterLayer::GetDisasterCost", "the count is the occupants removed, so it stays zero while every building stands");
        g.basic_city()?;
        let before = buildings(g)?;
        ignite(g)?;
        g.frames(2);
        let after = buildings(g)?;
        let (count, _) = g.city().disaster_cost()?;
        if before == after {
            g.ensure(count == 0, format!("{o}: no building changed but the cost count is {count}"))?;
        }
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: one day after the ignition every building far from the ignited cell still stands.
    /// Why: a fire spreads from a burning cell to its neighbours cell by cell, so it cannot jump across the city in a day.
    fn a_fire_does_not_jump_across_the_city(g) {
        let o = original!("cSC4DisasterInstanceFire::ChooseSpreadCell", "a burning cell spreads only to a cell next to it");
        g.basic_city()?;
        let before = buildings(g)?;
        let (fx, fz) = ignite(g)?;
        g.run_days(1)?;
        let after = buildings(g)?;
        for b in before.iter().filter(|b| (b.0 - fx).abs().max((b.1 - fz).abs()) > 20) {
            g.ensure(after.contains(b), format!("{o}: the building at ({}, {}) is gone a day after a fire at ({fx}, {fz})", b.0, b.1))?;
        }
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: a second start on top of a running fire is harmless: the layer stays consistent
    /// (ongoing implies an active instance) and the state check passes.
    /// Why: the fire manager keeps one fire instance and lights more cells in it.
    fn a_second_ignition_joins_the_running_fire(g) {
        let o = original!("cSC4DisasterManagerFire::IgniteCell", "lights a cell of the one fire instance");
        g.basic_city()?;
        let (fx, fz) = ignite(g)?;
        g.setup().start_disaster(DisasterKind::Fire, fx, fz)?;
        g.setup().start_disaster(DisasterKind::Fire, fx + 1, fz)?;
        g.frames(5);
        let d = g.city().disasters()?;
        g.ensure(!d.ongoing || d.active_instances.get("fire").copied().unwrap_or(0) > 0, format!("{o}: {d:?}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a fire on an empty map removes no occupant: the cost count stays zero.
    /// Why: there is nothing to burn down, so nothing is counted.
    fn a_fire_on_an_empty_map_costs_nothing(g) {
        let o = original!("cSC4DisasterManagerFire::AttemptDisasterStart(int,int)", "a start on a cell without an occupant has no building to burn");
        g.load_template(Template::FlatEmpty)?;
        g.resume();
        g.frames(5);
        let area = whole(g)?;
        let (cx, cz) = ((area.x2 + 1) / 2, (area.z2 + 1) / 2);
        for i in 0..5 {
            g.setup().start_disaster(DisasterKind::Fire, cx + i, cz)?;
        }
        g.run_days(30)?;
        let (count, total) = g.city().disaster_cost()?;
        g.ensure(count == 0 && total == 0, format!("{o}: cost {count} / {total} on an empty map"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a fire on an empty map is over within thirty days.
    /// Why: with nothing flammable a fire has nothing to keep burning.
    fn a_fire_on_an_empty_map_is_over_soon(g) {
        let o = original!("cSC4FlammabilitySimulator::GetCellFlammability", "an empty cell holds no flammability, so a fire cannot keep going");
        g.load_template(Template::FlatEmpty)?;
        g.resume();
        g.frames(5);
        let area = whole(g)?;
        g.setup().start_disaster(DisasterKind::Fire, (area.x2 + 1) / 2, (area.z2 + 1) / 2)?;
        run_until_over(g, 30)?;
        g.ensure(!g.city().disaster_ongoing()?, format!("{o}: a fire on empty ground is still ongoing after 30 days"))
    }
);

e2e_test!(
    /// Behaviour: a fire in a city with a fire station: the station's coverage at the ignited cell
    /// is read before the fire and the fire still ends within ninety days.
    /// Why: the dispatched engines put a covered fire out; coverage is never a reason to keep burning.
    fn a_fire_in_a_covered_city_ends(g) {
        let o = original!("cSC4FireProtectionSimulator::ProtectionEndOfCycle", "rebuilds the coverage grid and dispatch effect from the stations");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(14, 10, 40, 48)?;
        // The fire station catalog item, plopped on the free land east of the zones (as tests/sim_services_coverage.rs).
        g.pick_item((Menu::Fire, 0xa9dd_1e4c))?;
        g.map_click(30, 30, Btn::Left)?;
        g.cancel()?;
        g.run_months(1)?;
        g.run_days(14)?;
        let (fx, fz) = ignite(g)?;
        let cov = g.city().fire_coverage_at(fx, fz)?;
        let days = run_until_over(g, 90)?;
        g.note(format!("stations {}, coverage at ({fx}, {fz}) {cov}, fire over after {days} days", g.city().fire_station_count()?));
        g.ensure(!g.city().disaster_ongoing()?, format!("{o}: fire still ongoing after {days} days with {} stations", g.city().fire_station_count()?))
    }
);

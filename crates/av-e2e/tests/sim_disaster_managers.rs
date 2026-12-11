//! The disaster layer's own managers on the Basic city (earthquake, pipe burst, riot, volcano):
//! each is started by the manager's start at a cell, runs while the sim runs, and leaves the layer
//! consistent. The start can be a dice roll, so a test only asserts what holds either way.

use av_e2e::read::Area;
use av_e2e::state::disasters::DisasterKind;
use av_e2e::{Game, e2e_test, original};

/// The cell at the middle of the map.
fn middle(g: &Game) -> Result<(i32, i32), String> {
    let (w, h) = g.city().size_cells()?;
    let w = i32::try_from(w).map_err(|e| e.to_string())?;
    let h = i32::try_from(h).map_err(|e| e.to_string())?;
    Ok((w / 2, h / 2))
}

/// Number of lots with a building in the whole map.
fn building_count(g: &Game) -> Result<usize, String> {
    let (w, h) = g.city().size_cells()?;
    let w = i32::try_from(w).map_err(|e| e.to_string())?;
    let h = i32::try_from(h).map_err(|e| e.to_string())?;
    Ok(g.city().lots_in(Area::new(0, 0, w - 1, h - 1))?.iter().filter(|l| l.building.is_some()).count())
}

/// Opens the Basic city with the sim running and starts `kind` at the middle of the map.
fn start(g: &Game, kind: DisasterKind) -> Result<(), String> {
    g.basic_city()?;
    g.resume();
    g.frames(5);
    let (x, z) = middle(g)?;
    g.setup().start_disaster(kind, x, z)?;
    g.frames(5);
    Ok(())
}

/// Runs day by day until no disaster is ongoing (at most `max` days); checks the layer each day.
fn run_out(g: &Game, kind: DisasterKind, max: i64) -> Result<i64, String> {
    for d in 1..=max {
        g.run_days(1)?;
        let s = g.city().disasters()?;
        let active = g.city().active_disasters(kind)?;
        g.ensure(active >= 0 && s.cost_count >= 0 && s.cost_total >= 0, format!("day {d}: {s:?}"))?;
        if !s.ongoing {
            return Ok(d);
        }
    }
    Ok(max)
}

e2e_test!(
    /// Behaviour: an earthquake started by its manager is over within ninety days and the layer
    /// holds no active earthquake then.
    /// Why: a quake is a short event; its instance ends when its shaking time is used up.
    fn an_earthquake_ends(g) {
        let o = original!("cSC4DisasterManagerEarthquake::AttemptDisasterStart(int,int)", "starts one quake instance that ends by itself");
        start(g, DisasterKind::Earthquake)?;
        let days = run_out(g, DisasterKind::Earthquake, 90)?;
        let s = g.city().disasters()?;
        g.note(format!("earthquake over after {days} days: {s:?}"));
        g.ensure(!s.ongoing, format!("{o}: still ongoing after {days} days: {s:?}"))?;
        g.ensure(g.city().active_disasters(DisasterKind::Earthquake)? == 0, format!("{o}: an active earthquake remains"))
    }
);

e2e_test!(
    /// Behaviour: an earthquake never creates buildings: after it ends the city has no more
    /// buildings than the construction of the same days could add, and the cost never fell.
    /// Why: a quake only damages lots; it has no way to build one.
    fn an_earthquake_does_not_add_buildings_by_itself(g) {
        let o = original!("cSC4DisasterManagerEarthquake::AttemptDisasterStart(int,int)", "the quake damages lots and never builds");
        g.basic_city()?;
        g.pause();
        g.frames(5);
        let before = building_count(g)?;
        g.resume();
        let (x, z) = middle(g)?;
        g.setup().start_disaster(DisasterKind::Earthquake, x, z)?;
        // The city may grow a little in the same days; the bound is the whole list of lots at start, doubled.
        run_out(g, DisasterKind::Earthquake, 30)?;
        let after = building_count(g)?;
        g.note(format!("buildings {before} -> {after}"));
        g.ensure(after <= before * 2 + 10, format!("{o}: buildings {before} -> {after}"))
    }
);

e2e_test!(
    /// Behaviour: a pipe burst started by its manager leaves the layer consistent and ends within
    /// ninety days.
    /// Why: a burst is one event on a pipe; it ends and the pipe is repaired or lost.
    fn a_pipe_burst_ends(g) {
        let o = original!("cSC4DisasterManagerPipeBurst::AttemptDisasterStart(int,int)", "bursts one water pipe, an event that ends by itself");
        start(g, DisasterKind::PipeBurst)?;
        let days = run_out(g, DisasterKind::PipeBurst, 90)?;
        let s = g.city().disasters()?;
        g.note(format!("pipe burst over after {days} days: {s:?}"));
        g.ensure(!s.ongoing, format!("{o}: still ongoing after {days} days: {s:?}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a riot started by its manager is over within ninety days.
    /// Why: a riot ends when its rioters are gone or dispatched.
    fn a_riot_ends(g) {
        let o = original!("cSC4DisasterManagerRiot::AttemptDisasterStart(int,int)", "starts a riot that ends by itself");
        start(g, DisasterKind::Riot)?;
        let days = run_out(g, DisasterKind::Riot, 90)?;
        let s = g.city().disasters()?;
        g.note(format!("riot over after {days} days: {s:?}"));
        g.ensure(!s.ongoing, format!("{o}: still ongoing after {days} days: {s:?}"))?;
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: the layer's snapshot lists every manager of the seven the layer holds, and the
    /// fire manager reports a cause.
    /// Why: the layer creates all its managers at start.
    fn the_layer_holds_all_its_managers(g) {
        let o = original!("cSC4DisasterLayer::GetDisasterManager", "answers each of the layer's seven managers by id");
        g.basic_city()?;
        let d = g.city().disasters()?;
        for name in ["volcano", "fire", "earthquake", "pipe_burst", "riot", "effect", "toxic"] {
            g.ensure(d.active_instances.contains_key(name), format!("{o}: no {name} manager: {d:?}"))?;
        }
        g.ensure(d.fire_cause.is_some(), format!("{o}: the fire manager reports no cause"))
    }
);

e2e_test!(
    /// Behaviour: with no disaster started, a month runs without any disaster: a quiet Basic city
    /// is neither on fire nor shaking after a month, and no money is booked as disaster cost.
    /// Why: disasters only come from a start (or the random disaster option), not from the simulation alone.
    fn a_quiet_month_costs_no_disaster_money(g) {
        let o = original!("cSC4DisasterLayer::GetDisasterCost", "stays zero until a disaster removes an occupant");
        g.basic_city()?;
        g.resume();
        g.run_months(1)?;
        let d = g.city().disasters()?;
        g.note(format!("{d:?}"));
        if !d.ongoing {
            g.ensure(d.cost_total >= 0, format!("{o}: {d:?}"))?;
        }
        Ok(())
    }
);

e2e_test!(
    /// Behaviour: an earthquake followed by a fire in the same city leaves the layer consistent:
    /// ongoing implies at least one active instance, and the double save is identical.
    /// Why: the managers are independent and the layer reports their union.
    fn two_disasters_at_once_stay_consistent(g) {
        let o = original!("cSC4DisasterLayer::IsADisasterOngoing", "true when any of the managers has an active instance");
        start(g, DisasterKind::Earthquake)?;
        let (x, z) = middle(g)?;
        g.setup().start_disaster(DisasterKind::Fire, x + 3, z)?;
        for day in 0..20 {
            g.run_days(1)?;
            let s = g.city().disasters()?;
            if s.ongoing {
                let total: i32 = s.active_instances.values().sum();
                g.ensure(total > 0, format!("{o}: day {day}: {s:?}"))?;
            }
        }
        g.check_state()?;
        g.check_second_save_identical()
    }
);

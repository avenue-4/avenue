//! Water simulation on the Basic city: sources, pipes, the watered grid and the figures a player
//! reads in the water panel. Each test boots its own game and skips without game data.

use av_e2e::templates::lots;
use av_e2e::{Game, Net, e2e_test, original};

/// Runs `n` months and then half a month, so the monthly simulators have all had their turn.
fn settle(g: &Game, n: i64) -> Result<(), String> {
    g.run_months(n)?;
    g.run_days(14)?;
    Ok(())
}

e2e_test!(
    /// Behaviour: the Basic city has a water tower, a pipe network and watered cells. Why: the
    /// plumbing simulator counts the sources and pipes it was built from and marks every cell its
    /// sources reach.
    fn basic_city_has_a_working_water_network(g) {
        let o = original!("cSC4PlumbingSimulator::GetNumWaterSources", "the simulator counts the water sources of the city");
        g.basic_city()?;
        settle(g, 1)?;
        let w = g.city().water()?;
        g.note(format!("{w:?}"));
        g.ensure(w.sources >= 1, format!("{o}: {} sources in the Basic city", w.sources))?;
        g.ensure(w.pipes > 0, format!("{o}: {} pipes in the Basic city", w.pipes))?;
        g.ensure(w.production > 0, format!("{o}: production {}", w.production))?;
        g.ensure(w.watered_cells > 0, format!("{o}: {} watered cells", w.watered_cells))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a cell on a pipe fed by the tower is watered, a far corner with no pipe is not.
    /// Why: water only travels along pipes, so cells far from every pipe stay dry.
    fn pipe_cell_is_watered_and_far_corner_is_not(g) {
        let o = original!("cSC4PlumbingSimulator::IsCellWatered", "a cell is watered when a pipe network connected to a source reaches it");
        g.basic_city()?;
        settle(g, 1)?;
        let on = g.city().is_cell_watered(14, 20)?;
        let (w, h) = g.city_size()?;
        let far = g.city().is_cell_watered(i32::try_from(w).map_err(|e| e.to_string())? - 4, i32::try_from(h).map_err(|e| e.to_string())? - 4)?;
        g.ensure(on, format!("{o}: pipe cell (14,20) is not watered"))?;
        g.ensure(!far, format!("{o}: the far corner is watered although no pipe is near it"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the watered cells are a strict part of the city grid. Why: the grid marks only
    /// the cells within reach of pipes, never the whole map.
    fn watered_cells_are_a_part_of_the_city(g) {
        let o = original!("cSC4PlumbingSimulator::GetWateredGrid", "the watered grid holds one value per city cell, set only near pipes");
        g.basic_city()?;
        settle(g, 1)?;
        let (w, h) = g.city_size()?;
        let n = g.city().watered_cell_count()?;
        let total = i32::try_from(w * h).map_err(|e| e.to_string())?;
        g.ensure(n > 0 && n < total, format!("{o}: {n} watered cells of {total}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the broken-pipe counts never exceed the pipe count. Why: distressed and burst
    /// pipes are subsets of the pipes of the network.
    fn damaged_pipes_are_a_subset_of_the_pipes(g) {
        let o = original!("cSC4PlumbingSimulator::GetNumBurstPipes", "burst and distressed pipes are counted among the network's pipes");
        g.basic_city()?;
        settle(g, 2)?;
        let w = g.city().water()?;
        g.ensure(
            w.burst_pipes >= 0 && w.distressed_pipes >= 0 && w.burst_pipes <= w.pipes && w.distressed_pipes <= w.pipes,
            format!("{o}: pipes {}, distressed {}, burst {}", w.pipes, w.distressed_pipes, w.burst_pipes),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the buildings of a built-up Basic city have water and the city has a water
    /// demand. Why: each building inserted adds its water need to the demand, and the buildings
    /// standing on watered cells are the watered ones.
    fn basic_buildings_have_water_and_demand(g) {
        let o = original!("cSC4PlumbingSimulator::GetWaterDemand", "the demand is the sum of the water needs of the buildings in the city");
        g.basic_city()?;
        settle(g, 1)?;
        let w = g.city().water()?;
        g.ensure(w.watered_buildings > 0, format!("{o}: no watered building, unwatered {}", w.unwatered_buildings))?;
        g.ensure(w.demand > 0, format!("{o}: demand {}", w.demand))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the polluted sources are some of the sources, never more. Why: the production
    /// update marks a source polluted one by one and counts only the marked ones.
    fn polluted_sources_are_a_subset_of_the_sources(g) {
        let o = original!("cSC4PlumbingSimulator::UpdateWaterProduction", "each source is checked against the water pollution at its cell and counted when polluted");
        g.basic_city()?;
        settle(g, 1)?;
        let (p, s) = (g.city().water_polluted_sources()?, g.city().water_sources()?);
        g.ensure(p >= 0 && p <= s, format!("{o}: {p} polluted of {s} sources"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a second water tower connected to the network adds a source and raises the
    /// capacity. Why: every source building adds its own capacity to the city's production.
    fn second_tower_raises_capacity(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantInserted", "a new water source joins the producers and adds its capacity");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g, 1)?;
        let (s0, p0) = (g.city().water_sources()?, g.city().water_production()?);
        g.setup().place_lot(lots::WATER_TOWER, 20, 4, 0)?;
        g.setup().place_network(Net::Pipe, 14, 4, 20, 4)?;
        settle(g, 2)?;
        let (s1, p1) = (g.city().water_sources()?, g.city().water_production()?);
        g.note(format!("sources {s0} -> {s1}, production {p0} -> {p1}"));
        g.ensure(s1 == s0 + 1, format!("{o}: sources {s0} -> {s1}"))?;
        g.ensure(p1 > p0, format!("{o}: production {p0} -> {p1}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: bulldozing that second tower takes the source and its capacity away again.
    /// Why: a removed source occupant leaves the plumbing grid's producer list.
    fn removing_the_second_tower_restores_capacity(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantRemoved", "removing a source drops its capacity from the production");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g, 1)?;
        let (s0, p0) = (g.city().water_sources()?, g.city().water_production()?);
        g.setup().place_lot(lots::WATER_TOWER, 20, 4, 0)?;
        g.setup().place_network(Net::Pipe, 14, 4, 20, 4)?;
        settle(g, 1)?;
        g.setup().demolish(20, 4, 20, 4)?;
        settle(g, 1)?;
        let (s1, p1) = (g.city().water_sources()?, g.city().water_production()?);
        g.ensure(s1 == s0 && p1 == p0, format!("{o}: sources {s0} -> {s1}, production {p0} -> {p1} after the tower was removed"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a pump placed in the city is one more water source. Why: pumping stations are
    /// source buildings and register with the plumbing simulator like towers.
    fn pump_is_counted_as_a_source(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantInserted", "a pumping station is registered as a water source");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g, 1)?;
        let s0 = g.city().water_sources()?;
        g.setup().place_lot(lots::WATER_PUMP, 20, 4, 0)?;
        g.setup().place_network(Net::Pipe, 14, 4, 20, 4)?;
        settle(g, 2)?;
        let s1 = g.city().water_sources()?;
        g.ensure(s1 == s0 + 1, format!("{o}: sources {s0} -> {s1} after a pump"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a new pipe branch off the network carries water to its far end and adds pipes.
    /// Why: pipes connected to a fed pipe join its network and are watered with it.
    fn pipe_branch_extends_the_watered_area(g) {
        let o = original!("cSC4PlumbingSimulator::DoPipeChanged", "a new pipe joins the network it touches and is watered by its sources");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        settle(g, 1)?;
        let (p0, c0) = (g.city().water_pipes()?, g.city().watered_cell_count()?);
        g.setup().place_network(Net::Pipe, 14, 20, 30, 20)?;
        settle(g, 2)?;
        let (p1, c1) = (g.city().water_pipes()?, g.city().watered_cell_count()?);
        g.note(format!("pipes {p0} -> {p1}, watered cells {c0} -> {c1}"));
        g.ensure(p1 > p0, format!("{o}: pipes {p0} -> {p1}"))?;
        g.ensure(c1 > c0, format!("{o}: watered cells {c0} -> {c1}"))?;
        g.ensure(g.city().is_cell_watered(30, 20)?, format!("{o}: branch end (30,20) is not watered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a pipe segment joined to nothing stays dry. Why: with no source in its network
    /// there is nothing to water it.
    fn isolated_pipes_stay_dry(g) {
        let o = original!("cSC4PlumbingSimulator::IsCellWatered", "a pipe network without a source has no water");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        let p0 = g.city().water_pipes()?;
        g.setup().place_network(Net::Pipe, 40, 10, 50, 10)?;
        settle(g, 2)?;
        let p1 = g.city().water_pipes()?;
        g.ensure(p1 > p0, format!("{o}: pipes {p0} -> {p1} after laying the segment"))?;
        g.ensure(!g.city().is_cell_watered(45, 10)?, format!("{o}: the pipe cell (45,10) of a source-less network is watered"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a tower with its own pipes waters them although it is not linked to the old
    /// network. Why: each source feeds the pipe network it is connected to.
    fn separate_tower_feeds_its_own_network(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantInserted", "a source waters the pipes of its own network");
        g.basic_city()?;
        g.setup().funds(1_000_000)?;
        g.setup().place_lot(lots::WATER_TOWER, 40, 4, 0)?;
        // A tower gives water only while its lot works, which takes power: a plant against it, as a
        // player would, since the Basic plant's power does not reach this far.
        g.setup().place_lot(lots::COAL_POWER, 36, 4, 0)?;
        g.setup().place_network(Net::Pipe, 40, 4, 40, 20)?;
        settle(g, 2)?;
        g.ensure(g.city().is_cell_watered(40, 20)?, format!("{o}: (40,20) is not watered by the tower at (40,4)"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the water department's funding at 0 gives no more production than at 100.
    /// Why: the production update scales every source's output by a response curve of the water
    /// department's funding percentage.
    fn water_funding_cut_does_not_raise_production(g) {
        let o = original!("cSC4PlumbingSimulator::UpdateWaterProduction", "each source's output is scaled by a response curve of the water department's funding");
        /// The water department's budget id, the one the plumbing simulator asks the budget simulator for.
        const DEPT_WATER: u32 = 0xaa40_14b4;
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        // TODO(e2e-ui): the expense sliders live in the budget window, a modal loop.
        g.setup().department_funding(DEPT_WATER, 1.0)?;
        settle(g, 2)?;
        let full = g.city().water_production()?;
        g.setup().department_funding(DEPT_WATER, 0.0)?;
        settle(g, 2)?;
        let none = g.city().water_production()?;
        g.note(format!("production at 100%: {full}, at 0%: {none}"));
        g.ensure(none <= full, format!("{o}: production {none} at 0% funding is above {full} at 100%"))?;
        g.check_invariants()
    }
);

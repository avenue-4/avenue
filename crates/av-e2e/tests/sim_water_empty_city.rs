//! Water simulation on an empty flat map: what the plumbing simulator reports with nothing, only
//! pipes, or only a source built. Each test boots its own game and skips without game data.

use av_e2e::templates::lots;
use av_e2e::{Game, Net, Template, e2e_test, original};

/// Runs a month and half a month, so the monthly simulators have all had their turn.
fn settle(g: &Game, n: i64) -> Result<(), String> {
    g.run_months(n)?;
    g.run_days(14)?;
    Ok(())
}

/// Puts a coal plant against the tower at (20, 20), as a player powers a tower: the original gives
/// a source its capacity only while its lot is working, and a tower needs power for that.
fn power_the_tower(g: &Game) -> Result<(), String> {
    g.setup().place_lot(lots::COAL_POWER, 16, 20, 0)?;
    g.setup().place_network(Net::PowerLine, 19, 24, 21, 24)
}

e2e_test!(
    /// Behaviour: an empty map has no water source, pipe, watered cell or demand. Why: every
    /// plumbing figure is a sum over things the city has built.
    fn empty_city_has_no_water(g) {
        let o = original!("cSC4PlumbingSimulator::GetNumWaterSources", "an empty city has no sources, pipes or demand");
        g.load_template(Template::FlatEmpty)?;
        settle(g, 1)?;
        let w = g.city().water()?;
        g.ensure(
            w.sources == 0 && w.pipes == 0 && w.production == 0 && w.demand == 0 && w.watered_cells == 0 && w.watered_buildings == 0,
            format!("{o}: {w:?}"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: pipes laid with no source stay dry. Why: without a source the network has no
    /// water to carry, but the pipes still count as pipes.
    fn pipes_without_a_source_carry_no_water(g) {
        let o = original!("cSC4PlumbingSimulator::GetNumPipes", "pipes are counted whether or not they are fed");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.setup().place_network(Net::Pipe, 10, 10, 10, 30)?;
        settle(g, 2)?;
        let w = g.city().water()?;
        g.ensure(w.pipes > 0, format!("{o}: no pipes counted after laying 21 cells"))?;
        g.ensure(w.watered_cells == 0, format!("{o}: {} watered cells with no source", w.watered_cells))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a longer pipe line counts more pipes than a shorter one. Why: the pipe count
    /// grows with the network the player lays.
    fn pipe_count_grows_with_the_line(g) {
        let o = original!("cSC4PlumbingSimulator::GetNumPipes", "the pipe count follows the pipes laid");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.setup().place_network(Net::Pipe, 10, 10, 10, 15)?;
        settle(g, 1)?;
        let short = g.city().water_pipes()?;
        g.setup().place_network(Net::Pipe, 10, 16, 10, 40)?;
        settle(g, 1)?;
        let long = g.city().water_pipes()?;
        g.ensure(short > 0 && long > short, format!("{o}: pipes {short} then {long} after extending the line"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a lone (powered) water tower is one source with some capacity. Why: the tower registers
    /// with the plumbing simulator and adds its capacity even before any pipe exists.
    fn lone_tower_is_a_source_with_capacity(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantInserted", "a source building adds its capacity to the production");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.setup().place_lot(lots::WATER_TOWER, 20, 20, 0)?;
        power_the_tower(g)?;
        settle(g, 1)?;
        let (s, p) = (g.city().water_sources()?, g.city().water_production()?);
        g.ensure(s == 1 && p > 0, format!("{o}: {s} sources, production {p}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a tower with a pipe line waters the line and leaves the water demand as it was.
    /// Why: demand is the sum of the buildings' needs, and a tower and pipes are not demand.
    fn tower_waters_pipes_and_adds_no_demand(g) {
        let o = original!("cSC4PlumbingSimulator::GetWaterDemand", "the demand is the sum of the buildings' water needs, a tower adds none");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        // The plant that powers the tower is itself a building with a water need: measure with it first.
        power_the_tower(g)?;
        settle(g, 1)?;
        let before = g.city().water()?.demand;
        g.setup().place_lot(lots::WATER_TOWER, 20, 20, 0)?;
        g.setup().place_network(Net::Pipe, 20, 20, 20, 30)?;
        settle(g, 2)?;
        let w = g.city().water()?;
        g.ensure(g.city().is_cell_watered(20, 30)?, format!("{o}: pipe end (20,30) is dry, {w:?}"))?;
        g.ensure(w.demand == before, format!("{o}: demand {} -> {} after adding the tower and its pipe", before, w.demand))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: removing the only tower of an empty-map network leaves no source and no
    /// capacity. Why: the producer list loses the removed occupant.
    fn removing_the_lone_tower_empties_the_sources(g) {
        let o = original!("cSC4PlumbingSimulator::DoOccupantRemoved", "a removed source leaves the producers");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(1_000_000)?;
        g.setup().place_lot(lots::WATER_TOWER, 20, 20, 0)?;
        settle(g, 1)?;
        g.setup().demolish(20, 20, 20, 20)?;
        settle(g, 1)?;
        let (s, p) = (g.city().water_sources()?, g.city().water_production()?);
        g.ensure(s == 0 && p == 0, format!("{o}: {s} sources, production {p} after the tower was removed"))?;
        g.check_invariants()
    }
);

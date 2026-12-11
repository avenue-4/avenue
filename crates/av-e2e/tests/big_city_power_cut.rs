//! Utilities: bulldozing the big city's power-plant strip cuts its power production.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional.
//!
//! B0470 had two harness causes, both fixed here:
//! - the fixture was loaded with popup dialogs off and they were only turned on after the city
//!   view was up. With popups off, edge reconciliation with neighbouring cities returns at once,
//!   so the edges-reconciled message never came, the regional city never posted its message, and
//!   the power simulator never ran an idle cycle: the monthly production stayed at the figure
//!   loaded from the save. `Game::load_city_fixture` now keeps popups on from before the load
//!   (`Game::with_load_popups`).
//! - the strip is not the city's only power plant: the waste-to-energy plant at (108, 41)
//!   (scenarios/fixtures/big_city.lua, `B.plop("wte", 108, 41, ...)`) is outside the drag and keeps
//!   producing, so production falls sharply but not to zero.

use av_e2e::{Menu, e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// The tool class the bulldozer button makes current; the demolish menu creates it
/// (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// Power deal types: this is the deal type for power that comes in from a neighbour
/// (see crates/av-sim/src/power_simulator.rs).
const POWER_DEAL_IN: i32 = 0x4773ffe0;

e2e_test!(
    /// With the plants of the strip north of z = 24 (coal, gas, two wind turbines, x 108..121,
    /// z 20..23 in scenarios/fixtures/big_city.lua) bulldozed through the UI, two months later the
    /// power production fell to at most half of what it was: only the waste-to-energy plant at
    /// (108, 41), a small producer outside the drag, and a neighbour deal (if any) are left. When
    /// what is left is below the demand, some consumer is unpowered.
    fn bulldozing_the_big_citys_plants_cuts_the_power(g) {
        let prod = original!("cISC4PowerSimulator::GetMonthlyProduction", "production is the sum of the plants' output, so with the coal, gas and wind plants removed only the waste-to-energy plant (and a neighbour deal) is left");
        let unpowered = original!("cISC4PowerSimulator::GetUnpoweredConsumerCount", "consumers whose grid's production is below its demand are counted unpowered by the monthly simulation");
        let removed = original!("cSC4PowerSimulator::DoOccupantRemoved", "removing a power-plant occupant takes its production out of the grid");
        // Popups are on during the load (load_city_fixture): the power simulator is active.
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        g.setup().funds(50_000_000)?;
        g.run_months(1)?;
        let before = g.city().power_monthly_production()?;
        g.ensure(before > 0, format!("{prod}: no power production before the bulldozer"))?;
        let plants0 = g.city().power_plant_count()?;
        let by_type0 = g.city().power_plants_by_type()?;
        g.ensure(plants0 > 0, format!("{removed}: no power plant before the bulldozer"))?;
        g.show_cells(104, 18, 124, 25)?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(106, 20), (124, 23)])?;
        g.cancel()?;
        // The monthly figures are copied from the grid at the end of an idle cycle that restarts after
        // the removal (the removal sets the restart flag), so a single month can still show the previous
        // cycle's total.
        g.run_months(2)?;
        let plants = g.city().power_plant_count()?;
        let by_type = g.city().power_plants_by_type()?;
        g.ensure(plants < plants0, format!("{removed}: {plants} plants left of {plants0} after the bulldozer (by type {by_type0:?} -> {by_type:?})"))?;
        g.ensure(plants >= 1, format!("{removed}: no plant left, but the waste-to-energy plant at (108, 41) was outside the drag (by type {by_type:?})"))?;
        let bought = g.city().deals()?.iter().any(|d| d.kind == POWER_DEAL_IN && d.amount > 0);
        let p = g.city().power_monthly_production()?;
        g.note(format!("production {before} -> {p}, plants {plants0} -> {plants}, by type {by_type0:?} -> {by_type:?}, neighbour deal {bought}"));
        if bought {
            g.ensure(p < before, format!("{prod}: production {p} did not fall from {before} (a neighbour sells power)"))?;
        } else {
            g.ensure(p * 2 <= before, format!("{prod}: production {p} did not fall sharply from {before} with only the waste-to-energy plant left; plants {plants} of {plants0}, by type {by_type:?}"))?;
        }
        let demand = g.city().power_monthly_demand()?;
        if p < demand {
            let up = g.city().power_unpowered_consumers()?;
            g.ensure(up > 0, format!("{unpowered}: production {p} is below the demand {demand} but no consumer is unpowered"))?;
        }
        g.check_invariants()
    }
);

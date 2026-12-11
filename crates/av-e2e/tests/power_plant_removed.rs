//! Utilities: bulldozing the only power plant of the Basic city leaves nothing powered.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional.

use av_e2e::read::Area;
use av_e2e::{Game, Menu, e2e_test, ids, original};

/// The bulldozer button makes the demolish tool current, so this constant names the tool class that the input handling expects.
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// The coal plant lot (its configuration is the catalog item's id) touching the plant's corner.
fn plant_lot(g: &Game) -> Result<Option<av_e2e::state::lots::LotInfo>, String> {
    let lots = g.city().lots_in(Area::new(4, 0, 16, 12))?;
    Ok(lots.into_iter().find(|l| l.config == ids::lot::COAL_POWER.1))
}

e2e_test!(
    /// With the only coal plant bulldozed through the UI, a month later no cell is powered and
    /// the buildings are unpowered: the plant's removal drops its supply (DoOccupantRemoved) and
    /// the monthly power simulation finds no source for the grid.
    fn bulldozing_the_only_plant_unpowers_the_city(g) {
        let removed = original!("cSC4PowerSimulator::DoOccupantRemoved", "removing a power-plant occupant takes its production out of the power grid");
        let monthly = original!("cSC4PowerSimulator::DoMonthlySimulation", "the monthly simulation recomputes the powered grid from the remaining sources, so without a plant no cell stays powered and consumers go unpowered");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        g.show_cells(4, 0, 18, 14)?;
        let plant = match plant_lot(g)? {
            Some(l) => l,
            None => return g.err("the Basic city has no coal plant lot near (8, 4)"),
        };
        g.ensure(g.city().power_plant_count()? >= 1, format!("{removed}: the Basic city has no power plant before the bulldozer"))?;
        g.run_months(1)?;
        let powered0 = g.city().powered_cell_count()?;
        g.ensure(powered0 > 0, format!("{monthly}: no cell is powered with the plant standing"))?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(plant.x, plant.z), (plant.x + plant.w - 1, plant.z + plant.d - 1)])?;
        g.cancel()?;
        g.ensure(plant_lot(g)?.is_none(), format!("{removed}: the plant lot is still there after the bulldozer"))?;
        // The power simulator is a multi-phase state machine: a pass started by the removal may only clear the powered grid a month later, so this runs two months rather than one.
        g.run_months(2)?;
        g.ensure(g.city().power_plant_count()? == 0, format!("{removed}: the power simulator still counts {} plants", g.city().power_plant_count()?))?;
        let powered = g.city().powered_cell_count()?;
        g.ensure(powered == 0, format!("{monthly}: {powered} cells are still powered with no source"))?;
        let unpowered = g.city().power_unpowered_consumers()?;
        g.ensure(unpowered > 0, format!("{monthly}: no unpowered consumer after the plant was removed"))?;
        g.check_invariants()
    }
);

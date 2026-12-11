//! Utilities: removing the only water tower of the Basic city cuts its water.
//!
//! Boots its own game in a child process and skips without game data. Thresholds are directional.

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, e2e_test, ids, original};

/// The demolish tool is the input-control tool that the bulldozer button makes current.
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

/// The lot with configuration `config` touching `area`.
fn lot_of(g: &Game, config: u32, area: Area) -> Result<LotInfo, String> {
    let lots = g.city().lots_in(area)?;
    match lots.iter().find(|l| l.config == config) {
        Some(l) => Ok(l.clone()),
        None => g.err(format!(
            "no lot 0x{config:08x} in {area:?}; lots there: {:?}",
            lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
        )),
    }
}

e2e_test!(
    /// Bulldozing the Basic city's water tower leaves no watered cell and its buildings unwatered.
    /// B0320 (watering lags one month on connect) may make the cut lag too, so the test runs two
    /// months after the bulldozer, not one.
    fn bulldozing_the_water_tower_cuts_the_water(g) {
        let cut = original!("cSC4PlumbingSimulator::DoOccupantRemoved", "removing a water source occupant takes its supply out of the plumbing grid, so the pipe network it fed has no water and the buildings on it are unwatered");
        g.basic_city()?;
        g.ensure(g.city().watered_cell_count()? > 0, format!("{cut}: the Basic city has no watered cell before the bulldozer"))?;
        // The Basic recipe's tower lot is at 14,3 (templates.rs).
        let tower = lot_of(g, ids::lot::WATER_TOWER.1, Area::new(8, 0, 20, 10))?;
        g.show_cells(tower.x - 4, tower.z - 2, tower.x + 12, tower.z + 12)?;
        g.setup().funds(1_000_000)?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(tower.x, tower.z), (tower.x + tower.w - 1, tower.z + tower.d - 1)])?;
        g.cancel()?;
        let left = g.city().lots_in(Area::new(8, 0, 20, 10))?;
        g.ensure(
            left.iter().all(|l| l.config != ids::lot::WATER_TOWER.1),
            format!("{cut}: the water tower is still standing after the bulldozer"),
        )?;
        g.run_months(2)?;
        let cells = g.city().watered_cell_count()?;
        g.ensure(cells == 0, format!("{cut}: {cells} cells are still watered two months after the tower went"))?;
        let unwatered = g.city().water_unwatered_buildings()?;
        g.ensure(unwatered > 0, format!("{cut}: no building is unwatered after the tower went"))?;
        g.check_invariants()
    }
);

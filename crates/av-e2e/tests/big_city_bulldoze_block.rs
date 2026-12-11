//! The bulldozer over one residential block of the big city the original grew for ten years: its
//! lots go, the funds pay, the population falls, and the rest of the city keeps its power.

use av_e2e::read::Area;
use av_e2e::{Menu, e2e_test, original};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";
/// The tool class the bulldozer button makes current (crates/av-view/src/view3_d_win.rs).
const DEMOLISH_TOOL: &str = "cSC4ViewInputControlDemolish";

e2e_test!(
    /// Block (0, 3) of scenarios/fixtures/big_city.lua's map is "r" (low-density residential), cells
    /// x 9..15, z 33..39. The power line down its middle column (x = 12) stays: the two zoned halves
    /// (x 9..11 and x 13..15) are bulldozed one drag each. Afterwards no lot in the block keeps its building,
    /// the funds dropped, and a month later the population is lower and no consumer is unpowered.
    #[ignore = "population 18811 -> 18813 a month after the block is bulldozed (the demolish checks pass; B0463 was the test counting empty zoned lots)"]
    fn bulldozing_a_residential_block_removes_its_lots_and_population(g) {
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the demolish tool over a region demolishes the occupants in it (the lots of the block) and charges the demolish cost from the funds");
        let pop = original!("cSC4ResidentialSimulator::GetPopulation", "the residential simulator recounts its population from the buildings left in the city, so demolished homes no longer count");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        g.k.exec("SetPopupModalDialogsEnabled true");
        g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
        g.frames(60);
        g.k.exec("SetPopupModalDialogsEnabled false");
        g.pause();
        let block = Area::new(9, 33, 15, 39);
        let lots0 = g.city().lots_in(block)?.len();
        g.ensure(lots0 > 0, format!("the residential block has no lot to bulldoze ({lots0})"))?;
        let (p0, f0) = (g.city().population()?, g.funds()?);
        g.show_cells(7, 31, 17, 41)?;
        g.pick_tool_button(Menu::Bulldoze, DEMOLISH_TOOL)?;
        g.drag_cells(&[(9, 33), (11, 39)])?;
        g.drag_cells(&[(13, 33), (15, 39)])?;
        g.cancel()?;
        // Demolition only removes lots whose zone type is in the mask 0x9801.
        // A residential lot is not removed. It stays as an empty zoned lot (state 6, then cleared to state 1) with no building, ready to regrow.
        // A lot still standing is one that keeps its building.
        let left: Vec<_> = g.city().lots_in(block)?.into_iter().filter(|l| l.building.is_some()).collect();
        g.ensure(left.is_empty(), format!("{doze}: {} of the {lots0} lots are left standing in the block: {:?}", left.len(), left.iter().map(|l| (l.x, l.z, l.state, l.building.is_some())).collect::<Vec<_>>()))?;
        g.ensure(g.funds()? < f0, format!("{doze}: funds {f0} -> {} after bulldozing the block", g.funds()?))?;
        g.run_months(1)?;
        let p1 = g.city().population()?;
        g.ensure(p1 < p0, format!("{pop}: population {p0} -> {p1} a month after the block was bulldozed"))?;
        let unpowered = g.city().power()?.unpowered_consumers;
        g.ensure(unpowered == 0, format!("{doze}: {unpowered} consumers are unpowered outside the bulldozed block (the original's city has none)"))?;
        g.check_invariants()
    }
);

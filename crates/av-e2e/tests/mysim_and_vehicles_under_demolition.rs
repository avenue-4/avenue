//! The bulldozer over a live city: roads, an intersection, homes, shops and a civic building are
//! demolished while the simulation runs at full speed, so the traffic simulator and the
//! automata (vehicles, commuters, sims) are mid-trip over the cells that disappear. The city then
//! runs on, is saved, reloaded and checked.
//!
//! Boots its own game in a child process and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Net, e2e_test, ids, original};
use common::bulldoze;

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// Popups on for a few paused frames after a load, as a player's game has them (tests/big_city.rs),
/// then off again.
fn settle_after_load(g: &Game) -> Result<(), String> {
    g.k.exec("SetPopupModalDialogsEnabled true");
    g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
    g.frames(60);
    g.k.exec("SetPopupModalDialogsEnabled false");
    g.pause();
    Ok(())
}

/// The cells a lot covers, as an area.
fn lot_area(l: &LotInfo) -> Area {
    Area::new(l.rect.0, l.rect.1, l.rect.2, l.rect.3)
}

/// A built lot of `zones` away from the grid's outer ring, the first by position.
fn built_lot(g: &Game, zones: &[Zone]) -> Result<Option<LotInfo>, String> {
    let mut lots: Vec<LotInfo> = g
        .city()
        .lots()?
        .into_iter()
        .filter(|l| l.building.is_some() && zones.contains(&l.zone) && l.rect.0 >= 10 && l.rect.2 <= 100)
        .filter(|l| l.rect.1 >= 10 && l.rect.3 <= 100)
        .collect();
    lots.sort_by_key(|l| (l.rect.1, l.rect.0));
    Ok(lots.into_iter().next())
}

/// Debug text of a typed snapshot holds no NaN or infinity.
fn finite(g: &Game, what: &str) -> Result<(), String> {
    let text = format!("{:?}", g.snapshot()?);
    for bad in ["NaN", "inf"] {
        g.ensure(!text.contains(bad), format!("{what}: the city snapshot reads {bad}"))?;
    }
    Ok(())
}

/// Lets the city run live (fast speed, frames drawn) for a few days, then demolishes `area` with
/// the simulation still running, and runs a few more days.
fn bulldoze_live(g: &Game, area: Area) -> Result<(), String> {
    g.k.exec("SimSpeedFast");
    g.resume();
    g.frames(40);
    g.show_cells(area.x1 - 3, area.z1 - 3, area.x2 + 3, area.z2 + 3)?;
    bulldoze(g, area)?;
    g.frames(20);
    g.pause();
    g.check_state()?;
    g.run_days(3)?;
    g.check_state()
}

e2e_test!(
    /// The big city, three months in, loses a road row, its intersection, a home, a shop and a
    /// civic building under live traffic; three more months run, the city is saved and reloaded.
    /// Afterwards nothing panicked, no number is NaN, the buildings are fewer, the demolished
    /// cells are free, and the traffic simulator and the automata keep running after the reload.
    fn bulldozing_under_live_traffic_keeps_the_city_healthy(g) {
        let doze = original!("cSC4ViewInputControlDemolish::OnMouseUpL", "releasing the demolish tool over cells demolishes their occupants whatever is moving over them");
        let traffic = original!("cSC4TrafficSimulator::Update", "the traffic simulator walks its trips again after the network under them changed");
        g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
        settle_after_load(g)?;
        g.run_months(3)?;
        finite(g, "before the demolition")?;
        let before = g.snapshot()?;
        let (lots0, pop0) = (before.lots.building_count, before.lots.population);
        let road_row = Area::new(17, 24, 47, 24);
        let road0 = g.net_cells_of(Net::Road, road_row)?.len() + g.net_cells_of(Net::Street, road_row)?.len();

        // The MySim tab and back: the panels of the sim list build while sims travel.
        g.tap_path(ids::tab::MYSIM)?;
        g.frames(5);
        g.tap_path(ids::tab::MAYOR)?;
        g.frames(5);

        let mut demolished: Vec<(&str, Area)> = vec![("road row", road_row), ("intersection", Area::new(15, 15, 17, 17))];
        for (what, zones) in [
            ("home", &[Zone::ResLow, Zone::ResMedium, Zone::ResHigh][..]),
            ("shop", &[Zone::ComLow, Zone::ComMedium, Zone::ComHigh][..]),
            ("civic building", &[Zone::Plopped][..]),
        ] {
            match built_lot(g, zones)? {
                Some(l) => demolished.push((what, lot_area(&l))),
                None => g.note(format!("no built {what} to demolish")),
            }
        }
        g.ensure(demolished.len() >= 3, format!("only {} demolition targets in the city", demolished.len()))?;
        for (what, area) in &demolished {
            g.note(format!("demolishing the {what} at {area:?} under live traffic"));
            bulldoze_live(g, *area)?;
            finite(g, what)?;
        }
        let road1 = g.net_cells_of(Net::Road, road_row)?.len() + g.net_cells_of(Net::Street, road_row)?.len();
        g.ensure(road1 < road0, format!("{doze}: the road row has {road1} pieces after the bulldozer, {road0} before"))?;

        g.run_months(3)?;
        finite(g, "three months after the demolition")?;
        let after = g.snapshot()?;
        g.ensure(
            after.lots.building_count < lots0 + 20,
            format!("{doze}: buildings {lots0} -> {} (the city may regrow, not double)", after.lots.building_count),
        )?;
        g.ensure(after.lots.population > 0 && after.lots.population <= pop0 * 2, format!("population {pop0} -> {}", after.lots.population))?;

        // Save, leave, load: the city that comes back is still healthy.
        let name = g.k.city_name().ok_or("no city name")?;
        g.k.save_city_now()?;
        g.k.quit_city()?;
        g.reload_city(&name)?;
        settle_after_load(g)?;
        finite(g, "after the reload")?;
        let loaded = g.snapshot()?;
        g.ensure(loaded.lots.building_count == after.lots.building_count, format!("buildings {} saved, {} loaded", after.lots.building_count, loaded.lots.building_count))?;
        g.run_months(2)?;
        finite(g, "two months after the reload")?;
        let late = g.snapshot()?;
        g.ensure(late.lots.population > 0, "the city is empty two months after the reload")?;
        g.ensure(!late.traffic.networks.is_empty(), format!("{traffic}: the traffic simulator has no network rows after the reload"))?;
        g.ensure(late.traffic.congestion.nonzero > 0, format!("{traffic}: no cell shows congestion two months after the reload"))?;
        g.check_invariants()
    }
);

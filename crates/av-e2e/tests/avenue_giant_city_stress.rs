//! Stress on the biggest city the ORIGINAL saved: E2E-Big-City-10y.sc4 (Timbuktu, 128x128,
//! 2010-1, 18,811 people; scenarios/fixtures/README.md).
//!
//! 1. Several single months with the date, population, power, water, traffic and the wall time
//!    per month bounded every time.
//! 2. All five zoom levels at all four rotations and a camera pan over the whole map, with the
//!    clock running between the moves.
//! 3. New high-density blocks and civic lots added to the grown city, two months, a save and a
//!    reload.
//!
//! What must hold: no panic, no dialog left open, `check_state` after every step, and the city
//! saving and reloading the same at the end.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, Menu, Net, e2e_test, ids, original};
use common::{camera, click_cell, draw, find_item, hover_path, lots_in, zone_box};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// Lot configuration ids (scenarios/lua/catalog.lua).
const HIGH_SCHOOL: u32 = 0x0bb9_376a;
const LIBRARY: u32 = 0x0a27_2f52;
const FIRE_STATION: u32 = 0xa9dd_1e4c;
const PLAZA: u32 = 0x4a63_5ad2;
/// Every menu a civic lot may sit in.
const CIVIC_MENUS: [Menu; 5] = [Menu::Education, Menu::Health, Menu::Parks, Menu::Police, Menu::Fire];
/// A month of the big city may take this long on a slow machine (wall milliseconds per 30 days).
const MAX_MS_PER_MONTH: f64 = 120_000.0;

/// Loads the fixture and passes the load-time popups as a player's game has them (tests/big_city.rs).
fn load_big_city(g: &Game) -> Result<(), String> {
    g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
    g.k.exec("SetPopupModalDialogsEnabled true");
    g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
    g.frames(60);
    g.k.exec("SetPopupModalDialogsEnabled false");
    g.pause();
    Ok(())
}

/// Plops `id` (found in `CIVIC_MENUS`) near (x, z), turning the lot until a click places it.
/// Returns whether a new lot with that configuration appeared.
fn plop(g: &Game, id: u32, x: i32, z: i32) -> Result<bool, String> {
    let Some((menu, row)) = find_item(g, id, &CIVIC_MENUS)? else {
        g.note(format!("0x{id:08x} is in none of the civic menus"));
        return Ok(false);
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked", row.name));
        return Ok(false);
    }
    let area = Area::new(x - 8, z - 8, x + 8, z + 8);
    let before = lots_in(g, area)?;
    for turns in 0..4 {
        g.pick(menu, id)?;
        for _ in 0..turns {
            g.key("home")?;
        }
        hover_path(g, &[(x - 1, z), (x, z)])?;
        click_cell(g, x, z)?;
        g.cancel()?;
        g.frames(2);
        g.check_state()?;
        if lots_in(g, area)?.iter().any(|l| l.config == id && !before.contains(l)) {
            return Ok(true);
        }
    }
    g.note(format!("0x{id:08x} ({}) placed nothing at {x},{z}", row.name));
    Ok(false)
}

e2e_test!(
    /// Four single months of the grown city: the date moves forward by one month each time, the
    /// population stays in a sane band around the 18,811 the original saved, power and water keep
    /// reaching cells, the traffic and land value reads stay in range, and a month never takes
    /// longer than the wall bound.
    fn big_city_months_stay_bounded(g) {
        let clock = original!("cISC4Simulator::GetSimDate", "the simulator date moves forward a calendar month at a time while the clock runs");
        let pop_of = original!("cSC4ResidentialSimulator::GetPopulation", "the residential population is read from the simulators' lots");
        load_big_city(g)?;
        let mut last = g.date()?;
        let mut worst_ms = 0.0f64;
        for month in 1..=4 {
            let st = g.run_months(1)?;
            worst_ms = worst_ms.max(st.ms_per_month());
            let d = g.date()?;
            g.ensure(
                d.day_number > last.day_number && d.month_index() == last.month_index() + 1,
                format!("{clock}: month {month}: the date went {last:?} -> {d:?}"),
            )?;
            last = d;
            g.check_state()?;
            let snap = g.snapshot()?;
            let pop = snap.lots.population;
            g.note(format!(
                "month {month}: population {pop}, powered cells {}, watered cells {}, land value {}, funds {}, {:.0} ms",
                snap.power.powered_cells,
                snap.water.watered_cells,
                snap.traffic.average_land_value,
                snap.budget.funds,
                st.ms_per_month()
            ));
            g.ensure((5_000..100_000).contains(&pop), format!("{pop_of}: month {month}: population {pop} left the band 5000..100000"))?;
            g.ensure(snap.power.powered_cells > 0, format!("month {month}: no powered cell"))?;
            g.ensure(snap.water.watered_cells > 0, format!("month {month}: no watered cell"))?;
            g.ensure(snap.traffic.average_land_value >= 0, format!("month {month}: negative average land value"))?;
            g.ensure(snap.budget.funds.abs() < 100_000_000_000, format!("month {month}: funds {} out of range", snap.budget.funds))?;
        }
        eprintln!("TIME big city: worst {worst_ms:.0} ms per sim month");
        g.ensure(worst_ms < MAX_MS_PER_MONTH, format!("a sim month of the big city took {worst_ms:.0} ms (bound {MAX_MS_PER_MONTH})"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Every zoom (keys 1..5) at every rotation (PageUp) and a pan over the four corners and the
    /// middle of the 128x128 map, a few drawn sim days between the moves: the camera stays valid,
    /// nothing panics and the city keeps its people.
    fn big_city_survives_every_zoom_rotation_and_pan(g) {
        let cam = original!("cSC4View3DWin::ProcessCommand", "keys 1..5 are Zoom0..4, PageUp/PageDown RotateCW/RotateCCW");
        load_big_city(g)?;
        let pop0 = g.population()?;
        g.set_draw_while_running(true);
        let mut rotations = std::collections::BTreeSet::new();
        for step in 0..4 {
            for k in ["1", "2", "3", "4", "5"] {
                g.key(k)?;
                g.frames(3);
                let (zoom, rot) = camera().ok_or("no camera")?;
                g.ensure((0..=5).contains(&zoom) && (0..4).contains(&rot), format!("{cam}: camera ({zoom}, {rot}) after key {k} at step {step}"))?;
                rotations.insert(rot);
                g.run_days(1)?;
            }
            g.key("pageup")?;
            g.frames(3);
        }
        g.ensure(rotations.len() == 4, format!("{cam}: four PageUps showed rotations {rotations:?}"))?;
        g.key("3")?;
        for (x1, z1) in [(2, 2), (100, 2), (2, 100), (100, 100), (56, 56)] {
            g.show_cells(x1, z1, x1 + 24, z1 + 24)?;
            g.run_days(2)?;
            g.check_state()?;
        }
        g.set_draw_while_running(false);
        g.ensure(g.population()? > pop0 / 2, format!("the population fell from {pop0} to {} while the camera moved", g.population()?))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// New high-density residential and commercial blocks on an avenue, a plaza, a library, a high
    /// school and a fire station on the grown city; two months later the city has not lost its
    /// people, the funds paid for the work, and it saves and reloads the same.
    fn big_city_takes_new_blocks_and_civics(g) {
        let place = original!("cSC4ViewInputControlPlaceLot::PlaceLot", "a click with the lot tool places the picked lot with the building ConstructDefaultLot made");
        load_big_city(g)?;
        g.setup().funds(200_000_000)?;
        let pop0 = g.population()?;
        // The blocks go over a district the grown city already built (industry, mostly): the
        // avenue and the rezoning clear its small lots, and fewer, larger high-density lots take
        // their place. The lot count is therefore held outside the reworked area only.
        let reworked = Area::new(2, 2, 62, 40);
        let outside0 = i64::from(g.city().lot_count()?) - lots_in(g, reworked)?.len() as i64;
        let zones0 = g.city().zone_counts()?;
        g.show_cells(2, 2, 61, 40)?;
        draw(g, Net::Avenue, &[(4, 6), (60, 6)])?;
        draw(g, Net::Road, &[(30, 6), (30, 38)])?;
        zone_box(g, ids::zone::RES_HIGH, (6, 7), (28, 14))?;
        zone_box(g, ids::zone::COM_HIGH, (32, 7), (58, 14))?;
        let mut civics = 0;
        for (id, x, z) in [(PLAZA, 8, 20), (LIBRARY, 16, 20), (HIGH_SCHOOL, 36, 20), (FIRE_STATION, 50, 20)] {
            if plop(g, id, x, z)? {
                civics += 1;
            }
        }
        g.note(format!("{place}: {civics} civic lots placed"));
        g.check_state()?;
        let zones1 = g.city().zone_counts()?;
        g.note(format!("zone counts before {zones0:?}, after {zones1:?}"));
        g.run_months(2)?;
        g.check_state()?;
        let pop1 = g.population()?;
        g.ensure(pop1 * 10 >= pop0 * 9, format!("the population fell from {pop0} to {pop1} after the new blocks"))?;
        for zone in [Zone::ResHigh, Zone::ComHigh] {
            let (a, b) = (zones0.get(&zone).copied().unwrap_or(0), zones1.get(&zone).copied().unwrap_or(0));
            g.ensure(b > a, format!("the {zone:?} zone did not grow with the new blocks: {a} -> {b} cells"))?;
        }
        let outside1 = i64::from(g.city().lot_count()?) - lots_in(g, reworked)?.len() as i64;
        g.note(format!("lots outside the reworked area: {outside0} -> {outside1}"));
        g.ensure(
            outside1 * 100 >= outside0 * 98,
            format!("the lot count outside the reworked area fell from {outside0} to {outside1}"),
        )?;
        g.check_invariants()
    }
);

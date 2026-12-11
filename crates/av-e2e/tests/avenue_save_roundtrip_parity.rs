//! Save -> quit -> load parity: what the game writes is what it reads back, twice in a row.
//! 1. A diverse city built through the UI (roads, rail, zones, power, water, civic lots, taxes, ordinances, a bond) runs two months, is saved, quit and loaded; every metric reads back the same. Taxes are changed and more is built, two more months run and the second round trip reads back the same again.
//! 2. The tax rates, the ordinances and the bond of a fresh city survive a round trip exactly.
//! 3. The bundled big-city save (E2E-Big-City-10y.sc4) is loaded, simulated a month, saved and loaded again with zero drift in population, date, treasury, power, water and services.
//! 4. Two round trips in a row of the big city end in the same state (the reload is a fixed point).
//!    The comparison ignores what the save format does not store: the year-to-date budget amounts and the plumbing building counts. Advisor advices are also excluded, as `Game::check_save_reload` does.

mod common;

use av_e2e::read::Area;
use av_e2e::state::ordinances::OrdinanceId;
use av_e2e::state::{CitySnapshot, Diff, TaxGroup, Wealth};
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{click_cell, draw, find_item, hover_path, lots_in, zone_box};

const FIXTURE: &str = "scenarios/fixtures/E2E-Big-City-10y.sc4";
/// Staged under the regional record's name (see tests/big_city.rs).
const FILE: &str = "City - New City (24).sc4";
const CITY: &str = "E2E Big City";

/// Lot configuration ids (scenarios/lua/catalog.lua).
const WATER_PUMP: u32 = 0x0300_0002;
const CLINIC: u32 = 0x2a27_35a0;
const ELEMENTARY: u32 = 0x89dd_094e;
const LIBRARY: u32 = 0x0a27_2f52;
const POLICE_PRECINCT: u32 = 0x69de_426b;
const FIRE_STATION: u32 = 0xa9dd_1e4c;
const PLAZA: u32 = 0x4a63_5ad2;
/// Every menu a civic or utility lot may sit in.
const LOT_MENUS: [Menu; 7] =
    [Menu::Education, Menu::Health, Menu::Parks, Menu::Police, Menu::Fire, Menu::Water, Menu::Power];
const TOWN: Area = Area { x1: 2, z1: 2, x2: 61, z2: 61 };

/// The numbers a player reads off the city, taken right before a save and right after a load.
#[derive(Debug, PartialEq)]
struct Metrics {
    year: i64,
    month: i64,
    day_number: i64,
    funds: i64,
    population: i64,
    powered_cells: i32,
    watered_cells: i32,
    lots: i32,
    buildings: u32,
    police: i32,
    fire: i32,
    schools: i32,
    hospitals: i32,
    res_tax: Vec<f32>,
    com_tax: Vec<f32>,
    ind_tax: Vec<f32>,
    ordinances_on: Vec<OrdinanceId>,
    borrowed: i64,
    loans: usize,
}

fn metrics(g: &Game) -> Result<Metrics, String> {
    let c = g.city();
    let d = c.date()?;
    let snap = g.snapshot()?;
    let rates =
        |group: TaxGroup| -> Result<Vec<f32>, String> { Wealth::ALL.iter().map(|w| c.tax_rate(group, *w)).collect() };
    let mut on = Vec::new();
    for id in c.ordinance_ids()? {
        if c.ordinance_is_on(id)? {
            on.push(id);
        }
    }
    Ok(Metrics {
        year: d.year,
        month: d.month,
        day_number: d.day_number,
        funds: g.funds()?,
        population: snap.lots.population,
        powered_cells: snap.power.powered_cells,
        watered_cells: snap.water.watered_cells,
        lots: snap.lots.lot_count,
        buildings: snap.lots.building_count,
        police: snap.services.police_stations,
        fire: snap.services.fire_stations,
        schools: snap.services.school_buildings,
        hospitals: snap.services.hospital_buildings,
        res_tax: rates(TaxGroup::Residential)?,
        com_tax: rates(TaxGroup::Commercial)?,
        ind_tax: rates(TaxGroup::Industrial)?,
        ordinances_on: on,
        borrowed: snap.budget.total_borrowed,
        loans: snap.budget.loans.len(),
    })
}

/// Save -> quit -> load of the open city, performed the way a player does it (same steps as tests/big_city_reload_determinism.rs). The load's takeover clears the pauses restored from the save, so the game is paused again before any frame runs.
fn round_trip(g: &Game) -> Result<(), String> {
    let name = g.k.city_name().ok_or("no city name")?;
    g.pause();
    g.k.save_city()?;
    g.k.quit_city()?;
    g.k.load_city(&name)?;
    g.pause();
    g.frames(5);
    Ok(())
}

/// The typed snapshot after a load must equal the one before the save, minus what the original
/// does not save (see the file's doc). Returns the changed fields.
fn drift(before: &CitySnapshot, after: &CitySnapshot) -> Vec<String> {
    let mut before = before.clone();
    before.budget.est_income -= before.budget.ytd_income;
    before.budget.est_expenses -= before.budget.ytd_expenses;
    before.budget.ytd_income = 0;
    before.budget.ytd_expenses = 0;
    before.water.unwatered_buildings = 0;
    before.water.watered_buildings = 0;
    before.diff(after).into_iter().filter(|l| !l.starts_with("sim.paused") && !l.starts_with("mayor.advice")).collect()
}

/// Two loads of the same city must agree field by field, nothing excused but the paused flag and
/// the advisor advices (B0455).
fn drift_between_loads(a: &CitySnapshot, b: &CitySnapshot) -> Vec<String> {
    a.diff(b).into_iter().filter(|l| !l.starts_with("sim.paused") && !l.starts_with("mayor.advice")).collect()
}

/// Plops `id` (found in `LOT_MENUS`) near (x, z), turning the lot until a click places it.
fn plop(g: &Game, id: u32, x: i32, z: i32) -> Result<bool, String> {
    let Some((menu, row)) = find_item(g, id, &LOT_MENUS)? else {
        g.note(format!("0x{id:08x} is in none of the lot menus"));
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

/// The diverse city of the first test: roads, rail, zones, power, water, civic lots, taxes,
/// ordinances and a bond.
fn build_diverse_city(g: &Game) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(80_000_000)?;
    g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
    draw(g, Net::Avenue, &[(4, 20), (60, 20)])?;
    draw(g, Net::Road, &[(4, 40), (60, 40)])?;
    draw(g, Net::Road, &[(30, 20), (30, 40)])?;
    draw(g, Net::Rail, &[(4, 58), (60, 58)])?;
    zone_box(g, ids::zone::RES_MEDIUM, (5, 21), (28, 31))?;
    zone_box(g, ids::zone::COM_MEDIUM, (32, 21), (58, 31))?;
    zone_box(g, ids::zone::IND_MEDIUM, (32, 33), (58, 39))?;
    zone_box(g, ids::zone::RES_HIGH, (5, 33), (28, 39))?;
    plop(g, ids::lot::COAL_POWER.1, 8, 52)?;
    plop(g, ids::lot::WATER_TOWER.1, 22, 52)?;
    plop(g, WATER_PUMP, 26, 52)?;
    draw(g, Net::PowerLine, &[(3, 54), (60, 54)])?;
    draw(g, Net::PowerLine, &[(3, 21), (3, 54)])?;
    draw(g, Net::PowerLine, &[(3, 32), (60, 32)])?;
    draw(g, Net::Pipe, &[(21, 52), (21, 32)])?;
    draw(g, Net::Pipe, &[(5, 32), (58, 32)])?;
    for (id, x, z) in [
        (ELEMENTARY, 12, 14),
        (CLINIC, 22, 14),
        (LIBRARY, 34, 14),
        (POLICE_PRECINCT, 44, 12),
        (FIRE_STATION, 52, 12),
        (PLAZA, 8, 8),
    ] {
        plop(g, id, x, z)?;
    }
    // Taxes, an ordinance and a bond.
    g.setup().tax_rate(TaxGroup::Residential, 9.5)?;
    g.setup().tax_rate(TaxGroup::Commercial, 8.5)?;
    g.setup().tax_rate(TaxGroup::Industrial, 10.5)?;
    g.setup().ordinance_available(OrdinanceId::SMOKE_DETECTORS, true)?;
    g.setup().ordinance_on(OrdinanceId::SMOKE_DETECTORS, true)?;
    g.setup().issue_bond(10_000)?;
    g.check_state()
}

e2e_test!(
    /// Build a diverse city, run two months, save -> quit -> load and compare every metric and the
    /// whole typed snapshot; change the taxes, build more, run two months, and do it again.
    fn diverse_city_survives_two_round_trips_exactly(g) {
        let save = original!("cSC4City::SaveCity", "the save holds the state every simulator reads next");
        let load = original!("cSC4City::LoadCity", "the load restores it, so the city reads as it was saved");
        build_diverse_city(g)?;
        g.run_months(2)?;
        g.pause();
        let snap1 = g.snapshot()?;
        let m1 = metrics(g)?;
        g.note(format!("before the first save: {m1:?}"));
        g.ensure(m1.ordinances_on.contains(&OrdinanceId::SMOKE_DETECTORS), "the ordinance is not on before the first save")?;
        g.ensure(m1.loans == 1, format!("the bond is not listed before the first save: {} loans", m1.loans))?;

        round_trip(g)?;
        let m1b = metrics(g)?;
        g.ensure(m1 == m1b, format!("{save} / {load}: the first round trip changed the metrics:\n before {m1:?}\n after  {m1b:?}"))?;
        let changes = drift(&snap1, &g.snapshot()?);
        g.ensure(changes.is_empty(), format!("{save} / {load}: the first round trip changed the snapshot:\n{}", changes.join("\n")))?;

        // More taxes, more buildings, two more months.
        g.setup().tax_rate(TaxGroup::Residential, 11.0)?;
        g.setup().tax_rate(TaxGroup::Commercial, 7.0)?;
        g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
        zone_box(g, ids::zone::RES_LOW, (5, 42), (28, 50))?;
        draw(g, Net::Road, &[(4, 41), (4, 56)])?;
        plop(g, PLAZA, 40, 46)?;
        g.run_months(2)?;
        g.pause();
        let snap2 = g.snapshot()?;
        let m2 = metrics(g)?;
        g.ensure(m2.day_number > m1.day_number, format!("the date did not move: {m1:?} -> {m2:?}"))?;
        g.ensure(m2.res_tax.iter().all(|r| (r - 11.0).abs() < 0.01), format!("residential taxes {:?}, want 11.0", m2.res_tax))?;

        round_trip(g)?;
        let m2b = metrics(g)?;
        g.ensure(m2 == m2b, format!("{save} / {load}: the second round trip changed the metrics:\n before {m2:?}\n after  {m2b:?}"))?;
        let changes = drift(&snap2, &g.snapshot()?);
        g.ensure(changes.is_empty(), format!("{save} / {load}: the second round trip changed the snapshot:\n{}", changes.join("\n")))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Tax rates, an ordinance and a bond of a fresh city are exactly what they were after a
    /// save -> quit -> load, and the bond's monthly payment keeps being charged.
    fn taxes_ordinances_and_bonds_round_trip(g) {
        let bond = original!("cISC4BudgetSimulator::IssueBond", "issuing a bond records a loan the budget simulator writes and reads back");
        g.enter_new_city()?;
        g.setup().funds(1_000_000)?;
        g.setup().tax_rate(TaxGroup::Residential, 12.0)?;
        g.setup().tax_rate(TaxGroup::Commercial, 6.0)?;
        g.setup().tax_rate(TaxGroup::Industrial, 14.0)?;
        g.setup().ordinance_available(OrdinanceId::SMOKE_DETECTORS, true)?;
        g.setup().ordinance_on(OrdinanceId::SMOKE_DETECTORS, true)?;
        g.setup().issue_bond(20_000)?;
        g.frames(3);
        g.run_months(1)?;
        g.pause();
        let before = metrics(g)?;
        let loans = g.city().loans()?;
        let payments = g.city().monthly_bond_payments()?;
        g.ensure(loans.len() == 1 && payments > 0, format!("{bond}: the bond is not recorded: {loans:?}, payments {payments}"))?;
        round_trip(g)?;
        let after = metrics(g)?;
        g.ensure(before == after, format!("a round trip changed the metrics:\n before {before:?}\n after  {after:?}"))?;
        g.ensure(g.city().loans()? == loans, format!("{bond}: the loans changed: {loans:?} -> {:?}", g.city().loans()?))?;
        g.ensure(g.city().monthly_bond_payments()? == payments, format!("{bond}: the monthly payments changed from {payments} to {}", g.city().monthly_bond_payments()?))?;
        g.ensure(
            after.res_tax.iter().all(|r| (r - 12.0).abs() < 0.01) && after.com_tax.iter().all(|r| (r - 6.0).abs() < 0.01),
            format!("tax rates after the load: {:?} {:?}", after.res_tax, after.com_tax),
        )?;
        g.ensure(after.ordinances_on.contains(&OrdinanceId::SMOKE_DETECTORS), "the ordinance is off after the load")?;
        g.run_months(1)?;
        g.check_state()?;
        g.check_invariants()
    }
);

/// Loads the original's big city and passes its load-time popups, as in tests/big_city.rs.
fn load_big_city(g: &Game) -> Result<(), String> {
    g.load_city_fixture("Timbuktu", FIXTURE, FILE, CITY)?;
    g.k.exec("SetPopupModalDialogsEnabled true");
    g.schedule(av_e2e::input::Script::new().wait(2).close_any_modal().wait(5).close_any_modal().ops())?;
    g.frames(60);
    g.k.exec("SetPopupModalDialogsEnabled false");
    g.pause();
    Ok(())
}

e2e_test!(
    /// The big city the original saved: read as it was saved (2010-1, 18,811 people), simulated a
    /// month, saved by the port and loaded again with the same date, people, funds, power, water
    /// and services, and the whole typed snapshot.
    fn original_big_city_saved_by_the_port_reads_back_the_same(g) {
        let pop = original!("cSC4ResidentialSimulator::GetPopulation", "the residential population is read from the city file");
        let save = original!("cSC4City::SaveCity", "the save holds the state every simulator reads next");
        load_big_city(g)?;
        let d = g.city().date()?;
        g.ensure((d.year, d.month) == (2010, 1), format!("the original saved the city in 2010-1; the port reads {d:?}"))?;
        g.ensure(g.population()? == 18811, format!("{pop}: the original's population is 18811; the port reads {}", g.population()?))?;
        g.run_months(1)?;
        g.pause();
        let snap = g.snapshot()?;
        let before = metrics(g)?;
        g.ensure(before.powered_cells > 0 && before.watered_cells > 0, format!("no power or water a month after the load: {before:?}"))?;
        round_trip(g)?;
        let after = metrics(g)?;
        g.ensure(before == after, format!("{save}: the port's save of the original's city changed the metrics:\n before {before:?}\n after  {after:?}"))?;
        let changes = drift(&snap, &g.snapshot()?);
        g.ensure(changes.is_empty(), format!("{save}: the reload changed the snapshot:\n{}", changes.join("\n")))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Two round trips in a row of the big city: the second load reads exactly what the first
    /// load read, so a reload is a fixed point of save -> load.
    fn big_city_reload_is_a_fixed_point(g) {
        let load = original!("cSC4City::LoadCity", "the load restores what the save wrote, so a second save and load change nothing");
        load_big_city(g)?;
        g.run_months(1)?;
        g.pause();
        round_trip(g)?;
        let first = g.snapshot()?;
        let m1 = metrics(g)?;
        round_trip(g)?;
        let second = g.snapshot()?;
        let m2 = metrics(g)?;
        g.ensure(m1 == m2, format!("{load}: the second round trip changed the metrics:\n first  {m1:?}\n second {m2:?}"))?;
        let changes = drift_between_loads(&first, &second);
        g.ensure(changes.is_empty(), format!("{load}: the second round trip changed the snapshot:\n{}", changes.join("\n")))?;
        g.check_invariants()
    }
);

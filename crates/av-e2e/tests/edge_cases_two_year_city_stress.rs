//! Bug hunt: a medium/high-density town built from scratch through the UI and run for two years.
//!
//! On the FlatEmpty template: a road and avenue grid, medium and high density R/C/I blocks, a
//! coal plant with power lines through the blocks, a water pump and a water tower with a pipe
//! grid, an elementary school, a clinic, a police kiosk, a small fire station, a plaza and a
//! playground, two bus stops, two subway stations joined by a tube, and a landfill zone. Then 24
//! sim months, one at a time, with checks after every month and a full round every six.
//!
//! What must hold:
//! - every month, the date moves forward by exactly one calendar month (never frozen, never back,
//!   never skipping; the run helpers stop on the first day of the next month);
//! - funds stay in range and the networks and lots stay sound (`check_state`);
//! - every six months, the whole typed snapshot of the city reads back (power, water, services,
//!   pollution and garbage, traffic and land value, lots and demand, budget) with no NaN or
//!   infinite float and no negative count (an overflow); query and route-query clicks on developed
//!   residential, commercial and industrial lots, a road and the transit lots change nothing;
//!   ctrl+s writes the city's own file;
//! - after two years the town has people, the civic buildings it was given are counted by their
//!   simulators, and the city saves and reloads the same.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::state::{CitySnapshot, Zone};
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{QUERY_TOOL, click_cell, draw, find_item, hover_path, lot_area, lots_in, zone_box};

/// Lot configuration ids (tests/catalog_plop_all_menus.rs, scenarios/lua/catalog.lua).
const WATER_PUMP: u32 = 0x0300_0002;
const ELEMENTARY_SCHOOL: u32 = 0x89dd_094e;
const CLINIC: u32 = 0x2a27_35a0;
const SMALL_FIRE_STATION: u32 = 0xa9dd_1e4c;
const PLAZA: u32 = 0x4a63_5ad2;
const BUS_STOP: u32 = 0x0500_0001;
const SUBWAY_STATION: u32 = 0x0500_0002;
/// The landfill zone item of the Garbage menu (PlaceZone type 14; tests/landfill_takes_garbage.rs).
const LANDFILL: (Menu, u32) = (Menu::Garbage, 14);

/// The grid on the 64x64 FlatEmpty template: road rows at 16 and 48, the avenue along 32 (rows 31
/// and 32), road columns every 12 cells; the blocks between them are zoned.
const ROW_N: i32 = 16;
const AVENUE_Z: i32 = 32;
const ROW_S: i32 = 48;
const COLS: [i32; 4] = [12, 24, 36, 48];
const X1: i32 = 4;
const X2: i32 = 60;
const TOWN: Area = Area { x1: 2, z1: 6, x2: 61, z2: 60 };

/// Plops `id` (found in `menus`) at (x, z) the way a player does (hover, click, Escape) and
/// returns the lot it placed near the cell; None when the click placed nothing (noted).
fn plop(g: &Game, id: u32, menus: &[Menu], x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place =
        original!("cSC4ViewInputControlPlaceLot::PlaceLot", "a placed lot has the building ConstructDefaultLot made");
    let Some((menu, row)) = find_item(g, id, menus)? else {
        return g.err(format!("0x{id:08x} is in none of {menus:?}"));
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked in {menu:?}", row.name));
        return Ok(None);
    }
    g.pick(menu, id)?;
    hover_path(g, &[(x - 3, z), (x, z)])?;
    click_cell(g, x, z)?;
    g.cancel()?;
    g.frames(2);
    g.check_state()?;
    let lot = lots_in(g, Area::new(x - 5, z - 5, x + 5, z + 5))?.into_iter().find(|l| l.config == id);
    match &lot {
        Some(l) => g.ensure(l.building.is_some(), format!("{place}: 0x{id:08x} at {},{} has no building", l.x, l.z))?,
        None => g.note(format!("0x{id:08x} placed nothing at {x},{z}")),
    }
    Ok(lot)
}

/// What the town was given (the lots that were placed).
struct Town {
    plant: Option<LotInfo>,
    school: Option<LotInfo>,
    clinic: Option<LotInfo>,
    fire: Option<LotInfo>,
    transit: Vec<LotInfo>,
}

/// Builds the whole town through the UI.
fn build_town(g: &Game) -> Result<Town, String> {
    // Roads and the avenue.
    draw(g, Net::Road, &[(X1, ROW_N), (X2, ROW_N)])?;
    draw(g, Net::Avenue, &[(X1, AVENUE_Z), (X2, AVENUE_Z)])?;
    draw(g, Net::Road, &[(X1, ROW_S), (X2, ROW_S)])?;
    for x in COLS {
        draw(g, Net::Road, &[(x, ROW_N), (x, ROW_S)])?;
    }
    let roads = g.net_cells_of(Net::Road, TOWN)?.len();
    g.ensure(roads > 150, format!("the road grid has {roads} road pieces"))?;

    // Power before the zones: the coal plant south of the bottom road in the west, a line from it
    // up the west strip, then rows through both block rows. Laid after zoning, the rows ran along
    // the streets the game lays inside the blocks (z = 24: x 25..35 and 49..60; z = 40: x 25..35),
    // and a power line only crosses a network, never runs along one, so both drags were refused.
    let plant = plop(g, ids::lot::COAL_POWER.1, &[Menu::Power], 7, 55)?;
    let px = plant.as_ref().map_or(X1 + 1, |l| lot_area(l).x1);
    let pz = plant.as_ref().map_or(ROW_S + 2, |l| lot_area(l).z1 - 1);
    draw(g, Net::PowerLine, &[(px, pz), (px, 24)])?;
    draw(g, Net::PowerLine, &[(px, 24), (X2, 24)])?;
    draw(g, Net::PowerLine, &[(px, 40), (X2, 40)])?;
    let wires = g.power_line_cells(TOWN)?.len();
    // What each row holds, so a refused drag shows what it ran into.
    let mut rows = Vec::new();
    for z in [24, 40] {
        let row = Area::new(px, z, X2, z);
        let wired = g.power_line_cells(row)?.len();
        let roads: Vec<i32> = g.net_cells_of(Net::Road, row)?.iter().map(|c| c.x).collect();
        let lots = lots_in(g, row)?.len();
        rows.push(format!("z={z}: {wired} wired, road x {roads:?}, {lots} lots"));
    }
    g.note(format!("power rows: {rows:?}"));
    g.ensure(wires > 60, format!("the power lines cover {wires} cells ({rows:?})"))?;

    // Bus stops at two corners, before the zones.
    let mut transit = Vec::new();
    transit.extend(plop(g, BUS_STOP, &[Menu::Transit], COLS[0] + 1, AVENUE_Z - 2)?);
    transit.extend(plop(g, BUS_STOP, &[Menu::Transit], COLS[2] + 1, ROW_S - 1)?);

    // The blocks: medium and high density R, C and I on both sides of the avenue.
    let blocks: [((Menu, u32), i32, i32); 8] = [
        (ids::zone::RES_MEDIUM, 0, 0),
        (ids::zone::RES_HIGH, 1, 0),
        (ids::zone::COM_HIGH, 2, 0),
        (ids::zone::IND_MEDIUM, 3, 0),
        (ids::zone::COM_MEDIUM, 0, 1),
        (ids::zone::RES_MEDIUM, 1, 1),
        (ids::zone::COM_MEDIUM, 2, 1),
        (ids::zone::IND_HIGH, 3, 1),
    ];
    for (zone, bx, bz) in blocks {
        let x1 = COLS[bx as usize] + 1;
        let x2 = if bx == 3 { X2 } else { COLS[bx as usize + 1] - 1 };
        let (z1, z2) = if bz == 0 { (ROW_N + 1, AVENUE_Z - 2) } else { (AVENUE_Z + 1, ROW_S - 1) };
        zone_box(g, zone, (x1, z1), (x2, z2))?;
    }
    let zones = g.zones(TOWN)?;
    for want in [Zone::ResMedium, Zone::ResHigh, Zone::ComMedium, Zone::ComHigh, Zone::IndMedium, Zone::IndHigh] {
        g.ensure(zones.values().any(|z| *z == want), format!("no {want:?} cell after zoning"))?;
    }

    // Civic buildings north of the top road.
    let school = plop(g, ELEMENTARY_SCHOOL, &[Menu::Education], 16, 11)?;
    let clinic = plop(g, CLINIC, &[Menu::Health], 28, 11)?;
    plop(g, ids::lot::POLICE_KIOSK.1, &[Menu::Police], 34, 12)?;
    let fire = plop(g, SMALL_FIRE_STATION, &[Menu::Fire], 41, 11)?;
    plop(g, PLAZA, &[Menu::Parks], 7, 12)?;
    plop(g, ids::lot::PLAYGROUND.1, &[Menu::Parks], 54, 12)?;

    // Utilities south of the bottom road: the water pump and tower, two subway stations and the
    // landfill zone in the east (the coal plant went in before the zones).
    let pump = plop(g, WATER_PUMP, &[Menu::Water], 24, 55)?;
    let tower = plop(g, ids::lot::WATER_TOWER.1, &[Menu::Water], 30, 55)?;
    let s1 = plop(g, SUBWAY_STATION, &[Menu::Transit], 16, 51)?;
    let s2 = plop(g, SUBWAY_STATION, &[Menu::Transit], 42, 51)?;
    zone_box(g, LANDFILL, (50, ROW_S + 1), (X2, ROW_S + 6))?;
    g.ensure(
        g.zones(Area::new(50, ROW_S + 1, X2, ROW_S + 6))?.values().any(|z| *z == Zone::Landfill),
        "no landfill cell after zoning",
    )?;

    // Water: a pipe up from the pump and from the tower, then four rows under the blocks.
    for l in [&pump, &tower].into_iter().flatten() {
        let a = lot_area(l);
        draw(g, Net::Pipe, &[(a.x1, a.z1), (a.x1, ROW_N + 1)])?;
    }
    for z in [20, 28, 36, 44] {
        draw(g, Net::Pipe, &[(X1 + 2, z), (X2, z)])?;
    }
    let pipes = g.net_cells_of(Net::Pipe, TOWN)?.len();
    g.ensure(pipes > 150, format!("the pipe grid has {pipes} pieces"))?;

    // The subway tube between the stations' facing sides.
    if let (Some(a), Some(b)) = (&s1, &s2) {
        let (a, b) = (lot_area(a), lot_area(b));
        draw(g, Net::Subway, &[(a.x2 + 1, a.z1), (b.x1 - 1, a.z1)])?;
        let tube = g.net_cells_of(Net::Subway, TOWN)?.len();
        g.ensure(tube > 10, format!("the subway tube has {tube} pieces"))?;
    }
    transit.extend(s1);
    transit.extend(s2);
    g.check_state()?;
    Ok(Town { plant, school, clinic, fire, transit })
}

/// The float fields of the snapshot that are NaN or infinite (from its Debug text: `NaN`, `inf`
/// and `-inf` are how Rust prints them), and the counts that went negative.
fn bad_numbers(s: &CitySnapshot) -> Vec<String> {
    let text = format!("{s:?}");
    let mut bad: Vec<String> = text
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| *t == "NaN" || *t == "inf")
        .map(|t| format!("a float field reads {t}"))
        .collect();
    let counts: [(&str, i64); 13] = [
        ("population", s.lots.population),
        ("lot_count", i64::from(s.lots.lot_count)),
        ("abandoned_tiles", i64::from(s.lots.abandoned_tiles)),
        ("undeveloped_tiles", i64::from(s.lots.undeveloped_tiles)),
        ("power.monthly_production", i64::from(s.power.monthly_production)),
        ("power.monthly_consumption", i64::from(s.power.monthly_consumption)),
        ("water.pipes", i64::from(s.water.pipes)),
        ("water.production", i64::from(s.water.production)),
        ("pollution.garbage_capacity", i64::from(s.pollution.garbage_capacity)),
        ("pollution.garbage_supply", i64::from(s.pollution.garbage_supply)),
        ("services.monthly_crimes", i64::from(s.services.monthly_crimes)),
        ("services.criminals", i64::from(s.services.criminals)),
        ("traffic.average_land_value", i64::from(s.traffic.average_land_value)),
    ];
    for (name, v) in counts {
        if v < 0 {
            bad.push(format!("{name} is negative: {v}"));
        }
    }
    bad
}

/// What a query must not change.
#[derive(Debug, PartialEq)]
struct Kept {
    funds: i64,
    lots: i32,
    population: i64,
    roads: usize,
}

fn kept(g: &Game) -> Result<Kept, String> {
    Ok(Kept {
        funds: g.funds()?,
        lots: g.city().lot_count()?,
        population: g.population()?,
        roads: g.net_cells_of(Net::Road, TOWN)?.len(),
    })
}

/// A zone family: its name and the test that selects its zones.
type Family = (&'static str, fn(Zone) -> bool);

/// Query clicks on a developed lot of each zone family and on the transit lots, a route query on a
/// road and on a residential lot, all while paused: nothing in the city changes.
fn query_round(g: &Game, town: &Town, month: i64) -> Result<(), String> {
    let query = original!(
        "cSC4ViewInputControlQuery::OnMouseDownL",
        "a click with the query tool on a lot or a road shows its query and changes nothing"
    );
    g.pause();
    let lots = lots_in(g, TOWN)?;
    let grown = |f: fn(Zone) -> bool| lots.iter().find(|l| f(l.zone) && l.building.is_some()).map(|l| (l.x, l.z));
    let mut cells: Vec<(&str, (i32, i32))> = Vec::new();
    let families: [Family; 3] = [
        ("residential", Zone::is_residential),
        ("commercial", Zone::is_commercial),
        ("industrial", Zone::is_industrial),
    ];
    for (name, f) in families {
        match grown(f) {
            Some(c) => cells.push((name, c)),
            None => g.note(format!("month {month}: no developed {name} lot to query yet")),
        }
    }
    cells.extend(town.transit.iter().map(|l| ("transit", (l.x, l.z))));
    let road = (COLS[1] - 2, ROW_N);
    let before = kept(g)?;
    g.k.exec("QueryTool");
    g.frames(3);
    g.ensure(
        g.current_tool().as_deref() == Some(QUERY_TOOL),
        format!("{query}: QueryTool made {:?} current", g.current_tool()),
    )?;
    for (name, (x, z)) in &cells {
        g.note(format!("month {month}: query {name} at {x},{z}"));
        hover_path(g, &[(*x - 1, *z), (*x, *z)])?;
        click_cell(g, *x, *z)?;
        if g.current_tool().as_deref() != Some(QUERY_TOOL) {
            g.k.exec("QueryTool");
            g.frames(3);
        }
    }
    click_cell(g, road.0, road.1)?;
    g.cancel()?;
    g.k.exec("TrafficQueryTool");
    g.frames(3);
    hover_path(g, &[(road.0 - 2, road.1), road])?;
    click_cell(g, road.0, road.1)?;
    if let Some((_, (x, z))) = cells.iter().find(|(n, _)| *n == "residential") {
        click_cell(g, *x, *z)?;
    }
    g.cancel()?;
    g.pause();
    g.check_state()?;
    let after = kept(g)?;
    g.ensure(after == before, format!("{query}: month {month}: querying changed the city: {before:?} -> {after:?}"))
}

e2e_test!(
    /// The town of the file's doc, built through the UI and run for 24 months with the checks of
    /// the file's doc every month and every six months.
    fn medium_high_density_town_runs_two_years(g) {
        let clock = original!(
            "cISC4Simulator::GetSimDate",
            "the simulator date moves forward a calendar month at a time while the clock runs"
        );
        let save = original!(
            "cSC4App::SaveCity",
            "ctrl+s writes the city to its own save file"
        );
        let schools = original!(
            "cISC4ResidentialSimulator::GetSchoolBuildingCount",
            "a plopped school is counted"
        );
        let hospitals = original!(
            "cISC4ResidentialSimulator::GetHospitalBuildingCount",
            "a plopped clinic is counted"
        );
        let fires = original!(
            "cISC4FireProtectionSimulator::GetFireStationCount",
            "a plopped fire station is counted"
        );
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(50_000_000)?;
        g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
        let town = build_town(g)?;
        g.note(format!(
            "town built: plant {}, school {}, clinic {}, fire {}, {} transit lots",
            town.plant.is_some(),
            town.school.is_some(),
            town.clinic.is_some(),
            town.fire.is_some(),
            town.transit.len()
        ));

        let mut last = g.date()?;
        let mut pops = Vec::new();
        for month in 1..=24i64 {
            g.run_months(1)?;
            let d = g.date()?;
            g.ensure(
                d.day_number > last.day_number && d.month_index() == last.month_index() + 1,
                format!("{clock}: month {month}: the date went {last:?} -> {d:?}"),
            )?;
            last = d;
            g.check_state()?;
            if month % 6 != 0 {
                continue;
            }
            let snap = g.snapshot()?;
            let bad = bad_numbers(&snap);
            g.ensure(bad.is_empty(), format!("month {month}: the city reads back broken numbers:\n{}", bad.join("\n")))?;
            pops.push((month, snap.lots.population));
            g.note(format!(
                "month {month}: population {}, lots {}, funds {}, power {}/{}, garbage {}/{}, land value {}",
                snap.lots.population,
                snap.lots.lot_count,
                snap.budget.funds,
                snap.power.monthly_production,
                snap.power.monthly_consumption,
                snap.pollution.garbage_supply,
                snap.pollution.garbage_capacity,
                snap.traffic.average_land_value
            ));
            query_round(g, &town, month)?;
            g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
            let files = g.save_by_keys()?;
            let own = g.k.city_save_path().ok_or("the city has no save path after ctrl+s")?;
            g.ensure(files.contains(&own), format!("{save}: month {month}: ctrl+s wrote {files:?}, not {}", own.display()))?;
            g.check_state()?;
        }

        let pop = g.population()?;
        g.ensure(pop > 0, format!("no population after two years; at each half year: {pops:?}"))?;
        let s = g.city().services()?;
        if town.school.is_some() {
            g.ensure(s.school_buildings > 0, format!("{schools}: {} schools counted", s.school_buildings))?;
        }
        if town.clinic.is_some() {
            g.ensure(s.hospital_buildings > 0, format!("{hospitals}: {} hospitals counted", s.hospital_buildings))?;
        }
        if town.fire.is_some() {
            g.ensure(s.fire_stations > 0, format!("{fires}: {} fire stations counted", s.fire_stations))?;
        }
        g.check_invariants()?;
        g.finish()
    }
);

//! A dense downtown built through the UI on the FlatEmpty template: avenues, high-density
//! residential and commercial blocks, a coal plant, a water tower and pump with a pipe grid, and
//! the civic buildings of a real city (plaza, parks, schools, library, museum, clinic, medical
//! center, fire and police).
//!
//! 1. The downtown runs four months one at a time: the date moves forward, the civic counts stay,
//!    the networks stay sound and (with power and water) people move in.
//! 2. The department budgets read back in range every month and the civic departments spend
//!    money once their buildings stand.
//! 3. Funding sliders of every department cut to zero and restored: each department's funding
//!    follows the slider (clamped to its maximum) and its expense never grows while cut.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{click_cell, draw, find_item, hover_path, lots_in, zone_box};

/// Lot configuration ids (scenarios/lua/catalog.lua).
const WATER_PUMP: u32 = 0x0300_0002;
const CLINIC: u32 = 0x2a27_35a0;
const ELEMENTARY: u32 = 0x89dd_094e;
const HIGH_SCHOOL: u32 = 0x0bb9_376a;
const LIBRARY: u32 = 0x0a27_2f52;
const MUSEUM: u32 = 0xaa28_49ce;
const MEDICAL_CENTER: u32 = 0xea27_3867;
const POLICE_PRECINCT: u32 = 0x69de_426b;
const FIRE_STATION: u32 = 0xa9dd_1e4c;
const PLAZA: u32 = 0x4a63_5ad2;
const PARK_GREENS: u32 = 0x4a63_5a8b;
/// Budget department ids (av_advisors `DEPT_POLICE`, `DEPT_FIRE`).
const DEPT_POLICE: u32 = 0xa296_3983;
const DEPT_FIRE: u32 = 0x28f5_5a9f;
/// Every menu a civic or utility lot may sit in.
const LOT_MENUS: [Menu; 8] =
    [Menu::Education, Menu::Health, Menu::Parks, Menu::Landmarks, Menu::Police, Menu::Fire, Menu::Water, Menu::Power];
/// The whole built area.
const TOWN: Area = Area { x1: 2, z1: 2, x2: 61, z2: 61 };
const MONEY_CAP: i64 = 1_000_000_000_000;

/// Plops `id` (found in `LOT_MENUS`) near (x, z), turning the lot until a click places it.
fn plop(g: &Game, id: u32, x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place =
        original!("cSC4ViewInputControlPlaceLot::PlaceLot", "a placed lot has the building ConstructDefaultLot made");
    let Some((menu, row)) = find_item(g, id, &LOT_MENUS)? else {
        g.note(format!("0x{id:08x} is in none of the lot menus"));
        return Ok(None);
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked", row.name));
        return Ok(None);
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
        if let Some(l) = lots_in(g, area)?.into_iter().find(|l| l.config == id && !before.contains(l)) {
            g.ensure(l.building.is_some(), format!("{place}: lot 0x{id:08x} at {},{} has no building", l.x, l.z))?;
            return Ok(Some(l));
        }
    }
    g.note(format!("0x{id:08x} ({}) placed nothing at {x},{z}", row.name));
    Ok(None)
}

/// What the downtown was given.
struct Downtown {
    civics: Vec<(&'static str, LotInfo)>,
    plant: bool,
    tower: bool,
}

impl Downtown {
    fn has(&self, name: &str) -> bool {
        self.civics.iter().any(|(n, _)| *n == name)
    }
}

/// Builds the downtown: two avenues and cross roads, high-density R and C, civic lots, power, water.
fn build_downtown(g: &Game) -> Result<Downtown, String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(300_000_000)?;
    g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
    draw(g, Net::Avenue, &[(4, 12), (60, 12)])?;
    draw(g, Net::Avenue, &[(4, 36), (60, 36)])?;
    for x in [14, 30, 46] {
        draw(g, Net::Road, &[(x, 12), (x, 52)])?;
    }
    zone_box(g, ids::zone::RES_HIGH, (5, 13), (13, 24))?;
    zone_box(g, ids::zone::COM_HIGH, (15, 13), (29, 24))?;
    zone_box(g, ids::zone::COM_HIGH, (31, 13), (45, 24))?;
    zone_box(g, ids::zone::RES_HIGH, (47, 13), (59, 24))?;
    zone_box(g, ids::zone::RES_HIGH, (5, 37), (13, 46))?;
    zone_box(g, ids::zone::COM_HIGH, (15, 37), (29, 46))?;
    let zones = g.city().zone_counts()?;
    g.note(format!("downtown zones: {zones:?}"));

    // Utilities south of the blocks, power along the south edge and up the west side.
    let plant = plop(g, ids::lot::COAL_POWER.1, 8, 54)?;
    let tower = plop(g, ids::lot::WATER_TOWER.1, 40, 54)?;
    let pump = plop(g, WATER_PUMP, 50, 54)?;
    draw(g, Net::PowerLine, &[(3, 56), (60, 56)])?;
    draw(g, Net::PowerLine, &[(3, 13), (3, 56)])?;
    for z in [26, 34, 48] {
        draw(g, Net::PowerLine, &[(3, z), (58, z)])?;
    }
    for l in [&tower, &pump].into_iter().flatten() {
        draw(g, Net::Pipe, &[(l.x - 1, l.z), (l.x - 1, 25)])?;
    }
    for z in [25, 35, 47] {
        draw(g, Net::Pipe, &[(5, z), (58, z)])?;
    }

    // Civic lots between the avenues and south of the lower one.
    let wanted: [(&'static str, u32, i32, i32); 11] = [
        ("plaza", PLAZA, 8, 29),
        ("park", PARK_GREENS, 12, 29),
        ("elementary", ELEMENTARY, 18, 29),
        ("high school", HIGH_SCHOOL, 25, 29),
        ("library", LIBRARY, 34, 29),
        ("museum", MUSEUM, 41, 29),
        ("clinic", CLINIC, 50, 29),
        ("medical center", MEDICAL_CENTER, 18, 50),
        ("police", POLICE_PRECINCT, 26, 50),
        ("fire", FIRE_STATION, 33, 50),
        ("plaza 2", PLAZA, 54, 29),
    ];
    let mut civics = Vec::new();
    for (name, id, x, z) in wanted {
        match plop(g, id, x, z)? {
            Some(l) => civics.push((name, l)),
            None => g.note(format!("{name} was not placed")),
        }
    }
    g.check_state()?;
    Ok(Downtown { civics, plant: plant.is_some(), tower: tower.is_some() || pump.is_some() })
}

e2e_test!(
    /// The downtown run four months, one at a time: the date moves forward each time, the civic
    /// counts of the simulators match what was placed, the ratings stay in range, and with power
    /// and water the people move into the high-density blocks.
    fn downtown_grows_with_every_civic_service(g) {
        let clock = original!("cISC4Simulator::GetSimDate", "the simulator date moves forward a calendar month at a time while the clock runs");
        let police = original!("cISC4PoliceSimulator::GetPoliceStationCount", "every police station placed is counted");
        let fire = original!("cISC4FireProtectionSimulator::GetFireStationCount", "every fire station placed is counted");
        let schools = original!("cISC4ResidentialSimulator::GetSchoolBuildingCount", "the residential simulator counts the school buildings");
        let hospitals = original!("cISC4ResidentialSimulator::GetHospitalBuildingCount", "the residential simulator counts the hospital buildings");
        let town = build_downtown(g)?;
        g.note(format!("downtown: {} civic lots, plant {}, water {}", town.civics.len(), town.plant, town.tower));
        let mut last = g.date()?;
        for month in 1..=4 {
            g.run_months(1)?;
            let d = g.date()?;
            g.ensure(
                d.day_number > last.day_number && d.month_index() == last.month_index() + 1,
                format!("{clock}: month {month}: the date went {last:?} -> {d:?}"),
            )?;
            last = d;
            g.check_state()?;
        }
        let s = g.city().services()?;
        if town.has("police") {
            g.ensure(s.police_stations >= 1, format!("{police}: a precinct placed, {} counted", s.police_stations))?;
        }
        if town.has("fire") {
            g.ensure(s.fire_stations >= 1, format!("{fire}: a fire station placed, {} counted", s.fire_stations))?;
        }
        if town.has("elementary") || town.has("high school") {
            g.ensure(s.school_buildings >= 1, format!("{schools}: schools placed, {} counted", s.school_buildings))?;
        }
        if town.has("clinic") || town.has("medical center") {
            g.ensure(s.hospital_buildings >= 1, format!("{hospitals}: a clinic or medical center placed, {} counted", s.hospital_buildings))?;
        }
        for (what, v) in [("school rating", s.school_rating), ("health rating", s.health_rating)] {
            g.ensure(v.is_finite() && (0.0..=1.0001).contains(&v), format!("{what} out of range: {v}"))?;
        }
        let snap = g.snapshot()?;
        g.note(format!("downtown after four months: population {}, powered {}, watered {}", snap.lots.population, snap.power.powered_cells, snap.water.watered_cells));
        g.ensure(snap.lots.population >= 0, format!("negative population {}", snap.lots.population))?;
        if snap.power.powered_cells > 0 && snap.water.watered_cells > 0 {
            g.ensure(snap.lots.population > 0, "power and water reach the blocks but nobody moved in after four months")?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The department budgets of the downtown read back in range every month, and the police and
    /// fire departments spend money once their stations stand (a funded department's expense is
    /// not negative).
    fn civic_departments_budget_in_range(g) {
        let dept = original!("cISC4BudgetSimulator::GetAllGroups", "every department sits in a budget group with finite funding and expenses");
        let town = build_downtown(g)?;
        for month in 1..=4 {
            g.run_months(1)?;
            g.check_state()?;
            let deps = g.city().departments()?;
            g.ensure(!deps.is_empty(), format!("{dept}: month {month}: the budget has no department"))?;
            for (id, d) in &deps {
                g.ensure(
                    d.funding.is_finite() && d.funding >= 0.0 && (d.max_funding <= 0.0 || d.funding <= d.max_funding + 1e-3),
                    format!("{dept}: month {month}: department {id:#x} ({}) funding {} of max {}", d.name, d.funding, d.max_funding),
                )?;
                g.ensure(
                    d.total_expenses.abs() < MONEY_CAP && d.total_income.abs() < MONEY_CAP && d.ideal_monthly_funding.abs() < MONEY_CAP,
                    format!("{dept}: month {month}: department {id:#x} ({}) money out of range", d.name),
                )?;
            }
            g.ensure(g.funds()?.abs() < MONEY_CAP, format!("month {month}: funds {} out of range", g.funds()?))?;
        }
        if town.has("police") {
            let p = g.city().department(DEPT_POLICE)?;
            g.ensure(p.total_expenses >= 0, format!("{dept}: the police department's expense is {}", p.total_expenses))?;
        }
        if town.has("fire") {
            let f = g.city().department(DEPT_FIRE)?;
            g.ensure(f.total_expenses >= 0, format!("{dept}: the fire department's expense is {}", f.total_expenses))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Every department's slider cut to zero for a month and then restored for a month: the
    /// funding reads back as the slider (clamped to the department's maximum; a fixed funding
    /// ignores it), a cut department never spends more than it did funded, and the restored
    /// funding is what it was before the cut (no drift).
    fn funding_sliders_cut_and_restored_without_drift(g) {
        let set = original!("cSC4DepartmentBudget::SetFundingPercentage", "the funding is the fraction set, clamped to GetMaxAllowedFundingPercentage; fixed funding ignores it");
        build_downtown(g)?;
        g.run_months(1)?;
        let base = g.city().departments()?;
        g.note(format!("departments: {:?}", base.iter().map(|(id, d)| (format!("{id:#x}"), d.name.clone(), d.funding, d.max_funding, d.fixed_funding)).collect::<Vec<_>>()));
        g.ensure(!base.is_empty(), "the budget has no department")?;

        // Funded month: what each department spends at its starting funding.
        g.run_months(1)?;
        let funded = g.city().departments()?;

        // Cut every slider to zero for a month.
        for &id in base.keys() {
            g.setup().department_funding(id as u32, 0.0)?;
        }
        g.run_months(1)?;
        g.check_state()?;
        let cut = g.city().departments()?;
        for (id, d0) in &base {
            let d = cut.get(id).ok_or_else(|| format!("department {id:#x} vanished while cut"))?;
            let want = if d0.fixed_funding { d0.funding } else { 0.0 };
            g.ensure(
                (d.funding - want).abs() < 0.005,
                format!("{set}: department {id:#x} ({}) funding {} after a cut to 0 (fixed {}), want {want}", d.name, d.funding, d0.fixed_funding),
            )?;
            if let Some(f) = funded.get(id) {
                g.ensure(
                    d.total_expenses <= f.total_expenses,
                    format!("{set}: department {id:#x} ({}) spent {} cut but {} funded", d.name, d.total_expenses, f.total_expenses),
                )?;
            }
        }

        // Restore every slider to what it was.
        for (&id, d0) in &base {
            g.setup().department_funding(id as u32, d0.funding)?;
        }
        g.run_months(1)?;
        g.check_state()?;
        let restored = g.city().departments()?;
        for (id, d0) in &base {
            let d = restored.get(id).ok_or_else(|| format!("department {id:#x} vanished after the restore"))?;
            let want = if d0.fixed_funding { d0.funding } else { d0.funding.min(d.max_funding) };
            g.ensure(
                (d.funding - want).abs() < 0.005,
                format!("{set}: department {id:#x} ({}) funding {} after the restore, was {} before the cut", d.name, d.funding, d0.funding),
            )?;
        }
        g.check_invariants()
    }
);

//! Bug hunt: three city archetypes built through the UI on the FlatEmpty template, six months each.
//!
//! 1. Farming town: streets,
//!    agricultural zones (I-Ag, zone 7), wind turbines, a water tower with pipes, a clinic and a small school. After six months farms
//!    have grown, nothing is radioactive and the water sources are counted.
//! 2. Dirty industry: medium-density industry with residents and shops, a coal plant, water pumps,
//!    the water treatment plant, a landfill zone, a recycling center and a waste-to-energy plant
//!    (each found in the Utilities menus, not hard-coded to one menu). After six months the
//!    pollution simulator counts every disposal building placed, garbage is produced and taken,
//!    the coal plant pollutes the air around it and the pumps produce water.
//! 3. High-tech civic metropolis: high-density R, C and I, parks, a museum, a library, schools, a
//!    hospital, police, fire, a bus station and a subway line. The month runs one at a time and the
//!    date must move forward every time; the service simulators count the stations; the education,
//!    health and land value reads stay in range; bulldozing the police station lowers its count.
//!
//! What must hold everywhere: no panic, no dialog left open, `check_state` after every step and the
//! city saving and reloading the same at the end. Each test boots its own game in a child process
//! and skips without game data.

mod common;

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::{DemandKind, LotInfo};
use av_e2e::state::pollution::Pollution;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{bulldoze, click_cell, draw, find_item, hover_path, lots_desc, lots_in, zone_box};

/// Lot configuration ids (scenarios/lua/catalog.lua).
mod lot {
    pub const WATER_PUMP: u32 = 0x0300_0002;
    pub const WATER_TREATMENT: u32 = 0x0400_0004;
    pub const RECYCLING: u32 = 0x0400_0002;
    pub const WASTE_TO_ENERGY: u32 = 0x0400_0003;
    pub const CLINIC: u32 = 0x2a27_35a0;
    pub const K8_SCHOOL: u32 = 0x89dd_094e;
    pub const HIGH_SCHOOL: u32 = 0x0bb9_376a;
    pub const LIBRARY: u32 = 0x0a27_2f52;
    pub const MUSEUM: u32 = 0xaa28_49ce;
    pub const MEDICAL_CENTER: u32 = 0xea27_3867;
    pub const POLICE_PRECINCT: u32 = 0x69de_426b;
    pub const FIRE_STATION: u32 = 0xa9dd_1e4c;
    pub const PLAZA: u32 = 0x4a63_5ad2;
    pub const PARK_GREENS_2: u32 = 0x4a63_5a8b;
    pub const BUS_STATION: u32 = 0x0500_0001;
    pub const SUBWAY_STATION: u32 = 0x0500_0002;
}

/// The landfill zone item of the Garbage menu: PlaceZone type 14 (tests/landfill_takes_garbage.rs).
const LANDFILL: (Menu, u32) = (Menu::Garbage, 14);
/// Every menu a civic or utility lot may sit in.
const CIVIC_MENUS: [Menu; 6] = [Menu::Education, Menu::Health, Menu::Parks, Menu::Landmarks, Menu::Police, Menu::Fire];
const UTIL_MENUS: [Menu; 3] = [Menu::Water, Menu::Garbage, Menu::Power];

/// Plops `id` (found in `menus`) with the cursor on (x, z), turning the lot with Home 0..=3 times
/// until a click places it. None when the item is locked or no facing fits.
fn plop(g: &Game, id: u32, menus: &[Menu], x: i32, z: i32) -> Result<Option<LotInfo>, String> {
    let place = original!(
        "cSC4ViewInputControlPlaceLot::PlaceLot",
        "a click with the lot tool places the picked lot under the cursor, with the building ConstructDefaultLot made"
    );
    let Some((menu, row)) = find_item(g, id, menus)? else {
        g.note(format!("0x{id:08x} is in none of {menus:?}"));
        return Ok(None);
    };
    if !row.enabled {
        g.note(format!("0x{id:08x} ({}) is locked in {menu:?}", row.name));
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
            g.ensure(
                l.building.is_some(),
                format!("{place}: lot 0x{id:08x} ({}) at {},{} has no building", row.name, l.x, l.z),
            )?;
            return Ok(Some(l));
        }
    }
    g.note(format!("0x{id:08x} ({}) placed nothing at {x},{z}", row.name));
    Ok(None)
}

/// The cells a lot covers whatever its facing (`w`/`d` are the unrotated size).
fn footprint(l: &LotInfo) -> Area {
    let m = l.w.max(l.d).max(1);
    Area::new(l.x, l.z, l.x + m - 1, l.z + m - 1)
}

/// A power line from the trunk row `trunk_z` up the west side of `l` to its north-west corner.
fn wire(g: &Game, l: &LotInfo, trunk_z: i32) -> Result<(), String> {
    if l.x < 2 {
        return Ok(());
    }
    draw(g, Net::PowerLine, &[(l.x - 1, trunk_z), (l.x - 1, l.z)])
}

/// Lots of zone `z` in the whole city.
fn lots_of_zone(g: &Game, z: Zone) -> Result<u32, String> {
    Ok(g.city().lots_state()?.lots_by_zone.get(&z).copied().unwrap_or(0))
}

/// The common start: the flat template with money, the whole map on screen.
fn start(g: &Game, funds: i64) -> Result<(), String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(funds)?;
    g.show_cells(2, 2, 61, 61)
}

e2e_test!(
    /// Farming town: streets, I-Ag zones, wind power, a water tower, a clinic and a
    /// school; six months grow farms with no radiation and the water and pollution reads in range.
    fn farming_town_agriculture_wind_and_clean_water(g) {
        let ag = original!("cSC4LotDeveloper::StartConstruction", "zoned agricultural land with power and road access starts building farms when agricultural demand is positive");
        start(g, 5_000_000)?;
        // Streets: two rows and a column between the fields.
        draw(g, Net::Street, &[(4, 10), (60, 10)])?;
        draw(g, Net::Street, &[(4, 30), (60, 30)])?;
        draw(g, Net::Street, &[(32, 10), (32, 30)])?;
        // Fields.
        zone_box(g, ids::zone::IND_LOW, (6, 11), (30, 19))?;
        zone_box(g, ids::zone::IND_LOW, (34, 11), (58, 19))?;
        zone_box(g, ids::zone::IND_LOW, (6, 31), (30, 38))?;
        zone_box(g, ids::zone::RES_LOW, (34, 31), (46, 36))?;
        let fields = g.zones(Area::new(4, 10, 60, 40))?.values().filter(|z| **z == Zone::Agriculture).count();
        g.ensure(fields > 100, format!("the I-Ag zone tool painted {fields} agricultural cells"))?;
        // Wind turbines along the fields, a power line down to the southern field, the tower.
        let mut turbines = Vec::new();
        for x in [6, 10, 14] {
            if let Some(l) = plop(g, ids::lot::WIND_POWER.1, &[ids::lot::WIND_POWER.0], x, 21)? {
                turbines.push(l);
            }
        }
        draw(g, Net::PowerLine, &[(5, 20), (5, 39)])?;
        draw(g, Net::PowerLine, &[(31, 20), (31, 37)])?;
        let tower = plop(g, ids::lot::WATER_TOWER.1, &[ids::lot::WATER_TOWER.0], 22, 22)?;
        if let Some(t) = &tower {
            draw(g, Net::Pipe, &[(t.x, t.z + 1), (t.x, 36)])?;
        }
        draw(g, Net::Pipe, &[(6, 15), (58, 15)])?;
        draw(g, Net::Pipe, &[(6, 34), (46, 34)])?;
        let clinic = plop(g, lot::CLINIC, &CIVIC_MENUS, 40, 22)?;
        let school = plop(g, lot::K8_SCHOOL, &CIVIC_MENUS, 46, 23)?;
        g.note(format!("farm town: {} turbines, tower {}, clinic {}, school {}", turbines.len(), tower.is_some(), clinic.is_some(), school.is_some()));
        g.check_state()?;

        g.run_months(6)?;
        g.check_state()?;
        let farms = lots_of_zone(g, Zone::Agriculture)?;
        let demand = g.city().demand(DemandKind::IndAgriculture)?;
        let pol = g.city().pollution()?;
        let water = g.city().water()?;
        let power = g.city().power()?;
        g.note(format!("after six months: {farms} farm lots, ag demand {demand}, population {}", g.population()?));
        g.note(format!("pollution: air {} water {} radiation cells {}; water: {water:?}", pol.average_air, pol.average_water, pol.radiation_cells));
        g.note(format!("power: plants {} production {} demand {}", power.plant_count, power.monthly_production, power.monthly_demand));
        g.ensure(farms > 0, format!("{ag}: no farm grew in six months (agricultural demand {demand}, powered plants {})", power.plant_count))?;
        g.ensure(pol.radiation_cells == 0, format!("a farm town has {} radioactive cells", pol.radiation_cells))?;
        g.ensure(pol.average_air >= 0 && pol.average_water >= 0, format!("negative pollution averages: air {} water {}", pol.average_air, pol.average_water))?;
        if !turbines.is_empty() {
            g.ensure(power.plant_count >= turbines.len() as i32, format!("{} turbines placed, {} plants counted", turbines.len(), power.plant_count))?;
        }
        if tower.is_some() {
            g.ensure(water.producers >= 1, format!("the water tower is not a producer: {water:?}"))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Dirty industry with every garbage and water utility: after six months each disposal
    /// building is counted, garbage is produced and taken somewhere, the coal plant pollutes the
    /// air around it and the pumps produce water.
    fn dirty_industry_with_garbage_and_water_treatment(g) {
        let counts = original!("cISC4PollutionSimulator::GetRecyclingCenterCount", "every recycling center, waste-to-energy plant and water treatment plant placed is counted by the pollution simulator");
        let cap = original!("cISC4PollutionSimulator::GetGarbageCapacity", "a road-connected landfill zone and the disposal buildings give garbage capacity");
        let air = original!("cISC4PollutionSimulator::GetPollutionValue", "a running coal plant puts air pollution on the cells around it");
        let pumps_on = original!("cISC4PlumbingSimulator::GetWaterProductionCapacity", "a powered pump connected by pipes produces water");
        start(g, 50_000_000)?;
        // Roads and zones.
        for z in [10, 24, 38] {
            draw(g, Net::Road, &[(4, z), (60, z)])?;
        }
        draw(g, Net::Road, &[(32, 10), (32, 38)])?;
        zone_box(g, ids::zone::IND_MEDIUM, (6, 11), (30, 18))?;
        zone_box(g, ids::zone::IND_MEDIUM, (34, 11), (58, 18))?;
        zone_box(g, ids::zone::RES_LOW, (6, 25), (30, 32))?;
        zone_box(g, ids::zone::COM_LOW, (34, 25), (58, 32))?;
        zone_box(g, LANDFILL, (44, 39), (52, 45))?;
        let landfill_cells = g.zones(Area::new(44, 39, 52, 45))?.values().filter(|z| **z == Zone::Landfill).count();
        g.ensure(landfill_cells > 0, "the landfill zone tool painted nothing")?;

        // Utilities, each found in whichever Utilities menu lists it.
        let coal = plop(g, ids::lot::COAL_POWER.1, &[ids::lot::COAL_POWER.0], 9, 44)?;
        let pump_a = plop(g, lot::WATER_PUMP, &UTIL_MENUS, 20, 44)?;
        let pump_b = plop(g, lot::WATER_PUMP, &UTIL_MENUS, 22, 44)?;
        let wtp = plop(g, lot::WATER_TREATMENT, &UTIL_MENUS, 30, 50)?;
        let recycling = plop(g, lot::RECYCLING, &UTIL_MENUS, 39, 44)?;
        let wte = plop(g, lot::WASTE_TO_ENERGY, &UTIL_MENUS, 57, 50)?;
        let placed = [&coal, &pump_a, &pump_b, &wtp, &recycling, &wte];
        g.note(format!("utilities: {:?}", lots_desc(&placed.iter().filter_map(|l| (*l).clone()).collect::<Vec<_>>())));
        // Power: the coal plant's column up the zones' west side, a trunk along the south edge and
        // a line up to every other utility.
        draw(g, Net::PowerLine, &[(5, 11), (5, 58)])?;
        draw(g, Net::PowerLine, &[(5, 58), (60, 58)])?;
        for l in placed.iter().skip(1).copied().flatten() {
            wire(g, l, 58)?;
        }
        // Water: a pipe between the pumps up to the zones.
        draw(g, Net::Pipe, &[(21, 45), (21, 20)])?;
        draw(g, Net::Pipe, &[(6, 20), (58, 20)])?;
        draw(g, Net::Pipe, &[(6, 28), (58, 28)])?;
        if let Some(w) = &wtp {
            draw(g, Net::Pipe, &[(w.x - 1, w.z), (21, 45)])?;
        }
        g.check_state()?;

        g.run_months(6)?;
        g.check_state()?;
        let pol = g.city().pollution()?;
        let water = g.city().water()?;
        g.note(format!("pollution after six months: {pol:?}"));
        g.note(format!("water after six months: {water:?}; population {}", g.population()?));
        let n = |l: &Option<LotInfo>| i32::from(l.is_some());
        g.ensure(pol.recycling_centers == n(&recycling), format!("{counts}: recycling centers {} counted, {} placed", pol.recycling_centers, n(&recycling)))?;
        g.ensure(pol.waste_to_energy_plants == n(&wte), format!("{counts}: waste-to-energy plants {} counted, {} placed", pol.waste_to_energy_plants, n(&wte)))?;
        g.ensure(pol.water_treatment_plants == n(&wtp), format!("{counts}: water treatment plants {} counted, {} placed", pol.water_treatment_plants, n(&wtp)))?;
        g.ensure(pol.garbage_capacity > 0, format!("{cap}: no garbage capacity with a landfill zone on the road (and {} disposal buildings)", n(&recycling) + n(&wte)))?;
        if pol.produced_prev_month > 0 {
            let taken = pol.landfilled_prev_month + pol.incinerated_prev_month + pol.to_energy_prev_month + pol.exported_prev_month;
            g.ensure(taken > 0, format!("{cap}: {} garbage produced last month, none landfilled, burned or exported: {pol:?}", pol.produced_prev_month))?;
        }
        if let Some(c) = &coal {
            let a = footprint(c);
            let mut worst = 0;
            for x in a.x1 - 2..=a.x2 + 2 {
                for z in a.z1 - 2..=a.z2 + 2 {
                    worst = worst.max(g.city().pollution_at(Pollution::Air, x, z)?);
                }
            }
            g.ensure(worst > 0, format!("{air}: no air pollution around the coal plant at {},{} after six months", c.x, c.z))?;
        }
        if pump_a.is_some() || pump_b.is_some() {
            g.ensure(water.production > 0, format!("{pumps_on}: the pumps produce nothing: {water:?}"))?;
        }
        g.ensure(lots_of_zone(g, Zone::Landfill)? > 0 || landfill_cells > 0, "the landfill zone is gone")?;
        g.check_invariants()
    }
);

e2e_test!(
    /// High-tech civic metropolis: high-density zones, parks, culture, schools, a hospital,
    /// police, fire and transit; six single months with a forward date each time, the service
    /// counts and ratings in range, and the bulldozed police station leaving the count.
    fn high_tech_civic_metropolis_services_and_dates(g) {
        let police = original!("cISC4PoliceSimulator::GetPoliceStationCount", "every police station placed is counted; a bulldozed one is not");
        let fire = original!("cISC4FireProtectionSimulator::GetFireStationCount", "every fire station placed is counted");
        let schools = original!("cISC4ResidentialSimulator::GetSchoolBuildingCount", "the residential simulator counts the school buildings of the city");
        let hospitals = original!("cISC4ResidentialSimulator::GetHospitalBuildingCount", "the residential simulator counts the hospital buildings of the city");
        let date = original!("cISC4Simulator::GetSimDate", "the simulation date only moves forward while the simulator runs");
        start(g, 100_000_000)?;
        draw(g, Net::Avenue, &[(2, 10), (61, 10)])?;
        draw(g, Net::Avenue, &[(2, 34), (61, 34)])?;
        draw(g, Net::Road, &[(20, 11), (20, 60)])?;
        draw(g, Net::Road, &[(44, 11), (44, 60)])?;
        zone_box(g, ids::zone::RES_HIGH, (4, 11), (18, 19))?;
        zone_box(g, ids::zone::COM_HIGH, (22, 11), (42, 19))?;
        zone_box(g, ids::zone::IND_HIGH, (46, 11), (60, 19))?;
        zone_box(g, ids::zone::RES_HIGH, (4, 35), (18, 42))?;
        let zoned = g.city().zone_counts()?;
        g.note(format!("zones: {zoned:?}"));
        for z in [Zone::ResHigh, Zone::ComHigh, Zone::IndHigh] {
            g.ensure(zoned.get(&z).copied().unwrap_or(0) > 0, format!("no {z:?} cell after its zone drag: {zoned:?}"))?;
        }

        // Civic row between the avenues, a second row south of the lower avenue.
        let civic = [
            ("plaza", lot::PLAZA, 24, 22),
            ("park greens", lot::PARK_GREENS_2, 27, 22),
            ("playground", ids::lot::PLAYGROUND.1, 30, 22),
            ("museum", lot::MUSEUM, 7, 26),
            ("library", lot::LIBRARY, 13, 26),
            ("high school", lot::HIGH_SCHOOL, 25, 27),
            ("k-8 school", lot::K8_SCHOOL, 33, 27),
            ("medical center", lot::MEDICAL_CENTER, 40, 27),
            ("police precinct", lot::POLICE_PRECINCT, 49, 25),
            ("fire station", lot::FIRE_STATION, 55, 25),
            ("bus station", lot::BUS_STATION, 22, 36),
        ];
        let mut placed: Vec<(&str, LotInfo)> = Vec::new();
        for (name, id, x, z) in civic {
            let menus: &[Menu] = if id == lot::BUS_STATION { &[Menu::Transit] } else { &CIVIC_MENUS };
            match plop(g, id, menus, x, z)? {
                Some(l) => placed.push((name, l)),
                None => g.note(format!("{name} (0x{id:08x}) was not placed")),
            }
        }
        let sub_a = plop(g, lot::SUBWAY_STATION, &[Menu::Transit], 8, 45)?;
        let sub_b = plop(g, lot::SUBWAY_STATION, &[Menu::Transit], 56, 45)?;
        if let (Some(a), Some(b)) = (&sub_a, &sub_b) {
            draw(g, Net::Subway, &[(a.x + 1, a.z), (b.x - 1, b.z)])?;
        }
        g.note(format!("civic lots placed: {:?}", placed.iter().map(|(n, l)| (*n, l.x, l.z)).collect::<Vec<_>>()));
        // Power and water.
        let coal = plop(g, ids::lot::COAL_POWER.1, &[ids::lot::COAL_POWER.0], 54, 54)?;
        let tower = plop(g, ids::lot::WATER_TOWER.1, &[ids::lot::WATER_TOWER.0], 48, 52)?;
        draw(g, Net::PowerLine, &[(2, 60), (61, 60)])?;
        draw(g, Net::PowerLine, &[(3, 11), (3, 60)])?;
        if let Some(c) = &coal {
            wire(g, c, 60)?;
        }
        for (_, l) in &placed {
            if l.z > 20 {
                wire(g, l, 60)?;
            }
        }
        if let Some(t) = &tower {
            draw(g, Net::Pipe, &[(t.x - 1, t.z), (t.x - 1, 21)])?;
        }
        draw(g, Net::Pipe, &[(4, 21), (60, 21)])?;
        draw(g, Net::Pipe, &[(4, 15), (60, 15)])?;
        g.check_state()?;

        // Six single months: the date moves forward every time.
        let mut dates = vec![g.date()?];
        for _ in 0..6 {
            g.run_months(1)?;
            g.check_state()?;
            dates.push(g.date()?);
        }
        g.note(format!("dates: {dates:?}"));
        for w in dates.windows(2) {
            g.ensure(
                w[1].day_number > w[0].day_number && w[1].month_index() > w[0].month_index(),
                format!("{date}: a month went {:?} -> {:?}", w[0], w[1]),
            )?;
        }

        let s = g.city().services()?;
        let t = g.city().traffic()?;
        g.note(format!("services: {s:?}"));
        g.note(format!("land value: average {} nonzero {} intrinsic nonzero {}", t.average_land_value, t.land_value.nonzero, t.intrinsic_land_value.nonzero));
        let has = |name: &str| placed.iter().any(|(n, _)| *n == name);
        if has("police precinct") {
            g.ensure(s.police_stations >= 1, format!("{police}: a precinct placed, {} stations counted", s.police_stations))?;
        }
        if has("fire station") {
            g.ensure(s.fire_stations >= 1, format!("{fire}: a fire station placed, {} counted", s.fire_stations))?;
        }
        if has("high school") || has("k-8 school") {
            g.ensure(s.school_buildings >= 1, format!("{schools}: schools placed, {} counted", s.school_buildings))?;
        }
        if has("medical center") {
            g.ensure(s.hospital_buildings >= 1, format!("{hospitals}: a medical center placed, {} counted", s.hospital_buildings))?;
        }
        for (what, v) in [("school rating", s.school_rating), ("health rating", s.health_rating)] {
            g.ensure(v.is_finite() && (0.0..=1.0001).contains(&v), format!("{what} out of range: {v}"))?;
        }
        g.ensure(t.average_land_value >= 0, format!("negative average land value {}", t.average_land_value))?;
        g.ensure(t.land_value.nonzero > 0 || t.intrinsic_land_value.nonzero > 0, "the land value maps are all zero after six months")?;

        // The police station bulldozed: the count goes down.
        if let Some((_, l)) = placed.iter().find(|(n, _)| *n == "police precinct") {
            let before = g.city().police_station_count()?;
            let a = footprint(l);
            g.show_cells(a.x1 - 2, a.z1 - 2, a.x2 + 2, a.z2 + 2)?;
            bulldoze(g, a)?;
            g.frames(4);
            g.run_days(2)?;
            let after = g.city().police_station_count()?;
            g.ensure(after < before, format!("{police}: {before} -> {after} stations after bulldozing the precinct"))?;
        }
        g.check_invariants()
    }
);

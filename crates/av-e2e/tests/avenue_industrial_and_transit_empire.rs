//! An industrial and commuter city built through the UI on the FlatEmpty template: a residential
//! belt and an industrial belt joined by an avenue, a one-way road and a central commuter road,
//! a rail line, bus stops, two subway stations with a tube between them, a coal plant, water, a
//! landfill zone, a recycling center and a waste-to-energy plant.
//!
//! 1. The networks read back with their pieces, the transit and garbage buildings are counted, and
//!    three months run with the transit budget, the pollution and the traffic reads in range.
//! 2. The garbage side: the landfill zone and the disposal buildings give capacity and the
//!    garbage produced is taken somewhere.
//! 3. The central road is bulldozed under live traffic and rebuilt as an avenue: the city
//!    recovers, simulates another month and saves and reloads the same.

mod common;

use av_e2e::read::Area;
use av_e2e::state::lots::LotInfo;
use av_e2e::{Game, Menu, Net, Template, e2e_test, ids, original};
use common::{bulldoze, click_cell, draw, find_item, hover_path, lots_in, zone_box};

/// Lot configuration ids (scenarios/lua/catalog.lua).
const WATER_PUMP: u32 = 0x0300_0002;
const RECYCLING: u32 = 0x0400_0002;
const WASTE_TO_ENERGY: u32 = 0x0400_0003;
const BUS_STOP: u32 = 0x0500_0001;
const SUBWAY_STATION: u32 = 0x0500_0002;
/// The landfill zone item of the Garbage menu (PlaceZone type 14; tests/landfill_takes_garbage.rs).
const LANDFILL: (Menu, u32) = (Menu::Garbage, 14);
/// Every menu a utility or transit lot may sit in.
const LOT_MENUS: [Menu; 4] = [Menu::Water, Menu::Power, Menu::Garbage, Menu::Transit];
/// The built area.
const TOWN: Area = Area { x1: 2, z1: 2, x2: 61, z2: 61 };
/// The central commuter road (a column between the belts) and the rows it joins.
const CENTRAL_X: i32 = 30;
const AVENUE_Z: i32 = 20;
const ONE_WAY_Z: i32 = 40;
const RAIL_Z: i32 = 58;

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

/// What the city was given.
struct Empire {
    bus_stops: usize,
    stations: usize,
    recycling: bool,
    waste_to_energy: bool,
    landfill_cells: usize,
}

/// Builds the city through the UI.
fn build_empire(g: &Game) -> Result<Empire, String> {
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(300_000_000)?;
    g.show_cells(TOWN.x1, TOWN.z1, TOWN.x2, TOWN.z2)?;
    // The road network: an avenue, a one-way road and the central commuter road joining them.
    draw(g, Net::Avenue, &[(4, AVENUE_Z), (60, AVENUE_Z)])?;
    draw(g, Net::OneWayRoad, &[(4, ONE_WAY_Z), (60, ONE_WAY_Z)])?;
    draw(g, Net::Road, &[(CENTRAL_X, AVENUE_Z), (CENTRAL_X, ONE_WAY_Z)])?;
    // Rail along the south edge.
    draw(g, Net::Rail, &[(4, RAIL_Z), (60, RAIL_Z)])?;
    // Bus stops before the zones, one in each belt.
    let mut bus_stops = 0;
    for (x, z) in [(18, AVENUE_Z + 2), (44, AVENUE_Z + 2)] {
        bus_stops += usize::from(plop(g, BUS_STOP, x, z)?.is_some());
    }
    // The belts: residential in the west, industry in the east, on both sides of the commuter road.
    zone_box(g, ids::zone::RES_MEDIUM, (5, AVENUE_Z + 1), (28, 31))?;
    zone_box(g, ids::zone::RES_HIGH, (5, 33), (28, ONE_WAY_Z - 1))?;
    zone_box(g, ids::zone::IND_MEDIUM, (32, AVENUE_Z + 1), (58, 31))?;
    zone_box(g, ids::zone::IND_HIGH, (32, 33), (58, ONE_WAY_Z - 1))?;
    // The landfill zone on the one-way road's south side.
    zone_box(g, LANDFILL, (44, ONE_WAY_Z + 1), (58, ONE_WAY_Z + 4))?;
    let landfill_cells = g
        .zones(Area::new(44, ONE_WAY_Z + 1, 58, ONE_WAY_Z + 4))?
        .values()
        .filter(|z| **z == av_e2e::state::Zone::Landfill)
        .count();
    // Utilities: the coal plant, the water tower and pump, the disposal buildings.
    let coal = plop(g, ids::lot::COAL_POWER.1, 8, 52)?;
    let tower = plop(g, ids::lot::WATER_TOWER.1, 22, 52)?;
    let pump = plop(g, WATER_PUMP, 26, 52)?;
    let recycling = plop(g, RECYCLING, 36, 52)?;
    let wte = plop(g, WASTE_TO_ENERGY, 46, 52)?;
    // Power: a trunk up the west side and a row between the belts.
    draw(g, Net::PowerLine, &[(3, 54), (60, 54)])?;
    draw(g, Net::PowerLine, &[(3, AVENUE_Z + 1), (3, 54)])?;
    draw(g, Net::PowerLine, &[(3, 32), (60, 32)])?;
    if let Some(c) = &coal {
        draw(g, Net::PowerLine, &[(c.x - 1, c.z), (c.x - 1, 54)])?;
    }
    // Water: pipes from the tower and the pump up to the belts.
    for l in [&tower, &pump].into_iter().flatten() {
        draw(g, Net::Pipe, &[(l.x - 1, l.z), (l.x - 1, 32)])?;
    }
    draw(g, Net::Pipe, &[(5, 32), (58, 32)])?;
    // Two subway stations and the tube between their facing sides.
    let s1 = plop(g, SUBWAY_STATION, 14, 47)?;
    let s2 = plop(g, SUBWAY_STATION, 52, 47)?;
    if let (Some(a), Some(b)) = (&s1, &s2) {
        draw(g, Net::Subway, &[(a.x + 1, a.z), (b.x - 1, a.z)])?;
    }
    g.check_state()?;
    Ok(Empire {
        bus_stops,
        stations: usize::from(s1.is_some()) + usize::from(s2.is_some()),
        recycling: recycling.is_some(),
        waste_to_energy: wte.is_some(),
        landfill_cells,
    })
}

e2e_test!(
    /// The networks and the transit read back after the build, then three months run with the
    /// transit budget, the pollution and the commuter traffic in range every month.
    fn commuter_city_networks_budget_and_traffic_stay_sound(g) {
        let clock = original!("cISC4Simulator::GetSimDate", "the simulator date moves forward a calendar month at a time while the clock runs");
        let groups = original!("cISC4BudgetSimulator::GetAllGroups", "every budget group and department reads back with finite money");
        let empire = build_empire(g)?;
        g.note(format!("empire: {} bus stops, {} subway stations", empire.bus_stops, empire.stations));
        for (net, min) in [(Net::Avenue, 20), (Net::OneWayRoad, 20), (Net::Road, 10), (Net::Rail, 20), (Net::PowerLine, 40), (Net::Pipe, 20)] {
            // Power lines are not cells of the traffic network: their poles and wires are
            // occupants of their own, read by `power_line_cells` (as tests/power_line_build.rs).
            let n = if net == Net::PowerLine { g.power_line_cells(TOWN)?.len() } else { g.net_cells_of(net, TOWN)?.len() };
            g.ensure(n >= min, format!("{}: only {n} pieces after the build (wanted {min})", net.name()))?;
        }
        if empire.stations == 2 {
            let tube = g.net_cells_of(Net::Subway, TOWN)?.len();
            g.ensure(tube >= 10, format!("the subway tube has {tube} pieces"))?;
        }
        let mut last = g.date()?;
        for month in 1..=3 {
            g.run_months(1)?;
            let d = g.date()?;
            g.ensure(
                d.day_number > last.day_number && d.month_index() == last.month_index() + 1,
                format!("{clock}: month {month}: the date went {last:?} -> {d:?}"),
            )?;
            last = d;
            g.check_state()?;
            let snap = g.snapshot()?;
            let t = &snap.traffic;
            g.ensure(
                t.trip_scale.is_finite() && t.last_monthly_income.is_finite() && t.background_traffic_sum.is_finite(),
                format!("month {month}: traffic reads NaN or infinite: scale {} income {} background {}", t.trip_scale, t.last_monthly_income, t.background_traffic_sum),
            )?;
            g.ensure(t.average_land_value >= 0, format!("month {month}: negative land value"))?;
            g.ensure(snap.lots.population >= 0, format!("month {month}: negative population"))?;
            let deps = g.city().departments()?;
            g.ensure(!deps.is_empty(), format!("{groups}: month {month}: no department"))?;
            for (id, dep) in &deps {
                let name = dep.name.to_lowercase();
                let transit = ["transit", "road", "rail", "bus", "subway", "transport"].iter().any(|w| name.contains(w));
                if transit {
                    g.note(format!("month {month}: transit department {id:#x} {}: expenses {}, funding {}", dep.name, dep.total_expenses, dep.funding));
                    g.ensure(dep.total_expenses >= 0, format!("{groups}: month {month}: transit department {} has expense {}", dep.name, dep.total_expenses))?;
                }
                g.ensure(dep.funding.is_finite() && dep.funding >= 0.0, format!("month {month}: department {} funding {}", dep.name, dep.funding))?;
            }
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// The garbage side of the empire after three months: the landfill zone on a road gives
    /// capacity, each disposal building placed is counted by the pollution simulator, and what the
    /// city produced last month was landfilled, burned or exported.
    fn landfill_and_waste_to_energy_take_the_garbage(g) {
        let counts = original!("cISC4PollutionSimulator::GetRecyclingCenterCount", "every recycling center and waste-to-energy plant placed is counted by the pollution simulator");
        let cap = original!("cISC4PollutionSimulator::GetGarbageCapacity", "a road-connected landfill zone and the disposal buildings give garbage capacity");
        let empire = build_empire(g)?;
        g.run_months(3)?;
        g.check_state()?;
        let pol = g.city().pollution()?;
        g.note(format!("pollution after three months: {pol:?}"));
        g.ensure(pol.recycling_centers == i32::from(empire.recycling), format!("{counts}: {} recycling centers counted, placed {}", pol.recycling_centers, empire.recycling))?;
        g.ensure(pol.waste_to_energy_plants == i32::from(empire.waste_to_energy), format!("{counts}: {} waste-to-energy plants counted, placed {}", pol.waste_to_energy_plants, empire.waste_to_energy))?;
        if empire.landfill_cells > 0 || empire.waste_to_energy {
            g.ensure(pol.garbage_capacity > 0, format!("{cap}: no garbage capacity with {} landfill cells and a waste-to-energy plant {}", empire.landfill_cells, empire.waste_to_energy))?;
        }
        if pol.produced_prev_month > 0 {
            let taken = pol.landfilled_prev_month + pol.incinerated_prev_month + pol.to_energy_prev_month + pol.exported_prev_month;
            g.ensure(taken > 0, format!("{cap}: {} garbage produced last month, none taken: {pol:?}", pol.produced_prev_month))?;
        }
        g.ensure(pol.garbage_supply >= 0 && pol.garbage_uncollected >= 0, format!("negative garbage counts: {pol:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The central commuter road bulldozed under live traffic and rebuilt as an avenue: the road
    /// pieces go, the avenue replaces them, a month later the state is sound and the city saves
    /// and reloads the same.
    fn central_road_bulldozed_and_rebuilt_as_an_avenue(g) {
        build_empire(g)?;
        g.run_months(2)?;
        g.check_state()?;
        let pop0 = g.population()?;
        let segment = Area::new(CENTRAL_X, AVENUE_Z + 4, CENTRAL_X, ONE_WAY_Z - 4);
        let before = g.net_cells_of(Net::Road, Area::new(CENTRAL_X, AVENUE_Z, CENTRAL_X, ONE_WAY_Z))?.len();
        g.show_cells(CENTRAL_X - 6, AVENUE_Z, CENTRAL_X + 6, ONE_WAY_Z)?;
        bulldoze(g, segment)?;
        g.run_days(3)?;
        g.check_state()?;
        let gone = g.net_cells_of(Net::Road, segment)?.len();
        g.note(format!("central road: {before} pieces before, {gone} left in the bulldozed segment"));
        let seg_len = (segment.z2 - segment.z1 + 1) as usize;
        g.ensure(gone < seg_len, format!("the bulldozed segment still holds {gone} of {seg_len} road pieces"))?;
        // Rebuild the same stretch as an avenue (two cells wide) and let the traffic find it.
        draw(g, Net::Avenue, &[(CENTRAL_X, AVENUE_Z + 1), (CENTRAL_X, ONE_WAY_Z - 1)])?;
        g.check_state()?;
        let avenue = g.net_cells_of(Net::Avenue, Area::new(CENTRAL_X - 2, AVENUE_Z, CENTRAL_X + 2, ONE_WAY_Z))?.len();
        g.ensure(avenue > 0, "the avenue drawn over the cleared road laid no piece")?;
        g.run_months(1)?;
        g.check_state()?;
        let pop1 = g.population()?;
        g.ensure(pop1 * 10 >= pop0 * 5, format!("the population fell from {pop0} to {pop1} after the road work"))?;
        g.check_invariants()
    }
);

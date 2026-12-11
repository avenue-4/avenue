//! Police and fire coverage on the Basic city: stations create coverage around themselves, it falls
//! with distance, it goes away when the station is bulldozed, and the two services are independent.
//! The monthly simulators run at some point inside the month, so every read happens mid-month
//! (`settle`).

use av_e2e::{Btn, Game, Menu, e2e_test, ids, original};

/// Fire station house (scenarios/lua/catalog.lua).
const FIRE: (Menu, u32) = (Menu::Fire, 0xa9dd_1e4c);
/// A police kiosk spot and a fire station spot on the free land east of the Basic city's zones.
const POLICE_AT: (i32, i32) = (24, 20);
const POLICE_AT_2: (i32, i32) = (24, 40);
const FIRE_AT: (i32, i32) = (30, 30);

/// Opens the Basic city with money, the camera over the building area.
fn start(g: &Game) -> Result<(), String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    g.show_cells(14, 10, 40, 48)
}

/// Picks a catalog lot, clicks cell (x, z) with the place-lot tool and drops the tool.
fn plop(g: &Game, it: (Menu, u32), at: (i32, i32)) -> Result<(), String> {
    g.pick_item(it)?;
    g.ensure(
        g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
        format!("the tool is {:?} after picking 0x{:08x}", g.current_tool(), it.1),
    )?;
    g.map_click(at.0, at.1, Btn::Left)?;
    g.cancel()
}

/// Runs to the middle of the next month, after every monthly simulator has had its turn.
fn settle(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// A cell far from every station spot.
fn far_cell(g: &Game) -> Result<(i32, i32), String> {
    let (w, h) = g.city().size_cells()?;
    let w = i32::try_from(w).map_err(|e| e.to_string())?;
    let h = i32::try_from(h).map_err(|e| e.to_string())?;
    Ok((w - 3, h - 3))
}

e2e_test!(
    /// Plopping a police kiosk makes the police simulator count one station and cover cells that
    /// were uncovered before. The coverage grid is the sum of the stations' effect areas, so an
    /// empty city has none.
    fn kiosk_creates_police_coverage(g) {
        let o = original!("cSC4PoliceSimulator::UpdatePoliceGrid", "rebuilds the police coverage grid from the stations' effect areas");
        start(g)?;
        settle(g)?;
        let before = g.city().services()?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        settle(g)?;
        let after = g.city().services()?;
        g.ensure(after.police_stations == before.police_stations + 1, format!("{o}: stations {} -> {}", before.police_stations, after.police_stations))?;
        g.ensure(
            after.police_covered_cells > before.police_covered_cells,
            format!("{o}: covered cells {} -> {}", before.police_covered_cells, after.police_covered_cells),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Police coverage is strongest at the station and zero in a far corner of the tile.
    /// A station's effect fades with distance and stops at its radius.
    fn police_coverage_falls_with_distance(g) {
        let o = original!("cSC4PoliceSimulator::UpdatePoliceGrid", "a station's coverage is highest at its cell and decreases to zero at its radius");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        settle(g)?;
        let far = far_cell(g)?;
        let near = g.city().police_coverage_at(POLICE_AT.0 + 1, POLICE_AT.1)?;
        let away = g.city().police_coverage_at(far.0, far.1)?;
        g.note(format!("police coverage near {near}, far {away}"));
        g.ensure(near > away, format!("{o}: coverage next to the station {near} is not above the far corner {away}"))?;
        g.ensure(away == 0, format!("{o}: the far corner {far:?} has coverage {away}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A second kiosk far from the first covers more cells than one alone, and the city's police
    /// coverage percentage does not drop. Coverage cells add up over separate stations.
    fn second_police_station_widens_coverage(g) {
        let o = original!("cSC4PoliceSimulator::UpdatePoliceGrid", "every station adds its effect area to the grid");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        settle(g)?;
        let one = g.city().services()?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT_2)?;
        settle(g)?;
        let two = g.city().services()?;
        g.ensure(two.police_stations == 2, format!("{o}: {} stations after two kiosks", two.police_stations))?;
        g.ensure(
            two.police_covered_cells > one.police_covered_cells,
            format!("{o}: covered cells {} -> {} with a second kiosk", one.police_covered_cells, two.police_covered_cells),
        )?;
        g.ensure(
            two.police_percent_coverage >= one.police_percent_coverage,
            format!("{o}: coverage percentage {} -> {}", one.police_percent_coverage, two.police_percent_coverage),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Bulldozing the only police station leaves the city with no station and no covered cell.
    /// The simulator drops a station from its list when the building goes and rebuilds the grid.
    fn bulldozing_the_police_station_removes_coverage(g) {
        let o = original!("cSC4PoliceSimulator::UpdatePoliceGrid", "the grid is rebuilt each month from the stations still standing");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        settle(g)?;
        let with = g.city().services()?;
        g.ensure(with.police_stations == 1 && with.police_covered_cells > 0, format!("precondition: {} stations, {} covered cells", with.police_stations, with.police_covered_cells))?;
        g.setup().demolish(POLICE_AT.0 - 4, POLICE_AT.1 - 4, POLICE_AT.0 + 6, POLICE_AT.1 + 4)?;
        settle(g)?;
        let without = g.city().services()?;
        g.ensure(without.police_stations == 0, format!("{o}: {} stations after the bulldoze", without.police_stations))?;
        g.ensure(without.police_covered_cells == 0, format!("{o}: {} cells still covered", without.police_covered_cells))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Plopping a fire station makes the fire simulator count one station and cover cells that were
    /// uncovered before.
    fn fire_station_creates_fire_coverage(g) {
        let o = original!("cSC4FireProtectionSimulator::UpdateFireProtectionGrid", "rebuilds the fire protection grid from the stations' effect areas");
        start(g)?;
        settle(g)?;
        let before = g.city().services()?;
        plop(g, FIRE, FIRE_AT)?;
        settle(g)?;
        let after = g.city().services()?;
        g.ensure(after.fire_stations == before.fire_stations + 1, format!("{o}: stations {} -> {}", before.fire_stations, after.fire_stations))?;
        g.ensure(
            after.fire_covered_cells > before.fire_covered_cells,
            format!("{o}: covered cells {} -> {}", before.fire_covered_cells, after.fire_covered_cells),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Fire coverage is strongest at the station and zero in a far corner of the tile.
    fn fire_coverage_falls_with_distance(g) {
        let o = original!("cSC4FireProtectionSimulator::UpdateFireProtectionGrid", "a station's coverage is highest at its cell and decreases to zero at its radius");
        start(g)?;
        plop(g, FIRE, FIRE_AT)?;
        settle(g)?;
        let far = far_cell(g)?;
        let near = g.city().fire_coverage_at(FIRE_AT.0 + 1, FIRE_AT.1)?;
        let away = g.city().fire_coverage_at(far.0, far.1)?;
        g.note(format!("fire coverage near {near}, far {away}"));
        g.ensure(near > away, format!("{o}: coverage next to the station {near} is not above the far corner {away}"))?;
        g.ensure(away == 0, format!("{o}: the far corner {far:?} has coverage {away}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Bulldozing the only fire station leaves the city with no station and no fire coverage.
    fn bulldozing_the_fire_station_removes_coverage(g) {
        let o = original!("cSC4FireProtectionSimulator::UpdateFireProtectionGrid", "the grid is rebuilt each month from the stations still standing");
        start(g)?;
        plop(g, FIRE, FIRE_AT)?;
        settle(g)?;
        let with = g.city().services()?;
        g.ensure(with.fire_stations == 1 && with.fire_covered_cells > 0, format!("precondition: {} stations, {} covered cells", with.fire_stations, with.fire_covered_cells))?;
        g.setup().demolish(FIRE_AT.0 - 4, FIRE_AT.1 - 4, FIRE_AT.0 + 6, FIRE_AT.1 + 4)?;
        settle(g)?;
        let without = g.city().services()?;
        g.ensure(without.fire_stations == 0, format!("{o}: {} stations after the bulldoze", without.fire_stations))?;
        g.ensure(without.fire_covered_cells == 0, format!("{o}: {} cells still covered", without.fire_covered_cells))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// A fire station does not change police coverage, and a police kiosk does not change fire
    /// coverage: the two services keep separate grids.
    fn police_and_fire_grids_are_independent(g) {
        let o = original!("cSC4FireProtectionSimulator::UpdateFireProtectionGrid", "the fire grid is built from fire stations only, apart from the police grid");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        settle(g)?;
        let police_only = g.city().services()?;
        plop(g, FIRE, FIRE_AT)?;
        settle(g)?;
        let both = g.city().services()?;
        g.ensure(
            both.police_covered_cells == police_only.police_covered_cells && both.police_coverage_sum == police_only.police_coverage_sum,
            format!("{o}: police grid changed {} cells / {} -> {} / {} when a fire station was added", police_only.police_covered_cells, police_only.police_coverage_sum, both.police_covered_cells, both.police_coverage_sum),
        )?;
        g.ensure(police_only.fire_covered_cells == 0, format!("{o}: {} cells have fire coverage with no fire station", police_only.fire_covered_cells))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// The coverage percentages and averages the simulators report stay within 0..=1 with stations
    /// of both kinds standing, and a covered city has a positive percentage.
    fn coverage_figures_stay_in_range(g) {
        let o = original!("cISC4PoliceSimulator::GetPercentCoverage", "the share of the city's cells that the grid covers, a fraction");
        start(g)?;
        plop(g, ids::lot::POLICE_KIOSK, POLICE_AT)?;
        plop(g, FIRE, FIRE_AT)?;
        // The percentage is written when a whole protection cycle over the grid has ended, which
        // takes the daily passes of more than one month; read it after two.
        settle(g)?;
        settle(g)?;
        let s = g.city().services()?;
        g.note(format!("police {} avg {}, fire {} avg {}", s.police_percent_coverage, s.police_average_coverage, s.fire_percent_coverage, s.fire_average_coverage));
        for (name, v) in [("police", s.police_percent_coverage), ("fire", s.fire_percent_coverage)] {
            g.ensure((0.0..=1.0).contains(&v), format!("{o}: {name} coverage percentage {v} is outside 0..1"))?;
        }
        g.ensure(s.police_percent_coverage > 0.0, format!("{o}: police percentage {} with a kiosk standing", s.police_percent_coverage))?;
        g.ensure(s.fire_percent_coverage > 0.0, format!("{o}: fire percentage {} with a station standing", s.fire_percent_coverage))?;
        g.check_invariants()
    }
);

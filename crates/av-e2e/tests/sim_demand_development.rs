//! Development: zones read back as drawn, lots follow the rules of the lot developer (no overlap,
//! states, needs), and bulldozing a building takes its residents or workers with it.
//!
//! Every test boots its own game in a child process and skips without game data. Only relations
//! and invariants are asserted, no exact counts.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::state::lots::LotState;
use av_e2e::{Game, Template, e2e_test, original};

/// Runs a month and half of the next one, when the monthly simulators have reported.
fn mid_month(g: &Game) -> Result<(), String> {
    g.run_months(1)?;
    g.run_days(14)?;
    Ok(())
}

/// Zones `zone` on a 4x4 block of the empty city and checks every cell reads back as it.
fn zone_reads_back(g: &Game, zone: Zone) -> Result<(), String> {
    let z = original!(
        "cISC4ZoneManager::PlaceZone",
        "a zone type drawn on cells is stored on those cells and counted by type"
    );
    g.load_template(Template::FlatEmpty)?;
    g.setup().funds(5_000_000)?;
    g.setup().place_zone(zone, 10, 10, 13, 13)?;
    let cells = g.city().zones_in(Area::new(10, 10, 13, 13))?;
    let wrong: Vec<_> = cells.iter().filter(|(_, v)| **v != zone).collect();
    g.ensure(wrong.is_empty(), format!("{z}: cells not reading {zone:?}: {wrong:?}"))?;
    // Zoning a block also lays streets through it, so some of the 16 cells hold a street instead.
    let counted = g.city().zone_counts()?.get(&zone).copied().unwrap_or(0);
    let zoned = u32::try_from(cells.len()).unwrap_or(u32::MAX);
    g.ensure(
        zoned > 0 && counted == zoned,
        format!("{z}: zone manager counts {counted} cells of {zone:?}, {zoned} read back"),
    )?;
    g.check_invariants()
}

e2e_test!(
    /// Behaviour: a block of low-density residential zone reads back as that zone on every cell and is counted once per cell.
    /// Why: the zone manager keeps one zone type per cell and a count per type.
    fn residential_zone_reads_back(g) {
        zone_reads_back(g, Zone::ResLow)
    }
);

e2e_test!(
    /// Behaviour: a block of high-density residential zone reads back as that zone on every cell and is counted once per cell.
    /// Why: density is part of the zone type, so a high-density block must not be stored as low.
    fn high_density_residential_zone_reads_back(g) {
        zone_reads_back(g, Zone::ResHigh)
    }
);

e2e_test!(
    /// Behaviour: a block of commercial zone reads back as that zone on every cell and is counted once per cell.
    /// Why: commercial zones are their own zone family with their own demand.
    fn commercial_zone_reads_back(g) {
        zone_reads_back(g, Zone::ComMedium)
    }
);

e2e_test!(
    /// Behaviour: a block of industrial zone reads back as that zone on every cell and is counted once per cell.
    /// Why: industrial zones are their own zone family with their own demand.
    fn industrial_zone_reads_back(g) {
        zone_reads_back(g, Zone::IndMedium)
    }
);

e2e_test!(
    /// Behaviour: the undeveloped tile count is the map's cell count and zoning leaves it there.
    /// Why: the zone manager sets it to width times height when it starts, and only loading a save
    /// writes it again.
    fn undeveloped_tiles_stay_at_the_map_size(g) {
        let un = original!("cSC4ZoneManager::GetUndevelopedTileCount", "returns the count set to width times height at start");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        let before = g.city().undeveloped_tiles()?;
        g.setup().place_zone(Zone::ResLow, 10, 10, 13, 13)?;
        mid_month(g)?;
        let after = g.city().undeveloped_tiles()?;
        let cells = g.city().size_cells()?;
        g.ensure(
            i64::from(before) == i64::from(cells.0) * i64::from(cells.1) && after == before,
            format!("{un}: undeveloped tiles {before} -> {after} on a {cells:?} map"),
        )?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a zone that cannot grow (no road, no power) stays zoned: six months later its cells still read as the zone and no building stands there.
    /// Why: growth only adds buildings; the zone itself is removed by the player, never by the simulation.
    fn unserved_zone_stays_zoned(g) {
        let keep = original!("cSC4ZoneDeveloper::CanCreateLotOnCell", "a cell without road access gets no lot and keeps its zone");
        g.load_template(Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.setup().place_zone(Zone::ComLow, 10, 10, 13, 13)?;
        g.run_months(6)?;
        let area = Area::new(10, 10, 13, 13);
        let cells = g.city().zones_in(area)?;
        let lost: Vec<_> = cells.iter().filter(|(_, v)| **v != Zone::ComLow).collect();
        let built = g.city().lots_in(area)?.into_iter().filter(|l| l.building.is_some()).count();
        g.ensure(lost.is_empty(), format!("{keep}: cells that lost the zone: {lost:?}"))?;
        g.ensure(built == 0, format!("{keep}: {built} buildings grew on a zone with no road"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: no two lots of the Basic city share a cell.
    /// Why: the lot developer only makes a lot on cells no other lot covers, so lots tile the land without overlap.
    fn basic_city_lots_do_not_overlap(g) {
        let ov = original!("cSC4LotDeveloper::CanLotBePlaced", "a new lot is refused when any of its cells already belongs to a lot");
        g.basic_city()?;
        let o = g.city().overlapping_lot_cell()?;
        g.ensure(o.is_none(), format!("{ov}: a cell is covered by two lots: {o:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: no two lots of the grid-street Traffic city share a cell.
    /// Why: same rule as in the Basic city, here over a few hundred lots of all three families.
    fn traffic_city_lots_do_not_overlap(g) {
        let ov = original!("cSC4LotDeveloper::CanLotBePlaced", "a new lot is refused when any of its cells already belongs to a lot");
        g.load_template(Template::Traffic)?;
        let o = g.city().overlapping_lot_cell()?;
        g.ensure(o.is_none(), format!("{ov}: a cell is covered by two lots: {o:?}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a lot that still holds a building is in a growth state the game knows: under construction, occupied, abandoned or being demolished, never "cleared".
    /// Why: a cleared lot is an empty plot; the building occupant is created when construction starts and removed again before the lot returns to the cleared state.
    fn lots_with_buildings_are_in_a_building_state(g) {
        let st = original!("cSC4Lot::SetState", "a lot's state follows its building: construction, occupied, abandoned, demolition, cleared");
        g.basic_city()?;
        for l in g.city().lots()?.into_iter().filter(|l| l.building.is_some()) {
            g.ensure(
                l.state != LotState::CLEARED,
                format!("{st}: lot at ({}, {}) has a building but is in state {:?}", l.x, l.z, l.state),
            )?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a lot still under construction has nobody living or working in it.
    /// Why: people move in when the building is finished and occupied; the construction stage adds no population to the censuses.
    fn construction_sites_hold_nobody(g) {
        let st = original!("cSC4Lot::SetState", "population counts only for occupied lots");
        g.load_template(Template::Traffic)?;
        for l in g.city().lots()?.into_iter().filter(|l| l.state == LotState::UNDER_CONSTRUCTION) {
            g.ensure(l.population == 0, format!("{st}: lot at ({}, {}) under construction holds {}", l.x, l.z, l.population))?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the zone manager counts abandoned tiles exactly when some lot is abandoned.
    /// Why: abandoned tiles are the cells of the lots in the abandoned state; the count and the lots are two views of the same buildings.
    fn abandoned_tiles_match_abandoned_lots(g) {
        let ab = original!("cSC4ZoneManager::GetAbandonedTileCount", "the abandoned tile count covers the lots in the abandoned state");
        g.load_template(Template::Traffic)?;
        mid_month(g)?;
        let lots = g.city().lots()?.iter().filter(|l| l.state == LotState::ABANDONED).count();
        let tiles = g.city().abandoned_tiles()?;
        g.note(format!("{lots} abandoned lots, {tiles} abandoned tiles"));
        g.ensure((lots > 0) == (tiles > 0), format!("{ab}: {lots} abandoned lots but {tiles} abandoned tiles"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the lot count of the lot manager equals the number of lots read one by one.
    /// Why: both come from the same lot manager; a mismatch would mean a lot is counted but cannot be reached, or the other way round.
    fn lot_count_matches_lot_list(g) {
        let lm = original!("cSC4LotManager::GetLotCount", "the lot count is the number of lots the manager holds");
        g.load_template(Template::Traffic)?;
        let n = g.city().lot_count()?;
        let v = g.city().lots()?.len();
        g.ensure(usize::try_from(n).is_ok_and(|n| n == v), format!("{lm}: lot count {n}, lots listed {v}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: bulldozing every residential building of the Basic city lowers the population within three mid-month censuses.
    /// Why: the residential census sums the occupied buildings; a demolished building takes its residents with it.
    /// The census (about day 10) reads a population map the growth developer refreshes as late as day 18, so the drop can
    /// land a census or two after the demolition.
    fn demolishing_houses_removes_residents(g) {
        let census = original!("cSC4DemandSimulator::PerformCensus", "the residential census sums the occupied residential buildings");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        mid_month(g)?;
        let before = g.city().population()?;
        let houses: Vec<_> = g.city().lots()?.into_iter().filter(|l| l.zone == Zone::ResLow && l.building.is_some()).collect();
        g.ensure(!houses.is_empty() && before > 0, format!("{census}: no houses to demolish, population {before}"))?;
        let before_lot_pop: u32 = g.city().lots()?.iter().filter(|l| l.zone == Zone::ResLow).map(|l| l.population).sum();
        // Phase A: demolish every house and prove the demolition alone cleared the lots.
        for l in &houses {
            // The covered rect already accounts for the lot's facing.
            let (x1, z1, x2, z2) = l.rect;
            g.setup().demolish(x1, z1, x2, z2)?;
        }
        let survivors: Vec<_> = g.city().lots()?.into_iter().filter(|l| l.zone == Zone::ResLow && l.building.is_some()).collect();
        let remaining_houses_after_demo = survivors.len();
        if !survivors.is_empty() {
            let sample: Vec<_> = survivors.iter().take(8).map(|l| format!("rect {:?} building {:?} state {:?}", l.rect, l.building, l)).collect();
            return Err(g.explain(&format!(
                "{census}: demolish left {remaining_houses_after_demo} of {} houses standing (before dezoning); \
                 residential_by_wealth {:?}; survivors: {sample:?}",
                houses.len(),
                g.city().residential_by_wealth()
            )));
        }
        // Phase B: dezone the cleared cells so the houses cannot regrow before the census.
        for l in &houses {
            let (x1, z1, x2, z2) = l.rect;
            g.setup().place_zone(Zone::None, x1, z1, x2, z2)?;
        }
        mid_month(g)?;
        let mut after = g.city().population()?;
        let mut censuses = 1;
        while after >= before && censuses < 3 {
            mid_month(g)?;
            after = g.city().population()?;
            censuses += 1;
        }
        let lots = g.city().lots()?;
        let after_houses = lots.iter().filter(|l| l.zone == Zone::ResLow && l.building.is_some()).count();
        let after_lot_pop: u32 = lots.iter().filter(|l| l.zone == Zone::ResLow).map(|l| l.population).sum();
        let after_date = g.date()?;
        let report = format!(
            "population {before} -> {after} after {censuses} censuses, lot_pop {before_lot_pop} -> {after_lot_pop}, \
             houses {} -> {remaining_houses_after_demo} -> {after_houses}, date {after_date:?}, grids {:?}",
            houses.len(),
            g.city().residential_by_wealth()
        );
        g.note(report.clone());
        g.ensure(after < before, format!("{census}: {report}"))?;
        g.ensure(after_houses == 0 && after_lot_pop == 0, format!("{census}: demolished houses came back: {report}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: bulldozing every industrial building of the Basic city lowers the jobs held in industrial lots.
    /// Why: the job census counts the workers' places of the standing buildings; demolishing a factory removes its jobs.
    fn demolishing_factories_removes_jobs(g) {
        let jobs = original!("cSC4DemandSimulator::GetJobsBySensus", "jobs are the capacity of the standing non-residential buildings");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let sum = |g: &Game| -> Result<u32, String> {
            Ok(g.city().lots()?.iter().filter(|l| l.zone == Zone::IndMedium).map(|l| l.population).sum())
        };
        let before = sum(g)?;
        let plants: Vec<_> = g.city().lots()?.into_iter().filter(|l| l.zone == Zone::IndMedium && l.building.is_some()).collect();
        g.ensure(!plants.is_empty() && before > 0, format!("{jobs}: no factories to demolish, jobs {before}"))?;
        for l in &plants {
            let (x1, z1, x2, z2) = l.rect;
            g.setup().demolish(x1, z1, x2, z2)?;
        }
        g.run_days(5)?;
        let after = sum(g)?;
        g.note(format!("{} factories demolished, jobs {before} -> {after}", plants.len()));
        g.ensure(after < before, format!("{jobs}: jobs {before} -> {after} after demolishing {} factories", plants.len()))?;
        g.check_invariants()
    }
);

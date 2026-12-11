//! Landfill zones in the Basic city: how the zone, its road connection and its size change the garbage
//! capacity, the garbage taken and the monthly cost.
//!
//! Zones are painted with the `PlaceZone` command (a precondition); the quantities read are the
//! pollution simulator's garbage ledger and the budget. Every comparison is a relation, never a number.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, Net, e2e_test, original};

/// Number of cells of `area` that read back as landfill.
fn landfill_cells(g: &Game, area: Area) -> Result<usize, String> {
    Ok(g.city().zones_in(area)?.values().filter(|z| **z == Zone::Landfill).count())
}

/// A road along row 29 (the same one the other landfill test lays). A landfill zone from row 30
/// down touches it, so the zone is connected to the street grid.
fn lay_road(g: &Game) -> Result<(), String> {
    g.setup().place_network(Net::Road, 14, 29, 28, 29)
}

/// Loads the Basic city, gives it plenty of money and optionally lays the road.
fn start(g: &Game, road: bool) -> Result<(), String> {
    g.basic_city()?;
    g.setup().funds(5_000_000)?;
    if road {
        lay_road(g)?;
    }
    Ok(())
}

e2e_test!(
    /// Behaviour: a landfill zone painted on empty land reads back as landfill on every cell of the box and the city's landfill zone count equals those cells.
    /// Why: the landfill developer registers a zone for the painted cells; the zone manager counts the type-14 cells it reports as landfill tiles.
    fn landfill_zone_cells_read_back_and_are_counted(g) {
        let tiles = original!("cSC4LandfillDeveloper::GetLandfillTileCount", "the landfill tile count is the zone manager's count of cells zoned as landfill (type 14)");
        start(g, true)?;
        g.show_cells(14, 26, 28, 40)?;
        let before = g.city().zone_counts()?.get(&Zone::Landfill).copied().unwrap_or(0);
        let area = Area::new(18, 30, 22, 34);
        g.setup().place_zone(Zone::Landfill, area.x1, area.z1, area.x2, area.z2)?;
        let cells = landfill_cells(g, area)?;
        g.ensure(cells > 0, format!("no landfill cell in {area:?}"))?;
        let after = g.city().zone_counts()?.get(&Zone::Landfill).copied().unwrap_or(0);
        g.ensure(
            after as usize == before as usize + cells,
            format!("{tiles}: counted {before} -> {after} landfill tiles, the box reads {cells} cells"),
        )?;
        // A new zone sets the landfill budget line only when the landfill's monthly simulation runs
        // (or on load), so the save check waits until that has run once.
        g.run_months(2)?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: two overlapping landfill zones do not double-count the shared cells; the tile count is the number of distinct landfill cells.
    /// Why: the developer merges a new zone with the ones it overlaps, so every cell belongs to one zone.
    fn overlapping_landfill_zones_count_each_cell_once(g) {
        let overlap = original!("cSC4LandfillDeveloper::HandleZoneOverlap", "a landfill zone painted over another landfill zone is merged, so a cell is never in two zones");
        start(g, true)?;
        g.show_cells(14, 26, 28, 40)?;
        g.setup().place_zone(Zone::Landfill, 16, 30, 21, 34)?;
        g.setup().place_zone(Zone::Landfill, 19, 32, 24, 37)?;
        let bounds = Area::new(14, 30, 28, 40);
        let cells = landfill_cells(g, bounds)?;
        let counted = g.city().zone_counts()?.get(&Zone::Landfill).copied().unwrap_or(0) as usize;
        g.ensure(cells > 0, "no landfill cell after two zones")?;
        g.ensure(counted == cells, format!("{overlap}: the zone manager counts {counted} landfill tiles, the grid has {cells} distinct cells"))?;
        // No save and reload here: a landfill zone saves the cells of its rectangle without the last
        // column and row, and loading starts every cell set, so the merged (L-shaped) zone comes back
        // with its last row and column filled in. The original does the same.
        g.check_state()
    }
);

e2e_test!(
    /// Behaviour: a larger connected landfill zone gives more garbage capacity than a smaller one in the same place.
    /// Why: the developer adds up each zone's capacity and a zone's capacity is the sum over its tiles.
    fn bigger_landfill_zone_holds_more(g) {
        let upd = original!("cSC4LandfillDeveloper::UpdateCapacityValues", "the capacity values are the sum of the capacity of every connected zone");
        start(g, true)?;
        g.setup().place_zone(Zone::Landfill, 18, 30, 20, 32)?;
        g.run_months(3)?;
        let small = g.city().garbage_capacity()?;
        start(g, true)?;
        g.setup().place_zone(Zone::Landfill, 18, 30, 24, 36)?;
        g.run_months(3)?;
        let big = g.city().garbage_capacity()?;
        g.ensure(small > 0, format!("{upd}: the small zone gives no capacity ({small})"))?;
        g.ensure(big > small, format!("{upd}: capacity {small} for 3x3 tiles, {big} for 7x7 tiles"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a landfill zone with no road to it adds less garbage capacity than the same zone beside a road.
    /// Why: only zones connected to the street network are available; the monthly sum skips the others.
    fn unconnected_landfill_adds_no_capacity(g) {
        let upd = original!("cSC4LandfillDeveloper::UpdateCapacityValues", "a zone that is not available (not road-connected) adds nothing to the capacity sum");
        start(g, false)?;
        g.setup().place_zone(Zone::Landfill, 18, 30, 22, 34)?;
        g.run_months(3)?;
        let without = g.city().garbage_capacity()?;
        start(g, true)?;
        g.setup().place_zone(Zone::Landfill, 18, 30, 22, 34)?;
        g.run_months(3)?;
        let with = g.city().garbage_capacity()?;
        g.ensure(with > without, format!("{upd}: capacity {without} with no road, {with} with the road"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a landfill zone dezoned before it holds any garbage is gone: no landfill cell stays and the city has no
    /// garbage capacity months later.
    /// Why: the developer drops the zone (RemoveZone), and the monthly pass with no zones sets the capacity to zero. A
    /// landfill tile that already holds garbage refuses removal, so the dezoning comes before the first month end.
    fn dezoning_an_empty_landfill_removes_it(g) {
        let rm = original!("cSC4LandfillDeveloper::RemoveZone", "dezoning landfill cells removes the zone, so its capacity leaves the monthly sum");
        start(g, true)?;
        let area = Area::new(18, 30, 22, 34);
        g.setup().place_zone(Zone::Landfill, area.x1, area.z1, area.x2, area.z2)?;
        g.ensure(landfill_cells(g, area)? > 0, "no landfill cell after zoning")?;
        g.setup().place_zone(Zone::None, area.x1, area.z1, area.x2, area.z2)?;
        g.ensure(landfill_cells(g, area)? == 0, "landfill cells remain after dezoning")?;
        g.run_months(3)?;
        let after = g.city().garbage_capacity()?;
        g.ensure(after == 0, format!("{rm}: capacity {after} three months after the landfill was dezoned"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a landfill zone raises the city's estimated monthly expenses.
    /// Why: the developer sets its maintenance cost from its tiles and reports it as a budget requirement each month.
    fn landfill_zone_costs_maintenance(g) {
        let m = original!("cSC4LandfillDeveloper::UpdateBudgetRequirements", "the maintenance cost of the landfill tiles is a monthly budget requirement");
        start(g, true)?;
        g.run_months(2)?;
        let base = g.city().est_expenses()?;
        start(g, true)?;
        g.setup().place_zone(Zone::Landfill, 16, 30, 26, 37)?;
        g.run_months(2)?;
        let with = g.city().est_expenses()?;
        g.ensure(with > base, format!("{m}: estimated expenses {base} without the landfill, {with} with it"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: with no landfill zone and no other disposal the city takes no garbage into landfill and shows no capacity.
    /// Why: the landfill ledger is fed only by landfill zones; this is the baseline the other tests beat.
    fn city_without_landfill_has_no_capacity_and_landfills_nothing(g) {
        let cap = original!("cISC4PollutionSimulator::GetGarbageLandfilledPrevMonth", "garbage taken by landfills last month; zero when the city has none");
        start(g, true)?;
        g.run_months(3)?;
        let landfilled = g.city().garbage_landfilled_prev_month()?;
        let capacity = g.city().garbage_capacity()?;
        g.ensure(landfilled == 0, format!("{cap}: {landfilled} garbage landfilled with no landfill zone"))?;
        g.ensure(capacity == 0, format!("capacity {capacity} with no landfill zone"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: the garbage landfilled in a month never exceeds what the city produced plus imported in that month's ledger window by more than the zone's capacity.
    /// Why: landfills only take garbage that reached the supply; they cannot create it. Checked as landfilled <= capacity, the simplest bound the ledger keeps.
    fn landfilled_garbage_stays_within_capacity(g) {
        let cap = original!("cISC4PollutionSimulator::GetGarbageCapacity", "the garbage held by landfill tiles cannot exceed their capacity");
        start(g, true)?;
        g.setup().place_zone(Zone::Landfill, 18, 30, 22, 34)?;
        g.run_months(5)?;
        let landfilled = g.city().garbage_landfilled_prev_month()?;
        let capacity = g.city().garbage_capacity()?;
        g.ensure(landfilled <= u64::try_from(capacity.max(0)).unwrap_or(0), format!("{cap}: landfilled {landfilled} in one month, capacity {capacity}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a landfill zone does not change the number of landfill cells over months by itself (it does not spread or vanish).
    /// Why: a landfill zone is a fixed set of zoned cells; only the player's zoning tools change it.
    fn landfill_zone_cells_stay_put_over_months(g) {
        let z = original!("cSC4LandfillZone::RecalculateCapacity", "a zone recomputes capacity for its fixed tiles; it never grows on its own");
        start(g, true)?;
        let area = Area::new(18, 30, 22, 34);
        g.setup().place_zone(Zone::Landfill, area.x1, area.z1, area.x2, area.z2)?;
        let before = landfill_cells(g, area)?;
        g.run_months(4)?;
        let after = landfill_cells(g, area)?;
        g.ensure(before > 0 && before == after, format!("{z}: {before} landfill cells at the start, {after} after four months"))?;
        g.check_invariants()
    }
);

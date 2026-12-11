//! Airport and seaport zones: painting them, counting them and dezoning them.
//!
//! The suite has no reader for the port developers' internal state (airport/seaport demand caps), so
//! these tests assert what the zone grid and zone manager show.

use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Game, e2e_test, original};

/// Cells of `area` whose zone is `zone`.
fn cells_of(g: &Game, area: Area, zone: Zone) -> Result<usize, String> {
    Ok(g.city().zones_in(area)?.values().filter(|z| **z == zone).count())
}

/// Count of `zone` cells city-wide according to the zone manager.
fn counted(g: &Game, zone: Zone) -> Result<usize, String> {
    Ok(g.city().zone_counts()?.get(&zone).copied().unwrap_or(0) as usize)
}

e2e_test!(
    /// Behaviour: an airport zone painted on empty land reads back as airport cells and the zone manager counts exactly those cells.
    /// Why: the airport developer owns the type-11 cells; the zone manager's per-type count is what its demand logic uses.
    fn airport_zone_reads_back_and_is_counted(g) {
        let a = original!("cSC4AirportDeveloper::DoZoneChange", "painting the airport zone type registers those cells with the airport developer");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let before = counted(g, Zone::Airport)?;
        let area = Area::new(20, 30, 29, 34);
        g.setup().place_zone(Zone::Airport, area.x1, area.z1, area.x2, area.z2)?;
        let cells = cells_of(g, area, Zone::Airport)?;
        g.ensure(cells > 0, format!("{a}: no airport cell in {area:?}"))?;
        let after = counted(g, Zone::Airport)?;
        g.ensure(after == before + cells, format!("airport tiles counted {before} -> {after}, the box has {cells}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: a seaport zone painted on empty land reads back as seaport cells and the zone manager counts exactly those cells.
    /// Why: the seaport developer owns the type-12 cells, as the airport developer owns type 11.
    fn seaport_zone_reads_back_and_is_counted(g) {
        let a = original!("cSC4SeaportDeveloper::DoZoneChange", "painting the seaport zone type registers those cells with the seaport developer");
        g.basic_city()?;
        g.setup().funds(5_000_000)?;
        let before = counted(g, Zone::Seaport)?;
        let area = Area::new(20, 30, 29, 34);
        g.setup().place_zone(Zone::Seaport, area.x1, area.z1, area.x2, area.z2)?;
        let cells = cells_of(g, area, Zone::Seaport)?;
        g.ensure(cells > 0, format!("{a}: no seaport cell in {area:?}"))?;
        let after = counted(g, Zone::Seaport)?;
        g.ensure(after == before + cells, format!("seaport tiles counted {before} -> {after}, the box has {cells}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: dezoning an airport zone clears its cells and the count falls back.
    /// Why: the developer removes the cells it owned when the zone type changes to none.
    fn dezoning_an_airport_zone_clears_it(g) {
        let a = original!("cSC4AirportDeveloper::DoZoneChange", "setting the zone type of airport cells to none releases them from the developer");
        g.basic_city()?;
        let before = counted(g, Zone::Airport)?;
        let area = Area::new(20, 30, 29, 34);
        g.setup().place_zone(Zone::Airport, area.x1, area.z1, area.x2, area.z2)?;
        g.ensure(cells_of(g, area, Zone::Airport)? > 0, "no airport cell painted")?;
        g.setup().place_zone(Zone::None, area.x1, area.z1, area.x2, area.z2)?;
        let left = cells_of(g, area, Zone::Airport)?;
        let after = counted(g, Zone::Airport)?;
        g.ensure(left == 0 && after == before, format!("{a}: {left} airport cells left, count {before} -> {after}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: dezoning a seaport zone clears its cells and the count falls back.
    /// Why: as for the airport, the seaport developer releases the cells when they are dezoned.
    fn dezoning_a_seaport_zone_clears_it(g) {
        let a = original!("cSC4SeaportDeveloper::DoZoneChange", "setting the zone type of seaport cells to none releases them from the developer");
        g.basic_city()?;
        let before = counted(g, Zone::Seaport)?;
        let area = Area::new(20, 30, 29, 34);
        g.setup().place_zone(Zone::Seaport, area.x1, area.z1, area.x2, area.z2)?;
        g.ensure(cells_of(g, area, Zone::Seaport)? > 0, "no seaport cell painted")?;
        g.setup().place_zone(Zone::None, area.x1, area.z1, area.x2, area.z2)?;
        let left = cells_of(g, area, Zone::Seaport)?;
        let after = counted(g, Zone::Seaport)?;
        g.ensure(left == 0 && after == before, format!("{a}: {left} seaport cells left, count {before} -> {after}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: airport and seaport zones painted side by side keep their own type; neither overwrites the other, and the two counts add up.
    /// Why: each port developer handles only its zone type, so adjacent port zones stay separate.
    fn airport_and_seaport_zones_stay_separate(g) {
        let a = original!("cSC4SeaportDeveloper::DoZoneChange", "a seaport zone change touches only seaport cells, leaving airport cells alone");
        g.basic_city()?;
        let (a0, s0) = (counted(g, Zone::Airport)?, counted(g, Zone::Seaport)?);
        let air = Area::new(20, 30, 24, 34);
        let sea = Area::new(25, 30, 29, 34);
        g.setup().place_zone(Zone::Airport, air.x1, air.z1, air.x2, air.z2)?;
        g.setup().place_zone(Zone::Seaport, sea.x1, sea.z1, sea.x2, sea.z2)?;
        let wrong = cells_of(g, air, Zone::Seaport)? + cells_of(g, sea, Zone::Airport)?;
        g.ensure(wrong == 0, format!("{a}: {wrong} cells carry the other port's zone"))?;
        let (a1, s1) = (counted(g, Zone::Airport)?, counted(g, Zone::Seaport)?);
        g.ensure(a1 == a0 + cells_of(g, air, Zone::Airport)? && s1 == s0 + cells_of(g, sea, Zone::Seaport)?, format!("airport {a0}->{a1}, seaport {s0}->{s1}"))?;
        g.check_invariants()
    }
);

e2e_test!(
    /// Behaviour: port zones left alone for months keep their cells and the zone counts do not drift.
    /// Why: a zone is only changed by the player's tools; the developers' monthly step does not add or remove cells.
    fn port_zones_are_stable_over_months(g) {
        let a = original!("cSC4AirportDeveloper::DoMonthlySimulation", "the monthly step updates demand and budget; it never rezones cells");
        g.basic_city()?;
        let air = Area::new(20, 30, 24, 34);
        let sea = Area::new(25, 30, 29, 34);
        g.setup().place_zone(Zone::Airport, air.x1, air.z1, air.x2, air.z2)?;
        g.setup().place_zone(Zone::Seaport, sea.x1, sea.z1, sea.x2, sea.z2)?;
        let (a0, s0) = (counted(g, Zone::Airport)?, counted(g, Zone::Seaport)?);
        g.run_months(3)?;
        let (a1, s1) = (counted(g, Zone::Airport)?, counted(g, Zone::Seaport)?);
        g.ensure(a1 == a0 && s1 == s0, format!("{a}: airport tiles {a0} -> {a1}, seaport tiles {s0} -> {s1}"))?;
        g.check_invariants()
    }
);

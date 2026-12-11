//! This exists only in Avenue: `avenue_mod_api::LotCommand::SetZone`.
//!
//! The command waits in the domain queue and is carried out by [`set_zone`] once the mod's call is over. The zone of the lot's cells is changed in place: nothing is demolished or
//! charged, so a placed building can be given a growable zone. Military, airport, seaport, spaceport and landfill
//! zones cannot be given this way, airport, seaport and landfill lots cannot lose theirs, and a lot is never left
//! without a zone.

use av_city::zone_manager::{ZoneManager, can_replace_zone_in_place, can_set_zone_in_place};
use av_iface::prelude::ctx;
use av_iface::{GridRect, Lot_HabitationState, LotInterface};
use avenue_mod_api::{CellXZ, ZoneKind};
use framework::object::RoleLookup;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request {
    cell: CellXZ,
    zone: ZoneKind,
    historical: bool,
}

/// Whether the lot has to be zoned again (`false`: it already has the zone, only the historical mark changes), or why
/// it cannot be. `current` is the lot's zone number.
fn needs_zoning(current: i32, zone: ZoneKind) -> Result<bool, String> {
    if current == i32::from(zone.index()) {
        return Ok(false);
    }
    if zone == ZoneKind::None {
        return Err("a lot cannot be left without a zone".to_owned());
    }
    if !can_set_zone_in_place(zone.index()) {
        return Err(format!("a lot cannot be given the zone {}", zone.name()));
    }
    if !u8::try_from(current).is_ok_and(can_replace_zone_in_place) {
        return Err(format!("a lot of zone {current} cannot be zoned again"));
    }
    Ok(true)
}

fn is_in_city(cell: CellXZ, count_x: i32, count_z: i32) -> bool {
    (0..count_x).contains(&cell.x) && (0..count_z).contains(&cell.z)
}

/// The lot on the cell and whether it has to be zoned again.
fn check(cell: CellXZ, zone: ZoneKind) -> Result<(std::rc::Rc<dyn LotInterface>, bool), String> {
    let city = ctx().try_city().ok_or("no city is open")?;
    if !is_in_city(cell, city.cell_count_x(), city.cell_count_z()) {
        return Err(format!("({}, {}) is outside the city", cell.x, cell.z));
    }
    let lots = city.get_lot_manager().ok_or("no lot manager")?;
    let lot = lots.get_lot(cell.x, cell.z, false).ok_or_else(|| format!("no lot on ({}, {})", cell.x, cell.z))?;
    let zoning = needs_zoning(lot.get_zone_type(), zone)?;
    Ok((lot, zoning))
}

/// Gives every cell of the lot the zone, keeping what stands on it.
fn rezone(lot: &std::rc::Rc<dyn LotInterface>, zone: ZoneKind) -> Result<(), String> {
    let zones = ctx()
        .try_city()
        .and_then(|city| city.get_zone_manager())
        .and_then(|zones| zones.role::<ZoneManager>())
        .ok_or("no zone manager")?;
    let mut rect = GridRect::<i32>::default();
    lot.get_bounding_rect(&mut rect);
    let corner = |value: i32| u32::try_from(value).map_err(|_| "the lot leaves the city".to_owned());
    if !zones.rezone_cells_in_place(
        corner(rect.x1)?,
        corner(rect.y1)?,
        corner(rect.x2)?,
        corner(rect.y2)?,
        zone.index(),
    ) {
        return Err(format!("the cells of the lot cannot be given the zone {}", zone.name()));
    }
    lot.update_zone_type();
    // The ground of an empty lot shows its zone, so it has to be drawn again.
    if lot.get_state() == Lot_HabitationState(1)
        && let Some(developer) = ctx().building_development_sim().get_lot_developer()
    {
        developer.set_empty_lot_base_texture(Some(lot));
    }
    Ok(())
}

fn carry_out(request: Request) -> Result<(), String> {
    let (lot, zoning) = check(request.cell, request.zone)?;
    if zoning {
        rezone(&lot, request.zone)?;
    }
    lot.set_historical(request.historical);
    Ok(())
}

/// Changes the zone of the lot on `cell` and sets its historical mark. The host already checked that `zone` names a
/// zone and the cell is in the city.
///
/// # Errors
/// Why the lot cannot be given the zone.
pub(super) fn set_zone(cell: CellXZ, zone: u8, historical: bool) -> Result<(), String> {
    let zone = ZoneKind::from_index(zone).ok_or_else(|| format!("{zone} names no zone"))?;
    carry_out(Request { cell, zone, historical })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_placed_or_grown_lot_can_be_given_any_growable_zone() {
        let growable = &ZoneKind::ALL[1..=9];
        for current in [ZoneKind::Plopped, ZoneKind::ResidentialLow, ZoneKind::IndustrialHigh, ZoneKind::Military] {
            for &zone in growable.iter().filter(|&&zone| zone != current) {
                assert_eq!(needs_zoning(i32::from(current.index()), zone), Ok(true), "{current:?} to {zone:?}");
            }
        }
        assert_eq!(needs_zoning(1, ZoneKind::Plopped), Ok(true));
        let medium = ZoneKind::ResidentialMedium;
        assert_eq!(needs_zoning(i32::from(medium.index()), medium), Ok(false), "same zone: only the mark");
    }

    #[test]
    fn zones_with_their_own_developer_and_dezoning_are_refused() {
        assert!(needs_zoning(1, ZoneKind::None).is_err());
        for zone in [ZoneKind::Military, ZoneKind::Airport, ZoneKind::Seaport, ZoneKind::Spaceport, ZoneKind::Landfill]
        {
            assert!(needs_zoning(15, zone).is_err(), "to {zone:?}");
        }
        for current in [ZoneKind::Airport, ZoneKind::Seaport, ZoneKind::Landfill] {
            assert!(needs_zoning(i32::from(current.index()), ZoneKind::ResidentialLow).is_err(), "from {current:?}");
        }
    }

    #[test]
    fn a_cell_outside_the_city_is_not_looked_up() {
        assert!(is_in_city(CellXZ { x: 0, z: 63 }, 64, 64));
        for (x, z) in [(-1, 0), (0, -1), (64, 0), (0, 64)] {
            assert!(!is_in_city(CellXZ { x, z }, 64, 64), "({x}, {z})");
        }
    }

    #[test]
    fn a_value_that_names_no_zone_or_a_missing_lot_is_refused() {
        let cell = CellXZ { x: 1, z: 1 };
        assert!(set_zone(cell, 200, false).expect_err("no such zone").contains("no zone"));
        assert!(set_zone(cell, 1, true).is_err(), "no city");
    }
}

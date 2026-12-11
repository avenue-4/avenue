//! The open city's own consistency checks, shared by the Lua probe `sc4test.invariants()` and the e2e harness's
//! `Game::check_state`. They hold in the original game at every frame boundary, so any failure is a port bug.

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{GridRect, OccupantInterface};

/// Funds beyond this many simoleons mean an overflow or a garbage value, never a played city.
const FUNDS_LIMIT: i64 = 1_000_000_000_000;

/// Checks the open city: funds in range, at most one network occupant of each network type per cell, and no cell
/// covered by two distinct lots. `Err` names the first broken invariant.
pub fn city_invariants() -> Result<(), String> {
    let city = ctx().try_city().ok_or("no city")?;
    let funds = city.get_budget_simulator().ok_or("no budget simulator")?.get_total_funds();
    if funds.abs() > FUNDS_LIMIT {
        return Err(format!("funds out of range: {funds}"));
    }
    if let Some((x, z, ty, n)) = duplicate_network_cell()? {
        return Err(format!(
            "{n} network occupants of {} on cell {x},{z}: occupants must be unique per cell and type",
            crate::NETWORK_NAMES[ty]
        ));
    }
    if let Some((x, z, n)) = overlapping_lot_cell()? {
        return Err(format!("cell {x},{z} is covered by {n} distinct lots"));
    }
    Ok(())
}

/// The network occupants seen so far, counted by (x, z, lowest network type).
type NetCount = BTreeMap<(u32, u32, usize), u32>;

fn count_net_cb(occ: &Rc<dyn OccupantInterface>, cx: *mut c_void) -> bool {
    // SAFETY: cx is the &mut NetCount that duplicate_network_cell passes to IterateOccupants, alive for the call.
    let seen = unsafe { &mut *cx.cast::<NetCount>() };
    if occ.get_type() == avenue::city_dump::AUTOMATON_TYPE {
        return true;
    }
    let Some(n) = occ.as_network_occupant() else { return true };
    let Some(ty) = (0..avenue::city_dump::NETWORK_TYPE_COUNT)
        .find(|&t| n.is_of_type(av_iface::networks::NetworkManager_eNetworkType(t)))
    else {
        return true;
    };
    let (mut x, mut z) = (0u32, 0u32);
    n.get_occupied_cell(&mut x, &mut z);
    let ty = usize::try_from(ty).unwrap_or(usize::MAX);
    *seen.entry((x, z, ty)).or_insert(0) += 1;
    true
}

/// The first (x, z, network type index, count) with more than one network occupant of that type.
fn duplicate_network_cell() -> Result<Option<(u32, u32, usize, u32)>, String> {
    let om = ctx().try_city().and_then(|c| c.get_occupant_manager()).ok_or("no occupant manager")?;
    let mut seen = NetCount::new();
    om.iterate_occupants(count_net_cb, (&raw mut seen).cast::<c_void>(), None, None, 0);
    Ok(seen.into_iter().find(|(_, n)| *n > 1).map(|((x, z, t), n)| (x, z, t, n)))
}

/// The first cell covered by two distinct lot objects, with how many cover it. Each lot is counted once by
/// identity, marking the cells of its bounding rectangle (inclusive, after its facing).
fn overlapping_lot_cell() -> Result<Option<(i32, i32, u32)>, String> {
    let city = ctx().try_city().ok_or("no city")?;
    let lm = city.get_lot_manager().ok_or("no lot manager")?;
    let (cx, cz) = (city.cell_count_x(), city.cell_count_z());
    let mut lots = Vec::new();
    lm.get_lots_in_cell_rect(&mut lots, 0, 0, cx - 1, cz - 1, false);
    let mut seen = HashSet::new();
    let mut cover: BTreeMap<(i32, i32), u32> = BTreeMap::new();
    for lot in &lots {
        if !seen.insert(Rc::as_ptr(lot).cast::<()>()) {
            continue;
        }
        let mut r = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
        lot.get_bounding_rect(&mut r);
        for z in r.y1..=r.y2 {
            for x in r.x1..=r.x2 {
                *cover.entry((x, z)).or_insert(0) += 1;
            }
        }
    }
    Ok(cover.into_iter().find(|(_, n)| *n > 1).map(|((x, z), n)| (x, z, n)))
}

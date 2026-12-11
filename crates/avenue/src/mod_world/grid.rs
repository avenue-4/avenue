//! Bulk map reads for the mod API (`avenue_mod_api::SimView::grid`). Each map is a simulation grid read tract by tract through the sim-grid cell accessor (`av_lib::sim_grid`, u8 cell values). The requested size is checked against `avenue_mod_api::GRID_BYTES` before anything is allocated.

use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{PollutionSimulator_PollutionType as Pollution, SimGridInterface};
use avenue_mod_api::{CellRect, GRID_BYTES, GridData, GridMap, GridValueKind};

/// The tracts of `grid` under `rect`, one value per tract, each written by `put`; `None` when the rectangle misses
/// the map or its tracts pass [`GRID_BYTES`].
fn sample<T: 'static>(
    grid: &dyn SimGridInterface<T>,
    rect: CellRect,
    kind: GridValueKind,
    put: impl Fn(T, &mut Vec<u8>),
) -> Option<GridData> {
    let shift = u8::try_from(grid.get_tract_shift()).ok()?;
    let tracts = (u32::try_from(grid.get_tract_count_x()).ok()?, u32::try_from(grid.get_tract_count_z()).ok()?);
    let (x0, z0, width, height) = GridData::tracts_of(rect, shift, tracts)?;
    let len = usize::try_from(width).ok()?.checked_mul(usize::try_from(height).ok()?)?.checked_mul(kind.size())?;
    if len > GRID_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(len);
    for z in z0..z0 + height {
        for x in x0..x0 + width {
            // The corner cell of the tract: GetCellValue shifts it back to the tract.
            let cell_x = i32::try_from(x << shift).ok()?;
            let cell_z = i32::try_from(z << shift).ok()?;
            put(grid.get_cell_value(cell_x, cell_z), &mut bytes);
        }
    }
    GridData::new(width, height, shift, kind, bytes)
}

fn u8_grid(grid: Option<Rc<dyn SimGridInterface<u8>>>, rect: CellRect) -> Option<GridData> {
    sample(&*grid?, rect, GridValueKind::U8, |value, out| out.push(value))
}

fn i16_grid(grid: Option<Rc<dyn SimGridInterface<i16>>>, rect: CellRect) -> Option<GridData> {
    sample(&*grid?, rect, GridValueKind::I16, |value, out| out.extend_from_slice(&value.to_le_bytes()))
}

/// One map of the open city under `rect`; `None` with no city, no such simulator, or a rectangle too large.
pub(super) fn read(map: GridMap, rect: CellRect) -> Option<GridData> {
    let city = ctx().try_city()?;
    let pollution = |kind: Pollution| city.get_pollution_simulator().and_then(|p| p.get_pollution_grid(kind));
    match map {
        GridMap::LandValue => u8_grid(city.get_land_value_simulator().and_then(|s| s.get_total_land_value_map()), rect),
        GridMap::Crime => u8_grid(city.get_crime_simulator().and_then(|s| s.get_crime_grid()), rect),
        GridMap::AirPollution => i16_grid(pollution(Pollution::AIR), rect),
        GridMap::WaterPollution => i16_grid(pollution(Pollution::WATER), rect),
        GridMap::GarbagePollution => i16_grid(pollution(Pollution::GARBAGE), rect),
        GridMap::RadiationPollution => i16_grid(pollution(Pollution::RADIATION), rect),
        GridMap::Traffic => u8_grid(city.get_traffic_simulator().and_then(|s| s.get_congestion_map()), rect),
        GridMap::Flammability => {
            u8_grid(city.get_flammability_simulator().and_then(|s| s.get_flammability_grid()), rect)
        }
        GridMap::Power => u8_grid(city.get_power_simulator().and_then(|s| s.get_powered_grid()), rect),
        GridMap::Water => u8_grid(city.get_plumbing_simulator().and_then(|s| s.get_watered_grid()), rect),
        GridMap::FireCoverage => {
            u8_grid(city.get_fire_protection_simulator().and_then(|s| s.get_fire_protection_grid()), rect)
        }
        GridMap::PoliceCoverage => u8_grid(city.get_police_simulator().and_then(|s| s.get_police_power_grid()), rect),
    }
}

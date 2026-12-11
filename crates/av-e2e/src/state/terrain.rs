//! Terrain: TerrainMapInterface (altitudes, water cells), TerrainInterface (flags, brush costs) and
//! SurfaceWaterInterface (water depth).
//!
//! Cell reads use the cell centre (16x+8, 16z+8), a cell being 16 m wide.

use super::{City, R};
use crate::snapshot;
use av_iface::prelude::ctx;

snapshot! {
    /// Whole-city terrain summary (a walk of every cell centre).
    pub struct TerrainState {
        /// Cells walked (cell_count_x * cell_count_z).
        pub cells: u32,
        /// Lowest cell-centre altitude (metres).
        pub min_altitude: f32,
        /// Highest cell-centre altitude.
        pub max_altitude: f32,
        /// Sum of the cell-centre altitudes (changes with any terraforming).
        pub altitude_sum: f64,
        /// Cells for which TerrainMapInterface::CellHasWater is true.
        pub water_cells: u32,
        /// TerrainMapInterface::GetSeaLevel (metres).
        pub sea_level: f32,
    }
}

impl City {
    fn terrain_map(&self) -> R<std::rc::Rc<dyn av_iface::TerrainMapInterface>> {
        ctx().try_terrain_map().ok_or_else(|| "no terrain map (no city)".to_string())
    }

    /// TerrainMapInterface::GetAltitude at the centre of cell (x, z) (16x+8, 16z+8).
    pub fn altitude(&self, x: i32, z: i32) -> R<f32> {
        Ok(self.terrain_map()?.get_altitude(x as f32 * 16.0 + 8.0, z as f32 * 16.0 + 8.0))
    }

    /// TerrainMapInterface::GetAltitudeAtVertex: the altitude of grid vertex (x, z) (the corner at
    /// the north-west of cell (x, z); vertices run 0..=cell_count).
    pub fn vertex_altitude(&self, x: i32, z: i32) -> R<f32> {
        Ok(self.terrain_map()?.get_altitude_at_vertex(x, z))
    }

    /// TerrainMapInterface::CellHasWater.
    pub fn has_water(&self, x: i32, z: i32) -> R<bool> {
        if x < 0 || z < 0 {
            return Err(format!("cell ({x}, {z}) is outside the city"));
        }
        Ok(self.terrain_map()?.cell_has_water(x as u32, z as u32))
    }

    /// SurfaceWaterInterface::GetWaterDepthForCell (metres of water over the cell).
    pub fn water_depth(&self, x: i32, z: i32) -> R<f32> {
        let w = self.get("surface water", |c| c.get_surface_water())?;
        Ok(w.get_water_depth_for_cell(x, z))
    }

    /// Bits 0-1 come from vertex flag bits 5-6, bit 2 from bit 9, and bit 3 from bit 13; cells outside the city report 0.
    pub fn terrain_cell_flags(&self, x: u32, z: u32) -> R<u32> {
        let t = self.get("terrain", |c| c.get_terrain())?;
        Ok(t.get_terrain_cell_flags(x, z))
    }

    /// TerrainInterface::GetDefaultTerrainRaiseLowerAmount (kTerrainRaiseLowerAmount, tuning
    /// parameter 0x48cd7b73; 20 compiled in).
    pub fn terrain_raise_lower_amount(&self) -> R<f32> {
        let t = self.get("terrain", |c| c.get_terrain())?;
        Ok(t.get_default_terrain_raise_lower_amount())
    }

    /// Returns the cost of one application of the given brush. Brushes the terrain does not recognise cost 32.
    pub fn brush_cost(&self, brush: u32) -> R<i64> {
        let t = self.get("terrain", |c| c.get_terrain())?;
        Ok(t.get_cost_per_brush_application(brush))
    }

    /// The terrain summary: min/max/sum of the cell-centre altitudes and the water cell count.
    pub fn terrain(&self) -> R<TerrainState> {
        let (w, h) = self.size_cells()?;
        let t = self.terrain_map()?;
        let (mut min, mut max, mut sum, mut water) = (f32::INFINITY, f32::NEG_INFINITY, 0f64, 0u32);
        for z in 0..h {
            for x in 0..w {
                let a = t.get_altitude(x as f32 * 16.0 + 8.0, z as f32 * 16.0 + 8.0);
                min = min.min(a);
                max = max.max(a);
                sum += a as f64;
                if t.cell_has_water(x, z) {
                    water += 1;
                }
            }
        }
        if w * h == 0 {
            return Err("the city has no cells".to_string());
        }
        Ok(TerrainState {
            cells: w * h,
            min_altitude: min,
            max_altitude: max,
            altitude_sum: sum,
            water_cells: water,
            sea_level: t.get_sea_level(),
        })
    }
}

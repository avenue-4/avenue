//! Water: reads of PlumbingSimulator through PlumbingSimulatorInterface
//! (`City::get_plumbing_simulator`, av_api av-sim/isc4_plumbing_simulator.rs): the watered grid,
//! pipe, source and building counts, production, consumption and demand.
//!
//! Units: the production/consumed/demand figures are the simulator's own integers (gallons).

use av_iface::PlumbingSimulatorInterface;
use std::rc::Rc;

use super::{City, R};
use crate::snapshot;

macro_rules! getter {
    ($($(#[$m:meta])* $name:ident : $t:ty = $call:ident;)*) => {$(
        $(#[$m])*
        pub fn $name(&self) -> R<$t> {
            Ok(self.water_sim()?.$call())
        }
    )*};
}

impl City {
    fn water_sim(&self) -> R<Rc<dyn PlumbingSimulatorInterface>> {
        self.get("plumbing simulator", |c| c.get_plumbing_simulator())
    }

    getter! {
        /// Number of pipes in the water network.
        water_pipes: i32 = get_num_pipes;
        /// Number of distressed water pipes.
        water_distressed_pipes: i32 = get_num_distressed_pipes;
        /// Number of burst water pipes.
        water_burst_pipes: i32 = get_num_burst_pipes;
        /// Number of buildings that have water.
        water_watered_buildings: i32 = get_num_watered_buildings;
        /// Number of buildings without water.
        water_unwatered_buildings: i32 = get_num_unwatered_buildings;
        /// Number of water sources.
        water_sources: i32 = get_num_water_sources;
        /// Number of polluted water sources.
        water_polluted_sources: i32 = get_num_polluted_water_sources;
        /// Water production capacity.
        water_production: i32 = get_water_production_capacity;
        /// Water consumed.
        water_consumed: i32 = get_water_consumed;
        /// Water imported.
        water_imported: i32 = get_water_imported;
        /// Water exported.
        water_exported: i32 = get_water_exported;
        /// Water demand.
        water_demand: i32 = get_water_demand;
    }

    /// Whether the cell at the given coordinates has water.
    pub fn is_cell_watered(&self, x: i32, z: i32) -> R<bool> {
        Ok(self.water_sim()?.is_cell_watered(x, z))
    }

    /// Water supply value of the cell at the given coordinates.
    pub fn water_supply_value(&self, x: i32, z: i32) -> R<u8> {
        Ok(self.water_sim()?.get_supply_value(x, z))
    }

    /// Whether the cell at the given coordinates contains watered buildings.
    pub fn water_buildings_in_cell(&self, x: i32, z: i32) -> R<bool> {
        Ok(self.water_sim()?.are_watered_buildings_in_cell(x, z))
    }

    /// Number of water producers.
    pub fn water_producer_count(&self) -> R<usize> {
        let mut v = Vec::new();
        self.water_sim()?.get_water_producers(&mut v);
        Ok(v.len())
    }

    /// Counts the cells that have water, by walking the whole city grid and testing bit 0 of each cell, the same bit `is_cell_watered` reads.
    /// Only bit 0 means water; the other bits do not. Pipe cells without water are stored as 8 by the idle update, so they stay non-zero but are not counted.
    /// Returns an error when the grid is missing.
    pub fn watered_cell_count(&self) -> R<i32> {
        let c = self.raw()?;
        let g = self.water_sim()?.get_watered_grid().ok_or("the plumbing simulator has no watered grid")?;
        let mut n = 0;
        for x in 0..c.cell_count_x() {
            for z in 0..c.cell_count_z() {
                if g.get_cell_value(x, z) & 1 != 0 {
                    n += 1;
                }
            }
        }
        Ok(n)
    }
}

snapshot! {
    /// The water network of the city.
    pub struct WaterState {
        pub pipes: i32,
        pub distressed_pipes: i32,
        pub burst_pipes: i32,
        pub watered_buildings: i32,
        pub unwatered_buildings: i32,
        pub sources: i32,
        pub polluted_sources: i32,
        pub producers: usize,
        /// Water production capacity.
        pub production: i32,
        pub consumed: i32,
        pub imported: i32,
        pub exported: i32,
        pub demand: i32,
        /// Cells of the watered grid that are non-zero.
        pub watered_cells: i32,
    }
}

impl City {
    /// The whole water state (one grid walk of the city).
    pub fn water(&self) -> R<WaterState> {
        Ok(WaterState {
            pipes: self.water_pipes()?,
            distressed_pipes: self.water_distressed_pipes()?,
            burst_pipes: self.water_burst_pipes()?,
            watered_buildings: self.water_watered_buildings()?,
            unwatered_buildings: self.water_unwatered_buildings()?,
            sources: self.water_sources()?,
            polluted_sources: self.water_polluted_sources()?,
            producers: self.water_producer_count()?,
            production: self.water_production()?,
            consumed: self.water_consumed()?,
            imported: self.water_imported()?,
            exported: self.water_exported()?,
            demand: self.water_demand()?,
            watered_cells: self.watered_cell_count()?,
        })
    }
}

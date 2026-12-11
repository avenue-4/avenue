//! Pollution and garbage: reads of the city's pollution simulator via `City::get_pollution_simulator`: air, water, garbage and radiation per cell, the city averages, the garbage ledger and the garbage buildings.
//! Units: cell values are the simulator's own integers (a cell maps to its tract); the garbage figures are in the simulator's garbage units.

use av_iface::PollutionSimulator_PollutionType as Kind;
use av_iface::PollutionSimulatorInterface;
use std::rc::Rc;

use super::{City, R};
use crate::snapshot;

/// The four pollution layers: AIR 0, WATER 1, GARBAGE 2, RADIATION 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pollution {
    Air,
    Water,
    Garbage,
    Radiation,
}
crate::leaf_diff!(Pollution);

impl Pollution {
    fn kind(self) -> Kind {
        match self {
            Pollution::Air => Kind::AIR,
            Pollution::Water => Kind::WATER,
            Pollution::Garbage => Kind::GARBAGE,
            Pollution::Radiation => Kind::RADIATION,
        }
    }
}

macro_rules! getter {
    ($($(#[$m:meta])* $name:ident : $t:ty = $call:ident;)*) => {$(
        $(#[$m])*
        pub fn $name(&self) -> R<$t> {
            Ok(self.pollution_sim()?.$call())
        }
    )*};
}

impl City {
    fn pollution_sim(&self) -> R<Rc<dyn PollutionSimulatorInterface>> {
        self.get("pollution simulator", |c| c.get_pollution_simulator())
    }

    getter! {
        /// City-wide average air pollution value.
        pollution_average_air: i32 = get_average_air_value;
        /// City-wide average water pollution value.
        pollution_average_water: i32 = get_average_water_value;
        /// City-wide average garbage value.
        pollution_average_garbage: i32 = get_average_garbage_value;
        /// Current garbage supply.
        garbage_supply: i32 = get_garbage_supply;
        /// Garbage capacity.
        garbage_capacity: i32 = get_garbage_capacity;
        /// Garbage capacity of one landfill tile.
        garbage_landfill_tile_capacity: i32 = get_landfill_tile_capacity;
        /// Total garbage not yet collected.
        garbage_uncollected: i32 = get_total_garbage_uncollected;
        /// Whether any garbage is uncollected.
        garbage_is_uncollected: bool = is_garbage_uncollected;
        /// Monthly capacity of incinerators.
        garbage_monthly_incinerator_capacity: i32 = get_monthly_incinerator_capacity;
        /// Monthly capacity of waste-to-energy plants.
        garbage_monthly_waste_to_energy_capacity: i32 = get_monthly_waste_to_energy_capacity;
        /// Garbage abducted last month.
        garbage_abducted_prev_month: i32 = get_garbage_abducted_prev_month;
        /// Garbage produced last month.
        garbage_produced_prev_month: u64 = get_garbage_produced_prev_month;
        /// Garbage imported last month.
        garbage_imported_prev_month: u64 = get_garbage_imported_prev_month;
        /// Garbage exported last month.
        garbage_exported_prev_month: u64 = get_garbage_exported_prev_month;
        /// Garbage incinerated last month.
        garbage_incinerated_prev_month: u64 = get_garbage_incinerated_prev_month;
        /// Garbage converted to energy last month.
        garbage_to_energy_prev_month: u64 = get_garbage_converted_to_energy_prev_month;
        /// Garbage landfilled last month.
        garbage_landfilled_prev_month: u64 = get_garbage_landfilled_prev_month;
        /// Number of incinerator buildings.
        incinerator_count: i32 = get_incinerator_count;
        /// Number of waste-to-energy buildings.
        waste_to_energy_count: i32 = get_waste_to_energy_building_count;
        /// Number of recycling centers.
        recycling_center_count: i32 = get_recycling_center_count;
        /// Number of water treatment plants.
        water_treatment_plant_count: i32 = get_water_treatment_plant_count;
    }

    /// Value of one pollution layer at the cell (x, z).
    pub fn pollution_at(&self, kind: Pollution, x: i32, z: i32) -> R<i32> {
        Ok(self.pollution_sim()?.get_pollution_value(kind.kind(), x, z))
    }

    /// Whether the cell at (x, z) is radioactive.
    pub fn is_radioactive(&self, x: u32, z: u32) -> R<bool> {
        Ok(self.pollution_sim()?.is_radioactive(x, z))
    }

    /// Recycling center effect, as a fraction.
    pub fn recycling_center_effect(&self) -> R<f32> {
        Ok(self.pollution_sim()?.get_recycling_center_effect().0)
    }

    /// Cells whose value of one layer is above zero, and the sum of those values (a walk of the whole city grid).
    pub fn pollution_cells_above_zero(&self, kind: Pollution) -> R<(i32, i64)> {
        let c = self.raw()?;
        let s = self.pollution_sim()?;
        let (mut n, mut sum) = (0, 0i64);
        for x in 0..c.cell_count_x() {
            for z in 0..c.cell_count_z() {
                let v = s.get_pollution_value(kind.kind(), x, z);
                if v > 0 {
                    n += 1;
                    sum += v as i64;
                }
            }
        }
        Ok((n, sum))
    }
}

snapshot! {
    /// Pollution layers and the garbage ledger.
    pub struct PollutionState {
        pub average_air: i32,
        pub average_water: i32,
        pub average_garbage: i32,
        /// Cells with air pollution above zero.
        pub air_cells: i32,
        /// Sum of the positive air values.
        pub air_sum: i64,
        pub water_cells: i32,
        pub water_sum: i64,
        pub garbage_cells: i32,
        pub garbage_sum: i64,
        pub radiation_cells: i32,
        pub radiation_sum: i64,
        pub garbage_supply: i32,
        pub garbage_capacity: i32,
        pub landfill_tile_capacity: i32,
        pub garbage_uncollected: i32,
        pub monthly_incinerator_capacity: i32,
        pub monthly_waste_to_energy_capacity: i32,
        pub produced_prev_month: u64,
        pub imported_prev_month: u64,
        pub exported_prev_month: u64,
        pub incinerated_prev_month: u64,
        pub to_energy_prev_month: u64,
        pub landfilled_prev_month: u64,
        pub incinerators: i32,
        pub waste_to_energy_plants: i32,
        pub recycling_centers: i32,
        pub water_treatment_plants: i32,
    }
}

impl City {
    /// The whole pollution state (four grid walks of the city).
    pub fn pollution(&self) -> R<PollutionState> {
        let (air_cells, air_sum) = self.pollution_cells_above_zero(Pollution::Air)?;
        let (water_cells, water_sum) = self.pollution_cells_above_zero(Pollution::Water)?;
        let (garbage_cells, garbage_sum) = self.pollution_cells_above_zero(Pollution::Garbage)?;
        let (radiation_cells, radiation_sum) = self.pollution_cells_above_zero(Pollution::Radiation)?;
        Ok(PollutionState {
            average_air: self.pollution_average_air()?,
            average_water: self.pollution_average_water()?,
            average_garbage: self.pollution_average_garbage()?,
            air_cells,
            air_sum,
            water_cells,
            water_sum,
            garbage_cells,
            garbage_sum,
            radiation_cells,
            radiation_sum,
            garbage_supply: self.garbage_supply()?,
            garbage_capacity: self.garbage_capacity()?,
            landfill_tile_capacity: self.garbage_landfill_tile_capacity()?,
            garbage_uncollected: self.garbage_uncollected()?,
            monthly_incinerator_capacity: self.garbage_monthly_incinerator_capacity()?,
            monthly_waste_to_energy_capacity: self.garbage_monthly_waste_to_energy_capacity()?,
            produced_prev_month: self.garbage_produced_prev_month()?,
            imported_prev_month: self.garbage_imported_prev_month()?,
            exported_prev_month: self.garbage_exported_prev_month()?,
            incinerated_prev_month: self.garbage_incinerated_prev_month()?,
            to_energy_prev_month: self.garbage_to_energy_prev_month()?,
            landfilled_prev_month: self.garbage_landfilled_prev_month()?,
            incinerators: self.incinerator_count()?,
            waste_to_energy_plants: self.waste_to_energy_count()?,
            recycling_centers: self.recycling_center_count()?,
            water_treatment_plants: self.water_treatment_plant_count()?,
        })
    }
}

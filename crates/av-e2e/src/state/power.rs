//! Power: reads of PowerSimulator through PowerSimulatorInterface (`City::get_power_simulator`,
//! av_api av-sim/isc4_power_simulator.rs): monthly production/demand/requirement, consumer and
//! plant counts, per-cell powered/wired, the powered grid, strike state.
//!
//! Units: the monthly figures are the simulator's own integers (MW-hours as the original keeps
//! them); percentages are Percentage fractions (1.0 = 100%).

use av_iface::PowerSimulator_PowerSourceType as PowerSourceType;
use av_iface::PowerSimulatorInterface;
use std::rc::Rc;

use super::{City, R};
use crate::snapshot;

macro_rules! getter {
    ($($(#[$m:meta])* $name:ident : $t:ty = $call:ident;)*) => {$(
        $(#[$m])*
        pub fn $name(&self) -> R<$t> {
            Ok(self.power_sim()?.$call())
        }
    )*};
}

impl City {
    fn power_sim(&self) -> R<Rc<dyn PowerSimulatorInterface>> {
        self.get("power simulator", |c| c.get_power_simulator())
    }

    getter! {
        /// Monthly power production.
        power_monthly_production: i32 = get_monthly_production;
        /// Monthly power demand.
        power_monthly_demand: i32 = get_monthly_demand;
        /// Monthly power requirement.
        power_monthly_requirement: i32 = get_monthly_requirement;
        /// Monthly power consumption.
        power_monthly_consumption: i32 = get_monthly_consumption;
        /// Monthly power imported.
        power_monthly_import: i32 = get_monthly_import;
        /// Monthly power exported.
        power_monthly_export: i32 = get_monthly_export;
        /// Annual power consumption.
        power_annual_consumption: i32 = get_annual_consumption;
        /// Number of powered consumers.
        power_powered_consumers: i32 = get_powered_consumer_count;
        /// Number of unpowered consumers.
        power_unpowered_consumers: i32 = get_unpowered_consumer_count;
        /// Number of power plants.
        power_plant_count: i32 = get_power_plant_count;
        /// Number of power poles.
        power_pole_count: i32 = get_power_pole_count;
        /// Number of overworked power plants.
        power_overworked_plants: i32 = get_overworked_power_plant_count;
        /// Number of aged power plants.
        power_aged_plants: i32 = get_aged_power_plant_count;
        /// Number of distressed power plants.
        power_distressed_plants: i32 = get_distressed_power_plant_count;
        /// Whether a power strike is in progress.
        power_on_strike: bool = is_on_strike;
        /// Chance of a strike.
        power_chance_of_strike: f32 = get_chance_of_strike;
        /// Length of the current strike.
        power_strike_length: i32 = get_strike_length;
    }

    /// Funding level as a fraction (1.0 = 100%).
    pub fn power_funding(&self) -> R<f32> {
        Ok(self.power_sim()?.get_funding_percent().0)
    }

    /// Strike efficiency as a fraction.
    pub fn power_strike_efficiency(&self) -> R<f32> {
        Ok(self.power_sim()?.get_strike_efficiency_percent().0)
    }

    /// Supply value at the given cell.
    pub fn power_supply_value(&self, x: i32, z: i32) -> R<i32> {
        Ok(self.power_sim()?.get_supply_value(x, z))
    }

    /// Whether the given cell is powered.
    pub fn is_cell_powered(&self, x: i32, z: i32) -> R<bool> {
        Ok(self.power_sim()?.is_powered(x, z))
    }

    /// Whether the given cell is wired (a power line or pole reaches it).
    pub fn is_cell_wired(&self, x: i32, z: i32) -> R<bool> {
        Ok(self.power_sim()?.is_wired(x, z))
    }

    /// Number of power plants for each of the ten source types (`PowerSourceType::COUNT`).
    pub fn power_plants_by_type(&self) -> R<Vec<i32>> {
        let s = self.power_sim()?;
        Ok((0..PowerSourceType::COUNT).map(|t| s.get_power_plant_count_by_type(PowerSourceType(t))).collect())
    }

    /// Annual consumption for each power source type.
    pub fn power_annual_consumption_by_type(&self) -> R<Vec<i32>> {
        let s = self.power_sim()?;
        Ok((0..PowerSourceType::COUNT as i32).map(|t| s.get_annual_consumption_by_power_type(t)).collect())
    }

    /// Number of powered cells, found by walking the whole city grid.
    /// The grid stores `wire ? 1 + powered : 0` per cell, so 1 means wired but unpowered and 2 means powered.
    /// Errors when the grid is missing.
    pub fn powered_cell_count(&self) -> R<i32> {
        let c = self.raw()?;
        let g = self.power_sim()?.get_powered_grid().ok_or("the power simulator has no powered grid")?;
        let mut n = 0;
        for x in 0..c.cell_count_x() {
            for z in 0..c.cell_count_z() {
                if g.get_cell_value(x, z) == 2 {
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    /// Number of wired cells, found by walking the whole grid.
    pub fn wired_cell_count(&self) -> R<i32> {
        let c = self.raw()?;
        let s = self.power_sim()?;
        let mut n = 0;
        for x in 0..c.cell_count_x() {
            for z in 0..c.cell_count_z() {
                if s.is_wired(x, z) {
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    /// Current efficiency of every plant, as fractions, in plant-list order.
    pub fn power_plant_efficiencies(&self) -> R<Vec<f32>> {
        let s = self.power_sim()?;
        let mut plants = Vec::new();
        s.get_power_plants(&mut plants);
        Ok(plants.iter().map(|p| s.get_current_plant_efficiency_percent(Some(p))).collect())
    }
}

snapshot! {
    /// The power network of the city.
    pub struct PowerState {
        /// Monthly power production.
        pub monthly_production: i32,
        /// Monthly power demand.
        pub monthly_demand: i32,
        /// Monthly power requirement.
        pub monthly_requirement: i32,
        /// Monthly power consumption.
        pub monthly_consumption: i32,
        pub monthly_import: i32,
        pub monthly_export: i32,
        pub annual_consumption: i32,
        pub powered_consumers: i32,
        pub unpowered_consumers: i32,
        pub plant_count: i32,
        pub plants_by_type: Vec<i32>,
        pub pole_count: i32,
        pub overworked_plants: i32,
        pub aged_plants: i32,
        pub distressed_plants: i32,
        /// Cells of the powered grid that are non-zero.
        pub powered_cells: i32,
        /// Cells reached by the wiring (IsWired).
        pub wired_cells: i32,
        pub on_strike: bool,
        /// Fraction (1.0 = 100%).
        pub funding: f32,
    }
}

impl City {
    /// The whole power state (two grid walks of the city).
    pub fn power(&self) -> R<PowerState> {
        Ok(PowerState {
            monthly_production: self.power_monthly_production()?,
            monthly_demand: self.power_monthly_demand()?,
            monthly_requirement: self.power_monthly_requirement()?,
            monthly_consumption: self.power_monthly_consumption()?,
            monthly_import: self.power_monthly_import()?,
            monthly_export: self.power_monthly_export()?,
            annual_consumption: self.power_annual_consumption()?,
            powered_consumers: self.power_powered_consumers()?,
            unpowered_consumers: self.power_unpowered_consumers()?,
            plant_count: self.power_plant_count()?,
            plants_by_type: self.power_plants_by_type()?,
            pole_count: self.power_pole_count()?,
            overworked_plants: self.power_overworked_plants()?,
            aged_plants: self.power_aged_plants()?,
            distressed_plants: self.power_distressed_plants()?,
            powered_cells: self.powered_cell_count()?,
            wired_cells: self.wired_cell_count()?,
            on_strike: self.power_on_strike()?,
            funding: self.power_funding()?,
        })
    }
}

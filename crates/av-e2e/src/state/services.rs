//! City services: police (PoliceSimulator), fire protection (FireProtectionSimulator),
//! crime (CrimeSimulator), school and health ratings (ResidentialSimulator) and the
//! civic building simulator (CivicBuildingSimulator), each through its interface
//! (av_api av-sim/isc4_*_simulator.rs).
//!
//! Units: coverage and rating floats are fractions (Percentage / the original's float,
//! 1.0 = 100%); the coverage grids are the simulators' u8 cells.
//!
//! NOT READ: the civic building simulator exposes only GetLandmarkCount and IsBuildingExcluded
//! (av_api isc4_civic_building_simulator.rs:21-29); GetConditionalBuildingStatus needs a
//! building id the test must supply, so it is not in the snapshot.

use av_iface::{
    CivicBuildingSimulatorInterface, CrimeSimulatorInterface, FireProtectionSimulatorInterface,
    PoliceSimulatorInterface, ResidentialSimulatorInterface, SimGridInterface,
};
use std::rc::Rc;

use super::{City, R};
use crate::snapshot;

impl City {
    fn police_sim(&self) -> R<Rc<dyn PoliceSimulatorInterface>> {
        self.get("police simulator", |c| c.get_police_simulator())
    }
    fn fire_sim(&self) -> R<Rc<dyn FireProtectionSimulatorInterface>> {
        self.get("fire protection simulator", |c| c.get_fire_protection_simulator())
    }
    fn crime_sim(&self) -> R<Rc<dyn CrimeSimulatorInterface>> {
        self.get("crime simulator", |c| c.get_crime_simulator())
    }
    fn residential_sim(&self) -> R<Rc<dyn ResidentialSimulatorInterface>> {
        self.get("residential simulator", |c| c.get_residential_simulator())
    }
    fn civic_sim(&self) -> R<Rc<dyn CivicBuildingSimulatorInterface>> {
        self.get("civic building simulator", |c| c.get_civic_building_simulator())
    }

    /// Cells with a non-zero value in a u8 city grid, and their sum (whole-grid walk).
    fn grid_nonzero(&self, g: &dyn SimGridInterface<u8>) -> R<(i32, i64)> {
        let c = self.raw()?;
        let (mut n, mut sum) = (0, 0i64);
        for x in 0..c.cell_count_x() {
            for z in 0..c.cell_count_z() {
                let v = g.get_cell_value(x, z);
                if v != 0 {
                    n += 1;
                    sum += v as i64;
                }
            }
        }
        Ok((n, sum))
    }

    // ---- police ----

    /// Returns the number of police stations.
    pub fn police_station_count(&self) -> R<i32> {
        Ok(self.police_sim()?.get_police_station_count())
    }
    /// Returns the police coverage percentage as a fraction (1.0 = 100%).
    pub fn police_percent_coverage(&self) -> R<f32> {
        Ok(self.police_sim()?.get_percent_coverage().0)
    }
    /// Returns the average police coverage.
    pub fn police_average_coverage(&self) -> R<f32> {
        Ok(self.police_sim()?.get_average_coverage())
    }
    /// Returns whether the police are on strike.
    pub fn police_on_strike(&self) -> R<bool> {
        Ok(self.police_sim()?.is_on_strike())
    }
    /// Returns the chance of a police strike.
    pub fn police_chance_of_strike(&self) -> R<f32> {
        Ok(self.police_sim()?.get_chance_of_strike())
    }
    /// Returns the police coverage value at the given cell.
    pub fn police_coverage_at(&self, x: i32, z: i32) -> R<u8> {
        let g = self.police_sim()?.get_police_power_grid().ok_or("no police power grid")?;
        Ok(g.get_cell_value(x, z))
    }
    /// Returns the efficiency of every police station, in the same order as the police station list.
    pub fn police_station_efficiencies(&self) -> R<Vec<f32>> {
        let s = self.police_sim()?;
        let mut v = Vec::new();
        s.get_police_stations(&mut v);
        Ok(v.iter().map(|o| s.get_station_efficiency(Some(o))).collect())
    }
    /// Returns the number of jails.
    pub fn jail_count(&self) -> R<i32> {
        Ok(self.police_sim()?.get_jail_count())
    }
    /// Returns the jail capacity.
    pub fn jail_capacity(&self) -> R<i32> {
        Ok(self.police_sim()?.get_jail_capacity())
    }
    /// Returns the current jail population.
    pub fn jail_population(&self) -> R<i32> {
        Ok(self.police_sim()?.get_jail_population())
    }
    /// Returns the number of criminals.
    pub fn criminal_count(&self) -> R<i32> {
        Ok(self.police_sim()?.get_criminal_count())
    }
    /// Returns the number of arrests.
    pub fn arrest_count(&self) -> R<i32> {
        Ok(self.police_sim()?.get_arrest_count())
    }

    // ---- fire ----

    /// Returns the number of fire stations.
    pub fn fire_station_count(&self) -> R<i32> {
        Ok(self.fire_sim()?.get_fire_station_count())
    }
    /// Returns the fire protection coverage percentage as a fraction.
    pub fn fire_percent_coverage(&self) -> R<f32> {
        Ok(self.fire_sim()?.get_percent_coverage().0)
    }
    /// Returns the average fire protection coverage.
    pub fn fire_average_coverage(&self) -> R<f32> {
        Ok(self.fire_sim()?.get_average_coverage())
    }
    /// Returns whether the fire department is on strike.
    pub fn fire_on_strike(&self) -> R<bool> {
        Ok(self.fire_sim()?.is_on_strike())
    }
    /// Returns the chance of a fire department strike.
    pub fn fire_chance_of_strike(&self) -> R<f32> {
        Ok(self.fire_sim()?.get_chance_of_strike())
    }
    /// Returns the fire protection coverage value at the given cell.
    pub fn fire_coverage_at(&self, x: i32, z: i32) -> R<u8> {
        let g = self.fire_sim()?.get_fire_protection_grid().ok_or("no fire protection grid")?;
        Ok(g.get_cell_value(x, z))
    }
    /// Returns the efficiency of every fire station, in the same order as the fire station list.
    pub fn fire_station_efficiencies(&self) -> R<Vec<f32>> {
        let s = self.fire_sim()?;
        let mut v = Vec::new();
        s.get_fire_stations(&mut v);
        Ok(v.iter().map(|o| s.get_station_efficiency(Some(o))).collect())
    }

    // ---- crime ----

    /// Returns the average crime level.
    pub fn crime_average(&self) -> R<i32> {
        Ok(self.crime_sim()?.get_average_crime())
    }
    /// Returns the monthly crime count.
    pub fn crime_monthly_count(&self) -> R<i32> {
        Ok(self.crime_sim()?.get_monthly_crime_count())
    }
    /// Returns the crime value stored in the crime grid at the given cell.
    pub fn crime_at(&self, x: i32, z: i32) -> R<u8> {
        let g = self.crime_sim()?.get_crime_grid().ok_or("no crime grid")?;
        Ok(g.get_cell_value(x, z))
    }

    // ---- health and schools ----

    /// Returns the school system rating, from 0 to 1.
    pub fn school_rating(&self) -> R<f32> {
        Ok(self.residential_sim()?.get_school_system_rating())
    }
    /// Returns the health system rating, from 0 to 1.
    pub fn health_rating(&self) -> R<f32> {
        Ok(self.residential_sim()?.get_health_system_rating())
    }
    /// Returns the number of school buildings.
    pub fn school_building_count(&self) -> R<i32> {
        Ok(self.residential_sim()?.get_school_building_count())
    }
    /// Returns the number of hospital buildings.
    pub fn hospital_building_count(&self) -> R<i32> {
        Ok(self.residential_sim()?.get_hospital_building_count())
    }
    /// Returns the residential simulator's own population total.
    pub fn residential_population(&self) -> R<i32> {
        Ok(self.residential_sim()?.get_population())
    }

    // ---- civic ----

    /// Returns the number of landmarks.
    pub fn landmark_count(&self) -> R<i32> {
        Ok(self.civic_sim()?.get_landmark_count())
    }
}

snapshot! {
    /// Services of the city: police, fire, crime, schools, health, landmarks.
    pub struct ServicesState {
        pub police_stations: i32,
        /// Fraction (1.0 = 100%).
        pub police_percent_coverage: f32,
        pub police_average_coverage: f32,
        /// Cells with police coverage above zero.
        pub police_covered_cells: i32,
        pub police_coverage_sum: i64,
        pub police_on_strike: bool,
        /// Station efficiencies in the simulator's station order.
        pub police_efficiencies: Vec<f32>,
        pub jails: i32,
        pub jail_capacity: i32,
        pub jail_population: i32,
        pub criminals: i32,
        pub arrests: i32,
        pub fire_stations: i32,
        pub fire_percent_coverage: f32,
        pub fire_average_coverage: f32,
        pub fire_covered_cells: i32,
        pub fire_coverage_sum: i64,
        pub fire_on_strike: bool,
        pub fire_efficiencies: Vec<f32>,
        pub average_crime: i32,
        pub monthly_crimes: i32,
        pub crime_cells: i32,
        pub crime_sum: i64,
        /// 0..1.
        pub school_rating: f32,
        pub health_rating: f32,
        pub school_buildings: i32,
        pub hospital_buildings: i32,
        pub landmarks: i32,
    }
}

impl City {
    /// The whole services state (three grid walks of the city).
    pub fn services(&self) -> R<ServicesState> {
        let (police_covered_cells, police_coverage_sum) =
            self.grid_nonzero(&*self.police_sim()?.get_police_power_grid().ok_or("no police power grid")?)?;
        let (fire_covered_cells, fire_coverage_sum) =
            self.grid_nonzero(&*self.fire_sim()?.get_fire_protection_grid().ok_or("no fire protection grid")?)?;
        let (crime_cells, crime_sum) =
            self.grid_nonzero(&*self.crime_sim()?.get_crime_grid().ok_or("no crime grid")?)?;
        Ok(ServicesState {
            police_stations: self.police_station_count()?,
            police_percent_coverage: self.police_percent_coverage()?,
            police_average_coverage: self.police_average_coverage()?,
            police_covered_cells,
            police_coverage_sum,
            police_on_strike: self.police_on_strike()?,
            police_efficiencies: self.police_station_efficiencies()?,
            jails: self.jail_count()?,
            jail_capacity: self.jail_capacity()?,
            jail_population: self.jail_population()?,
            criminals: self.criminal_count()?,
            arrests: self.arrest_count()?,
            fire_stations: self.fire_station_count()?,
            fire_percent_coverage: self.fire_percent_coverage()?,
            fire_average_coverage: self.fire_average_coverage()?,
            fire_covered_cells,
            fire_coverage_sum,
            fire_on_strike: self.fire_on_strike()?,
            fire_efficiencies: self.fire_station_efficiencies()?,
            average_crime: self.crime_average()?,
            monthly_crimes: self.crime_monthly_count()?,
            crime_cells,
            crime_sum,
            school_rating: self.school_rating()?,
            health_rating: self.health_rating()?,
            school_buildings: self.school_building_count()?,
            hospital_buildings: self.hospital_building_count()?,
            landmarks: self.landmark_count()?,
        })
    }
}

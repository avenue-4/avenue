//! Shared fixtures of the crime simulator tests: lots, zones, police and a simulator with grids.

use super::*;
pub use crate::aura_simulator::tests_support::{curve, get, grid, put};
use av_testkit::api::{
    FakeBuildingOccupantInterface, FakeLotInterface, FakeLotManager, FakePoliceSimulatorInterface,
    FakeZoneManagerInterface,
};
use std::cell::Cell;

pub struct Building {
    pub purpose: u32,
    pub wealth: u32,
}
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_profile(&self) -> Rc<BuildingOccupant_BuildingProfile> {
        Rc::new(BuildingOccupant_BuildingProfile { purpose: self.purpose, wealth: self.wealth, ..Default::default() })
    }
    fn as_occupant(&self) -> Rc<dyn OccupantInterface> {
        av_testkit::FakeOccupant::at_cell(1, 0, 0).occupant()
    }
}

#[derive(Clone)]
pub struct Lot {
    pub rect: GridRect<i32>,
    pub condition: u32,
    /// (purpose, wealth) of the building, if any.
    pub building: Option<(u32, u32)>,
}

impl Default for Lot {
    fn default() -> Self {
        Lot { rect: GridRect { x1: 0, y1: 0, x2: 1, y2: 1 }, condition: 0, building: Some((1, 1)) }
    }
}

impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_location(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = (self.rect.x1, self.rect.y1);
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect;
    }
    fn get_center(&self, out: &mut [f32; 3]) {
        *out = [88.0, 0.0, 40.0];
    }
    fn get_condition(&self) -> Lot_BuildingCondition {
        Lot_BuildingCondition(self.condition)
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building
            .map(|(purpose, wealth)| Rc::new(Building { purpose, wealth }) as Rc<dyn BuildingOccupantInterface>)
    }
}

pub fn lot(l: Lot) -> Rc<dyn LotInterface> {
    Rc::new(l)
}

/// A lot manager whose random draw and cell lookup always answer the same lot (or none).
pub struct Lots(pub Option<Rc<dyn LotInterface>>);
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_random_lot(&self) -> Option<Rc<dyn LotInterface>> {
        self.0.clone()
    }
    fn get_lot(&self, x: i32, _z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        if x == 0 { self.0.clone() } else { None }
    }
}

/// Every cell has the given zone type, except the cells listed in `zoned` when that is non-empty.
pub struct Zones {
    pub zone: i32,
    pub zoned: Vec<(i32, i32)>,
}
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, x: i32, z: i32) -> i32 {
        if self.zoned.is_empty() || self.zoned.contains(&(x, z)) { self.zone } else { 0 }
    }
}

pub fn zones(zone: i32) -> Rc<Zones> {
    Rc::new(Zones { zone, zoned: Vec::new() })
}

pub struct Police {
    pub power: Rc<dyn SimGridInterface<u8>>,
    pub jail: i32,
    pub unjailed: i32,
    pub processed: Cell<u32>,
}

pub fn police(power: u8, jail: i32, unjailed: i32) -> Rc<Police> {
    Rc::new(Police { power: grid::<u8>(1, 8, power), jail, unjailed, processed: Cell::new(0) })
}

impl Object for Police {}
impl FakePoliceSimulatorInterface for Police {
    fn get_police_power_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.power.clone())
    }
    fn get_jail_population(&self) -> i32 {
        self.jail
    }
    fn reset_unjailed_criminals(&self) -> i32 {
        self.unjailed
    }
    fn process_monthly_crime_stats(&self) {
        self.processed.set(self.processed.get() + 1);
    }
}

/// A simulator over an 8-cell city with 2-cell tracts (4x4), both grids zero.
pub fn sim() -> Rc<CrimeSimulator> {
    let s = CrimeSimulator::new();
    *s.crime_grid.borrow_mut() = Some(grid::<u8>(2, 8, 0));
    *s.crime_effect_grid.borrow_mut() = Some(grid::<u8>(2, 8, 0));
    s
}

pub fn crime_grid(s: &CrimeSimulator) -> Rc<dyn SimGridInterface<u8>> {
    s.crime_grid.borrow().clone().unwrap()
}

/// A crime type that matches every lot.
pub fn kind(id: u32, amount: u8, weight: f32) -> CrimeType {
    CrimeType {
        id,
        amount,
        weight,
        zone_bits: u32::MAX,
        building_bits_34: u32::MAX,
        building_bits_38: u32::MAX,
        condition_bits: u32::MAX,
        ..CrimeType::default()
    }
}

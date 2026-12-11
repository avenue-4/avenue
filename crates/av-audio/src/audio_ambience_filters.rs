//! cAmbienceCellFilterIsAbandoned, cAmbienceCellFilterIsAgriculture, cAmbienceCellFilterIsAirport, cAmbienceCellFilterIsBuilding, cAmbienceCellFilterIsCommercial, cAmbienceCellFilterIsContruction, cAmbienceCellFilterIsDistressed, cAmbienceCellFilterIsEmpty, cAmbienceCellFilterIsHighCrime, cAmbienceCellFilterIsHighDesirability, cAmbienceCellFilterIsHighGrowthStage, cAmbienceCellFilterIsHighWealth, cAmbienceCellFilterIsHighway, cAmbienceCellFilterIsIndustrial, cAmbienceCellFilterIsIndustrialClean, cAmbienceCellFilterIsIndustrialDirty, cAmbienceCellFilterIsLandfill, cAmbienceCellFilterIsLowCrime, cAmbienceCellFilterIsLowDesirability, cAmbienceCellFilterIsLowGrowthStage, cAmbienceCellFilterIsLowWealth, cAmbienceCellFilterIsMediumCrime, cAmbienceCellFilterIsMediumDesirability, cAmbienceCellFilterIsMediumGrowthStage, cAmbienceCellFilterIsMediumWealth, cAmbienceCellFilterIsPipe, cAmbienceCellFilterIsRail, cAmbienceCellFilterIsResidential, cAmbienceCellFilterIsRoad, cAmbienceCellFilterIsSeaport, cAmbienceCellFilterIsSpaceport, cAmbienceCellFilterIsStreet, cAmbienceCellFilterIsSubway, cAmbienceCellFilterIsUnzoned, cAmbienceCellFilterIsWater, cAmbienceCellFilterIsZoo, cAmbienceFilterIsAlways, cAmbienceFilterIsDay, cAmbienceFilterIsDrivingMode, cAmbienceFilterIsNight, cAmbienceFilterIsPipeView, cAmbienceFilterIsSimSpeedFast, cAmbienceFilterIsSimSpeedMedium, cAmbienceFilterIsSimSpeedPaused, cAmbienceFilterIsSimSpeedSlow, cAmbienceFilterIsSubwayView, cAmbienceFilterIsSurfaceView, cAmbienceOccupantFilterIsAbandoned, cAmbienceOccupantFilterIsAgriculture, cAmbienceOccupantFilterIsBuilding, cAmbienceOccupantFilterIsBus, cAmbienceOccupantFilterIsCheapVehicle, cAmbienceOccupantFilterIsCivillianVehicle, cAmbienceOccupantFilterIsCommercial, cAmbienceOccupantFilterIsConstructionVehicle, cAmbienceOccupantFilterIsDistressed, cAmbienceOccupantFilterIsEmergencyVehicle, cAmbienceOccupantFilterIsFarmVehicle, cAmbienceOccupantFilterIsGarbageTruck, cAmbienceOccupantFilterIsHighWealth, cAmbienceOccupantFilterIsIndustrialClean, cAmbienceOccupantFilterIsIndustrialDirty, cAmbienceOccupantFilterIsLandfill, cAmbienceOccupantFilterIsLowWealth, cAmbienceOccupantFilterIsMediumWealth, cAmbienceOccupantFilterIsMovingVan, cAmbienceOccupantFilterIsMySim, cAmbienceOccupantFilterIsNature, cAmbienceOccupantFilterIsOnFire, cAmbienceOccupantFilterIsPowered, cAmbienceOccupantFilterIsResidential, cAmbienceOccupantFilterIsRichVehicle, cAmbienceOccupantFilterIsSoccerMom, cAmbienceOccupantFilterIsTaxi, cAmbienceOccupantFilterIsTraffic, cAmbienceOccupantFilterIsTrain, cAmbienceOccupantFilterIsTvReporter, cAmbienceOccupantFilterIsVehicle: port of the original game module (sheet R2-O0-02a).

use std::cell::Cell;
use std::rc::Rc;

use av_api::prelude::ctx;
use av_iface::*;
use framework::cast::*;

/// One cell filter of the ambience cell-filter family. All 29 filter types share this layout (24 bytes): a vtable pointer, cached x and z coordinates, a cached result byte, and a count field that is initialised to -1, 0, 0 on creation but never used, so it has no effect.
/// The interface lookup returns the object itself for the cell-filter and ambience-filter interface IDs. For any other ID it returns false and leaves the output untouched. `AddRef`, Release, Init and Shutdown are the same for every filter, and Init and Shutdown return 1.
/// Only `is_true_cell` differs per class. It is written by hand as an inherent method, and the trait slot delegates to it.
/// Reusable by the other filters in this file: one invocation per class, then an inherent `is_true_cell(&self, a2: i32, a3: i32) -> bool`.
macro_rules! cell_filter {
    ($name:ident, $cname:literal) => {
        #[doc = concat!($cname, ": sizeof 0x18")]
        pub struct $name {
            /// Cached x value (starts at -1).
            pub f8: Cell<i32>,
            /// Cached z value, also -1: Create stores -1 as an 8-byte value starting at `f8`.
            pub fc: Cell<i32>,
            /// Cached result.
            pub f10: Cell<u8>,
            // The count (Create writes 0): not kept, see the Object impl.
        }

        impl $name {
            #[doc = concat!($cname, "::Create(): new(24); the 8-byte store of -1 at +0x08 sets f8 and fc to -1, +0x10 = 0, +0x14 = 0.")]
            pub fn create() -> Rc<Self> {
                Rc::new(Self {
                    f8: Cell::new(-1),
                    fc: Cell::new(-1),
                    f10: Cell::new(0),
                })
            }

            /// The cache test every `IsTrueCell` starts with: `f8 == a2 && fc == a3`, then `f10 != 0`.
            fn cached(&self, cell_x: i32, cell_y: i32) -> Option<bool> {
                if self.f8.get() == cell_x && self.fc.get() == cell_y { Some(self.f10.get() != 0) } else { None }
            }

            /// The cache write every `IsTrueCell` ends with.
            #[allow(dead_code, reason = "not every filter this macro builds has an IsTrueCell that writes the cache")]
            fn store(&self, cell_x: i32, cell_y: i32, v: u8) {
                self.f8.set(cell_x);
                self.fc.set(cell_y);
                self.f10.set(v);
            }
        }

        impl Object for $name {
            // The interface lookup (the `qi` address): the two IIDs, `this` with AddRef; AddRef and
            // Release are Unknown-like counts with no side effect (the `Rc` owns the
            // object), so the Object defaults. Faces: tools/sc4skel.py --faces.
            framework::interfaces! { $name { dyn AmbienceCellFilter, dyn AmbienceFilter } }
        }

        impl AmbienceFilter for $name {
            fn as_cell_filter(self: Rc<Self>) -> Option<Rc<dyn AmbienceCellFilter>> {
                Some(self)
            }
            #[doc = concat!($cname, "::Init(): returns 1.")]
            fn init(&self) -> bool {
                true
            }
            #[doc = concat!($cname, "::Shutdown(): returns 1.")]
            fn shutdown(&self) -> bool {
                true
            }
        }

        impl AmbienceCellFilter for $name {
            fn init(&self) -> bool {
                true
            }
            fn shutdown(&self) -> bool {
                true
            }
            fn is_true_cell(&self, x: i32, z: i32) -> bool {
                $name::is_true_cell(self, x, z)
            }
        }
    };
}

cell_filter!(AmbienceCellFilterIsEmpty, "cAmbienceCellFilterIsEmpty");
cell_filter!(AmbienceCellFilterIsRoad, "cAmbienceCellFilterIsRoad");
cell_filter!(AmbienceCellFilterIsRail, "cAmbienceCellFilterIsRail");
cell_filter!(AmbienceCellFilterIsPipe, "cAmbienceCellFilterIsPipe");
cell_filter!(AmbienceCellFilterIsResidential, "cAmbienceCellFilterIsResidential");
cell_filter!(AmbienceCellFilterIsCommercial, "cAmbienceCellFilterIsCommercial");
cell_filter!(AmbienceCellFilterIsIndustrial, "cAmbienceCellFilterIsIndustrial");
cell_filter!(AmbienceCellFilterIsAirport, "cAmbienceCellFilterIsAirport");
cell_filter!(AmbienceCellFilterIsLandfill, "cAmbienceCellFilterIsLandfill");
cell_filter!(AmbienceCellFilterIsContruction, "cAmbienceCellFilterIsContruction");
cell_filter!(AmbienceCellFilterIsLowGrowthStage, "cAmbienceCellFilterIsLowGrowthStage");
cell_filter!(AmbienceCellFilterIsMediumGrowthStage, "cAmbienceCellFilterIsMediumGrowthStage");
cell_filter!(AmbienceCellFilterIsHighGrowthStage, "cAmbienceCellFilterIsHighGrowthStage");
cell_filter!(AmbienceCellFilterIsHighCrime, "cAmbienceCellFilterIsHighCrime");
cell_filter!(AmbienceCellFilterIsMediumCrime, "cAmbienceCellFilterIsMediumCrime");
cell_filter!(AmbienceCellFilterIsLowCrime, "cAmbienceCellFilterIsLowCrime");
cell_filter!(AmbienceCellFilterIsLowDesirability, "cAmbienceCellFilterIsLowDesirability");
cell_filter!(AmbienceCellFilterIsMediumDesirability, "cAmbienceCellFilterIsMediumDesirability");
cell_filter!(AmbienceCellFilterIsHighDesirability, "cAmbienceCellFilterIsHighDesirability");
cell_filter!(AmbienceCellFilterIsHighway, "cAmbienceCellFilterIsHighway");
cell_filter!(AmbienceCellFilterIsAgriculture, "cAmbienceCellFilterIsAgriculture");
cell_filter!(AmbienceCellFilterIsDistressed, "cAmbienceCellFilterIsDistressed");
cell_filter!(AmbienceCellFilterIsIndustrialDirty, "cAmbienceCellFilterIsIndustrialDirty");
cell_filter!(AmbienceCellFilterIsIndustrialClean, "cAmbienceCellFilterIsIndustrialClean");
cell_filter!(AmbienceCellFilterIsBuilding, "cAmbienceCellFilterIsBuilding");
cell_filter!(AmbienceCellFilterIsAbandoned, "cAmbienceCellFilterIsAbandoned");
cell_filter!(AmbienceCellFilterIsLowWealth, "cAmbienceCellFilterIsLowWealth");
cell_filter!(AmbienceCellFilterIsMediumWealth, "cAmbienceCellFilterIsMediumWealth");
cell_filter!(AmbienceCellFilterIsHighWealth, "cAmbienceCellFilterIsHighWealth");

impl AmbienceCellFilterIsHighway {
    /// Highway filter: returns the cached result if present. Otherwise it asks the zone developer whether a network of type 4 exists at the cell, stores the answer in the cache, and repeats the query for the return value. The zone developer global is not null-checked.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(y);
        let has_network = ctx().zone_developer().exists_network_of_type(x, y, 4);
        self.f10.set(u8::from(has_network));
        ctx().zone_developer().exists_network_of_type(x, y, 4)
    }
}

impl AmbienceCellFilterIsRail {
    /// Rail filter: returns the cached result if present. Otherwise it asks the zone developer whether a network of type 2 exists at the cell, stores the answer in the cache, and repeats the query for the return value. The zone developer global is not null-checked.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(y);
        let has_network = ctx().zone_developer().exists_network_of_type(x, y, 2);
        self.f10.set(u8::from(has_network));
        ctx().zone_developer().exists_network_of_type(x, y, 2)
    }
}

impl AmbienceCellFilterIsPipe {
    /// Pipe filter: returns the cached result if present. Otherwise it asks the zone developer whether a network of type 16 exists at the cell, stores the answer in the cache, and repeats the query for the return value. The zone developer global is not null-checked.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(y);
        let has_network = ctx().zone_developer().exists_network_of_type(x, y, 16);
        self.f10.set(u8::from(has_network));
        ctx().zone_developer().exists_network_of_type(x, y, 16)
    }
}

impl AmbienceCellFilterIsResidential {
    /// Residential filter: returns the cached result if present. Otherwise it looks up the zone type at the cell and is true for zone types 1 to 3.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, y);
        let is_match = (zone_type.cast_unsigned()).wrapping_sub(1) < 3;
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsCommercial {
    /// Commercial filter: returns the cached result if present. Otherwise it looks up the zone type at the cell and is true for zone types 4 to 6.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, y);
        let is_match = (zone_type.cast_unsigned()).wrapping_sub(4) < 3;
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsIndustrial {
    /// Industrial filter: returns the cached result if present. Otherwise it looks up the zone type at the cell and is true for zone types 7 to 9.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, y);
        let is_match = (zone_type.cast_unsigned()).wrapping_sub(7) < 3;
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsAirport {
    /// Airport filter: returns the cached result if present. Otherwise it looks up the zone type at the cell and is true for zone type 11.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, y);
        let is_match = zone_type == 11;
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsLandfill {
    /// Landfill filter: returns the cached result if present. Otherwise it looks up the zone type at the cell and is true for zone type 14.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, y);
        let is_match = zone_type == 14;
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsContruction {
    /// Construction filter: returns the cached result if present. Otherwise it looks up the lot at the cell and is true when the lot's state is 2.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, y, false);
        let is_match = matches!(&lot_opt, Some(lot) if lot.get_state().0 == 2);
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsLowWealth {
    /// Low-wealth filter: returns the cached result if present. Otherwise it looks up the lot at the cell and is true when the occupant wealth is 1.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, y, false);
        let is_match = matches!(&lot_opt, Some(lot) if lot.get_occupant_wealth().0 == 1);
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsMediumWealth {
    /// Medium-wealth filter: returns the cached result if present. Otherwise it looks up the lot at the cell and is true when the occupant wealth is 2.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, y, false);
        let is_match = matches!(&lot_opt, Some(lot) if lot.get_occupant_wealth().0 == 2);
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsHighWealth {
    /// High-wealth filter: returns the cached result if present. Otherwise it looks up the lot at the cell and is true when the occupant wealth is 3.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, y, false);
        let is_match = matches!(&lot_opt, Some(lot) if lot.get_occupant_wealth().0 == 3);
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

/// The growth stage (truncated to a byte) and the zone type of the lot on a cell, when the cell
/// holds a lot with a configuration. The configuration is only read: the lot owns it, and the
/// `Rc` clone keeps it alive while it is read, so no reference is taken or released on it.
fn lot_growth_stage_and_zone(x: i32, y: i32) -> Option<(u8, u32)> {
    let lot = ctx().lot_manager().get_lot(x, y, false)?;
    let config = lot.get_lot_configuration()?;
    Some((config.get_growth_stage().trunc::<u8>(), lot.get_zone_type().cast_unsigned()))
}

/// Whether a zone type is one of the three industrial zones (7 to 9).
fn is_industrial_zone(zone: u32) -> bool {
    zone.wrapping_sub(7) < 3
}

impl AmbienceCellFilterIsLowGrowthStage {
    /// Low-growth-stage filter: returns the cached result if present. Otherwise it looks up the lot at the cell, its configuration and its growth stage, truncated to a byte.
    /// True when the growth stage is below 3, or when the lot is an industrial zone (zone type 7 to 9) and the stage is 0.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let v = lot_growth_stage_and_zone(x, y)
            .is_some_and(|(stage, zone)| stage < 3 || (is_industrial_zone(zone) && stage == 0));
        self.store(x, y, u8::from(v));
        v
    }
}

impl AmbienceCellFilterIsMediumGrowthStage {
    /// Medium-growth-stage filter: returns the cached result if present. Otherwise it looks up the lot at the cell, its configuration and its growth stage, truncated to a byte.
    /// True when the growth stage is 3 to 6, or when the lot is an industrial zone (zone type 7 to 9) and the stage is 1.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let v = lot_growth_stage_and_zone(x, y)
            .is_some_and(|(stage, zone)| (3..=6).contains(&stage) || (is_industrial_zone(zone) && stage == 1));
        self.store(x, y, u8::from(v));
        v
    }
}

impl AmbienceCellFilterIsHighGrowthStage {
    /// High-growth-stage filter: returns the cached result if present. Otherwise it looks up the lot at the cell, its configuration and its growth stage, truncated to a byte.
    /// True when the growth stage is above 6, or when the lot is an industrial zone (zone type 7 to 9) and the stage is above 1.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let v = lot_growth_stage_and_zone(x, y)
            .is_some_and(|(stage, zone)| stage > 6 || (is_industrial_zone(zone) && stage > 1));
        self.store(x, y, u8::from(v));
        v
    }
}

impl AmbienceCellFilterIsHighCrime {
    /// High-crime filter: returns the cached result if present. Otherwise it returns false when the `SL::crime_sim` global is null. If not, it reads the crime value at the cell as a byte and is true when the value is above 199.
    pub fn is_true_cell(&self, x: i32, y: i32) -> bool {
        if let Some(v) = self.cached(x, y) {
            return v;
        }
        let is_match = match ctx().try_crime_sim() {
            None => false,
            Some(sim) => {
                let crime_level: u8 = sim.get_crime_grid().unwrap().get_cell_value(x, y);
                crime_level > 199
            }
        };
        self.store(x, y, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsMediumCrime {
    /// Medium-crime filter: returns the cached result if present. Otherwise it returns false when the `SL::crime_sim` global is null. If not, it reads the crime value at the cell as a byte.
    /// True when the value minus 120 (wrapping as a byte) is below 80, that is, 120 to 199.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let is_match = match ctx().try_crime_sim() {
            None => false,
            Some(sim) => {
                let crime_level: u8 = sim.get_crime_grid().unwrap().get_cell_value(x, z);
                crime_level.wrapping_sub(120) < 80
            }
        };
        self.store(x, z, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsLowCrime {
    /// Low-crime filter: returns the cached result if present. Otherwise it returns false when the `SL::crime_sim` global is null. If not, it reads the crime value at the cell as a byte and is true when the value is below 120.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let is_match = match ctx().try_crime_sim() {
            None => false,
            Some(sim) => {
                let crime_level: u8 = sim.get_crime_grid().unwrap().get_cell_value(x, z);
                crime_level < 120
            }
        };
        self.store(x, z, u8::from(is_match));
        is_match
    }
}

impl AmbienceCellFilterIsLowDesirability {
    /// Low-desirability filter: returns the cached result if present. Otherwise it returns false when the `SL::land_value_sim` global is null. If not, it reads the land value at the cell as a byte and is true when the value is below 140.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let result = match ctx().try_land_value_sim() {
            None => false,
            Some(sim) => {
                let land_value: u8 = sim.get_total_land_value_map().unwrap().get_cell_value(x, z);
                land_value < 140
            }
        };
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsMediumDesirability {
    /// Medium-desirability filter: returns the cached result if present. Otherwise it returns false when the `SL::land_value_sim` global is null. If not, it reads the land value at the cell as a byte.
    /// True when the value plus 116 (wrapping as a byte) is below 60, that is, 140 to 199.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let result = match ctx().try_land_value_sim() {
            None => false,
            Some(sim) => {
                let land_value: u8 = sim.get_total_land_value_map().unwrap().get_cell_value(x, z);
                land_value.wrapping_add(116) < 60
            }
        };
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsHighDesirability {
    /// High-desirability filter: returns the cached result if present. Otherwise it returns false when the `SL::land_value_sim` global is null. If not, it reads the land value at the cell as a byte and is true when the value is above 199.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let result = match ctx().try_land_value_sim() {
            None => false,
            Some(sim) => {
                let land_value: u8 = sim.get_total_land_value_map().unwrap().get_cell_value(x, z);
                land_value > 199
            }
        };
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsEmpty {
    /// Empty filter: returns the cached result if present. Otherwise it asks the occupant manager for the first occupant at the cell. With no occupant the result is true. With one, the occupant reference is dropped and the result is false.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let mut l40: Option<Rc<dyn OccupantInterface>> = None;
        let first_occupant = ctx().occupant_manager().get_first_occupant_by_standard_city_cell(&mut l40, x, z, 0);
        let result = if first_occupant {
            drop(l40);
            false
        } else {
            true
        };
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsDistressed {
    /// Distressed filter: returns the cached result if present. Otherwise it looks up the lot and its condition. For conditions 2 to 6 it is true for conditions 2, 3, 5 and 6, and false for 4. Other conditions give false.
    /// Without a lot the result and the cached value are both 0.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        let (cached, result): (u8, bool);
        match &lot_opt {
            None => {
                cached = 0;
                result = false;
            }
            Some(lot) => {
                let offset = lot.get_condition().0.wrapping_sub(2);
                if offset <= 4 {
                    cached = (4311744769u64 >> (u64::from(offset.trunc::<u8>()) * 8)).trunc::<u8>();
                    result = ((27u64 >> offset).trunc::<u8>()) & 1 != 0;
                } else {
                    cached = 0;
                    result = false;
                }
            }
        }
        self.store(x, z, cached);
        result
    }
}

impl AmbienceCellFilterIsBuilding {
    /// Building filter: returns the cached result if present. Otherwise it is true when the lot exists and has a building. The building handle is released automatically when it goes out of scope.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        let result = matches!(&lot_opt, Some(lot) if lot.get_building().is_some());
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsAbandoned {
    /// Abandoned filter: returns the cached result if present. Otherwise it is true when the lot exists and its condition is 4.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        let result = matches!(&lot_opt, Some(lot) if lot.get_condition().0 == 4);
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsAgriculture {
    /// Agriculture filter: returns the cached result if present. Otherwise it looks up the lot at the cell and its building type. A nonzero type, with the building development simulation present, gives a copy of the building profile, and the result is whether the profile's first field is 5.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        if let Some(lot) = &lot_opt {
            let building_type = lot.get_building_type(true);
            if building_type != 0
                && let Some(sim) = ctx().try_building_development_sim()
            {
                let profile = sim.get_building_profile(building_type.cast_unsigned());
                if profile.purpose == 5 {
                    self.store(x, z, 1);
                    return true;
                }
            }
        }
        self.store(x, z, 0);
        false
    }
}

impl AmbienceCellFilterIsIndustrialDirty {
    /// Industrial-dirty filter: returns the cached result if present. Otherwise it looks up the lot at the cell and its building, and copies the building profile. True when the profile's first field, with its lowest bit cleared, equals 6 (so 6 or 7).
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        if let Some(building) = lot_opt.as_ref().and_then(|lot| lot.get_building()) {
            let profile = building.get_building_profile();
            if (profile.purpose & 0xffff_fffe) == 6 {
                self.store(x, z, 1);
                return true;
            }
        }
        self.store(x, z, 0);
        false
    }
}

impl AmbienceCellFilterIsIndustrialClean {
    /// Industrial-clean filter: returns the cached result if present. Otherwise it looks up the lot at the cell and its building, and copies the building profile. True when the profile's first field equals 8.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let lot_opt = ctx().lot_manager().get_lot(x, z, false);
        if let Some(building) = lot_opt.as_ref().and_then(|lot| lot.get_building()) {
            let profile = building.get_building_profile();
            if profile.purpose == 8 {
                self.store(x, z, 1);
                return true;
            }
        }
        self.store(x, z, 0);
        false
    }
}

// ---- R2-O0-02b: the rest of the cell filters ----

cell_filter!(AmbienceCellFilterIsSubway, "cAmbienceCellFilterIsSubway");
cell_filter!(AmbienceCellFilterIsWater, "cAmbienceCellFilterIsWater");
cell_filter!(AmbienceCellFilterIsSeaport, "cAmbienceCellFilterIsSeaport");
cell_filter!(AmbienceCellFilterIsSpaceport, "cAmbienceCellFilterIsSpaceport");
cell_filter!(AmbienceCellFilterIsUnzoned, "cAmbienceCellFilterIsUnzoned");
cell_filter!(AmbienceCellFilterIsStreet, "cAmbienceCellFilterIsStreet");
cell_filter!(AmbienceCellFilterIsZoo, "cAmbienceCellFilterIsZoo");

impl AmbienceCellFilterIsRoad {
    /// Road filter: returns the cached result if present. Otherwise it asks the zone developer whether a road-type network (type 1) exists at the cell, stores the answer in the cache, and repeats the query for the return value. The zone developer global is not null-checked.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(z);
        let result = ctx().zone_developer().exists_network_of_type(x, z, 1);
        self.f10.set(u8::from(result));
        ctx().zone_developer().exists_network_of_type(x, z, 1)
    }
}

impl AmbienceCellFilterIsStreet {
    /// Street filter: returns the cached result if present. Otherwise it asks the zone developer whether a street-type network (type 72) exists at the cell, stores the answer in the cache, and repeats the query for the return value. The zone developer global is not null-checked.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(z);
        let result = ctx().zone_developer().exists_network_of_type(x, z, 72);
        self.f10.set(u8::from(result));
        ctx().zone_developer().exists_network_of_type(x, z, 72)
    }
}

impl AmbienceCellFilterIsSubway {
    /// Caches the subway test per cell. On a miss, asks the zone developer whether a network of type 128 exists at (a2, a3), stores the answer with the cell coordinates, then returns the cached value.
    /// No null check is made on the zone developer global.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(z);
        let result = ctx().zone_developer().exists_network_of_type(x, z, 128);
        self.f10.set(u8::from(result));
        ctx().zone_developer().exists_network_of_type(x, z, 128)
    }
}

impl AmbienceCellFilterIsWater {
    /// Caches the water test per cell. On a miss, asks the zone developer whether the cell is water, stores the answer with the cell coordinates, then returns the cached value.
    /// No null check is made on the zone developer global.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        self.f8.set(x);
        self.fc.set(z);
        let result = ctx().zone_developer().is_cell_water(x, z);
        self.f10.set(u8::from(result));
        ctx().zone_developer().is_cell_water(x, z)
    }
}

impl AmbienceCellFilterIsUnzoned {
    /// Caches whether the cell is unzoned: true when the zone manager reports zone type 0 for it.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, z);
        let result = zone_type == 0;
        self.store(x, z, u8::from(result));
        result
    }
}

impl AmbienceCellFilterIsSeaport {
    /// Caches whether the cell is a seaport: true when the zone type is 12.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, z);
        let is_seaport = zone_type == 12;
        self.store(x, z, u8::from(is_seaport));
        is_seaport
    }
}

impl AmbienceCellFilterIsSpaceport {
    /// Caches whether the cell is a spaceport: true when the zone type is 13.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let zone_type = ctx().zone_manager().get_zone_type(x, z);
        let is_spaceport = zone_type == 13;
        self.store(x, z, u8::from(is_spaceport));
        is_spaceport
    }
}

impl AmbienceCellFilterIsZoo {
    /// Caches whether the cell holds a zoo. On a miss, looks up the lot at the cell without creating one, gets its building and checks whether the occupant is in group 5890. The building handle is released when its `Rc` goes out of scope.
    pub fn is_true_cell(&self, x: i32, z: i32) -> bool {
        if let Some(v) = self.cached(x, z) {
            return v;
        }
        let maybe_lot = ctx().lot_manager().get_lot(x, z, false);
        let has_zoo = match maybe_lot.as_ref().and_then(|lot| lot.get_building()) {
            // building -> AsOccupant (slot 0x18) -> IsOccupantGroup (slot 0xb0) 5890
            Some(building) => building.as_occupant().is_occupant_group(5890),
            None => false,
        };
        self.store(x, z, u8::from(has_zoo));
        has_zoo
    }
}

// ---- R2-O0-02b: the handle filters (AmbienceHandleFilter) ----

/// `SL::spLightingManager`; the original dereferences it with no null test.
fn lighting_manager() -> Rc<dyn LightingManagerInterface> {
    ctx().lighting_manager()
}

/// `SL::spView3D`; the original dereferences it with no null test.
fn view3d() -> Rc<dyn View3DWinInterface> {
    ctx().view3d()
}

/// Handle filter shared by the eleven filter types generated by `handle_filter!`. Each is a 16-byte object with a reference count that has no effect beyond counting. The interface lookup returns the object for the handle-filter and generic-filter interface IDs and fails for any other ID. `Init` and `Shutdown` succeed. Each type's `is_true` is written by hand as an inherent method.
macro_rules! handle_filter {
    ($name:ident, $cname:literal) => {
        #[doc = concat!($cname, ": sizeof 0x10")]
        pub struct $name {
            // The count (Create writes 0): not kept, see the Object impl.
        }

        impl $name {
            #[doc = concat!($cname, "::Create(): new(16); +0x08 = 0.")]
            pub fn create() -> Rc<Self> {
                Rc::new(Self {})
            }
        }

        impl Object for $name {
            // The interface lookup (the `qi` address): the two IIDs, `this` with AddRef; AddRef and
            // Release are Unknown-like counts with no side effect (the `Rc` owns the
            // object), so the Object defaults. Faces: tools/sc4skel.py --faces.
            framework::interfaces! { $name { dyn AmbienceHandleFilter, dyn AmbienceFilter } }
        }

        impl AmbienceFilter for $name {
            fn as_handle_filter(self: Rc<Self>) -> Option<Rc<dyn AmbienceHandleFilter>> {
                Some(self)
            }
            #[doc = concat!($cname, "::Init(): returns 1.")]
            fn init(&self) -> bool {
                true
            }
            #[doc = concat!($cname, "::Shutdown(): returns 1.")]
            fn shutdown(&self) -> bool {
                true
            }
        }

        impl AmbienceHandleFilter for $name {
            fn init(&self) -> bool {
                true
            }
            fn shutdown(&self) -> bool {
                true
            }
            fn is_true(&self) -> bool {
                $name::is_true(self)
            }
        }
    };
}

handle_filter!(AmbienceFilterIsAlways, "cAmbienceFilterIsAlways");
handle_filter!(AmbienceFilterIsDay, "cAmbienceFilterIsDay");
handle_filter!(AmbienceFilterIsNight, "cAmbienceFilterIsNight");
handle_filter!(AmbienceFilterIsPipeView, "cAmbienceFilterIsPipeView");
handle_filter!(AmbienceFilterIsSubwayView, "cAmbienceFilterIsSubwayView");
handle_filter!(AmbienceFilterIsSurfaceView, "cAmbienceFilterIsSurfaceView");
handle_filter!(AmbienceFilterIsSimSpeedPaused, "cAmbienceFilterIsSimSpeedPaused");
handle_filter!(AmbienceFilterIsSimSpeedSlow, "cAmbienceFilterIsSimSpeedSlow");
handle_filter!(AmbienceFilterIsSimSpeedMedium, "cAmbienceFilterIsSimSpeedMedium");
handle_filter!(AmbienceFilterIsSimSpeedFast, "cAmbienceFilterIsSimSpeedFast");
handle_filter!(AmbienceFilterIsDrivingMode, "cAmbienceFilterIsDrivingMode");

// Zoom handle filters: same layout and interface handling as the handle filters above. `Release` compares the count as a signed value, as `filter_release` does.
handle_filter!(AmbienceFilterIsZoom5, "cAmbienceFilterIsZoom5");
handle_filter!(AmbienceFilterIsZoom4, "cAmbienceFilterIsZoom4");
handle_filter!(AmbienceFilterIsZoom3, "cAmbienceFilterIsZoom3");
handle_filter!(AmbienceFilterIsZoom2, "cAmbienceFilterIsZoom2");
handle_filter!(AmbienceFilterIsZoom1, "cAmbienceFilterIsZoom1");

/// Reads the zoom level from the view utilities, discarding the rotation, with no null check. The zoom handle filters compare against this value.
fn zoom_of_view() -> i32 {
    ctx().view_utilities().zoom()
}

impl AmbienceFilterIsZoom5 {
    /// Zoom 5 filter: true when the zoom level is 4, compared as a 32-bit value.
    pub fn is_true(&self) -> bool {
        zoom_of_view() == 4
    }
}

impl AmbienceFilterIsZoom4 {
    /// Zoom 4 filter: true when the zoom level is 3, compared as a 32-bit value.
    pub fn is_true(&self) -> bool {
        zoom_of_view() == 3
    }
}

impl AmbienceFilterIsZoom3 {
    /// Zoom 3 filter: true when the zoom level is 2, compared as a 32-bit value.
    pub fn is_true(&self) -> bool {
        zoom_of_view() == 2
    }
}

impl AmbienceFilterIsZoom2 {
    /// Zoom 2 filter: true when the zoom level is 1.
    pub fn is_true(&self) -> bool {
        zoom_of_view() == 1
    }
}

impl AmbienceFilterIsZoom1 {
    /// Zoom 1 filter: true when the zoom level is 0.
    pub fn is_true(&self) -> bool {
        zoom_of_view() == 0
    }
}

impl AmbienceFilterIsAlways {
    /// Always true.
    pub fn is_true(&self) -> bool {
        true
    }
}

impl AmbienceFilterIsNight {
    /// True at night, as reported by the lighting manager.
    pub fn is_true(&self) -> bool {
        lighting_manager().is_night()
    }
}

impl AmbienceFilterIsDay {
    /// True during the day, i.e. when the lighting manager does not report night.
    pub fn is_true(&self) -> bool {
        !lighting_manager().is_night()
    }
}

impl AmbienceFilterIsPipeView {
    /// True when the current 3D view level is 3 (pipe view).
    pub fn is_true(&self) -> bool {
        view3d().get_current_view_level() == 3
    }
}

impl AmbienceFilterIsSubwayView {
    /// True when the current 3D view level is 2 (subway view).
    pub fn is_true(&self) -> bool {
        view3d().get_current_view_level() == 2
    }
}

impl AmbienceFilterIsSurfaceView {
    /// True when the current 3D view level is 1 (surface view).
    pub fn is_true(&self) -> bool {
        view3d().get_current_view_level() == 1
    }
}

impl AmbienceFilterIsSimSpeedPaused {
    /// True when the simulator is paused and not emergency-paused.
    pub fn is_true(&self) -> bool {
        let sim = ctx().simulator();
        if !sim.is_paused() {
            return false;
        }
        !sim.is_emergency_paused()
    }
}

impl AmbienceFilterIsSimSpeedSlow {
    /// True when the simulation speed is 0 (slow).
    pub fn is_true(&self) -> bool {
        ctx().simulator().get_sim_speed() == 0
    }
}

impl AmbienceFilterIsSimSpeedMedium {
    /// True when the simulation speed is 1 (medium).
    pub fn is_true(&self) -> bool {
        ctx().simulator().get_sim_speed() == 1
    }
}

impl AmbienceFilterIsSimSpeedFast {
    /// True when the simulation speed is 2 (fast).
    pub fn is_true(&self) -> bool {
        ctx().simulator().get_sim_speed() == 2
    }
}

impl AmbienceFilterIsDrivingMode {
    /// True when the vehicle manager reports driving mode.
    pub fn is_true(&self) -> bool {
        ctx().vehicle_manager().is_driving_mode()
    }
}

// ---- R2-O0-02b: the occupant filters (AmbienceOccupantFilter) ----

/// The address the occupant filters cache and compare (`f8 == a2`); a null `OccupantInterface*` is 0.
fn occupant_addr(occ: Option<&Rc<dyn OccupantInterface>>) -> usize {
    match occ {
        Some(o) => Rc::as_ptr(o).cast::<()>() as usize,
        None => 0,
    }
}

/// Occupant handle filter shared by the occupant filter types generated by `occupant_filter!`. Each is a 24-byte object holding a cached occupant pointer, a cached result flag and a reference count with no effect beyond counting. The interface lookup returns the object for the occupant-filter and generic-filter interface IDs and fails for any other ID. `Init` and `Shutdown` succeed. Each type's `is_true_occupant` is written by hand as an inherent method.
macro_rules! occupant_filter {
    ($name:ident, $cname:literal) => {
        #[doc = concat!($cname, ": sizeof 0x18")]
        pub struct $name {
            /// Cached occupant pointer.
            pub f8: Cell<usize>,
            /// Cached result.
            pub f10: Cell<u8>,
            // The count (Create writes 0): not kept, see the Object impl.
        }

        impl $name {
            #[doc = concat!($cname, "::Create(): new(24); +0x08 = 0, +0x10 = 0, +0x14 = 0.")]
            pub fn create() -> Rc<Self> {
                Rc::new(Self { f8: Cell::new(0), f10: Cell::new(0) })
            }

            /// The cache test every `IsTrueOccupant` starts with: `f8 == a2`, then `f10 != 0`.
            fn cached(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> Option<bool> {
                if self.f8.get() == occupant_addr(occ) { Some(self.f10.get() != 0) } else { None }
            }

            /// The cache write every `IsTrueOccupant` ends with.
            fn store(&self, occ: Option<&Rc<dyn OccupantInterface>>, v: u8) {
                self.f8.set(occupant_addr(occ));
                self.f10.set(v);
            }

            /// The pattern of the vehicle filters: the cache, else `IsOccupantGroup` (slot 0xb0) on each group in
            /// order until one is true; the original dereferences the occupant with no null test.
            #[allow(dead_code, reason = "not every filter this macro builds checks occupant groups")]
            fn any_group(&self, occ: Option<&Rc<dyn OccupantInterface>>, groups: &[u32]) -> bool {
                if let Some(v) = self.cached(occ) {
                    return v;
                }
                let o = occ.expect("cISC4Occupant*");
                let v = groups.iter().any(|&g| o.is_occupant_group(g));
                self.store(occ, u8::from(v));
                v
            }
        }

        impl Object for $name {
            // The interface lookup (the `qi` address): the two IIDs, `this` with AddRef; AddRef and
            // Release are Unknown-like counts with no side effect (the `Rc` owns the
            // object), so the Object defaults. Faces: tools/sc4skel.py --faces.
            framework::interfaces! { $name { dyn AmbienceOccupantFilter, dyn AmbienceFilter } }
        }

        impl AmbienceFilter for $name {
            fn as_occupant_filter(self: Rc<Self>) -> Option<Rc<dyn AmbienceOccupantFilter>> {
                Some(self)
            }
            #[doc = concat!($cname, "::Init(): returns 1.")]
            fn init(&self) -> bool {
                true
            }
            #[doc = concat!($cname, "::Shutdown(): returns 1.")]
            fn shutdown(&self) -> bool {
                true
            }
        }

        impl AmbienceOccupantFilter for $name {
            fn init(&self) -> bool {
                true
            }
            fn shutdown(&self) -> bool {
                true
            }
            fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
                $name::is_true_occupant(self, occupant)
            }
        }
    };
}

occupant_filter!(AmbienceOccupantFilterIsDistressed, "cAmbienceOccupantFilterIsDistressed");
occupant_filter!(AmbienceOccupantFilterIsIndustrialClean, "cAmbienceOccupantFilterIsIndustrialClean");
occupant_filter!(AmbienceOccupantFilterIsBuilding, "cAmbienceOccupantFilterIsBuilding");
occupant_filter!(AmbienceOccupantFilterIsEmergencyVehicle, "cAmbienceOccupantFilterIsEmergencyVehicle");
occupant_filter!(AmbienceOccupantFilterIsFarmVehicle, "cAmbienceOccupantFilterIsFarmVehicle");
occupant_filter!(AmbienceOccupantFilterIsCivillianVehicle, "cAmbienceOccupantFilterIsCivillianVehicle");
occupant_filter!(AmbienceOccupantFilterIsCheapVehicle, "cAmbienceOccupantFilterIsCheapVehicle");
occupant_filter!(AmbienceOccupantFilterIsBus, "cAmbienceOccupantFilterIsBus");
occupant_filter!(AmbienceOccupantFilterIsGarbageTruck, "cAmbienceOccupantFilterIsGarbageTruck");
occupant_filter!(AmbienceOccupantFilterIsCommercial, "cAmbienceOccupantFilterIsCommercial");
occupant_filter!(AmbienceOccupantFilterIsAgriculture, "cAmbienceOccupantFilterIsAgriculture");
occupant_filter!(AmbienceOccupantFilterIsAbandoned, "cAmbienceOccupantFilterIsAbandoned");
occupant_filter!(AmbienceOccupantFilterIsConstructionVehicle, "cAmbienceOccupantFilterIsConstructionVehicle");
occupant_filter!(AmbienceOccupantFilterIsHighWealth, "cAmbienceOccupantFilterIsHighWealth");

impl AmbienceOccupantFilterIsDistressed {
    /// Caches the result per occupant. On a miss, takes the occupant's first bounding city cell. If that cell lies within the city's cell counts, looks up the lot there and is true when its condition minus 2 falls in {0, 1, 3, 4}, tested as a bit mask. Otherwise false. The occupant and globals are used without null checks.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let mut l64 = GridRect::<i32>::default();
        occupant.expect("cISC4Occupant*").get_bounding_city_cells(&mut l64);
        let x = l64.x1;
        let mut is_distressed = false;
        if x >= 0 {
            let city = ctx().city();
            if x < city.cell_count_x() {
                let y = l64.y1;
                if y >= 0 && y < city.cell_count_z() {
                    let maybe_lot = ctx().lot_manager().get_lot(l64.x1, l64.y1, false);
                    if let Some(lot) = maybe_lot {
                        let bucket = lot.get_condition().0.wrapping_sub(2);
                        if bucket <= 4 {
                            is_distressed = (27u64 >> bucket) & 1 != 0;
                        }
                    }
                }
            }
        }
        self.store(occupant, u8::from(is_distressed));
        is_distressed
    }
}

impl AmbienceOccupantFilterIsAbandoned {
    /// Caches the result per occupant. On a miss, takes the occupant's first bounding city cell and the lot at that cell, without a bounds check. True when the lot's condition is 4.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let mut l48 = GridRect::<i32>::default();
        occupant.expect("cISC4Occupant*").get_bounding_city_cells(&mut l48);
        let maybe_lot = ctx().lot_manager().get_lot(l48.x1, l48.y1, false);
        let is_abandoned = matches!(&maybe_lot, Some(lot) if lot.get_condition().0 == 4);
        self.store(occupant, u8::from(is_abandoned));
        is_abandoned
    }
}

impl AmbienceOccupantFilterIsBuilding {
    /// Caches the result per occupant. On a miss, true when the occupant can be queried as a building occupant. The queried interface handle is released when its `Rc` goes out of scope.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let is_building = occupant.expect("cISC4Occupant*").as_building_occupant().is_some();
        self.store(occupant, u8::from(is_building));
        is_building
    }
}

impl AmbienceOccupantFilterIsHighWealth {
    /// Caches the result per occupant. On a miss, looks up the occupant's lot. With no lot the result is false. Otherwise true when the occupant's wealth is 3, with the lot's reference taken and released around the query.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(lot) = ctx().lot_manager().get_occupant_lot(occupant) else {
            self.store(occupant, 0);
            return false;
        };
        framework::refcount::add_ref(&*lot); // Takes a reference on the counted lot object; this add-ref is kept on purpose.
        let is_high_wealth = lot.get_occupant_wealth().0 == 3;
        self.store(occupant, u8::from(is_high_wealth));
        framework::refcount::release(&*lot); // Releases the reference taken above.
        is_high_wealth
    }
}

impl AmbienceOccupantFilterIsEmergencyVehicle {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16898, 16936 or 16913, checked in that order and stopping at the first match.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16898, 16936, 16913])
    }
}

impl AmbienceOccupantFilterIsConstructionVehicle {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16932 or 16933, checked in that order and stopping at the first match.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16932, 16933])
    }
}

impl AmbienceOccupantFilterIsFarmVehicle {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16921.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16921])
    }
}

impl AmbienceOccupantFilterIsCivillianVehicle {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16907.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16907])
    }
}

impl AmbienceOccupantFilterIsCheapVehicle {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16910.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16910])
    }
}

impl AmbienceOccupantFilterIsBus {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16896 or 16911, checked in that order and stopping at the first match.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16896, 16911])
    }
}

impl AmbienceOccupantFilterIsGarbageTruck {
    /// Caches the result per occupant. On a miss, true when the occupant belongs to group 16901.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16901])
    }
}

impl AmbienceOccupantFilterIsCommercial {
    /// Caches the result per occupant. On a miss, the occupant must be a building occupant, otherwise the result is false. Then true when the building profile's first field is 2.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(l40) = occupant.expect("cISC4Occupant*").as_building_occupant() else {
            self.store(occupant, 0);
            return false;
        };
        // Calls `get_building_profile` to get the building profile, copied from the original; only
        // its purpose is tested.
        let profile = l40.get_building_profile();
        let v = profile.purpose == 2;
        self.store(occupant, u8::from(v));
        v
    }
}

impl AmbienceOccupantFilterIsIndustrialClean {
    /// Returns the cached result if present. Otherwise queries the occupant for the building-profile interface; without it the result is false. With it, reads the building profile and checks that its first field equals 8.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(l40) = occupant.expect("cISC4Occupant*").as_building_occupant() else {
            self.store(occupant, 0);
            return false;
        };
        // Calls `get_building_profile` to get the building profile, copied from the original; only
        // its purpose is tested.
        let profile = l40.get_building_profile();
        let v = profile.purpose == 8;
        self.store(occupant, u8::from(v));
        v
    }
}

impl AmbienceOccupantFilterIsAgriculture {
    /// Returns the cached result if present. Otherwise queries the occupant for the building-profile interface; without it the result is false. With it, reads the building profile and checks that its first field equals 5.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(l40) = occupant.expect("cISC4Occupant*").as_building_occupant() else {
            self.store(occupant, 0);
            return false;
        };
        // Calls `get_building_profile` to get the building profile, copied from the original; only
        // its purpose is tested.
        let profile = l40.get_building_profile();
        let v = profile.purpose == 5;
        self.store(occupant, u8::from(v));
        v
    }
}

// ---- R2-O0-02c: the remaining occupant filters ----

occupant_filter!(AmbienceOccupantFilterIsIndustrialDirty, "cAmbienceOccupantFilterIsIndustrialDirty");
occupant_filter!(AmbienceOccupantFilterIsNature, "cAmbienceOccupantFilterIsNature");
occupant_filter!(AmbienceOccupantFilterIsTraffic, "cAmbienceOccupantFilterIsTraffic");
occupant_filter!(AmbienceOccupantFilterIsLandfill, "cAmbienceOccupantFilterIsLandfill");
occupant_filter!(AmbienceOccupantFilterIsVehicle, "cAmbienceOccupantFilterIsVehicle");
occupant_filter!(AmbienceOccupantFilterIsTaxi, "cAmbienceOccupantFilterIsTaxi");
occupant_filter!(AmbienceOccupantFilterIsRichVehicle, "cAmbienceOccupantFilterIsRichVehicle");
occupant_filter!(AmbienceOccupantFilterIsSoccerMom, "cAmbienceOccupantFilterIsSoccerMom");
occupant_filter!(AmbienceOccupantFilterIsTvReporter, "cAmbienceOccupantFilterIsTvReporter");
occupant_filter!(AmbienceOccupantFilterIsTrain, "cAmbienceOccupantFilterIsTrain");
occupant_filter!(AmbienceOccupantFilterIsMovingVan, "cAmbienceOccupantFilterIsMovingVan");
occupant_filter!(AmbienceOccupantFilterIsMySim, "cAmbienceOccupantFilterIsMySim");
occupant_filter!(AmbienceOccupantFilterIsResidential, "cAmbienceOccupantFilterIsResidential");
occupant_filter!(AmbienceOccupantFilterIsOnFire, "cAmbienceOccupantFilterIsOnFire");
occupant_filter!(AmbienceOccupantFilterIsLowWealth, "cAmbienceOccupantFilterIsLowWealth");
occupant_filter!(AmbienceOccupantFilterIsMediumWealth, "cAmbienceOccupantFilterIsMediumWealth");
occupant_filter!(AmbienceOccupantFilterIsPowered, "cAmbienceOccupantFilterIsPowered");

impl AmbienceOccupantFilterIsVehicle {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16386. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16386])
    }
}

impl AmbienceOccupantFilterIsTaxi {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16908. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16908])
    }
}

impl AmbienceOccupantFilterIsRichVehicle {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16909. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16909])
    }
}

impl AmbienceOccupantFilterIsSoccerMom {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16906. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16906])
    }
}

impl AmbienceOccupantFilterIsTvReporter {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16920. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16920])
    }
}

impl AmbienceOccupantFilterIsTrain {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16389. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16389])
    }
}

impl AmbienceOccupantFilterIsMovingVan {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16902. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16902])
    }
}

impl AmbienceOccupantFilterIsMySim {
    /// Returns the cached result if present. Otherwise asks the occupant whether it belongs to occupant group 16905. The occupant is dereferenced without a null check.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.any_group(occupant, &[16905])
    }
}

impl AmbienceOccupantFilterIsLowWealth {
    /// Returns the cached result if present. Otherwise looks up the occupant's lot; with no lot the result is false. With a lot, the lot is referenced while its wealth is read, and the result is true when the wealth equals 1. The reference is released afterwards.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(lot) = ctx().lot_manager().get_occupant_lot(occupant) else {
            self.store(occupant, 0);
            return false;
        };
        framework::refcount::add_ref(&*lot); // Takes a reference to the lot while its wealth is queried.
        let is_low_wealth = lot.get_occupant_wealth().0 == 1;
        self.store(occupant, u8::from(is_low_wealth));
        framework::refcount::release(&*lot); // Releases the lot reference taken above.
        is_low_wealth
    }
}

impl AmbienceOccupantFilterIsMediumWealth {
    /// Returns the cached result if present. Otherwise looks up the occupant's lot; with no lot the result is false. With a lot, the lot is referenced while its wealth is read, and the result is true when the wealth equals 2. The reference is released afterwards.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(lot) = ctx().lot_manager().get_occupant_lot(occupant) else {
            self.store(occupant, 0);
            return false;
        };
        framework::refcount::add_ref(&*lot); // Takes a reference to the lot while its wealth is queried.
        let is_medium_wealth = lot.get_occupant_wealth().0 == 2;
        self.store(occupant, u8::from(is_medium_wealth));
        framework::refcount::release(&*lot); // Releases the lot reference taken above.
        is_medium_wealth
    }
}

impl AmbienceOccupantFilterIsPowered {
    /// Returns the cached result if present. Otherwise looks up the occupant's lot; with no lot the result is false. With a lot, the lot is referenced while its condition is read, and the result is true when the condition is not 1. The reference is released afterwards.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(lot) = ctx().lot_manager().get_occupant_lot(occupant) else {
            self.store(occupant, 0);
            return false;
        };
        framework::refcount::add_ref(&*lot); // Takes a reference to the lot while its condition is queried.
        let is_powered = lot.get_condition().0 != 1;
        self.store(occupant, u8::from(is_powered));
        framework::refcount::release(&*lot); // Releases the lot reference taken above.
        is_powered
    }
}

impl AmbienceOccupantFilterIsNature {
    /// Returns the cached result if present. Otherwise returns whether the occupant is a flora item.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let is_flora = occupant.expect("cISC4Occupant*").as_flora_occupant().is_some();
        self.store(occupant, u8::from(is_flora));
        is_flora
    }
}

impl AmbienceOccupantFilterIsTraffic {
    /// Returns the cached result if present. Otherwise returns true when the occupant is in group 16386 and not in group 16389. The second check only runs when the first is true.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let o = occupant.expect("cISC4Occupant*");
        let v = o.is_occupant_group(16386) && !o.is_occupant_group(16389);
        self.store(occupant, u8::from(v));
        v
    }
}

impl AmbienceOccupantFilterIsLandfill {
    /// Returns the cached result if present. Otherwise returns true when the occupant's type equals 1779547435 (0x6a11bd2b).
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let v = occupant.expect("cISC4Occupant*").get_type() == 0x6a11bd2b;
        self.store(occupant, u8::from(v));
        v
    }
}

impl AmbienceOccupantFilterIsOnFire {
    /// Returns the cached result if present. Otherwise reads the occupant's property holder and looks up the boolean property with ID 1776020449 (0x69dbebe1). The lookup is done inline because the property helper in this crate only provides setters. If there is no holder or no such property, the value is explicitly set to false rather than left uninitialised. Returns the stored boolean.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let holder = occupant.expect("cISC4Occupant*").as_property_holder().expect("cISCPropertyHolder*");
        let mut l33 = false;
        if let Some(prop) = holder.get_property(0x69dbebe1) {
            prop.get_property_value().get_val_bool(&mut l33);
        }
        self.store(occupant, u8::from(l33));
        l33
    }
}

impl AmbienceOccupantFilterIsResidential {
    /// Returns the cached result if present. Otherwise queries the occupant for the building-profile interface; without it the result is false. With it, reads the building profile and checks that its first field equals 1.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(l40) = occupant.expect("cISC4Occupant*").as_building_occupant() else {
            self.store(occupant, 0);
            return false;
        };
        // Calls `get_building_profile` to get the building profile, copied from the original; only
        // its purpose is tested.
        let profile = l40.get_building_profile();
        let v = profile.purpose == 1;
        self.store(occupant, u8::from(v));
        v
    }
}

impl AmbienceOccupantFilterIsIndustrialDirty {
    /// Returns the cached result if present. Otherwise queries the occupant for the building-profile interface; without it the result is false. With it, reads the building profile and checks that its first field, with the lowest bit masked off, equals 6.
    pub fn is_true_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        if let Some(v) = self.cached(occupant) {
            return v;
        }
        let Some(l40) = occupant.expect("cISC4Occupant*").as_building_occupant() else {
            self.store(occupant, 0);
            return false;
        };
        // Calls `get_building_profile` to get the building profile, copied from the original; only
        // its purpose is tested.
        let profile = l40.get_building_profile();
        let v = (profile.purpose & 0xffff_fffe) == 6;
        self.store(occupant, u8::from(v));
        v
    }
}

#[cfg(test)]
mod tests_growth_stage;

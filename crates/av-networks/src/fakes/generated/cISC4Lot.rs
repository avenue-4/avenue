// Generated fake of the `LotInterface` interface that records its calls to a log and returns configured values.
// Use: `let f = FakeLotInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_lot; struct FakeLotInterface: dyn av_iface::LotInterface;
    uses { use av_iface::*; use std::any::Any; use std::collections::BTreeMap; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsPropertyHolder", "AsTrafficSource", "Init", "IsInitialized", "Shutdown", "PostCityInit", "GetLotConfiguration", "SetLotConfiguration", "GetLotConfigurationObject", "GetFlags", "SetFlags", "GetBoundingRect", "GetCenter", "GetAltitude", "SetAltitude", "GetSlope", "GetSlopeAtTimeOfConstruction", "UpdateSlope", "GetLocation", "GetSize", "GetFacing", "SetFacing", "GetUnit", "SetUnit", "HasJobAccess", "HasRoadAccess", "HasOrganicRoadAccess", "UpdateRoadAccess", "GetZoneType", "UpdateZoneType", "GetState", "SetState", "GetCondition", "SetCondition", "IsInLivableState", "HasCapacity", "IsInDemolishableState", "GetDaysSinceLastStateChange", "GetOccupantWealth", "GetLandValue", "IsHistorical", "SetHistorical", "GetVacateReason", "GetBuildingType", "SetBuildingType", "GetBuilding", "GetLotOccupants", "GetCapacity", "GetCapacity_2", "GetAvailableCapacity", "GetPopulation", "GetPopulations", "SetPopulation", "GetTravelPopulation", "ResetTravelPopulation", "AddTravelPopulation", "GetTravelDesignate", "SetTravelDesignate", "GetOccupancy", "GetOccupancyByType", "GetTravelJobs", "GetJobs", "GetNeedsPower", "GetHasPower", "SetHasPower", "GetVerticesAreLocked", "SetVerticesAreLocked"];
    iid Some(0xe818fced);
    impl av_iface::LotInterface {
        3 fn as_property_holder() -> Option<Rc<dyn PropertyHolderInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PropertyHolderInterface>>::new(v)).value();
        4 fn as_traffic_source() -> Option<Rc<dyn TrafficSource>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn TrafficSource>>::new(v)).value();
        5 fn init() -> bool [] |v| v.int() as u8 != 0;
        6 fn is_initialized() -> bool [] |v| v.int() as u8 != 0;
        7 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        8 fn post_city_init() [];
        9 fn get_lot_configuration() -> Option<Rc<dyn LotConfigurationInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LotConfigurationInterface>>::new(v)).value();
        10 fn set_lot_configuration(p0: Option<&Rc<dyn LotConfigurationInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        11 fn get_lot_configuration_object(p0: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<LotConfigObject>> [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| (&&crate::fakes::ret::RetOpt::<Rc<LotConfigObject>>::new(v)).value();
        12 fn get_flags() -> i32 [] |v| v.int() as i32;
        13 fn set_flags(p0: i32) [Arg::Int(p0 as u64, 4)];
        14 fn get_bounding_rect(p0: &mut GridRect<i32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        15 fn get_center(p0: &mut [f32; 3]) [Arg::Ptr(p0.as_ptr() as usize)];
        16 fn get_altitude() -> f32 [] |v| v.f32();
        17 fn set_altitude(p0: f32) [Arg::F32(p0)];
        18 fn get_slope() -> f32 [] |v| v.f32();
        19 fn get_slope_at_time_of_construction() -> f32 [] |v| v.f32();
        20 fn update_slope() [];
        21 fn get_location(p0: &mut i32, p1: &mut i32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        22 fn get_size(p0: &mut u8, p1: &mut u8) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        23 fn get_facing() -> i32 [] |v| v.int() as i32;
        24 fn set_facing(p0: i32) [Arg::Int(p0 as u64, 4)];
        25 fn get_unit() -> Option<Rc<dyn BusinessUnitInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn BusinessUnitInterface>>::new(v)).value();
        26 fn set_unit(p0: Option<&Rc<dyn BusinessUnitInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        27 fn has_job_access() -> bool [] |v| v.int() as u8 != 0;
        28 fn has_road_access() -> bool [] |v| v.int() as u8 != 0;
        29 fn has_organic_road_access(p0: BuildingOccupant_PurposeType) -> bool [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as u8 != 0;
        30 fn update_road_access() [];
        31 fn get_zone_type() -> i32 [] |v| v.int() as i32;
        32 fn update_zone_type() [];
        33 fn get_state() -> Lot_HabitationState [] |v| Lot_HabitationState(v.int() as u32);
        34 fn set_state(p0: Lot_HabitationState, p1: BuildingOccupant_WealthType, p2: Lot_VacateReason) [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1.0), 4), Arg::Int(p2.0 as u64, 4)];
        35 fn get_condition() -> Lot_BuildingCondition [] |v| Lot_BuildingCondition(v.int() as u32);
        36 fn set_condition(p0: Lot_BuildingCondition) [Arg::Int(u64::from(p0.0), 4)];
        37 fn is_in_livable_state() -> bool [] |v| v.int() as u8 != 0;
        38 fn has_capacity() -> bool [] |v| v.int() as u8 != 0;
        39 fn is_in_demolishable_state() -> bool [] |v| v.int() as u8 != 0;
        40 fn get_days_since_last_state_change() -> i32 [] |v| v.int() as i32;
        41 fn get_occupant_wealth() -> BuildingOccupant_WealthType [] |v| BuildingOccupant_WealthType(v.int() as u32);
        42 fn get_land_value() -> u64 [] |v| v.int() as u64;
        43 fn is_historical() -> bool [] |v| v.int() as u8 != 0;
        44 fn set_historical(p0: bool) [Arg::Bool(p0)];
        45 fn get_vacate_reason() -> Lot_VacateReason [] |v| Lot_VacateReason(v.int() as i32);
        46 fn get_building_type(p0: bool) -> i32 [Arg::Bool(p0)] |v| v.int() as i32;
        47 fn set_building_type(p0: u32) [Arg::Int(u64::from(p0), 4)];
        48 fn get_building() -> Option<Rc<dyn BuildingOccupantInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn BuildingOccupantInterface>>::new(v)).value();
        49 fn get_lot_occupants(p0: &mut Vec<Rc<dyn OccupantInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        50 fn get_capacity_by_wealth(p0: BuildingOccupant_WealthType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        51 fn get_capacity_by_developer_type(p0: BuildingDevelopmentSimulator_DeveloperType, p1: bool) -> i32 [Arg::Int(u64::from(p0.0), 4), Arg::Bool(p1)] |v| v.int() as i32;
        52 fn get_available_capacity(p0: BuildingDevelopmentSimulator_DeveloperType, p1: bool) -> i32 [Arg::Int(u64::from(p0.0), 4), Arg::Bool(p1)] |v| v.int() as i32;
        53 fn get_population(p0: BuildingDevelopmentSimulator_DeveloperType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        54 fn get_populations() -> Vec<BTreeMap<u32, u16>> [] |v| (&&&&&crate::fakes::ret::Ret::<Vec<BTreeMap<u32, u16>>>::new(v, "cISC4Lot::GetPopulations")).value();
        55 fn set_population(p0: BuildingDevelopmentSimulator_DeveloperType, p1: u16) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1), 2)] |v| v.int() as u8 != 0;
        56 fn get_travel_population(p0: BuildingDevelopmentSimulator_DeveloperType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        57 fn reset_travel_population() [];
        58 fn add_travel_population(p0: Option<&Rc<dyn LotInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        59 fn get_travel_designate() -> Option<Rc<dyn LotInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LotInterface>>::new(v)).value();
        60 fn set_travel_designate(p0: Option<&Rc<dyn LotInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        61 fn get_occupancy() -> f32 [] |v| v.f32();
        62 fn get_occupancy_by_type(p0: &mut BTreeMap<u32, Percentage>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        63 fn get_travel_jobs(p0: BuildingOccupant_WealthType) -> f32 [Arg::Int(u64::from(p0.0), 4)] |v| v.f32();
        64 fn get_jobs(p0: &mut [f32; 4]) -> f32 [Arg::Ptr(p0.as_ptr() as usize)] |v| v.f32();
        65 fn get_needs_power() -> bool [] |v| v.int() as u8 != 0;
        66 fn get_has_power() -> bool [] |v| v.int() as u8 != 0;
        67 fn set_has_power(p0: bool) [Arg::Bool(p0)];
        68 fn get_vertices_are_locked() -> bool [] |v| v.int() as u8 != 0;
        69 fn set_vertices_are_locked(p0: bool) [Arg::Bool(p0)];
    }
}

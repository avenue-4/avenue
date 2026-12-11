// Test fake for the `BuildingDevelopmentSimulatorInterface` interface. It records calls and returns the configured values.
// Use: `let f = FakeBuildingDevelopmentSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_buildingdevelopmentsimulator; struct FakeBuildingDevelopmentSimulatorInterface: dyn av_iface::BuildingDevelopmentSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::collections::BTreeMap; use framework::libcxx::UnorderedSet; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "LocationIsOKForNewBuilding", "AddNewBuildingOccupant", "AddNewBuildingOccupant_2", "AddNewBuildingOccupant_3", "GetCostOfOccupantDemolition", "GetAllBuildingTypes", "GetAllBuildingTypes_2", "GetAllBuildingFamilyTypes", "GetBuildingKeyFromType", "IsBuildingTypeValid", "IsBuildingFamilyTypeValid", "GetBuildingTypesByFilter", "GetBuildingTypesByFamily", "GetBuildingTypesByFamily_2", "IsBuildingInFamily", "GetAllFoundationTypes", "GetFoundationKeyFromType", "AddNewFoundationOccupant", "AddNewFoundationOccupant_2", "DemolishFoundationOccupant", "GetCostOfOccupantDemolition_2", "LoadFoundationProperties", "GetAllLotRetainingWallTypes", "GetLotRetainingWallKeyFromType", "LoadLotRetainingWallProperties", "GetDeveloperType", "GetWealth", "GetDeveloper", "GetDeveloper_2", "GetDevelopers", "GetTractDeveloper", "GetLotDeveloper", "GetExemplarName", "GetBuildingName", "GetBuildingProfile", "GetBuildingProfilePtr", "GetBuildingMap", "GetBuildingMapKey", "GetBuildingMapKey_2", "GetSpecialBuildings", "GetMaxCapacity", "IsSuitableForConstruction", "PlopBuilding", "GetFreeConstructionResources", "GetTotalConstructionResources", "ClaimConstructionResources", "ReleaseConstructionResources", "GetDayOfLastSuccessfulBuild", "GetStagePopulationMultiplier", "CheatIgnorePlumbing", "CheatIgnorePower", "CheatIgnoreCaps", "CheatDebugGrowth", "CheatCoffeeBar", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage", "DoMessage_2"];
    iid Some(0x07813eae);
    impl av_iface::BuildingDevelopmentSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn location_is_ok_for_new_building(p0: u32, p1: f32, p2: f32) -> bool [Arg::Int(u64::from(p0), 4), Arg::F32(p1), Arg::F32(p2)] |v| v.int() as u8 != 0;
        6 fn add_new_building_occupant(p0: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        7 fn add_new_building_occupant_at(p0: u32, p1: &mut [f32; 3], p2: i32) -> Option<Rc<dyn BuildingOccupantInterface>> [Arg::Int(u64::from(p0), 4), Arg::Ptr(p1.as_ptr() as usize), Arg::Int(p2 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn BuildingOccupantInterface>>::new(v)).value();
        8 fn add_new_building_occupant_cell(p0: u32, p1: i32, p2: i32, p3: i32) -> Option<Rc<dyn BuildingOccupantInterface>> [Arg::Int(u64::from(p0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Int(p3 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn BuildingOccupantInterface>>::new(v)).value();
        9 fn get_cost_of_occupant_demolition(p0: Option<&Rc<dyn BuildingOccupantInterface>>, p1: u32) -> i64 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as i64;
        10 fn get_all_building_types(p0: Option<&mut [u32]>, p1: &mut u32) [match p0 { Some(x) => Arg::Ptr(x.as_ptr() as usize), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)];
        11 fn get_all_building_types_vec(p0: &mut Vec<u32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        12 fn get_all_building_family_types(p0: &mut Vec<u32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        13 fn get_building_key_from_type(p0: u32, p1: &mut PersistResourceKey) -> bool [Arg::Int(u64::from(p0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        14 fn is_building_type_valid(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        15 fn is_building_family_type_valid(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        16 fn get_building_types_by_filter(p0: &mut UnorderedSet<u32>, p1: Option<&Rc<dyn BuildingTypeFilter>>) -> u32 [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u32;
        17 fn get_building_types_by_family(p0: &mut UnorderedSet<u32>, p1: u32) -> u64 [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(u64::from(p1), 4)] |v| v.int() as u64;
        18 fn get_building_types_by_family_vec(p0: &mut Vec<u32>, p1: u32) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(u64::from(p1), 4)] |v| v.int() as i32;
        19 fn is_building_in_family(p0: u32, p1: u32) -> bool [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        20 fn get_all_foundation_types(p0: &mut Vec<u32>) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as i32;
        21 fn get_foundation_key_from_type(p0: u32, p1: &mut PersistResourceKey) -> bool [Arg::Int(u64::from(p0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        22 fn add_new_foundation_occupant(p0: Option<&Rc<dyn FoundationOccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        23 fn add_new_foundation_occupant_at(p0: u32, p1: i32, p2: &[f32; 3], p3: f32, p4: f32, p5: i32, p6: f32) -> bool [Arg::Int(u64::from(p0), 4), Arg::Int(p1 as u64, 4), Arg::Ptr(p2.as_ptr() as usize), Arg::F32(p3), Arg::F32(p4), Arg::Int(p5 as u64, 4), Arg::F32(p6)] |v| v.int() as u8 != 0;
        24 fn demolish_foundation_occupant(p0: Option<&Rc<dyn FoundationOccupantInterface>>, p1: u32) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as i32;
        25 fn get_cost_of_occupant_demolition_foundation(p0: Option<&Rc<dyn FoundationOccupantInterface>>, p1: u32) -> i64 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as i64;
        26 fn load_foundation_properties(p0: Option<&Rc<dyn FoundationOccupantInterface>>, p1: u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        27 fn get_all_lot_retaining_wall_types(p0: &mut Vec<u32>) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as i32;
        28 fn get_lot_retaining_wall_key_from_type(p0: u32, p1: &mut PersistResourceKey) -> bool [Arg::Int(u64::from(p0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        29 fn load_lot_retaining_wall_properties(p0: Option<&Rc<dyn LotRetainingWallOccupantInterface>>, p1: u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4)] |v| v.int() as u8 != 0;
        30 fn get_developer_type(p0: BuildingOccupant_PurposeType, p1: BuildingOccupant_WealthType) -> BuildingDevelopmentSimulator_DeveloperType [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1.0), 4)] |v| BuildingDevelopmentSimulator_DeveloperType(v.int() as u32);
        31 fn get_wealth(p0: BuildingDevelopmentSimulator_DeveloperType) -> BuildingOccupant_WealthType [Arg::Int(u64::from(p0.0), 4)] |v| BuildingOccupant_WealthType(v.int() as u32);
        32 fn get_developer(p0: BuildingOccupant_PurposeType, p1: BuildingOccupant_WealthType) -> Option<Rc<dyn GrowthDeveloperInterface>> [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1.0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn GrowthDeveloperInterface>>::new(v)).value();
        33 fn get_developer_by_type(p0: BuildingDevelopmentSimulator_DeveloperType) -> Option<Rc<dyn GrowthDeveloperInterface>> [Arg::Int(u64::from(p0.0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn GrowthDeveloperInterface>>::new(v)).value();
        34 fn get_developers() -> BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>> [] |v| (&&&&&crate::fakes::ret::Ret::<BTreeMap<u32, Rc<dyn GrowthDeveloperInterface>>>::new(v, "cISC4BuildingDevelopmentSimulator::GetDevelopers")).value();
        35 fn get_tract_developer() -> Option<Rc<dyn TractDeveloperInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn TractDeveloperInterface>>::new(v)).value();
        36 fn get_lot_developer() -> Option<Rc<dyn LotDeveloperInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn LotDeveloperInterface>>::new(v)).value();
        37 fn get_exemplar_name(p0: u32) -> EngineString [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4BuildingDevelopmentSimulator::GetExemplarName")).value();
        38 fn get_building_name(p0: u32) -> EngineString [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4BuildingDevelopmentSimulator::GetBuildingName")).value();
        39 fn get_building_profile(p0: u32) -> Rc<BuildingOccupant_BuildingProfile> [Arg::Int(u64::from(p0), 4)] |v| (&&&&&crate::fakes::ret::Ret::<Rc<BuildingOccupant_BuildingProfile>>::new(v, "cISC4BuildingDevelopmentSimulator::GetBuildingProfile")).value();
        40 fn get_building_profile_ptr(p0: u32) -> Option<Rc<BuildingOccupant_BuildingProfile>> [Arg::Int(u64::from(p0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<BuildingOccupant_BuildingProfile>>::new(v)).value();
        41 fn get_building_map() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        42 fn get_building_map_key(p0: u32) -> i32 [Arg::Int(u64::from(p0), 4)] |v| v.int() as i32;
        43 fn get_building_map_key_by_type(p0: BuildingOccupant_PurposeType, p1: BuildingOccupant_WealthType) -> i32 [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1.0), 4)] |v| v.int() as i32;
        44 fn get_special_buildings() -> Vec<Rc<dyn OccupantInterface>> [] |v| (&&&&&crate::fakes::ret::Ret::<Vec<Rc<dyn OccupantInterface>>>::new(v, "cISC4BuildingDevelopmentSimulator::GetSpecialBuildings")).value();
        45 fn get_max_capacity(p0: ZoneManager_ZoneType, p1: BuildingOccupant_PurposeType, p2: BuildingOccupant_WealthType) -> f32 [Arg::Int(u64::from(p0.0), 4), Arg::Int(u64::from(p1.0), 4), Arg::Int(u64::from(p2.0), 4)] |v| v.f32();
        46 fn is_suitable_for_construction(p0: &BuildingDevelopmentSimulator_ConstructionProfile, p1: &mut BuildingDevelopmentSimulator_ReasonForFailure) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        47 fn plop_building(p0: &BuildingDevelopmentSimulator_ConstructionProfile) -> Option<Rc<dyn BuildingOccupantInterface>> [Arg::Ref(crate::fakes::addr(p0), p0)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn BuildingOccupantInterface>>::new(v)).value();
        48 fn get_free_construction_resources() -> i32 [] |v| v.int() as i32;
        49 fn get_total_construction_resources() -> i32 [] |v| v.int() as i32;
        50 fn claim_construction_resources(p0: u16) -> bool [Arg::Int(u64::from(p0), 2)] |v| v.int() as u8 != 0;
        51 fn release_construction_resources(p0: u16) [Arg::Int(u64::from(p0), 2)];
        52 fn get_day_of_last_successful_build(p0: BuildingDevelopmentSimulator_DeveloperType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        53 fn get_stage_population_multiplier() -> f32 [] |v| v.f32();
        54 fn cheat_ignore_plumbing() -> bool [] |v| v.int() as u8 != 0;
        55 fn cheat_ignore_power() -> bool [] |v| v.int() as u8 != 0;
        56 fn cheat_ignore_caps() -> bool [] |v| v.int() as u8 != 0;
        57 fn cheat_debug_growth() -> bool [] |v| v.int() as u8 != 0;
        58 fn cheat_coffee_bar() -> bool [] |v| v.int() as u8 != 0;
    }
}

// Generated fake of the lot configuration interface. It records calls made to it and returns configured values.
// Use: `let f = FakeLotConfigurationInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_lotconfiguration; struct FakeLotConfigurationInterface: dyn av_iface::LotConfigurationInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "GetID", "GetName", "BelongsToFamily", "GetFamilyIDArray", "GetSize", "GetMaximumSlope", "GetMinimumSlope", "GetMaximumSlopeBeforeFoundation", "GetGrowthStage", "GetMinBuildingCapacity", "GetMaxBuildingCapacity", "IsCompatibleWithWater", "IsCompatibleWithZoneType", "IsCompatibleWithWealthType", "IsCompatibleWithPurposeType", "IsCompatibleWithStyle", "IsCompatibleWithMonopolyPieceUse", "IsDoConstruction", "GetRequiredRoads", "GetLotConfigurationObjectCount", "GetLotConfigurationObjectArray", "GetPrimaryBuildingConfigurationObject", "GetPrimaryBaseConfigurationObject", "GetPrimaryFoundationConfigurationObject", "HasObjectsOfType", "GetRetainingWallIDArray", "GetFenceIDArray", "GetFenceSegmentPositionArray", "Load", "Save", "Dtor", "DeletingDtor"];
    iid Some(0x68edbebc);
    impl av_iface::LotConfigurationInterface {
        3 fn get_id() -> i32 [] |v| v.int() as i32;
        4 fn get_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        5 fn belongs_to_family(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        6 fn get_family_id_array() -> Rc<Vec<u32>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Vec<u32>>>::new(v, "cISC4LotConfiguration::GetFamilyIDArray")).value();
        7 fn get_size(p0: &mut u32, p1: &mut u32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        8 fn get_maximum_slope() -> f32 [] |v| v.f32();
        9 fn get_minimum_slope() -> f32 [] |v| v.f32();
        10 fn get_maximum_slope_before_foundation() -> f32 [] |v| v.f32();
        11 fn get_growth_stage() -> i32 [] |v| v.int() as i32;
        12 fn get_min_building_capacity() -> i32 [] |v| v.int() as i32;
        13 fn get_max_building_capacity() -> i32 [] |v| v.int() as i32;
        14 fn is_compatible_with_water() -> bool [] |v| v.int() as u8 != 0;
        15 fn is_compatible_with_zone_type(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        16 fn is_compatible_with_wealth_type(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        17 fn is_compatible_with_purpose_type(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        18 fn is_compatible_with_style(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        19 fn is_compatible_with_monopoly_piece_use(p0: u32) -> bool [Arg::Int(u64::from(p0), 4)] |v| v.int() as u8 != 0;
        20 fn is_do_construction() -> bool [] |v| v.int() as u8 != 0;
        21 fn get_required_roads(p0: &mut Vec<bool>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        22 fn get_lot_configuration_object_count() -> u64 [] |v| v.int() as u64;
        23 fn get_lot_configuration_object_array() -> Rc<Vec<Rc<LotConfigObject>>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Vec<Rc<LotConfigObject>>>>::new(v, "cISC4LotConfiguration::GetLotConfigurationObjectArray")).value();
        24 fn get_primary_building_configuration_object() -> Option<Rc<LotConfigObject>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<LotConfigObject>>::new(v)).value();
        25 fn get_primary_base_configuration_object() -> Option<Rc<LotConfigObject>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<LotConfigObject>>::new(v)).value();
        26 fn get_primary_foundation_configuration_object() -> Option<Rc<LotConfigObject>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<LotConfigObject>>::new(v)).value();
        27 fn has_objects_of_type(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        28 fn get_retaining_wall_id_array() -> Rc<Vec<u32>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Vec<u32>>>::new(v, "cISC4LotConfiguration::GetRetainingWallIDArray")).value();
        29 fn get_fence_id_array() -> Rc<Vec<u32>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Vec<u32>>>::new(v, "cISC4LotConfiguration::GetFenceIDArray")).value();
        30 fn get_fence_segment_position_array() -> Rc<Vec<GridRect<i8>>> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<Vec<GridRect<i8>>>>::new(v, "cISC4LotConfiguration::GetFenceSegmentPositionArray")).value();
        31 fn load(p0: &PersistResourceKey, p1: u8) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), Arg::Int(u64::from(p1), 1)] |v| v.int() as u8 != 0;
        32 fn save(p0: &PersistResourceKey, p1: Option<&Rc<dyn PersistDBSegment>>) -> bool [Arg::Ref(crate::fakes::addr(p0), p0), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
    }
}

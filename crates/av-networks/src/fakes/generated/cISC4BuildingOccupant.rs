// Generated fake of the `BuildingOccupantInterface` interface.
// Its call log and return values mirror the reference fake this module is generated from.
// Use: `let f = FakeBuildingOccupantInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_buildingoccupant; struct FakeBuildingOccupantInterface: dyn av_iface::BuildingOccupantInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsOccupant", "GetBuildingType", "SetBuildingType", "GetBuildingAge", "SetBuildingAge", "SetBoundingBox", "GetCompletionPercent", "SetCompletionPercent", "GetBuildingProfile", "GetBuildingName", "GetExemplarName", "GetOrientation", "SetOrientation", "IsLit", "SetLit", "SetName", "GetName"];
    iid Some(0x87dda3a9);
    impl av_iface::BuildingOccupantInterface {
        3 fn as_occupant() -> Rc<dyn OccupantInterface> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<dyn OccupantInterface>>::new(v, "cISC4BuildingOccupant::AsOccupant")).value();
        4 fn get_building_type() -> i32 [] |v| v.int() as i32;
        5 fn set_building_type(p0: u32) [Arg::Int(u64::from(p0), 4)];
        6 fn get_building_age() -> i32 [] |v| v.int() as i32;
        7 fn set_building_age(p0: i32) [Arg::Int(p0 as u64, 4)];
        8 fn set_bounding_box(p0: &[f32; 3], p1: &[f32; 3]) [Arg::Ptr(p0.as_ptr() as usize), Arg::Ptr(p1.as_ptr() as usize)];
        9 fn get_completion_percent() -> Percentage [] |v| Percentage(v.int() as f32);
        10 fn set_completion_percent(p0: &Percentage) [Arg::Ref(crate::fakes::addr(p0), p0)];
        11 fn get_building_profile() -> Rc<BuildingOccupant_BuildingProfile> [] |v| (&&&&&crate::fakes::ret::Ret::<Rc<BuildingOccupant_BuildingProfile>>::new(v, "cISC4BuildingOccupant::GetBuildingProfile")).value();
        12 fn get_building_name() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4BuildingOccupant::GetBuildingName")).value();
        13 fn get_exemplar_name() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4BuildingOccupant::GetExemplarName")).value();
        14 fn get_orientation() -> i32 [] |v| v.int() as i32;
        15 fn set_orientation(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        16 fn is_lit() -> bool [] |v| v.int() as u8 != 0;
        17 fn set_lit(p0: bool) [Arg::Bool(p0)];
        18 fn set_name(p0: &mut EngineString) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        19 fn get_name(p0: &mut EngineString) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as u8 != 0;
    }
}

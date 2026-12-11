// Generated test fake of the [`RegionInterface`] interface. It records calls to its methods and returns configured values.
// Use: `let f = FakeRegionInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_region; struct FakeRegionInterface: dyn av_iface::RegionInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "GetName", "SetName", "GetDirectoryName", "SetDirectoryName", "LoadConfig", "Init", "Shutdown", "Delete", "GetCity", "InsertCity", "RemoveCity", "DeleteCity", "ReloadCity", "MoveCity", "GetAllCities", "GetBaseTerrainType", "SetBaseTerrainType", "GetBaseTerrainHeight", "GetWaterPrefs", "ResetTutorialCity", "GetCityLocations", "GetBoundingRect", "Dtor", "DeletingDtor"];
    iid Some(0x89d2be26);
    impl av_iface::RegionInterface {
        3 fn get_name() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4Region::GetName")).value();
        4 fn set_name(p0: &EngineString) [Arg::Ref(crate::fakes::addr(p0), p0)];
        5 fn get_directory_name() -> EngineString [] |v| (&&&&&crate::fakes::ret::Ret::<EngineString>::new(v, "cISC4Region::GetDirectoryName")).value();
        6 fn set_directory_name(p0: &EngineString) [Arg::Ref(crate::fakes::addr(p0), p0)];
        7 fn load_config() [];
        8 fn init() -> bool [] |v| v.int() as u8 != 0;
        9 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        10 fn delete() [];
        11 fn get_city(p0: i32, p1: i32) -> Option<Rc<dyn RegionalCityInterface>> [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RegionalCityInterface>>::new(v)).value();
        12 fn insert_city(p0: Option<&Rc<dyn RegionalCityInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        13 fn remove_city(p0: &mut Option<Rc<dyn RegionalCityInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        14 fn delete_city(p0: &mut Option<Rc<dyn RegionalCityInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        15 fn reload_city(p0: &mut Option<Rc<dyn RegionalCityInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        16 fn move_city(p0: Option<&Rc<dyn RegionInterface>>, p1: Option<&Rc<dyn RegionalCityInterface>>, p2: i32, p3: i32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(p2 as u64, 4), Arg::Int(p3 as u64, 4)] |v| v.int() as u8 != 0;
        17 fn get_all_cities(p0: &mut Vec<Rc<dyn RegionalCityInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        18 fn get_base_terrain_type() -> i32 [] |v| v.int() as i32;
        19 fn set_base_terrain_type(p0: Region_eBaseTerrainType) [Arg::Int(u64::from(p0.0), 4)];
        20 fn get_base_terrain_height() -> i32 [] |v| v.int() as i32;
        21 fn get_water_prefs(p0: &mut u8, p1: &mut u8) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        22 fn reset_tutorial_city(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        23 fn get_city_locations(p0: &mut Vec<Region_cLocation>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        24 fn get_bounding_rect(p0: &mut GridRect<i32>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
    }
}

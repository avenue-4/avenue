// Generated test double for the `ZoneManagerInterface` interface. It records calls and returns configured values.
// Use: `let f = FakeZoneManagerInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_zonemanager; struct FakeZoneManagerInterface: dyn av_iface::ZoneManagerInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use framework::libcxx::ByAddress; use std::collections::BTreeSet; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetZoneGrid", "GetZoneCount", "GetUndevelopedTileCount", "GetUndevelopedTileCount_2", "GetDevelopmentFailureCount", "GetAbandonedTileCount", "PlaceZone", "GetZoneType", "IsRCIZone", "GetTextureForZone", "GetZoneDragColor", "GetZoneDisplayAlpha", "GetDefaultZoneDisplayAlpha", "SetZoneDisplayAlpha", "GetMinZoneSize", "GetMaxZoneSize", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0x67652433);
    impl av_iface::ZoneManagerInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_zone_grid() -> Option<Rc<dyn SimGridInterface<i8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<i8>>>::new(v)).value();
        6 fn get_zone_count(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
        7 fn get_undeveloped_tile_count() -> i32 [] |v| v.int() as i32;
        8 fn get_undeveloped_tile_count_2(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
        9 fn get_development_failure_count(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        10 fn get_abandoned_tile_count() -> i32 [] |v| v.int() as i32;
        11 fn place_zone(p0: &mut CellRegion<i32>, p1: i32, p2: bool, p3: bool, p4: bool, p5: bool, p6: bool, p7: Option<&mut i64>, p8: Option<&mut i32>, p9: Option<&mut BTreeSet<ByAddress<Rc<dyn LotInterface>>>>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Int(p1 as u64, 4), Arg::Bool(p2), Arg::Bool(p3), Arg::Bool(p4), Arg::Bool(p5), Arg::Bool(p6), match p7 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p8 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p9 { Some(x) => Arg::Mut(crate::fakes::addr(&*x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        12 fn get_zone_type(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        13 fn is_rci_zone(p0: i32) -> bool [Arg::Int(p0 as u64, 4)] |v| v.int() as u8 != 0;
        14 fn get_texture_for_zone(p0: i32, p1: &mut PersistResourceKey) -> bool [Arg::Int(p0 as u64, 4), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        15 fn get_zone_drag_color(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
        16 fn get_zone_display_alpha() -> i32 [] |v| v.int() as i32;
        17 fn get_default_zone_display_alpha() -> i32 [] |v| v.int() as i32;
        18 fn set_zone_display_alpha(p0: u8) [Arg::Int(u64::from(p0), 1)];
        19 fn get_min_zone_size(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
        20 fn get_max_zone_size(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
    }
}

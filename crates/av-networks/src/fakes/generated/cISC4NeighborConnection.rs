// Generated fake of the `NeighborConnectionInterface` interface, with the same call log and return values as the reference fake it was derived from.
// Use: `let f = FakeNeighborConnectionInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_neighborconnection; struct FakeNeighborConnectionInterface: dyn av_iface::NeighborConnectionInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "AsISCPropertyHolder", "AsTrafficSource", "GetType", "GetConnectionCell", "GetConnectionInnerCell", "GetRegionCellOnOtherSideOfConnection", "GetCityOnOtherSideOfConnection", "Repair", "GetVisitedThisCycle", "SetVisitedThisCycle", "GetIsActive", "SetIsActive"];
    iid Some(0x0773fef2);
    impl av_iface::NeighborConnectionInterface {
        3 fn as_isc_property_holder() -> Option<Rc<dyn PropertyHolderInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PropertyHolderInterface>>::new(v)).value();
        4 fn as_traffic_source() -> Option<Rc<dyn TrafficSource>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn TrafficSource>>::new(v)).value();
        5 fn get_type() -> i32 [] |v| v.int() as i32;
        6 fn get_connection_cell(p0: &mut i32, p1: &mut i32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        7 fn get_connection_inner_cell(p0: &mut i32, p1: &mut i32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        8 fn get_region_cell_on_other_side_of_connection(p0: &mut i32, p1: &mut i32) [Arg::Out(&mut *p0), Arg::Out(&mut *p1)];
        9 fn get_city_on_other_side_of_connection() -> Option<Rc<dyn RegionalCityInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RegionalCityInterface>>::new(v)).value();
        10 fn repair(p0: Option<&Rc<dyn RegionalCityInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        11 fn get_visited_this_cycle() -> bool [] |v| v.int() as u8 != 0;
        12 fn set_visited_this_cycle(p0: bool) [Arg::Bool(p0)];
        13 fn get_is_active() -> bool [] |v| v.int() as u8 != 0;
        14 fn set_is_active(p0: bool) [Arg::Bool(p0)];
    }
}

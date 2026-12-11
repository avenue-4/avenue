// Generated test double for the network lot manager interface. It records calls and returns canned values.
// Use: let f = FakeNetworkLotManagerInterface::new("label");
crate::fakes::recording_fake! {
    mod fake_networklotmanager; struct FakeNetworkLotManagerInterface: dyn av_iface::NetworkLotManagerInterface;
    uses { use av_iface::*; use std::any::Any; use std::collections::BTreeSet; use framework::libcxx::ByAddress; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetNetworkLot", "GetNetworkLotConfigurationSet", "GetNetworkLotConfigurationById", "CreateProp", "GetZoneTypeForNetwork", "GetWealthForNetwork", "IterateAllNetworkLots", "RedevelopLot", "SetLotConfigurationForNextPiece", "WriteLotConfiguration", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0x89a5ba3f);
    impl av_iface::NetworkLotManagerInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_network_lot(p0: i32, p1: i32) -> Option<Rc<dyn NetworkLotInterface>> [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NetworkLotInterface>>::new(v)).value();
        6 fn get_network_lot_configuration_set(p0: &mut BTreeSet<ByAddress<Rc<dyn NetworkLotConfigurationInterface>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        7 fn get_network_lot_configuration_by_id(p0: u32, p1: &dyn NetworkLotConfigurationInterface) -> bool [Arg::Int(u64::from(p0), 4), Arg::Ptr(crate::fakes::addr(p1))] |v| v.int() as u8 != 0;
        8 fn create_prop(p0: Option<&Rc<dyn NetworkLotInterface>>, p1: u32, p2: u32) -> Option<Rc<dyn OccupantInterface>> [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn OccupantInterface>>::new(v)).value();
        9 fn get_zone_type_for_network(p0: i32, p1: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u32;
        10 fn get_wealth_for_network(p0: i32, p1: i32) -> u32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u32;
        11 fn iterate_all_network_lots(p0: fn(u32, u32, &Rc<dyn NetworkLotInterface>, *mut c_void) -> bool, p1: *mut c_void) -> bool [Arg::Ptr(p0 as usize), Arg::Ptr(p1 as *const () as usize)] |v| v.int() as u8 != 0;
        12 fn redevelop_lot(p0: u32, p1: u32, p2: Option<&Rc<dyn NetworkLotInterface>>) [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        13 fn set_lot_configuration_for_next_piece(p0: Option<&Rc<dyn NetworkLotConfigurationInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        14 fn write_lot_configuration(p0: Option<&Rc<dyn NetworkLotConfigurationInterface>>, p1: Option<&Rc<dyn PersistDBSegment>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        17 fn write(p0: &dyn OStream) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        18 fn read(p0: &dyn IStream) -> bool [Arg::Ptr(crate::fakes::addr(p0))] |v| v.int() as u8 != 0;
        19 fn get_gzclsid() -> i32 [] |v| v.int() as i32;
        20 fn do_message(p0: Option<&Rc<dyn Message2>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
    }
}

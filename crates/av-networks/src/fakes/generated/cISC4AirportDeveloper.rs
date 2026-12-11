// Test fake of the `AirportDeveloperInterface` interface (av_iface) that records calls and returns canned values.
// Usage: `let f = FakeAirportDeveloperInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_airportdeveloper; struct FakeAirportDeveloperInterface: dyn av_iface::AirportDeveloperInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetAvgEfficiency", "GetSimulatorType", "GetLeastEfficientPort", "GetAllPortLots", "GetNumPorts", "AsISC4PortDeveloper", "GetNumAirports", "GetAirportUsageValues", "GetNumAirportTrips", "GetMaintenanceCost"];
    iid Some(0xea20548d);
    impl av_iface::AirportDeveloperInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_avg_efficiency() -> f32 [] |v| v.f32();
        6 fn get_simulator_type() -> i32 [] |v| v.int() as i32;
        7 fn get_least_efficient_port(p0: &mut Percentage, p1: &mut GridPoint<i32>) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        8 fn get_all_port_lots(p0: &mut Vec<Rc<dyn LotInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        9 fn get_num_ports(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        10 fn as_port_developer() -> Option<Rc<dyn PortDeveloperInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn PortDeveloperInterface>>::new(v)).value();
        11 fn get_num_airports(p0: ePortSize) -> u32 [Arg::Int(p0.0 as u64, 4)] |v| v.int() as u32;
        12 fn get_airport_usage_values(p0: Option<&Rc<dyn LotInterface>>, p1: &mut u32, p2: &mut u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1), Arg::Out(&mut *p2)] |v| v.int() as u8 != 0;
        13 fn get_num_airport_trips() -> i32 [] |v| v.int() as i32;
        14 fn get_maintenance_cost(p0: Option<&Rc<dyn LotInterface>>) -> i64 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as i64;
    }
}

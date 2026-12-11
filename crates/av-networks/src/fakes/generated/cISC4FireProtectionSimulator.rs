// Generated file: a fake of the `FireProtectionSimulatorInterface` interface from `av_iface` that records calls to a log and returns configured values.
// Use: `let f = FakeFireProtectionSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_fireprotectionsimulator; struct FakeFireProtectionSimulatorInterface: dyn av_iface::FireProtectionSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetFireProtectionGrid", "GetDepartmentBudget", "IsFireStation", "GetStationFunding", "SetStationFunding", "GetStationEfficiency", "IsOnStrike", "GetChanceOfStrike", "BeginStrike", "EndStrike", "GetStrikeStartDate", "GetStrikeLength", "GetStrikingStations", "IsStationOnStrike", "GetAverageCoverage", "GetPercentCoverage", "GetOccupantCoverage", "GetFireStations", "GetFireStationCount", "GetStationDispatchRadius", "GetTotalDispatchCount"];
    iid Some(0x88f54c7b);
    impl av_iface::FireProtectionSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_fire_protection_grid() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        6 fn get_department_budget() -> Option<Rc<dyn DepartmentBudgetInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn DepartmentBudgetInterface>>::new(v)).value();
        7 fn is_fire_station(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        8 fn get_station_funding(p0: Option<&Rc<dyn OccupantInterface>>, p1: Option<&mut i32>, p2: Option<&mut Percentage>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p2 { Some(x) => Arg::Mut(crate::fakes::addr(&*x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        9 fn set_station_funding(p0: Option<&Rc<dyn OccupantInterface>>, p1: &Percentage) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1)] |v| v.int() as u8 != 0;
        10 fn get_station_efficiency(p0: Option<&Rc<dyn OccupantInterface>>) -> f32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f32();
        11 fn is_on_strike() -> bool [] |v| v.int() as u8 != 0;
        12 fn get_chance_of_strike() -> f32 [] |v| v.f32();
        13 fn begin_strike(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        14 fn end_strike() -> bool [] |v| v.int() as u8 != 0;
        15 fn get_strike_start_date() -> i32 [] |v| v.int() as i32;
        16 fn get_strike_length() -> i32 [] |v| v.int() as i32;
        17 fn get_striking_stations(p0: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as i32;
        18 fn is_station_on_strike(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        19 fn get_average_coverage() -> f32 [] |v| v.f32();
        20 fn get_percent_coverage() -> Percentage [] |v| Percentage(v.int() as f32);
        21 fn get_occupant_coverage(p0: Option<&Rc<dyn OccupantInterface>>, p1: &Percentage, p2: &mut f32, p3: &mut f32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3)] |v| v.int() as u8 != 0;
        22 fn get_fire_stations(p0: &mut Vec<Rc<dyn OccupantInterface>>) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0)] |v| v.int() as i32;
        23 fn get_fire_station_count() -> i32 [] |v| v.int() as i32;
        24 fn get_station_dispatch_radius(p0: Option<&Rc<dyn OccupantInterface>>) -> f32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f32();
        25 fn get_total_dispatch_count() -> i32 [] |v| v.int() as i32;
    }
}

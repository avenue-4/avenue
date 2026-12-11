// Generated file: a fake of the `PlumbingSimulatorInterface` trait (av_iface) that records its calls and returns configured values.
// Use: `let f = FakePlumbingSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_plumbingsimulator; struct FakePlumbingSimulatorInterface: dyn av_iface::PlumbingSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetSupplyValue", "GetSupplyValueMapPtr", "GetWateredGrid", "AreWateredBuildingsInCell", "IsBuildingWatered", "GetWaterProduction", "IsCellWatered", "GetNumWaterSources", "GetNumPollutedWaterSources", "GetWaterProductionCapacity", "GetWaterConsumed", "GetWaterImported", "GetWaterExported", "GetNumPipes", "GetNumDistressedPipes", "GetNumBurstPipes", "GetNumWateredBuildings", "GetNumUnwateredBuildings", "GetWaterDemand", "GetWaterProducerInfo", "GetWaterProducerConditionPercent", "GetOccupantMonthlyUpkeepCost", "FindWaterBuildings", "GetWaterProducers", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0x47782ccc);
    impl av_iface::PlumbingSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_supply_value(p0: i32, p1: i32) -> u8 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8;
        6 fn get_supply_value_map_ptr(p0: &mut Option<Rc<dyn SimGridInterface<u8>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        7 fn get_watered_grid() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        8 fn are_watered_buildings_in_cell(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        9 fn is_building_watered(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        10 fn get_water_production(p0: Option<&Rc<dyn OccupantInterface>>) -> i32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as i32;
        11 fn is_cell_watered(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        12 fn get_num_water_sources() -> i32 [] |v| v.int() as i32;
        13 fn get_num_polluted_water_sources() -> i32 [] |v| v.int() as i32;
        14 fn get_water_production_capacity() -> i32 [] |v| v.int() as i32;
        15 fn get_water_consumed() -> i32 [] |v| v.int() as i32;
        16 fn get_water_imported() -> i32 [] |v| v.int() as i32;
        17 fn get_water_exported() -> i32 [] |v| v.int() as i32;
        18 fn get_num_pipes() -> i32 [] |v| v.int() as i32;
        19 fn get_num_distressed_pipes() -> i32 [] |v| v.int() as i32;
        20 fn get_num_burst_pipes() -> i32 [] |v| v.int() as i32;
        21 fn get_num_watered_buildings() -> i32 [] |v| v.int() as i32;
        22 fn get_num_unwatered_buildings() -> i32 [] |v| v.int() as i32;
        23 fn get_water_demand() -> i32 [] |v| v.int() as i32;
        24 fn get_water_producer_info(p0: Option<&Rc<dyn OccupantInterface>>, p1: Option<&mut u32>, p2: Option<&mut u32>, p3: Option<&mut Percentage>, p4: Option<&mut bool>, p5: Option<&mut u32>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, match p1 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p2 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p3 { Some(x) => Arg::Mut(crate::fakes::addr(&*x), x), None => Arg::Ptr(0) }, match p4 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p5 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        25 fn get_water_producer_condition_percent(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut Percentage) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        26 fn get_occupant_monthly_upkeep_cost(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut i64) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        27 fn find_water_buildings(p0: &mut Option<Rc<dyn OccupantInterface>>, p1: &mut Percentage, p2: &mut Option<Rc<dyn OccupantInterface>>, p3: &mut i32) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2), Arg::Out(&mut *p3)];
        28 fn get_water_producers(p0: &mut Vec<Rc<dyn OccupantInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
    }
}

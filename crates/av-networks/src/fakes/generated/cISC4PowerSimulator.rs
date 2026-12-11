// Generated fake of the `PowerSimulatorInterface` interface (`av_iface::PowerSimulatorInterface`). It records calls to its log and returns configured values.
// Use: `let f = FakePowerSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_powersimulator; struct FakePowerSimulatorInterface: dyn av_iface::PowerSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "PositionToCell", "CellToPosition", "CellToStandardCityCell", "StandardCityCellToCell", "GetAnnualConsumption", "GetAnnualConsumptionByPowerType", "GetMonthlyRequirement", "GetMonthlyProduction", "GetMonthlyImport", "GetMonthlyExport", "GetMonthlyDemand", "GetMonthlyConsumption", "GetMonthlyConsumption_2", "GetMonthlyConsumptionMapPtr", "GetSupplyValue", "GetSupplyValueMapPtr", "GetUnpoweredConsumerCount", "GetPoweredConsumerCount", "GetPowerPlantCount", "GetPowerPlantCount_2", "GetPowerPlants", "GetPowerPoleCount", "GetOverworkedPowerPlantCount", "GetAgedPowerPlantCount", "GetDistressedPowerPlantCount", "FindPowerPlants", "IsOccupantPowered", "GetOccupantPowerConsumed", "GetOccupantPowerProduced", "GetOccupantMaxPowerProduced", "GetPoweredGrid", "GetPoweredGrid_2", "IsPowered", "IsWired", "IsOnStrike", "GetChanceOfStrike", "BeginStrike", "EndStrike", "GetStrikeStartDate", "GetStrikeLength", "GetCurrentPlantEfficiencyPercent", "GetCurrentPlantConditionPercent", "GetStrikeEfficiencyPercent", "GetFundingPercent", "GetMonthlyPowerGenerationCost", "GetPowerPlantFundingPercentage", "SetPowerPlantFundingPercentage", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0xe9e7bff5);
    impl av_iface::PowerSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn position_to_cell(p0: f32, p1: f32, p2: &mut i32, p3: &mut i32) [Arg::F32(p0), Arg::F32(p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        6 fn cell_to_position(p0: i32, p1: i32, p2: &mut f32, p3: &mut f32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        7 fn cell_to_standard_city_cell(p0: i32, p1: i32, p2: &mut i32, p3: &mut i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        8 fn standard_city_cell_to_cell(p0: i32, p1: i32, p2: &mut i32, p3: &mut i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4), Arg::Out(&mut *p2), Arg::Out(&mut *p3)];
        9 fn get_annual_consumption() -> i32 [] |v| v.int() as i32;
        10 fn get_annual_consumption_by_power_type(p0: i32) -> i32 [Arg::Int(p0 as u64, 4)] |v| v.int() as i32;
        11 fn get_monthly_requirement() -> i32 [] |v| v.int() as i32;
        12 fn get_monthly_production() -> i32 [] |v| v.int() as i32;
        13 fn get_monthly_import() -> i32 [] |v| v.int() as i32;
        14 fn get_monthly_export() -> i32 [] |v| v.int() as i32;
        15 fn get_monthly_demand() -> i32 [] |v| v.int() as i32;
        16 fn get_monthly_consumption() -> i32 [] |v| v.int() as i32;
        17 fn get_monthly_consumption_at(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        18 fn get_monthly_consumption_map_ptr(p0: &mut Vec<Vec<i16>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        19 fn get_supply_value(p0: i32, p1: i32) -> i32 [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as i32;
        20 fn get_supply_value_map_ptr(p0: &mut Option<Rc<dyn SimGridInterface<u8>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        21 fn get_unpowered_consumer_count() -> i32 [] |v| v.int() as i32;
        22 fn get_powered_consumer_count() -> i32 [] |v| v.int() as i32;
        23 fn get_power_plant_count() -> i32 [] |v| v.int() as i32;
        24 fn get_power_plant_count_by_type(p0: PowerSimulator_PowerSourceType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        25 fn get_power_plants(p0: &mut Vec<Rc<dyn OccupantInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        26 fn get_power_pole_count() -> i32 [] |v| v.int() as i32;
        27 fn get_overworked_power_plant_count() -> i32 [] |v| v.int() as i32;
        28 fn get_aged_power_plant_count() -> i32 [] |v| v.int() as i32;
        29 fn get_distressed_power_plant_count() -> i32 [] |v| v.int() as i32;
        30 fn find_power_plants(p0: &mut Option<Rc<dyn OccupantInterface>>, p1: &mut Percentage, p2: &mut Option<Rc<dyn OccupantInterface>>, p3: &mut i32) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2), Arg::Out(&mut *p3)];
        31 fn is_occupant_powered(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        32 fn get_occupant_power_consumed(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        33 fn get_occupant_power_produced(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut u32, p2: &mut u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1), Arg::Out(&mut *p2)] |v| v.int() as u8 != 0;
        34 fn get_occupant_max_power_produced(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut u32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        35 fn get_powered_grid() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        36 fn get_powered_grid_mut() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        37 fn is_powered(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        38 fn is_wired(p0: i32, p1: i32) -> bool [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| v.int() as u8 != 0;
        39 fn is_on_strike() -> bool [] |v| v.int() as u8 != 0;
        40 fn get_chance_of_strike() -> f32 [] |v| v.f32();
        41 fn begin_strike() -> bool [] |v| v.int() as u8 != 0;
        42 fn end_strike() -> bool [] |v| v.int() as u8 != 0;
        43 fn get_strike_start_date() -> i32 [] |v| v.int() as i32;
        44 fn get_strike_length() -> i32 [] |v| v.int() as i32;
        45 fn get_current_plant_efficiency_percent(p0: Option<&Rc<dyn OccupantInterface>>) -> f32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f32();
        46 fn get_current_plant_condition_percent(p0: Option<&Rc<dyn OccupantInterface>>) -> f32 [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f32();
        47 fn get_strike_efficiency_percent() -> Percentage [] |v| Percentage(v.int() as f32);
        48 fn get_funding_percent() -> Percentage [] |v| Percentage(v.int() as f32);
        49 fn get_monthly_power_generation_cost(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut i64) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1)] |v| v.int() as u8 != 0;
        50 fn get_power_plant_funding_percentage(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut Percentage) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        51 fn set_power_plant_funding_percentage(p0: Option<&Rc<dyn OccupantInterface>>, p1: &Percentage) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1)] |v| v.int() as u8 != 0;
    }
}

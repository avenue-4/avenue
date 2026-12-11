// Fake of the `ResidentialSimulatorInterface` interface that records its calls and returns canned values.
// Use: `let f = FakeResidentialSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_residentialsimulator; struct FakeResidentialSimulatorInterface: dyn av_iface::ResidentialSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "GetProximityMap", "SchoolIsOnStrike", "HealthIsOnStrike", "EndSchoolStrike", "EndHealthStrike", "ChanceOfSchoolStrike", "ChanceOfHealthStrike", "GetSchoolSystemRating", "GetHealthSystemRating", "GetSchoolSystemTotals", "GetHospitalSystemTotals", "GetPopulation", "GetTotalCityEducationUpkeepCost", "GetTotalCityHealthUpkeepCost", "SetOccupantFundingPercentages", "GetOccupantFundingPercentages", "GetAverageEQGrid", "GetAverageHQGrid", "GetEQGrids", "GetHQGrids", "GetPopulationGrids", "GetSchoolQueryData", "GetHospitalQueryData", "EstimateCurrentOccupantCapacity", "GetCellLifeExpectancy", "GetCellWorkforcePercent", "GetGlobalWorkforcePercent", "GetGlobalEQ", "GetGlobalHQ", "GetGlobalLE", "GetCellEQ", "GetCellHQ", "GetCellEQByWealth", "GetCellHQByWealth", "GetSchoolAverageGradeMap", "GetHospitalAverageGradeMap", "GetAverageAgeMap", "GetAverageNewAgeByWealth", "GetEQMinAndMaxCellCoords", "GetHQMinAndMaxCellCoords", "GetOccupantCoverage", "GetSchoolBuildingCount", "GetSchoolBuildings", "GetHospitalBuildingCount", "GetHospitalBuildings", "GetMaxEQ", "GetMaxHQ", "GetGlobalAutoBudgetForSchools", "SetGlobalAutoBudgetForSchools", "GetGlobalAutoBudgetForHospitals", "SetGlobalAutoBudgetForHospitals", "GetAutoBudget", "SetAutoBudget", "EstimateIdealFunding", "ToggleTractTracking", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage", "GetHealthAffectingBuildings", "TrackTracts", "OutputTractInfo"];
    iid Some(0x077ac1ee);
    impl av_iface::ResidentialSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn get_proximity_map(p0: BuildingOccupant_WealthType) -> Option<Rc<dyn SimGridInterface<u8>>> [Arg::Int(u64::from(p0.0), 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        6 fn school_is_on_strike() -> bool [] |v| v.int() as u8 != 0;
        7 fn health_is_on_strike() -> bool [] |v| v.int() as u8 != 0;
        8 fn end_school_strike() -> bool [] |v| v.int() as u8 != 0;
        9 fn end_health_strike() -> bool [] |v| v.int() as u8 != 0;
        10 fn chance_of_school_strike() -> f32 [] |v| v.f32();
        11 fn chance_of_health_strike() -> f32 [] |v| v.f32();
        12 fn get_school_system_rating() -> f32 [] |v| v.f32();
        13 fn get_health_system_rating() -> f32 [] |v| v.f32();
        14 fn get_school_system_totals(p0: &mut ResidentialSimulatorQueryData, p1: &[u32]) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Ptr(p1.as_ptr() as usize)] |v| v.int() as i32;
        15 fn get_hospital_system_totals(p0: &mut ResidentialSimulatorQueryData, p1: &[u32]) -> i32 [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Ptr(p1.as_ptr() as usize)] |v| v.int() as i32;
        16 fn get_population() -> i32 [] |v| v.int() as i32;
        17 fn get_total_city_education_upkeep_cost() -> i32 [] |v| v.int() as i32;
        18 fn get_total_city_health_upkeep_cost() -> i32 [] |v| v.int() as i32;
        19 fn set_occupant_funding_percentages(p0: Option<&Rc<dyn OccupantInterface>>, p1: &Percentage, p2: &Percentage, p3: bool) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::Ref(crate::fakes::addr(p2), p2), Arg::Bool(p3)];
        20 fn get_occupant_funding_percentages(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut Percentage, p2: &mut Percentage, p3: bool) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2), Arg::Bool(p3)];
        21 fn get_average_eq_grid(p0: &mut Option<Rc<dyn SimGridInterface<f32>>>, p1: Option<&mut f32>, p2: Option<&mut f32>) [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p2 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }];
        22 fn get_average_hq_grid(p0: &mut Option<Rc<dyn SimGridInterface<f32>>>, p1: Option<&mut f32>, p2: Option<&mut f32>) [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }, match p2 { Some(x) => Arg::Out(&mut *x), None => Arg::Ptr(0) }];
        23 fn get_eq_grids(p0: &mut Option<Rc<dyn SimGridInterface<f32>>>, p1: &mut Option<Rc<dyn SimGridInterface<f32>>>, p2: &mut Option<Rc<dyn SimGridInterface<f32>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2)];
        24 fn get_hq_grids(p0: &mut Option<Rc<dyn SimGridInterface<f32>>>, p1: &mut Option<Rc<dyn SimGridInterface<f32>>>, p2: &mut Option<Rc<dyn SimGridInterface<f32>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2)];
        25 fn get_population_grids(p0: &mut Option<Rc<dyn SimGridInterface<u16>>>, p1: &mut Option<Rc<dyn SimGridInterface<u16>>>, p2: &mut Option<Rc<dyn SimGridInterface<u16>>>) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Mut(crate::fakes::addr(&*p1), p1), Arg::Mut(crate::fakes::addr(&*p2), p2)];
        26 fn get_school_query_data(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut ResidentialSimulatorQueryData) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        27 fn get_hospital_query_data(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut ResidentialSimulatorQueryData) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        28 fn estimate_current_occupant_capacity(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut u32, p2: &mut u32) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Out(&mut *p1), Arg::Out(&mut *p2)];
        29 fn get_cell_life_expectancy(p0: u32, p1: u32) -> i32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| v.int() as i32;
        30 fn get_cell_workforce_percent(p0: u32, p1: u32) -> f32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| v.f32();
        31 fn get_global_workforce_percent() -> f32 [] |v| v.f32();
        32 fn get_global_eq() -> f32 [] |v| v.f32();
        33 fn get_global_hq() -> f32 [] |v| v.f32();
        34 fn get_global_le() -> i32 [] |v| v.int() as i32;
        35 fn get_cell_eq(p0: u32, p1: u32) -> f32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| v.f32();
        36 fn get_cell_hq(p0: u32, p1: u32) -> f32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4)] |v| v.f32();
        37 fn get_cell_eq_by_wealth(p0: u32, p1: u32, p2: BuildingOccupant_WealthType) -> f32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2.0), 4)] |v| v.f32();
        38 fn get_cell_hq_by_wealth(p0: u32, p1: u32, p2: BuildingOccupant_WealthType) -> f32 [Arg::Int(u64::from(p0), 4), Arg::Int(u64::from(p1), 4), Arg::Int(u64::from(p2.0), 4)] |v| v.f32();
        39 fn get_school_average_grade_map() -> Option<Rc<dyn SimGridInterface<f32>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<f32>>>::new(v)).value();
        40 fn get_hospital_average_grade_map() -> Option<Rc<dyn SimGridInterface<f32>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<f32>>>::new(v)).value();
        41 fn get_average_age_map() -> Option<Rc<dyn SimGridInterface<u8>>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn SimGridInterface<u8>>>::new(v)).value();
        42 fn get_average_new_age_by_wealth(p0: BuildingOccupant_WealthType) -> i32 [Arg::Int(u64::from(p0.0), 4)] |v| v.int() as i32;
        43 fn get_eq_min_and_max_cell_coords(p0: &mut u32, p1: &mut u32, p2: &mut u32, p3: &mut u32, p4: &mut f32, p5: &mut f32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3), Arg::Out(&mut *p4), Arg::Out(&mut *p5)] |v| v.int() as u8 != 0;
        44 fn get_hq_min_and_max_cell_coords(p0: &mut u32, p1: &mut u32, p2: &mut u32, p3: &mut u32, p4: &mut f32, p5: &mut f32) -> bool [Arg::Out(&mut *p0), Arg::Out(&mut *p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3), Arg::Out(&mut *p4), Arg::Out(&mut *p5)] |v| v.int() as u8 != 0;
        45 fn get_occupant_coverage(p0: Option<&Rc<dyn OccupantInterface>>, p1: &Percentage, p2: &mut f32, p3: &mut f32) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Ref(crate::fakes::addr(p1), p1), Arg::Out(&mut *p2), Arg::Out(&mut *p3)] |v| v.int() as u8 != 0;
        46 fn get_school_building_count() -> i32 [] |v| v.int() as i32;
        47 fn get_school_buildings(p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: Option<&[u32]>) [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Ptr(x.as_ptr() as usize), None => Arg::Ptr(0) }];
        48 fn get_hospital_building_count() -> i32 [] |v| v.int() as i32;
        49 fn get_hospital_buildings(p0: &mut Vec<Rc<dyn OccupantInterface>>, p1: Option<&[u32]>) [Arg::Mut(crate::fakes::addr(&*p0), p0), match p1 { Some(x) => Arg::Ptr(x.as_ptr() as usize), None => Arg::Ptr(0) }];
        50 fn get_max_eq() -> i32 [] |v| v.int() as i32;
        51 fn get_max_hq() -> i32 [] |v| v.int() as i32;
        52 fn get_global_auto_budget_for_schools() -> bool [] |v| v.int() as u8 != 0;
        53 fn set_global_auto_budget_for_schools(p0: bool) [Arg::Bool(p0)];
        54 fn get_global_auto_budget_for_hospitals() -> bool [] |v| v.int() as u8 != 0;
        55 fn set_global_auto_budget_for_hospitals(p0: bool) [Arg::Bool(p0)];
        56 fn get_auto_budget(p0: Option<&Rc<dyn OccupantInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        57 fn set_auto_budget(p0: Option<&Rc<dyn OccupantInterface>>, p1: bool) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Bool(p1)] |v| v.int() as u8 != 0;
        58 fn estimate_ideal_funding(p0: Option<&Rc<dyn OccupantInterface>>, p1: &mut Percentage) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)] |v| v.int() as u8 != 0;
        59 fn toggle_tract_tracking(p0: i32, p1: i32) [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)];
    }
}

// Test double for the neighbors simulator interface that records calls and returns canned values.
// Use: `let f = FakeNeighborsSimulatorInterface::new("label");`
crate::fakes::recording_fake! {
    mod fake_neighborssimulator; struct FakeNeighborsSimulatorInterface: dyn av_iface::NeighborsSimulatorInterface;
    uses { use av_iface::*; use std::any::Any; use std::ffi::c_void; use std::rc::Rc; use crate::fakes::Arg; }
    slots ["InterfaceLookup", "AddRef", "Release", "Init", "Shutdown", "RequestCreateConnection", "CreateConnection", "DeleteConnection", "DeleteOccupantConnection", "DeleteAllConnectionsOfType", "HasConnection", "FindConnection", "FindCityOnOtherSideOfConnection", "FindConnectionOnOtherSide", "FindConnectionOnOtherSide_2", "FindUnvisitedConnection", "GetAllConnections", "GetConnectionsOfType", "GetConnectionsOfTypeToCity", "GetConnectionsToCity", "GetAdjacentCities", "GetConnectedCities", "GetAllConnectedCities", "FindConnectionSuitableForDeal", "ProposeDeal", "ProposeDeals", "AddDeal", "SetUIDisableFlag", "FindDealsAll", "FindDeals", "FindDeals_2", "MarkDealsDirty", "GetTotalMonthlyNeighborDealIncome", "GetTotalMonthlyNeighborDealExpense", "UpdateCommodityStats", "GetDealCost", "GetDealMaxAmount", "GetTuningExemplar", "Dtor", "DeletingDtor", "Write", "Read", "GetGZCLSID", "DoMessage"];
    iid Some(0x0773fef0);
    impl av_iface::NeighborsSimulatorInterface {
        3 fn init() -> bool [] |v| v.int() as u8 != 0;
        4 fn shutdown() -> bool [] |v| v.int() as u8 != 0;
        5 fn request_create_connection(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32, p3: bool) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Bool(p3)] |v| v.int() as u8 != 0;
        6 fn create_connection(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32, p3: bool) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4), Arg::Bool(p3)] |v| v.int() as u8 != 0;
        7 fn delete_connection(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32) [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4)];
        8 fn delete_occupant_connection(p0: Option<&Rc<dyn OccupantInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        9 fn delete_all_connections_of_type(p0: NeighborsSimulator_ConnectionType) [Arg::Int(u64::from(p0.0), 4)];
        10 fn has_connection(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32) -> bool [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4)] |v| v.int() as u8 != 0;
        11 fn find_connection(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32) -> Option<Rc<dyn NeighborConnectionInterface>> [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NeighborConnectionInterface>>::new(v)).value();
        12 fn find_city_on_other_side_of_connection(p0: i32, p1: i32) -> Option<Rc<dyn RegionalCityInterface>> [Arg::Int(p0 as u64, 4), Arg::Int(p1 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn RegionalCityInterface>>::new(v)).value();
        13 fn find_connection_on_other_side(p0: NeighborsSimulator_ConnectionType, p1: i32, p2: i32) -> Option<Rc<dyn NeighborConnectionInterface>> [Arg::Int(u64::from(p0.0), 4), Arg::Int(p1 as u64, 4), Arg::Int(p2 as u64, 4)] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NeighborConnectionInterface>>::new(v)).value();
        14 fn find_connection_on_other_side_by_connection(p0: Option<&Rc<dyn NeighborConnectionInterface>>) -> Option<Rc<dyn NeighborConnectionInterface>> [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NeighborConnectionInterface>>::new(v)).value();
        15 fn find_unvisited_connection(p0: NeighborsSimulator_ConnectionType, p1: Option<&Rc<dyn RegionalCityInterface>>) -> Option<Rc<dyn NeighborConnectionInterface>> [Arg::Int(u64::from(p0.0), 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NeighborConnectionInterface>>::new(v)).value();
        16 fn get_all_connections(p0: &mut Vec<Rc<dyn NeighborConnectionInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        17 fn get_connections_of_type(p0: NeighborsSimulator_ConnectionType, p1: &mut Vec<Rc<dyn NeighborConnectionInterface>>) [Arg::Int(u64::from(p0.0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)];
        18 fn get_connections_of_type_to_city(p0: NeighborsSimulator_ConnectionType, p1: Option<&Rc<dyn RegionalCityInterface>>, p2: &mut Vec<Rc<dyn NeighborConnectionInterface>>) [Arg::Int(u64::from(p0.0), 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p2), p2)];
        19 fn get_connections_to_city(p0: Option<&Rc<dyn RegionalCityInterface>>, p1: &mut Vec<Rc<dyn NeighborConnectionInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p1), p1)];
        20 fn get_adjacent_cities(p0: &mut Vec<Rc<dyn RegionalCityInterface>>, p1: bool) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Bool(p1)];
        21 fn get_connected_cities(p0: &mut Vec<Rc<dyn RegionalCityInterface>>, p1: bool) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Bool(p1)];
        22 fn get_all_connected_cities(p0: &mut Vec<Rc<dyn RegionalCityInterface>>, p1: bool) [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Bool(p1)];
        23 fn find_connection_suitable_for_deal(p0: NeighborsSimulator_DealType, p1: Option<&Rc<dyn RegionalCityInterface>>) -> Option<Rc<dyn NeighborConnectionInterface>> [Arg::Int(u64::from(p0.0), 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn NeighborConnectionInterface>>::new(v)).value();
        24 fn propose_deal(p0: NeighborsSimulator_DealType, p1: Option<&Rc<dyn RegionalCityInterface>>, p2: &mut Option<Rc<dyn NeighborDealInterface>>) -> bool [Arg::Int(u64::from(p0.0), 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p2), p2)] |v| v.int() as u8 != 0;
        25 fn propose_deals(p0: &mut Vec<Rc<dyn NeighborDealInterface>>, p1: bool) -> bool [Arg::Mut(crate::fakes::addr(&*p0), p0), Arg::Bool(p1)] |v| v.int() as u8 != 0;
        26 fn add_deal(p0: Option<&Rc<dyn NeighborDealInterface>>) -> bool [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.int() as u8 != 0;
        27 fn set_ui_disable_flag(p0: bool) [Arg::Bool(p0)];
        28 fn find_deals_all(p0: &mut Vec<Rc<dyn NeighborDealInterface>>) [Arg::Mut(crate::fakes::addr(&*p0), p0)];
        29 fn find_deals_of_type(p0: NeighborsSimulator_DealType, p1: &mut Vec<Rc<dyn NeighborDealInterface>>) [Arg::Int(u64::from(p0.0), 4), Arg::Mut(crate::fakes::addr(&*p1), p1)];
        30 fn find_deals_of_type_to_city(p0: NeighborsSimulator_DealType, p1: Option<&Rc<dyn RegionalCityInterface>>, p2: &mut Vec<Rc<dyn NeighborDealInterface>>) [Arg::Int(u64::from(p0.0), 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }, Arg::Mut(crate::fakes::addr(&*p2), p2)];
        31 fn mark_deals_dirty() [];
        32 fn get_total_monthly_neighbor_deal_income() -> i64 [] |v| v.int() as i64;
        33 fn get_total_monthly_neighbor_deal_expense() -> i64 [] |v| v.int() as i64;
        34 fn update_commodity_stats(p0: Option<&Rc<dyn CityInterface>>) [match p0 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }];
        35 fn get_deal_cost(p0: i32, p1: f64, p2: Option<&Rc<dyn RegionalCityInterface>>) -> f64 [Arg::Int(p0 as u64, 4), Arg::F64(p1), match p2 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f64();
        36 fn get_deal_max_amount(p0: i32, p1: Option<&Rc<dyn RegionalCityInterface>>) -> f64 [Arg::Int(p0 as u64, 4), match p1 { Some(x) => Arg::Ref(crate::fakes::addr(&**x), x), None => Arg::Ptr(0) }] |v| v.f64();
        37 fn get_tuning_exemplar() -> Option<Rc<dyn ResExemplarInterface>> [] |v| (&&crate::fakes::ret::RetOpt::<Rc<dyn ResExemplarInterface>>::new(v)).value();
    }
}

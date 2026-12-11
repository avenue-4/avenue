//! Tests the transit switch query data and ferry terminal activation, using fake lots, occupants, managers and budget.
use super::*;
use ::av_networks::fakes::Val;
use av_iface::prelude::ctx;

use ::av_networks::fakes::{
    FakeBudgetSimulatorInterface, FakeBuildingOccupantInterface, FakeCityInterface, FakeDepartmentBudgetInterface,
    FakeLotInterface, FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborsSimulatorInterface,
    FakeOccupantInterface, FakeOccupantManagerInterface, FakePropOccupantInterface, FakeSimGrid_u16, FakeSimGrid_u32,
    FakeSurfaceWaterInterface, FakeTerrainInterface,
};

fn lot_with_rect(label: &str, r: GridRect<i32>) -> Rc<FakeLotInterface> {
    let lot = FakeLotInterface::new(label);
    lot.on("GetBoundingRect", move |c| *c.any_mut::<GridRect<i32>>(0).unwrap() = r);
    lot
}

fn grid_key(key: u32) -> Rc<FakeSimGrid_u32> {
    let g = FakeSimGrid_u32::new("grid");
    g.ret("GetCellValue", u64::from(key));
    g
}

/// Looks up the budget item for a purpose. Finds (dept 0x1234, cost) only when `found`, and
/// checks that the item was zeroed and the purpose is 0xca550301.
fn budget(
    found: bool,
    cost: i64,
    funding: u64,
) -> (Rc<FakeBudgetSimulatorInterface>, Rc<FakeDepartmentBudgetInterface>) {
    let bs = FakeBudgetSimulatorInterface::new("bs");
    let dept = FakeDepartmentBudgetInterface::new("dept");
    dept.ret("GetFundingPercentage", funding);
    bs.on("GetBudgetItemForPurpose", move |c| {
        assert_eq!(c.int(1), 0xca55_0301);
        let it = c.any_mut::<BudgetSimulator_BudgetItem>(2).unwrap();
        assert_eq!(it.local_funding, 0.0);
        if found {
            it.department_id = 0x1234;
            it.cost = cost;
            c.ret = Val::Int(1);
        }
    });
    bs.on("GetDepartmentBudget", |c| assert_eq!(c.int(0), 0x1234));
    bs.ret("GetDepartmentBudget", Val::obj(dept.clone() as Rc<dyn DepartmentBudgetInterface>));
    (bs, dept)
}

fn holder_occ(label: &str) -> Rc<FakeOccupantInterface> {
    let o = FakeOccupantInterface::new(label);
    let h: Rc<dyn PropertyHolderInterface> = ::av_lib::property::PropertyHolder::new().into_rc();
    o.ret("AsPropertyHolder", Val::obj(h));
    o
}

fn garbage() -> TrafficSimulator_TransitSwitchQueryData {
    TrafficSimulator_TransitSwitchQueryData { int_0: 99, int_4: 99, percentage: Percentage(9.0), int_c: 99, cost: 99 }
}

fn switch_sim(f96c: u8) -> (Rc<TrafficSimulator>, Rc<FakeOccupantInterface>) {
    let s = TrafficSimulator::new();
    *s.transit_switch_key_grid.borrow_mut() = Some(grid_key(7) as Rc<dyn SimGridInterface<u32>>);
    s.put_strike_state(f96c);
    let occ = holder_occ("tsocc");
    let ts = TransitSwitch {
        occupant: Some(occ.clone() as Rc<dyn OccupantInterface>),
        capacity: 12.75,
        last_load_bits: 7.9f32.to_bits(),
        congestion: Percentage(0.4),
        ..Default::default()
    };
    s.transit_switches.borrow_mut().insert(7, ts);
    (s, occ)
}

#[test]
fn query_transit_switch_with_budget() {
    let (s, occ) = switch_sim(2);
    let (bs, dept) = budget(true, 150, 2);
    ctx().set_budget_sim(Some(bs.clone() as Rc<dyn BudgetSimulatorInterface>));
    let mut out = garbage();
    assert!(TrafficSimulatorInterface::get_transit_switch_query_data(&*s, 3, 4, &mut out));
    assert_eq!((out.int_0, out.int_4, out.int_c, out.percentage.0, out.cost), (12, 12, 7, 0.4, 300));
    assert_eq!(occ.count("AsPropertyHolder"), 1);
    assert_eq!(dept.count("GetFundingPercentage"), 1);
    ctx().set_budget_sim(None);
}

#[test]
fn query_transit_switch_mode_one_no_budget_item() {
    let (s, _occ) = switch_sim(1);
    let (bs, dept) = budget(false, 0, 0);
    ctx().set_budget_sim(Some(bs.clone() as Rc<dyn BudgetSimulatorInterface>));
    let mut out = garbage();
    assert!(s.transit_switch_query_data(3, 4, &mut out));
    // f4 is written before the test; f0, f8 and fc are zero in mode 1.
    assert_eq!((out.int_0, out.int_4, out.int_c, out.percentage.0, out.cost), (0, 12, 0, 0.0, 0));
    assert_eq!(bs.count("GetDepartmentBudget"), 0);
    assert_eq!(dept.count("GetFundingPercentage"), 0);
    ctx().set_budget_sim(None);
}

#[test]
fn query_without_switch_and_without_lot_is_false() {
    let s = TrafficSimulator::new();
    *s.transit_switch_key_grid.borrow_mut() = Some(grid_key(0) as Rc<dyn SimGridInterface<u32>>);
    let lm = FakeLotManager::new("lm");
    lm.on("GetLot", |c| assert_eq!((c.int(0), c.int(1), c.int(2)), (5, 6, 0)));
    ctx().set_lot_manager(Some(lm.clone() as Rc<dyn LotManager>));
    let mut out = garbage();
    assert!(!s.transit_switch_query_data(5, 6, &mut out));
    assert_eq!(out.int_0, 99);
    assert_eq!(lm.count("GetLot"), 1);
    assert!(s.transit_switches.borrow().is_empty());
    ctx().set_lot_manager(None);
}

fn lot_sim(f96c: u8, lot: &Rc<FakeLotInterface>) -> (Rc<TrafficSimulator>, Rc<FakeLotManager>) {
    let s = TrafficSimulator::new();
    *s.transit_switch_key_grid.borrow_mut() = Some(grid_key(0) as Rc<dyn SimGridInterface<u32>>);
    s.put_strike_state(f96c);
    let lm = FakeLotManager::new("lm");
    lm.ret("GetLot", Val::obj(lot.clone() as Rc<dyn LotInterface>));
    ctx().set_lot_manager(Some(lm.clone() as Rc<dyn LotManager>));
    // An outside terminal first, then the one in the rect, then a second one in the rect.
    let mut l = s.ferry_terminals.borrow_mut();
    l.push(FerryTerminal { lot_x: 30, lot_z: 30, use_count_prev: 1, ..Default::default() });
    l.push(FerryTerminal { lot_x: 11, lot_z: 12, use_count_prev: 0x1_23, ..Default::default() });
    l.push(FerryTerminal { lot_x: 10, lot_z: 10, use_count_prev: 5, ..Default::default() });
    drop(l);
    (s, lm)
}

#[test]
fn query_ferry_terminal_without_building() {
    let lot = lot_with_rect("lot", GridRect { x1: 10, y1: 10, x2: 12, y2: 12 });
    let (s, _lm) = lot_sim(2, &lot);
    let bs = FakeBudgetSimulatorInterface::new("bs");
    ctx().set_budget_sim(Some(bs.clone() as Rc<dyn BudgetSimulatorInterface>));
    let mut out = garbage();
    assert!(s.transit_switch_query_data(11, 11, &mut out));
    assert_eq!((out.int_0, out.int_4, out.int_c, out.percentage.0, out.cost), (0x123, 0x123, 0x123, 1.0, 0));
    assert_eq!(lot.count("GetBuilding"), 1);
    assert_eq!(bs.count("GetBudgetItemForPurpose"), 0);
    ctx().set_budget_sim(None);
    ctx().set_lot_manager(None);
}

#[test]
fn query_ferry_terminal_with_building_budget_mode_one() {
    let lot = lot_with_rect("lot", GridRect { x1: 10, y1: 10, x2: 12, y2: 12 });
    let b = FakeBuildingOccupantInterface::new("b");
    let occ = holder_occ("bocc");
    b.ret("AsOccupant", Val::obj(occ.clone() as Rc<dyn OccupantInterface>));
    lot.ret("GetBuilding", Val::obj(b.clone() as Rc<dyn BuildingOccupantInterface>));
    let (s, _lm) = lot_sim(1, &lot);
    let (bs, _dept) = budget(true, 41, 3);
    ctx().set_budget_sim(Some(bs.clone() as Rc<dyn BudgetSimulatorInterface>));
    let mut out = garbage();
    assert!(s.transit_switch_query_data(11, 11, &mut out));
    assert_eq!((out.int_0, out.int_4, out.int_c, out.percentage.0, out.cost), (0, 0, 0, 0.0, 123));
    assert_eq!(occ.count("AsPropertyHolder"), 1);
    ctx().set_budget_sim(None);
    ctx().set_lot_manager(None);
}

#[test]
fn query_ferry_terminal_outside_the_lot_is_false() {
    let lot = lot_with_rect("lot", GridRect { x1: 40, y1: 40, x2: 41, y2: 41 });
    let (s, _lm) = lot_sim(2, &lot);
    let mut out = garbage();
    assert!(!s.transit_switch_query_data(40, 40, &mut out));
    assert_eq!(out.int_4, 99);
    assert_eq!(lot.count("GetBuilding"), 0);
    ctx().set_lot_manager(None);
}

/// A ferry prop at cell (cx, cz): QI 0xe9793a65 gives the prop interface; `GetPosition` gives
/// (cx, 0, cz) and the city fake's `PositionToCell` truncates.
fn prop(label: &str, ty: u32, cx: f32, cz: f32) -> (Rc<FakeOccupantInterface>, Rc<FakePropOccupantInterface>) {
    let o = FakeOccupantInterface::new(label);
    let p = FakePropOccupantInterface::new(&format!("{label}p"));
    p.ret("GetPropType", u64::from(ty));
    // The occupant's prop side, as its typed accessor finds it.
    o.iid(<dyn PropOccupantInterface as framework::object::InterfaceId>::IID, Some(p.clone() as framework::DynObj));
    o.on("GetPosition", move |c| {
        let ptr = c.int(0) as *mut f32;
        // SAFETY: the argument is the caller's writable [f32; 3].
        unsafe { *ptr = cx };
        // SAFETY: as above, offset 1 of the three floats.
        let p1 = unsafe { ptr.add(1) };
        // SAFETY: `p1` is the second float of the caller's array.
        unsafe { *p1 = 0.0 };
        // SAFETY: as above, offset 2 of the three floats.
        let p2 = unsafe { ptr.add(2) };
        // SAFETY: `p2` is the third float of the caller's array.
        unsafe { *p2 = cz };
    });
    (o, p)
}

struct Ferry {
    s: Rc<TrafficSimulator>,
    lot: Rc<FakeLotInterface>,
    om: Rc<FakeOccupantManagerInterface>,
    terrain: Rc<FakeTerrainInterface>,
    ns: Rc<FakeNeighborsSimulatorInterface>,
    water: Rc<FakeSurfaceWaterInterface>,
    city: Rc<FakeCityInterface>,
}

/// The lot (rect 10..12, location (10, 10)) whose building has `FerryType` `ty` (None: no
/// property), the managers and a water path finder whose `FindPath` fails (body of water 0).
fn ferry(ty: Option<u8>, occs: Vec<Rc<dyn OccupantInterface>>) -> Ferry {
    let s = TrafficSimulator::new();
    s.put_max_cell_x(64);
    s.put_max_cell_z(64);
    *s.water_path_finder.borrow_mut() = Some(crate::water_pathfinder::WaterPathFinder::new());
    let city = FakeCityInterface::new("city");
    city.on("PositionToCell", |c| {
        let (x, z) = (f32::from_bits(c.int(0).trunc::<u32>()), f32::from_bits(c.int(1).trunc::<u32>()));
        c.out(2, u64::from((x.trunc_sat::<i32>()).cast_unsigned()));
        c.out(3, u64::from((z.trunc_sat::<i32>()).cast_unsigned()));
    });
    *s.city.borrow_mut() = Some(city.clone() as Rc<dyn CityInterface>);
    let lot = lot_with_rect("lot", GridRect { x1: 10, y1: 10, x2: 12, y2: 12 });
    lot.on("GetLocation", |c| {
        c.out(0, 10);
        c.out(1, 10);
    });
    let b = FakeBuildingOccupantInterface::new("b");
    let bo = FakeOccupantInterface::new("bo");
    let h = ::av_lib::property::PropertyHolder::new().into_rc();
    if let Some(t) = ty {
        ::av_lib::property::PropertyHelp::set_property_value_uint8(&*h, PROP_FERRY_TERMINAL, t);
    }
    bo.ret("AsPropertyHolder", Val::obj(h as Rc<dyn PropertyHolderInterface>));
    b.ret("AsOccupant", Val::obj(bo as Rc<dyn OccupantInterface>));
    lot.ret("GetBuilding", Val::obj(b as Rc<dyn BuildingOccupantInterface>));
    let om = FakeOccupantManagerInterface::new("om");
    om.on("GetOccupantsByStandardCityCells", move |c| {
        assert_eq!((c.int(3), c.int(4)), (0xa823_821e, 0xffff_ffff));
        c.any_mut::<Vec<Rc<dyn OccupantInterface>>>(0).unwrap().extend(occs.iter().cloned());
        c.ret = Val::Int(1);
    });
    ctx().set_occupant_manager(Some(om.clone() as Rc<dyn OccupantManagerInterface>));
    let terrain = FakeTerrainInterface::new("terrain");
    terrain.loud("CellHasWater");
    ctx().set_terrain(Some(terrain.clone() as Rc<dyn TerrainInterface>));
    let ns = FakeNeighborsSimulatorInterface::new("ns");
    ctx().set_neighbors_sim(Some(ns.clone() as Rc<dyn NeighborsSimulatorInterface>));
    let water = FakeSurfaceWaterInterface::new("water");
    water.ret("GetBodyOfWaterMap", Val::obj(FakeSimGrid_u16::new("bow") as Rc<dyn SimGridInterface<u16>>));
    ctx().set_surface_water(Some(water.clone() as Rc<dyn SurfaceWaterInterface>));
    Ferry { s, lot, om, terrain, ns, water, city }
}

fn clear_sl() {
    ctx().set_occupant_manager(None);
    ctx().set_terrain(None);
    ctx().set_neighbors_sim(None);
    ctx().set_surface_water(None);
}

#[test]
fn ferry_without_building_or_type_does_nothing() {
    let f = ferry(None, Vec::new());
    f.lot.ret("GetBuilding", Val::Int(0));
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.lot.count("GetBoundingRect"), 0);
    let f = ferry(None, Vec::new());
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.lot.count("GetBoundingRect"), 1);
    assert_eq!(f.lot.count("GetLocation"), 0);
    assert!(f.s.ferry_terminals.borrow().is_empty());
    clear_sl();
}

#[test]
fn ferry_type_out_of_range_or_full_does_nothing() {
    let f = ferry(Some(3), Vec::new());
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.lot.count("GetLocation"), 0);
    let f = ferry(Some(0), Vec::new());
    f.s.put_ferry_terminal_count_type0(16);
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.lot.count("GetLocation"), 0);
    assert_eq!(f.om.count("GetOccupantsByStandardCityCells"), 0);
    // 15 is still allowed: the scan runs (and stops for lack of props).
    let f = ferry(Some(0), Vec::new());
    f.s.put_ferry_terminal_count_type0(15);
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.om.count("GetOccupantsByStandardCityCells"), 1);
    assert!(f.s.ferry_terminals.borrow().is_empty());
    assert_eq!(f.s.ferry_terminal_count_type0(), 15);
    clear_sl();
}

#[test]
fn ferry_without_water_cell_does_nothing() {
    let (a, _) = prop("a", FERRY_PROP_END_A, 10.5, 10.5);
    let (b, _) = prop("b", FERRY_PROP_END_B, 11.5, 11.5);
    // Water prop at (11, 11): all four neighbours are inside the lot, CellHasWater never runs.
    let (w, _) = prop("w", FERRY_PROP_WATER, 11.5, 11.5);
    let f = ferry(Some(2), vec![a as Rc<dyn OccupantInterface>, b, w]);
    let _ = ::av_networks::fakes::log_take();
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.terrain.count("CellHasWater"), 0);
    assert!(f.s.ferry_terminals.borrow().is_empty());
    assert_eq!(f.s.ferry_terminal_count_type2(), 0);
    assert_eq!(f.ns.count("GetConnectionsOfType"), 0);
    clear_sl();
}

#[test]
fn ferry_activated_links_terminals_and_neighbors() {
    let (a1, _) = prop("a1", FERRY_PROP_END_A, 1.0, 2.0);
    let (a2, _) = prop("a2", FERRY_PROP_END_A, 10.5, 11.5);
    let (b, _) = prop("b", FERRY_PROP_END_B, 12.5, 10.5);
    let (w, _) = prop("w", FERRY_PROP_WATER, 12.5, 12.5);
    let (other, op) = prop("other", 0x1234_0000, 0.0, 0.0);
    let plain = FakeOccupantInterface::new("plain");
    let occs: Vec<Rc<dyn OccupantInterface>> =
        vec![a1 as Rc<dyn OccupantInterface>, plain.clone(), other.clone(), a2, b, w];
    let f = ferry(Some(1), occs);
    // (13, 12) is dry, (12, 13) is water.
    f.terrain.on("CellHasWater", |c| c.ret = Val::Int(u64::from(c.int(0) == 12 && c.int(1) == 13)));
    let key_new: u32 = 10 << 8 | 0xb;
    let link = FerryTerminalLink { other_key: key_new, length: 3.0, ..Default::default() };
    f.s.ferry_terminals.borrow_mut().push(FerryTerminal {
        end_cells: [1, 1, 2, 2],
        ferry_type: 1,
        terminal_links: vec![link.clone()],
        ..Default::default()
    });
    f.s.ferry_terminals.borrow_mut().push(FerryTerminal {
        end_cells: [3, 3, 4, 4],
        ferry_type: 0,
        terminal_links: vec![link.clone()],
        ..Default::default()
    });
    f.s.put_ferry_terminal_count_type1(4);
    let c1 = FakeNeighborConnectionInterface::new("c1");
    c1.on("GetConnectionCell", |c| {
        c.out(0, u64::from((-1i32).cast_unsigned()));
        c.out(1, 20);
    });
    let c2 = FakeNeighborConnectionInterface::new("c2");
    c2.on("GetConnectionCell", |c| {
        c.out(0, 5);
        c.out(1, 5);
    });
    let conns: Vec<Rc<dyn NeighborConnectionInterface>> = vec![c1.clone(), c2.clone()];
    f.ns.on("GetConnectionsOfType", move |c| {
        assert_eq!(c.int(0), 9);
        c.any_mut::<Vec<Rc<dyn NeighborConnectionInterface>>>(1).unwrap().extend(conns.iter().cloned());
    });
    let _ = ::av_networks::fakes::log_take();
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    let log = ::av_networks::fakes::log_take();
    assert!(log.contains("terrain.CellHasWater(0xd,0xc)\nterrain.CellHasWater(0xc,0xd)\n"), "{log}");
    assert_eq!(f.terrain.count("CellHasWater"), 2);
    assert_eq!(op.count("GetPropType"), 1);
    assert_eq!(other.count("GetPosition"), 0);
    assert_eq!(plain.count("GetPosition"), 0);
    assert_eq!(f.city.count("PositionToCell"), 4);
    let l = f.s.ferry_terminals.borrow();
    assert_eq!(l.len(), 3);
    let t = &l[2];
    // The last END_A prop wins.
    assert_eq!(t.end_cells, [10, 11, 12, 10]);
    assert_eq!((t.water_x, t.water_z, t.ferry_type, t.transit_networks), (12, 13, 1, 3));
    assert_eq!((t.use_count_prev, t.use_count_cur, t.lot_x, t.lot_z, t.needs_routing), (0, 0, 10, 10, 0));
    assert!(t.terminal_links.is_empty() && t.neighbor_links.is_empty());
    // RouteAndLinkTerminals(new, same type) without a path drops the other's link to the new
    // one; the terminal of another type is not touched.
    assert!(l[0].terminal_links.is_empty());
    assert_eq!(l[1].terminal_links.len(), 1);
    drop(l);
    assert_eq!(f.s.ferry_terminal_count_type1(), 5);
    assert_eq!(f.s.ferry_by_first_end.borrow().get(&key_new).copied(), Some(2));
    assert_eq!(f.s.ferry_by_second_end.borrow().get(&(12u32 << 8 | 0xa)).copied(), Some(2));
    // One FindPath for the same-type terminal and one for c1 (c2 is inside the map: no route),
    // two GetBodyOfWaterMap each.
    assert_eq!(f.water.count("GetBodyOfWaterMap"), 4);
    assert_eq!((c1.count("GetConnectionCell"), c2.count("GetConnectionCell")), (1, 1));
    clear_sl();
}

#[test]
fn ferry_type_two_counts_in_0x244() {
    let (a, _) = prop("a", FERRY_PROP_END_A, 10.5, 10.5);
    let (b, _) = prop("b", FERRY_PROP_END_B, 11.5, 11.5);
    let (w, _) = prop("w", FERRY_PROP_WATER, 12.5, 12.5);
    let f = ferry(Some(2), vec![a as Rc<dyn OccupantInterface>, b, w]);
    f.terrain.ret("CellHasWater", 1u64);
    f.s.do_ferry_terminal_activated(&(f.lot.clone() as Rc<dyn LotInterface>));
    assert_eq!(f.s.ferry_terminals.borrow()[0].transit_networks, 2);
    assert_eq!(f.s.ferry_terminals.borrow()[0].water_x, 13);
    assert_eq!(f.s.ferry_terminal_count_type2(), 1);
    assert_eq!(TrafficSimulatorInterface::get_ferry_terminal_count(&*f.s, TrafficSimulator_FerryType(2)), 1);
    assert_eq!((f.s.ferry_terminal_count_type0(), f.s.ferry_terminal_count_type1()), (0, 0));
    // Deactivating gives the count back (`ferry_terminal_count_type2`).
    f.s.erase_ferry_terminal(0);
    assert_eq!(f.s.ferry_terminal_count_type2(), 0);
    clear_sl();
}

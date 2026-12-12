//! Shared fakes and the 64x64 test city of the power simulator tests.
use super::*;
use ::av_lib::property::PropertyHelp;
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_testkit::api::{
    FakeBudgetSimulatorInterface, FakeBuildingOccupantInterface, FakeDemolitionInterface,
    FakeDepartmentBudgetInterface, FakeHistoryWarehouseInterface, FakeLineItemInterface, FakeLotInterface,
    FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborDealInterface, FakeNeighborsSimulatorInterface,
    FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOrdinanceSimulatorInterface,
    FakePollutionSimulatorInterface, FakePowerLineOccupantInterface, FakePowerPoleOccupantInterface,
    FakeZoneManagerInterface,
};
use av_testkit::{FakeCity, FakeOccupantManager, World};
use framework::libcxx::ByAddress;
use std::collections::BTreeSet;

/// Cells per side of the test city (cells are 16 m wide).
pub const SIDE: i32 = 64;

/// The cell counts (x, z) the powered grid is sized to.
struct GridCity(i32, i32);
impl SimGridCity for GridCity {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
    fn cell_count_z(&self) -> i32 {
        self.1
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// An occupant with a real property holder, standing on one cell.
pub struct Occ {
    pub ty: u32,
    pub holder: Rc<dyn PropertyHolderInterface>,
    pub cell: (i32, i32),
    pub flags: Cell<u32>,
    pub pole: RefCell<Option<Rc<dyn PowerPoleOccupantInterface>>>,
    pub line: RefCell<Option<Rc<dyn PowerLineOccupantInterface>>>,
    pub net: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
    pub building: RefCell<Option<Rc<dyn BuildingOccupantInterface>>>,
}

impl Occ {
    pub fn new(ty: u32, x: i32, z: i32) -> Rc<Occ> {
        let ex: Rc<dyn ResExemplarInterface> = ::av_lib::sc_res_exemplar::ResExemplar::new();
        Rc::new(Occ {
            ty,
            holder: ex.as_isc_property_holder().expect("the exemplar's holder"),
            cell: (x, z),
            flags: Cell::new(1),
            pole: RefCell::new(None),
            line: RefCell::new(None),
            net: RefCell::new(None),
            building: RefCell::new(None),
        })
    }
    pub fn dynamic(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        let o: Rc<dyn OccupantInterface> = self.clone();
        framework::concrete_slot::publish_role(&o);
        o
    }
    pub fn u32(&self, id: u32, v: u32) {
        PropertyHelp::set_property_value_uint32(&*self.holder, id, v);
    }
    pub fn i32(&self, id: u32, v: i32) {
        PropertyHelp::set_property_value_sint32(&*self.holder, id, v);
    }
    pub fn i64(&self, id: u32, v: i64) {
        PropertyHelp::set_property_value_sint64(&*self.holder, id, v);
    }
    pub fn f32(&self, id: u32, v: f32) {
        PropertyHelp::set_property_value_float32(&*self.holder, id, v);
    }
    pub fn floats(&self, id: u32, v: &[f32]) {
        PropertyHelp::set_property_value_float32_array(&*self.holder, id, v);
    }
    pub fn read_i32(&self, id: u32) -> Option<i32> {
        let mut v = 0i32;
        av_iface::get_property_value(&*self.holder, id, &mut v).then_some(v)
    }
    pub fn read_i64(&self, id: u32) -> Option<i64> {
        let mut v = 0i64;
        av_iface::get_property_value(&*self.holder, id, &mut v).then_some(v)
    }
    pub fn read_f32(&self, id: u32) -> Option<f32> {
        let mut v = 0f32;
        av_iface::get_property_value(&*self.holder, id, &mut v).then_some(v)
    }
}

impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = [self.cell.0.to_f32_lossy() * 16.0 + 8.0, 0.0, self.cell.1.to_f32_lossy() * 16.0 + 8.0];
    }
    fn get_bounding_box(&self, out_min: &mut [f32; 3], out_max: &mut [f32; 3]) {
        let (x, z) = (self.cell.0.to_f32_lossy() * 16.0, self.cell.1.to_f32_lossy() * 16.0);
        *out_min = [x, 0.0, z];
        *out_max = [x + 15.0, 16.0, z + 15.0];
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: self.cell.0, y1: self.cell.1, x2: self.cell.0, y2: self.cell.1 };
    }
    fn is_flag_set(&self, flag: u32) -> bool {
        self.flags.get() & flag != 0
    }
    fn as_power_pole_occupant(&self) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
        self.pole.borrow().clone()
    }
    fn as_power_line_occupant(&self) -> Option<Rc<dyn PowerLineOccupantInterface>> {
        self.line.borrow().clone()
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.net.borrow().clone()
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building.borrow().clone()
    }
}

pub struct Pole {
    pub cell: (i32, i32),
    pub distressed: Cell<bool>,
    pub preview: bool,
    pub broken: RefCell<Vec<bool>>,
    pub occ: RefCell<Option<Rc<dyn OccupantInterface>>>,
}
impl Object for Pole {}
impl FakePowerPoleOccupantInterface for Pole {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.occ.borrow().clone()
    }
    fn get_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.cell;
    }
    fn get_distressed(&self) -> bool {
        self.distressed.get()
    }
    fn set_distressed(&self, d: bool) {
        self.distressed.set(d);
    }
    fn is_preview(&self) -> bool {
        self.preview
    }
    fn break_all_connections_at_destination(&self, quiet: bool) {
        self.broken.borrow_mut().push(quiet);
    }
}

/// A pole occupant on (x, z) whose pole cost property is `cost`.
pub fn pole(x: i32, z: i32, cost: i64, preview: bool) -> (Rc<Occ>, Rc<Pole>) {
    let o = Occ::new(POWER_POLE_OCCUPANT_TYPE, x, z);
    o.i64(PROP_POLE_COST, cost);
    let p = Rc::new(Pole {
        cell: (x, z),
        distressed: Cell::new(false),
        preview,
        broken: RefCell::default(),
        occ: RefCell::new(None),
    });
    *p.occ.borrow_mut() = Some(o.dynamic());
    *o.pole.borrow_mut() = Some(p.clone() as Rc<dyn PowerPoleOccupantInterface>);
    (o, p)
}

struct Wire {
    cell: (u32, u32),
    preview: bool,
}
impl Object for Wire {}
impl FakePowerLineOccupantInterface for Wire {
    fn get_cell(&self, x: &mut u32, z: &mut u32) {
        (*x, *z) = self.cell;
    }
    fn is_preview(&self) -> bool {
        self.preview
    }
}

pub fn power_line(x: i32, z: i32, preview: bool) -> Rc<Occ> {
    let o = Occ::new(POWER_LINE_OCCUPANT_TYPE, x, z);
    *o.line.borrow_mut() = Some(Rc::new(Wire { cell: (x.cast_unsigned(), z.cast_unsigned()), preview }));
    o
}

struct Net {
    cell: (u32, u32),
    flags: u32,
}
impl Object for Net {}
impl FakeNetworkOccupantInterface for Net {
    fn has_network_flag(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
    fn get_network_flag(&self) -> u32 {
        self.flags
    }
    fn get_occupied_cell(&self, x: &mut u32, z: &mut u32) {
        (*x, *z) = self.cell;
    }
}

pub fn network(x: i32, z: i32, flags: u32) -> Rc<Occ> {
    let o = Occ::new(NETWORK_OCCUPANT_TYPE, x, z);
    *o.net.borrow_mut() = Some(Rc::new(Net { cell: (x.cast_unsigned(), z.cast_unsigned()), flags }));
    o
}

struct Building;
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_type(&self) -> i32 {
        0x77
    }
}

/// A building on (x, z) with the given power consumption and production properties.
pub fn building(x: i32, z: i32, consumed: u32, produced: u32) -> Rc<Occ> {
    let o = Occ::new(BUILDING_OCCUPANT_TYPE, x, z);
    if consumed != 0 {
        o.u32(PROP_POWER_CONSUMED, consumed);
    }
    if produced != 0 {
        o.u32(PROP_POWER_PRODUCED, produced);
    }
    *o.building.borrow_mut() = Some(Rc::new(Building));
    o
}

/// A power plant of type `ty` whose condition curve is a flat 1.0.
pub fn plant(x: i32, z: i32, produced: u32, ty: u32) -> Rc<Occ> {
    let o = building(x, z, 0, produced);
    o.u32(PROP_POWER_PLANT_TYPE, ty);
    o.i32(PROP_CURRENT_POWER_PRODUCED, 0);
    o.floats(PROP_PLANT_CONDITION_CURVE, &[0.0, 1.0, 100.0, 1.0]);
    o
}

#[derive(Default)]
pub struct Line {
    pub secondary: Cell<i64>,
    pub full_expenses: Cell<i64>,
    pub display: RefCell<Vec<(u32, bool)>>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn get_secondary_info_field(&self) -> i64 {
        self.secondary.get()
    }
    fn set_secondary_info_field(&self, v: i64) {
        self.secondary.set(v);
    }
    fn set_full_expenses(&self, v: i64) {
        self.full_expenses.set(v);
    }
    fn set_display_flag(&self, bits: u32, on: bool) {
        self.display.borrow_mut().push((bits, on));
    }
}

#[derive(Default)]
pub struct Dept {
    pub funding: Cell<f32>,
    pub lines: RefCell<Vec<(u32, Rc<Line>)>>,
    pub funded: Cell<i32>,
    pub full_funding: RefCell<Vec<i64>>,
    pub local_percent: RefCell<Vec<f32>>,
}
impl Dept {
    pub fn line(&self, id: u32) -> Option<Rc<Line>> {
        self.lines.borrow().iter().find(|l| l.0 == id).map(|l| l.1.clone())
    }
}
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding.get())
    }
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        self.line(id).map(|l| l as Rc<dyn LineItemInterface>)
    }
    fn create_line_item_for_building_type(&self, id: u32, _local: bool) -> Option<Rc<dyn LineItemInterface>> {
        let l = Rc::new(Line::default());
        self.lines.borrow_mut().push((id, l.clone()));
        Some(l)
    }
    fn add_locally_funded_object(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _p: u32) {
        self.funded.set(self.funded.get() + 1);
    }
    fn remove_locally_funded_object(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _p: u32) {
        self.funded.set(self.funded.get() - 1);
    }
    fn set_local_full_funding(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, cost: i64, _p: u32) {
        self.full_funding.borrow_mut().push(cost);
    }
    fn set_local_funding_percent(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, pct: &Percentage, _p: u32) {
        self.local_percent.borrow_mut().push(pct.0);
    }
}

/// The budget simulator: every holder has the same budget item while `has_item` is set.
pub struct Budget {
    pub has_item: Cell<bool>,
    pub local_funding: Cell<f32>,
    pub cost: Cell<i64>,
    pub line_id: Cell<u32>,
    pub funding: Cell<i32>,
    pub dept: Rc<Dept>,
    pub changed_lines: RefCell<Vec<u32>>,
    pub changed_costs: RefCell<Vec<i64>>,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    /// A real line item announces its new expenses; nothing here tracks them.
    fn needed_funding_changed(&self, _d: Option<&Rc<dyn DepartmentBudgetInterface>>) {}
    fn get_budget_item_for_purpose(
        &self,
        _h: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        if !self.has_item.get() {
            return false;
        }
        out.department_id = DEPARTMENT_ID.0;
        out.line_item_id = self.line_id.get();
        out.purpose = purpose;
        out.cost = self.cost.get();
        out.local_funding = self.local_funding.get();
        true
    }
    fn get_department_budget(&self, _id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        Some(self.dept.clone())
    }
    fn get_funding(&self, _d: Option<&Rc<dyn DepartmentBudgetInterface>>) -> i32 {
        self.funding.get()
    }
    fn change_budget_item_line(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _i: i32, line: u32) {
        self.changed_lines.borrow_mut().push(line);
    }
    fn change_budget_item_cost(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _i: i32, cost: i64) {
        self.changed_costs.borrow_mut().push(cost);
    }
}

#[derive(Default)]
pub struct Zones {
    pub zoned: RefCell<Vec<(i32, i32)>>,
}
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, x: i32, z: i32) -> i32 {
        i32::from(self.zoned.borrow().contains(&(x, z)))
    }
}

#[derive(Default)]
pub struct Lot {
    pub has_power: Cell<bool>,
    pub needs_power: Cell<bool>,
    pub condition: Cell<u32>,
    pub state: Cell<u32>,
    pub rect: Cell<GridRect<i32>>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_has_power(&self) -> bool {
        self.has_power.get()
    }
    fn set_has_power(&self, v: bool) {
        self.has_power.set(v);
    }
    fn get_needs_power(&self) -> bool {
        self.needs_power.get()
    }
    fn set_condition(&self, c: Lot_BuildingCondition) {
        self.condition.set(c.0);
    }
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.state.get())
    }
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect.get();
    }
}

#[derive(Default)]
pub struct Lots {
    pub lot: RefCell<Option<Rc<Lot>>>,
    pub asked: RefCell<Vec<(i32, i32)>>,
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, _hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.asked.borrow_mut().push((x, z));
        self.lot.borrow().clone().map(|l| l as Rc<dyn LotInterface>)
    }
    fn get_occupant_lot(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        self.lot.borrow().clone().map(|l| l as Rc<dyn LotInterface>)
    }
}

#[derive(Default)]
pub struct Deal {
    pub kind: Cell<i32>,
    pub amount: Cell<i32>,
    pub used: Cell<i32>,
    pub flags: RefCell<Vec<(i32, bool)>>,
}
impl Deal {
    pub fn of(amount: i32, used: i32) -> Rc<Deal> {
        let d = Deal::default();
        d.amount.set(amount);
        d.used.set(used);
        Rc::new(d)
    }
}
impl Object for Deal {}
impl FakeNeighborDealInterface for Deal {
    fn get_city_on_other_side_of_connection(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        None
    }
    fn get_type(&self) -> i32 {
        self.kind.get()
    }
    fn get_amount(&self) -> i32 {
        self.amount.get()
    }
    fn get_amount_used(&self) -> i32 {
        self.used.get()
    }
    fn set_amount_used(&self, v: i32) {
        self.used.set(v);
    }
    fn set_flags(&self, bits: i32, on: bool) -> bool {
        self.flags.borrow_mut().push((bits, on));
        true
    }
}

pub struct Conn {
    pub cell: (i32, i32),
    pub visited: Cell<bool>,
    pub active: Cell<bool>,
}
impl Conn {
    pub fn at(x: i32, z: i32) -> Rc<Conn> {
        Rc::new(Conn { cell: (x, z), visited: Cell::new(false), active: Cell::new(false) })
    }
}
impl Object for Conn {}
impl FakeNeighborConnectionInterface for Conn {
    fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.cell;
    }
    fn set_visited_this_cycle(&self, v: bool) {
        self.visited.set(v);
    }
    fn set_is_active(&self, v: bool) {
        self.active.set(v);
    }
}

#[derive(Default)]
pub struct Neighbors {
    pub deals_in: RefCell<Vec<Rc<Deal>>>,
    pub deals_out: RefCell<Vec<Rc<Deal>>>,
    pub conns: RefCell<Vec<Rc<Conn>>>,
    pub dirty: Cell<u32>,
}
impl Neighbors {
    fn all(&self) -> Vec<Rc<dyn NeighborConnectionInterface>> {
        self.conns.borrow().iter().map(|c| c.clone() as Rc<dyn NeighborConnectionInterface>).collect()
    }
}
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn find_deals_of_type(&self, kind: NeighborsSimulator_DealType, list: &mut Vec<Rc<dyn NeighborDealInterface>>) {
        let src = if kind.0 == DEAL_TYPE_POWER_IN { &self.deals_in } else { &self.deals_out };
        list.clear();
        list.extend(src.borrow().iter().map(|d| d.clone() as Rc<dyn NeighborDealInterface>));
    }
    fn get_connections_of_type(
        &self,
        _t: NeighborsSimulator_ConnectionType,
        out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        out.extend(self.all());
    }
    fn get_connections_of_type_to_city(
        &self,
        _t: NeighborsSimulator_ConnectionType,
        _c: Option<&Rc<dyn RegionalCityInterface>>,
        out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        out.extend(self.all());
    }
    fn mark_deals_dirty(&self) {
        self.dirty.set(self.dirty.get() + 1);
    }
}

pub struct Ordinances {
    pub factor: Cell<f32>,
}
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_cumulative_factor(&self, _id: u32, _i: u32) -> f32 {
        self.factor.get()
    }
}

#[derive(Default)]
pub struct History {
    pub records: RefCell<Vec<(u32, i32)>>,
}
impl History {
    pub fn value(&self, id: u32) -> Option<i32> {
        self.records.borrow().iter().find(|r| r.0 == id).map(|r| r.1)
    }
}
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, v: i32) {
        self.records.borrow_mut().push((key, v));
    }
}

#[derive(Default)]
pub struct Demolisher {
    /// (number of lots, flags) of each `DemolishLots`.
    pub calls: RefCell<Vec<(usize, u32)>>,
}
impl Object for Demolisher {}
impl FakeDemolitionInterface for Demolisher {
    fn demolish_lots(
        &self,
        _first: bool,
        lots: &[Rc<dyn LotInterface>],
        _privilege: Demolition_PrivilegeType,
        flags: u32,
        _water: bool,
        _filter: Option<&Rc<dyn OccupantFilterInterface>>,
        _cost: Option<&mut i64>,
        _out: Option<&mut BTreeSet<ByAddress<Rc<dyn OccupantInterface>>>>,
    ) -> bool {
        self.calls.borrow_mut().push((lots.len(), flags));
        true
    }
}

#[derive(Default)]
pub struct Pollution {
    /// (amount, radius) of each `AddRadiationToCity`.
    pub radiation: RefCell<Vec<(f32, f32)>>,
}
impl Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn add_radiation_to_city(&self, _pos: &[f32; 3], amount: f32, radius: f32) {
        self.radiation.borrow_mut().push((amount, radius));
    }
}

/// A ready power simulator in an empty 64x64 city with the default tunables, full funding and a
/// budget item at 100% local funding.
pub struct Rig {
    pub sim: Rc<PowerSimulator>,
    pub om: Rc<FakeOccupantManager>,
    pub zones: Rc<Zones>,
    pub budget: Rc<Budget>,
    pub dept: Rc<Dept>,
    pub line: Rc<Line>,
    pub lots: Rc<Lots>,
    pub neighbors: Rc<Neighbors>,
    pub ordinances: Rc<Ordinances>,
    pub history: Rc<History>,
    pub demolisher: Rc<Demolisher>,
    pub pollution: Rc<Pollution>,
    pub world: World,
}

impl Rig {
    /// The rig on the 64x64 test city.
    pub fn new() -> Rig {
        Rig::with_cells(SIDE, SIDE)
    }

    /// The rig on a city of `x` by `z` cells (16 m each).
    pub fn with_cells(x: i32, z: i32) -> Rig {
        let om = Rc::new(FakeOccupantManager::new());
        let zones = Rc::new(Zones::default());
        let line = Rc::new(Line::default());
        let dept = Rc::new(Dept::default());
        dept.funding.set(1.0);
        dept.lines.borrow_mut().push((LINE_ITEM_ID, line.clone()));
        let budget = Rc::new(Budget {
            has_item: Cell::new(true),
            local_funding: Cell::new(1.0),
            cost: Cell::new(0),
            line_id: Cell::new(LINE_ITEM_ID),
            funding: Cell::new(0),
            dept: dept.clone(),
            changed_lines: RefCell::default(),
            changed_costs: RefCell::default(),
        });
        let lots = Rc::new(Lots::default());
        let neighbors = Rc::new(Neighbors::default());
        let ordinances = Rc::new(Ordinances { factor: Cell::new(1.0) });
        let history = Rc::new(History::default());
        let demolisher = Rc::new(Demolisher::default());
        let pollution = Rc::new(Pollution::default());
        let city: Rc<dyn CityInterface> =
            FakeCity::new().with_size(x.to_f32_lossy() * 16.0, z.to_f32_lossy() * 16.0).rc();
        let world = World::builder()
            .city(city.clone())
            .occupant_manager(om.clone())
            .budget_sim(budget.clone())
            .lot_manager(lots.clone())
            .neighbors_sim(neighbors.clone())
            .ordinance_sim(ordinances.clone())
            .history_warehouse(history.clone())
            .demolition(demolisher.clone())
            .pollution_sim(pollution.clone())
            .bus()
            .build();
        let sim = PowerSimulator::new();
        *sim.city.borrow_mut() = Some(city);
        *sim.occupant_manager.borrow_mut() = Some(om.clone());
        *sim.zone_manager.borrow_mut() = Some(zones.clone());
        *sim.neighbors_simulator.borrow_mut() = Some(neighbors.clone());
        *sim.budget_simulator.borrow_mut() = Some(budget.clone());
        *sim.demolition.borrow_mut() = Some(demolisher.clone());
        *sim.department.borrow_mut() = Some(dept.clone());
        sim.read_simulator_tunable_values();
        sim.init_mark_and_wire_bits();
        let grid = SimGrid::<u8>::new();
        grid.set_tract_size_on(1, &GridCity(x, z));
        *sim.powered_grid.borrow_mut() = Some(grid);
        sim.st.borrow_mut().consumption_map = vec![vec![0; z.wrap::<usize>()]; x.wrap::<usize>()];
        sim.set_initialized(true);
        sim.set_active(1);
        Rig { sim, om, zones, budget, dept, line, lots, neighbors, ordinances, history, demolisher, pollution, world }
    }

    /// Wires the cells `x0..=x1` of row `z`.
    pub fn wire_row(&self, x0: i32, x1: i32, z: i32) {
        let mut b_st = self.sim.st.borrow_mut();
        let b = &mut b_st.bits_330;
        for x in x0..=x1 {
            ::av_lib::su_bitmaps::bit1_pixel_set(b.as_mut().unwrap(), SIDE, x, z);
        }
    }

    pub fn wired(&self, x: i32, z: i32) -> bool {
        PowerSimulatorInterface::is_wired(&*self.sim, x, z)
    }

    /// The cell's bit in the bitmap the running cycle is filling with powered cells.
    pub fn supplied(&self, x: i32, z: i32) -> bool {
        ::av_lib::su_bitmaps::bit1_pixel_test(self.sim.st.borrow().bits_340.as_ref().unwrap(), SIDE, x, z)
    }

    /// Marks a cell as powered in the finished bitmap.
    pub fn set_powered(&self, x: i32, z: i32) {
        ::av_lib::su_bitmaps::bit1_pixel_set(self.sim.st.borrow_mut().bits_348.as_mut().unwrap(), SIDE, x, z);
    }

    pub fn tile(&self, x: i32, z: i32) -> u8 {
        self.sim.powered_grid.borrow().as_ref().unwrap().get_tract_value(x, z)
    }

    /// Adds a plant to the plant list in the given cycle state.
    pub fn add_plant(&self, p: &Rc<Occ>, state: u32) {
        self.sim.power_plants.borrow_mut().push(PowerPlantNode { state, occupant: Some(p.dynamic()) });
    }

    /// Wires row 4 from x = 3 to 20 with a plant of `produced` units at (4, 4) and `need` units of
    /// consumption at (10, 4).
    pub fn plant_and_consumer(&self, produced: u32, need: i16) -> Rc<Occ> {
        self.wire_row(3, 20, 4);
        let p = plant(4, 4, produced, 3);
        self.add_plant(&p, 0);
        self.sim.st.borrow_mut().consumption_map[10][4] = need;
        p
    }
}

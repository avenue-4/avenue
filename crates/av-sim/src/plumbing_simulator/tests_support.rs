//! Shared fixture of the plumbing simulator tests: a 32 x 32 cell city with the simulator's grids,
//! map and bitmap set up as after `Init`, and fakes for the services the simulator reads.
use super::*;
use ::av_lib::property::{PropertyHelp, PropertyHolder};
use ::av_lib::sim_grid::SimGrid;
use av_testkit::api::{
    FakeBudgetSimulatorInterface, FakeBuildingOccupantInterface, FakeDepartmentBudgetInterface,
    FakeDisasterLayerInterface, FakeDisasterManagerInterface, FakeHistoryWarehouseInterface, FakeLineItemInterface,
    FakeLotInterface, FakeLotManager, FakeNeighborConnectionInterface, FakeNeighborDealInterface,
    FakeNeighborsSimulatorInterface, FakeNetworkOccupantInterface, FakeOccupantInterface, FakeOccupantManagerInterface,
    FakeOrdinanceSimulatorInterface, FakePollutionSimulatorInterface, FakeTerrainInterface, FakeTerrainMapInterface,
};
use av_testkit::{FakeCity, World};
use std::collections::{HashMap, HashSet};

/// Side of the test city in cells.
pub(super) const SIDE: i32 = 32;

pub(super) fn holder() -> Rc<dyn PropertyHolderInterface> {
    PropertyHolder::new().into_rc()
}

pub(super) fn set_u32(h: &Rc<dyn PropertyHolderInterface>, id: u32, v: u32) {
    PropertyHelp::set_property_value_uint32(&**h, id, v);
}

pub(super) fn set_u8(h: &Rc<dyn PropertyHolderInterface>, id: u32, v: u8) {
    PropertyHelp::set_property_value_uint8(&**h, id, v);
}

pub(super) fn set_f32(h: &Rc<dyn PropertyHolderInterface>, id: u32, v: f32) {
    PropertyHelp::set_property_value_float32(&**h, id, v);
}

pub(super) fn set_i64(h: &Rc<dyn PropertyHolderInterface>, id: u32, v: i64) {
    PropertyHelp::set_property_value_sint64(&**h, id, v);
}

pub(super) fn set_curve(h: &Rc<dyn PropertyHolderInterface>, id: u32, floats: &[f32]) {
    PropertyHelp::set_property_value_float32_array(&**h, id, floats);
}

pub(super) fn get_f32(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<f32> {
    let mut v = 0.0f32;
    av_iface::get_property_value(&**h, id, &mut v).then_some(v)
}

pub(super) fn get_u32(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<u32> {
    let mut v = 0u32;
    av_iface::get_property_value(&**h, id, &mut v).then_some(v)
}

pub(super) fn get_i64(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<i64> {
    let mut v = 0i64;
    av_iface::get_property_value(&**h, id, &mut v).then_some(v)
}

/// An occupant on one cell, of a given type, optionally a building.
pub(super) struct Occ {
    pub ty: u32,
    pub x: i32,
    pub z: i32,
    pub holder: Rc<dyn PropertyHolderInterface>,
    pub building_type: Option<i32>,
    pub pipe: RefCell<Option<Rc<dyn NetworkOccupantInterface>>>,
}

impl Object for Occ {
    framework::interfaces! { Occ { dyn OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Occ {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = [self.x.to_f32_lossy() * 16.0 + 8.0, 0.0, self.z.to_f32_lossy() * 16.0 + 8.0];
    }
    fn get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let (x, z) = (self.x.to_f32_lossy() * 16.0, self.z.to_f32_lossy() * 16.0);
        *lo = [x, 0.0, z];
        *hi = [x + 16.0, 16.0, z + 16.0];
    }
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: self.x, y1: self.z, x2: self.x, y2: self.z };
    }
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        self.building_type.map(|t| Rc::new(Building(t)) as Rc<dyn BuildingOccupantInterface>)
    }
    fn as_pipe_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.pipe.borrow().clone()
    }
}

pub(super) struct Building(pub i32);
impl Object for Building {}
impl FakeBuildingOccupantInterface for Building {
    fn get_building_type(&self) -> i32 {
        self.0
    }
}

/// A building occupant on (x, z).
pub(super) fn building(x: i32, z: i32) -> Rc<Occ> {
    Rc::new(Occ {
        ty: BUILDING_OCCUPANT_TYPE,
        x,
        z,
        holder: holder(),
        building_type: Some(7),
        pipe: RefCell::new(None),
    })
}

pub(super) fn dyn_occ(o: &Rc<Occ>) -> Rc<dyn OccupantInterface> {
    let d: Rc<dyn OccupantInterface> = o.clone();
    framework::concrete_slot::publish_role(&d);
    d
}

/// A water pipe on one cell with connected neighbour directions.
pub(super) struct Pipe {
    pub x: i32,
    pub z: i32,
    pub connected: Vec<i32>,
    pub flags: Cell<u32>,
}

impl Object for Pipe {}

impl FakeNetworkOccupantInterface for Pipe {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(Rc::new(Occ {
            ty: NETWORK_OCCUPANT_TYPE,
            x: self.x,
            z: self.z,
            holder: holder(),
            building_type: None,
            pipe: RefCell::new(None),
        }))
    }
    fn connects_to_neighbor(&self, value: i32, network_type: NetworkManager_eNetworkType) -> bool {
        assert_eq!(network_type.0, 4, "the pipe network");
        self.connected.contains(&value)
    }
    fn get_network_flag(&self) -> u32 {
        self.flags.get()
    }
    fn has_network_flag(&self, f: u32) -> bool {
        self.flags.get() & f != 0
    }
    fn set_network_flag(&self, f: u32) {
        self.flags.set(self.flags.get() | f);
    }
    fn clear_network_flag(&self, f: u32) {
        self.flags.set(self.flags.get() & !f);
    }
    fn get_occupied_cell(&self, x: &mut u32, z: &mut u32) {
        *x = self.x.cast_unsigned();
        *z = self.z.cast_unsigned();
    }
}

pub(super) fn pipe(x: i32, z: i32, connected: &[i32]) -> Rc<Pipe> {
    Rc::new(Pipe { x, z, connected: connected.to_vec(), flags: Cell::new(0) })
}

pub(super) fn dyn_pipe(p: &Rc<Pipe>) -> Rc<dyn NetworkOccupantInterface> {
    p.clone()
}

#[derive(Default)]
pub(super) struct Line {
    pub full: Cell<i64>,
    pub secondary: Cell<i64>,
    pub display: Cell<u32>,
}
impl Object for Line {}
impl FakeLineItemInterface for Line {
    fn set_full_expenses(&self, v: i64) {
        self.full.set(v);
    }
    fn add_to_full_expenses(&self, v: i64) {
        self.full.set(self.full.get() + v);
    }
    fn get_secondary_info_field(&self) -> i64 {
        self.secondary.get()
    }
    fn set_secondary_info_field(&self, v: i64) {
        self.secondary.set(v);
    }
    fn set_display_flag(&self, bits: u32, enabled: bool) {
        if enabled {
            self.display.set(self.display.get() | bits);
        }
    }
}

pub(super) struct Dept {
    pub funding: Cell<f32>,
    pub lines: RefCell<HashMap<u32, Rc<Line>>>,
    pub local: Cell<bool>,
}
impl Object for Dept {}
impl FakeDepartmentBudgetInterface for Dept {
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding.get())
    }
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        self.lines.borrow().get(&id).map(|l| l.clone() as Rc<dyn LineItemInterface>)
    }
    fn create_line_item_for_building_type(&self, id: u32, _is_local: bool) -> Option<Rc<dyn LineItemInterface>> {
        let l = Rc::new(Line::default());
        self.lines.borrow_mut().insert(id, l.clone());
        Some(l)
    }
    fn is_locally_funded_object_in_department(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _p: u32) -> bool {
        self.local.get()
    }
}

/// Water pollution per cell.
#[derive(Default)]
pub(super) struct Pollution(pub RefCell<HashMap<(u32, u32), i32>>);
impl Object for Pollution {}
impl FakePollutionSimulatorInterface for Pollution {
    fn get_water_value(&self, x: u32, z: u32, out: &mut i32) {
        *out = self.0.borrow().get(&(x, z)).copied().unwrap_or(0);
    }
}

pub(super) struct Lot {
    pub rect: GridRect<i32>,
    pub needs_power: Cell<bool>,
    pub has_power: Cell<bool>,
    pub condition: Cell<Option<u32>>,
}
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.rect;
    }
    fn get_needs_power(&self) -> bool {
        self.needs_power.get()
    }
    fn get_has_power(&self) -> bool {
        self.has_power.get()
    }
    fn set_condition(&self, c: Lot_BuildingCondition) {
        self.condition.set(Some(c.0));
    }
}

pub(super) fn lot(x1: i32, y1: i32, x2: i32, y2: i32) -> Rc<Lot> {
    Rc::new(Lot {
        rect: GridRect { x1, y1, x2, y2 },
        needs_power: Cell::new(false),
        has_power: Cell::new(false),
        condition: Cell::new(None),
    })
}

/// Lots found by any cell inside their rectangle, and as the lot of an occupant on such a cell.
#[derive(Default)]
pub(super) struct Lots(pub RefCell<Vec<Rc<Lot>>>);
impl Lots {
    fn at(&self, x: i32, z: i32) -> Option<Rc<dyn LotInterface>> {
        self.0
            .borrow()
            .iter()
            .find(|l| x >= l.rect.x1 && x <= l.rect.x2 && z >= l.rect.y1 && z <= l.rect.y2)
            .map(|l| l.clone() as Rc<dyn LotInterface>)
    }
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.at(x, z)
    }
    fn get_occupant_lot(&self, o: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        let mut r = GridRect::<i32>::default();
        o?.get_bounding_city_cells(&mut r);
        self.at(r.x1, r.y1)
    }
}

#[derive(Default)]
pub(super) struct Occupants(pub RefCell<Vec<Rc<Occ>>>);
impl Object for Occupants {}
impl FakeOccupantManagerInterface for Occupants {
    fn get_occupants_by_standard_city_cells(
        &self,
        out: &mut Vec<Rc<dyn OccupantInterface>>,
        cell: Option<&[i32; 2]>,
        cell2: Option<&[i32; 2]>,
        ty: u32,
        _mask: u32,
    ) -> bool {
        let (Some(a), Some(b)) = (cell, cell2) else { return false };
        for o in self.0.borrow().iter() {
            if o.ty == ty && o.x >= a[0] && o.x <= b[0] && o.z >= a[1] && o.z <= b[1] {
                out.push(dyn_occ(o));
            }
        }
        true
    }
}

pub(super) struct Deal {
    pub ty: u32,
    pub amount: Cell<i32>,
    pub used: Cell<i32>,
    pub flags: Cell<i32>,
}
impl Object for Deal {
    framework::interfaces! { Deal { dyn NeighborDealInterface, dyn Object } }
}
impl FakeNeighborDealInterface for Deal {
    fn get_type(&self) -> i32 {
        self.ty.cast_signed()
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
    fn set_flags(&self, bits: i32, enabled: bool) -> bool {
        if enabled {
            self.flags.set(self.flags.get() | bits);
        }
        true
    }
    fn get_city_on_other_side_of_connection(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        None
    }
}

pub(super) fn deal(ty: u32, amount: i32, used: i32) -> Rc<Deal> {
    Rc::new(Deal { ty, amount: Cell::new(amount), used: Cell::new(used), flags: Cell::new(0) })
}

pub(super) struct Conn {
    pub x: i32,
    pub z: i32,
    pub visited: Cell<bool>,
    pub active: Cell<bool>,
}
impl Object for Conn {}
impl FakeNeighborConnectionInterface for Conn {
    fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
        *x = self.x;
        *z = self.z;
    }
    fn set_visited_this_cycle(&self, v: bool) {
        self.visited.set(v);
    }
    fn get_is_active(&self) -> bool {
        self.active.get()
    }
    fn set_is_active(&self, v: bool) {
        self.active.set(v);
    }
}

pub(super) fn conn(x: i32, z: i32) -> Rc<Conn> {
    Rc::new(Conn { x, z, visited: Cell::new(false), active: Cell::new(false) })
}

/// Deals and water connections of the city; `other` is what every connection has on its far side.
#[derive(Default)]
pub(super) struct Neighbors {
    pub deals: RefCell<Vec<Rc<Deal>>>,
    pub conns: RefCell<Vec<Rc<Conn>>>,
    pub other: RefCell<Option<Rc<Conn>>>,
    pub marked_dirty: Cell<u32>,
}
impl Object for Neighbors {}
impl FakeNeighborsSimulatorInterface for Neighbors {
    fn find_deals_of_type(&self, t: NeighborsSimulator_DealType, out: &mut Vec<Rc<dyn NeighborDealInterface>>) {
        for d in self.deals.borrow().iter().filter(|d| d.ty == t.0) {
            out.push(d.clone());
        }
    }
    fn get_connections_of_type(
        &self,
        _t: NeighborsSimulator_ConnectionType,
        out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        for c in self.conns.borrow().iter() {
            out.push(c.clone());
        }
    }
    fn get_connections_of_type_to_city(
        &self,
        _t: NeighborsSimulator_ConnectionType,
        _city: Option<&Rc<dyn RegionalCityInterface>>,
        out: &mut Vec<Rc<dyn NeighborConnectionInterface>>,
    ) {
        for c in self.conns.borrow().iter() {
            out.push(c.clone());
        }
    }
    fn find_unvisited_connection(
        &self,
        _t: NeighborsSimulator_ConnectionType,
        _city: Option<&Rc<dyn RegionalCityInterface>>,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        self.conns.borrow().iter().find(|c| !c.visited.get()).map(|c| c.clone() as Rc<dyn NeighborConnectionInterface>)
    }
    fn find_connection_on_other_side_by_connection(
        &self,
        _c: Option<&Rc<dyn NeighborConnectionInterface>>,
    ) -> Option<Rc<dyn NeighborConnectionInterface>> {
        self.other.borrow().clone().map(|c| c as Rc<dyn NeighborConnectionInterface>)
    }
    fn mark_deals_dirty(&self) {
        self.marked_dirty.set(self.marked_dirty.get() + 1);
    }
}

pub(super) struct Ordinances(pub Cell<f32>);
impl Object for Ordinances {}
impl FakeOrdinanceSimulatorInterface for Ordinances {
    fn get_cumulative_factor(&self, id: u32, _index: u32) -> f32 {
        assert_eq!(id, ORDINANCE_WATER_FACTOR);
        self.0.get()
    }
}

#[derive(Default)]
pub(super) struct History(pub RefCell<Vec<(u32, i32)>>);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, value: i32) {
        self.0.borrow_mut().push((key, value));
    }
}

/// Terrain with water on a set of cells; records redisplayed rectangles as (x1, z1, x2, z2).
#[derive(Default)]
pub(super) struct Terrain {
    pub water: RefCell<HashSet<(u32, u32)>>,
    pub redisplayed: RefCell<Vec<(i32, i32, i32, i32)>>,
}
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn cell_count_x(&self) -> i32 {
        SIDE
    }
    fn cell_count_z(&self) -> i32 {
        SIDE
    }
    fn cell_has_water(&self, x: u32, z: u32) -> bool {
        self.water.borrow().contains(&(x, z))
    }
}
impl FakeTerrainInterface for Terrain {
    fn redisplay_terrain_points(
        &self,
        _altitudes: bool,
        _water: bool,
        a: &GridPoint<i32>,
        b: &GridPoint<i32>,
        _flags: u32,
    ) {
        self.redisplayed.borrow_mut().push((a.x, a.y, b.x, b.y));
    }
}

/// The budget simulator: one water budget item answered for every holder when `item` is set.
#[derive(Default)]
pub(super) struct Budget {
    pub item: RefCell<Option<(u32, i64, f32)>>,
    pub dept: RefCell<Option<Rc<Dept>>>,
    pub line_changes: RefCell<Vec<u32>>,
    pub cost_changes: RefCell<Vec<i64>>,
}
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_budget_item_for_purpose(
        &self,
        _h: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        assert_eq!(purpose, BUDGET_PURPOSE_WATER);
        let Some((line, cost, local)) = *self.item.borrow() else { return false };
        out.line_item_id = line;
        out.cost = cost;
        out.local_funding = local;
        true
    }
    fn get_department_budget(&self, _id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.dept.borrow().clone().map(|d| d as Rc<dyn DepartmentBudgetInterface>)
    }
    fn change_budget_item_line(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _index: i32, line: u32) {
        self.line_changes.borrow_mut().push(line);
    }
    fn change_budget_item_cost(&self, _h: Option<&Rc<dyn PropertyHolderInterface>>, _index: i32, cost: i64) {
        self.cost_changes.borrow_mut().push(cost);
    }
    fn get_line_item_from_budget_item(
        &self,
        item: &mut BudgetSimulator_BudgetItem,
    ) -> Option<Rc<dyn LineItemInterface>> {
        let dept = self.dept.borrow().clone()?;
        av_iface::DepartmentBudgetInterface::get_line_item(&*dept, item.line_item_id)
    }
}

#[derive(Default)]
pub(super) struct Manager(pub RefCell<Vec<(i32, i32)>>);
impl Object for Manager {}
impl FakeDisasterManagerInterface for Manager {
    fn attempt_disaster_start_at(&self, x: i32, z: i32) -> bool {
        self.0.borrow_mut().push((x, z));
        true
    }
}
pub(super) struct Layer(pub Rc<Manager>);
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn get_disaster_manager(&self, id: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        assert_eq!(id, DISASTER_PIPE_BURST);
        Some(self.0.clone())
    }
}

pub(super) struct Rig {
    pub s: Rc<PlumbingSimulator>,
    pub dept: Rc<Dept>,
    pub pollution: Rc<Pollution>,
    pub lots: Rc<Lots>,
    pub occupants: Rc<Occupants>,
    pub neighbors: Rc<Neighbors>,
    pub ordinances: Rc<Ordinances>,
    pub history: Rc<History>,
    pub terrain: Rc<Terrain>,
    pub budget: Rc<Budget>,
    pub bursts: Rc<Manager>,
    pub w: World,
}

pub(super) fn new_grid() -> Rc<dyn SimGridInterface<u8>> {
    let g = SimGrid::<u8>::new();
    let city: Rc<dyn CityInterface> = FakeCity::new().with_size(512.0, 512.0).rc();
    g.set_tract_size_on(1, &*city);
    g
}

/// A city of 32 x 32 cells with the simulator enabled and its funding at 100%.
pub(super) fn rig() -> Rig {
    let dept = Rc::new(Dept { funding: Cell::new(1.0), lines: RefCell::default(), local: Cell::new(false) });
    dept.lines.borrow_mut().insert(LINE_ITEM_ID, Rc::new(Line::default()));
    let pollution = Rc::new(Pollution::default());
    let lots = Rc::new(Lots::default());
    let occupants = Rc::new(Occupants::default());
    let neighbors = Rc::new(Neighbors::default());
    let ordinances = Rc::new(Ordinances(Cell::new(1.0)));
    let history = Rc::new(History::default());
    let terrain = Rc::new(Terrain::default());
    let budget = Rc::new(Budget::default());
    *budget.dept.borrow_mut() = Some(dept.clone());
    let bursts = Rc::new(Manager::default());
    let city = FakeCity::new().with_size(512.0, 512.0).with_disaster_layer(Rc::new(Layer(bursts.clone())));
    *city.terrain.borrow_mut() = Some(terrain.clone() as Rc<dyn TerrainInterface>);
    let city = city.rc();
    let w = World::builder()
        .bus()
        .no_resources()
        .city(city.clone())
        .lot_manager(lots.clone())
        .neighbors_sim(neighbors.clone())
        .ordinance_sim(ordinances.clone())
        .history_warehouse(history.clone())
        .budget_sim(budget.clone())
        .build();
    let s = PlumbingSimulator::new();
    s.set_enabled(1);
    *s.city.borrow_mut() = Some(city as Rc<dyn CityInterface>);
    *s.ms2.borrow_mut() = Some(w.ms2());
    *s.department.borrow_mut() = Some(dept.clone() as Rc<dyn DepartmentBudgetInterface>);
    *s.pollution_simulator.borrow_mut() = Some(pollution.clone() as Rc<dyn PollutionSimulatorInterface>);
    *s.neighbors_simulator.borrow_mut() = Some(neighbors.clone() as Rc<dyn NeighborsSimulatorInterface>);
    *s.occupant_manager.borrow_mut() = Some(occupants.clone() as Rc<dyn OccupantManagerInterface>);
    s.st.borrow_mut().random = Some(Random::new(12345));
    *s.grid_58.borrow_mut() = Some(new_grid());
    *s.watered_grid.borrow_mut() = Some(new_grid());
    s.set_cell_count_x(SIDE);
    s.set_cell_count_z(SIDE);
    s.set_bitmap_size(SIDE);
    s.st.borrow_mut().cells = Some(vec![0u8; (SIDE * SIDE).cast_unsigned() as usize]);
    s.st.borrow_mut().bitmap = Some(vec![0u32; SIDE.cast_unsigned() as usize]);
    let mut it = new_scanning_iterator();
    it.rect.left = 0;
    it.rect.top = 0;
    it.rect.right = SIDE - 1;
    it.rect.bottom = SIDE - 1;
    s.st.borrow_mut().scanning_iterator = Some(Box::new(it));
    s.st.borrow_mut().curve_248.set_response_curve_data(&[pt(0.0, 0.0), pt(100.0, 100.0)]);
    s.st.borrow_mut().curve_1c0.set_response_curve_data(&[pt(0.0, 1.0), pt(1.0, 1.0)]);
    s.st.borrow_mut().curve_1e0.set_response_curve_data(&[pt(0.0, 1.0), pt(1.0, 1.0)]);
    s.st.borrow_mut().curve_268.set_response_curve_data(&[pt(0.0, -0.02), pt(120.0, 0.01)]);
    Rig { s, dept, pollution, lots, occupants, neighbors, ordinances, history, terrain, budget, bursts, w }
}

impl Rig {
    pub fn cell(&self, x: i32, z: i32) -> u8 {
        self.s.map_cell(x.cast_unsigned(), z.cast_unsigned())
    }
    pub fn set_cell(&self, x: i32, z: i32, v: u8) {
        self.s.map_update(x.cast_unsigned(), z.cast_unsigned(), |_| v);
    }
    pub fn grid_value(&self, x: i32, z: i32) -> u8 {
        self.s.grid58().get_cell_value(x, z)
    }
    /// Adds a producer on a new building occupant at (x, z) with the given capacity.
    pub fn producer(&self, x: i32, z: i32, capacity: i32) -> (Rc<Occ>, WaterProducerRef) {
        let o = building(x, z);
        let wp = Rc::new(RefCell::new(WaterProducer {
            x,
            z,
            capacity,
            occupant: Some(dyn_occ(&o)),
            ..WaterProducer::default()
        }));
        self.s.producers.borrow_mut().push(wp.clone());
        (o, wp)
    }
    pub fn water(&self, x: u32, z: u32) {
        self.terrain.water.borrow_mut().insert((x, z));
    }
}

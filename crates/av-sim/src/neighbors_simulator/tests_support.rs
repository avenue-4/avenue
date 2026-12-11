//! Shared fakes and the small region world of the neighbors simulator tests: stored inputs and
//! recorded calls only. The current city sits on region cell (4, 4) and is one region cell (64 by
//! 64 city cells) large.

use super::*;
use av_iface::prelude::{Ctx, enter};
use std::any::Any;
use std::collections::BTreeMap;

pub(super) const POWER: i32 = 1;
pub(super) const WATER: i32 = 2;
pub(super) const GARBAGE: i32 = 3;
pub(super) const DEPT_POWER: u32 = (-1_995_391_862_i32).cast_unsigned();
pub(super) const DEPT_WATER: u32 = (-1_438_640_972_i32).cast_unsigned();
pub(super) const DEPT_GARBAGE: u32 = 1_782_753_525;
pub(super) const POWER_LINE_ITEM: u32 = 0x1f47_0000;
pub(super) const TODAY: u32 = 5000;

pub(super) const EXPORT_POWER: u32 = 0x4773_ffe0;
pub(super) const IMPORT_POWER: u32 = 0x4773_ffe1;
pub(super) const EXPORT_WATER: u32 = 0x4773_ffe2;
pub(super) const IMPORT_WATER: u32 = 0x4773_ffe3;
pub(super) const EXPORT_GARBAGE: u32 = 0x4773_ffe4;
pub(super) const IMPORT_GARBAGE: u32 = 0x4773_ffe5;

pub(super) fn conn_type(t: u32) -> NeighborsSimulator_ConnectionType {
    NeighborsSimulator_ConnectionType(t)
}

pub(super) fn deal_type(t: u32) -> NeighborsSimulator_DealType {
    NeighborsSimulator_DealType(t)
}

// --- properties ---------------------------------------------------------------------------------

#[derive(Clone)]
pub(super) enum V {
    B(bool),
    U(u32),
    F(f32),
    D(f64),
    Us(Vec<u32>),
    /// A float array, such as a response curve's (x, y) pairs.
    Fs(Vec<f32>),
}

impl V {
    fn number(&self) -> f64 {
        match self {
            V::B(b) => f64::from(u8::from(*b)),
            V::U(u) => f64::from(*u),
            V::F(f) => f64::from(*f),
            V::D(d) => *d,
            V::Us(v) => f64::from(v.first().copied().unwrap_or(0)),
            V::Fs(v) => f64::from(v.first().copied().unwrap_or(0.0)),
        }
    }
}

pub(super) struct Var {
    v: RefCell<V>,
}

impl Object for Var {}

impl FakeVariantInterface for Var {
    fn get_type(&self) -> u32 {
        match &*self.v.borrow() {
            V::B(_) => 1,
            V::U(_) => 6,
            V::F(_) => 10,
            V::D(_) => 11,
            V::Us(_) => 0x8000 | 6,
            V::Fs(_) => 0x8000 | 0xa,
        }
    }
    fn get_count(&self) -> u32 {
        match &*self.v.borrow() {
            V::Us(v) => v.len().trunc::<u32>(),
            V::Fs(v) => v.len().trunc::<u32>(),
            _ => 1,
        }
    }
    fn get_val_bool(&self, out: &mut bool) -> u32 {
        *out = self.v.borrow().number() != 0.0;
        1
    }
    fn get_val_float32(&self, out: &mut f32) -> u32 {
        *out = self.v.borrow().number().to_f32_lossy();
        1
    }
    fn get_val_float64(&self, out: &mut f64) -> u32 {
        *out = self.v.borrow().number();
        1
    }
    fn ref_uint32(&self) -> *mut u32 {
        match &mut *self.v.borrow_mut() {
            V::Us(v) => v.as_mut_ptr(),
            _ => std::ptr::null_mut(),
        }
    }
    fn ref_float32(&self) -> *mut f32 {
        match &mut *self.v.borrow_mut() {
            V::Fs(v) => v.as_mut_ptr(),
            _ => std::ptr::null_mut(),
        }
    }
}

pub(super) struct Prop {
    id: u32,
    value: Rc<Var>,
}

impl Object for Prop {}

impl FakePropertyInterface for Prop {
    fn get_property_id(&self) -> u32 {
        self.id
    }
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.value.clone()
    }
}

#[derive(Default)]
pub(super) struct Holder {
    props: RefCell<BTreeMap<u32, Rc<Prop>>>,
}

impl Holder {
    pub(super) fn set(&self, id: u32, v: V) {
        self.props.borrow_mut().insert(id, Rc::new(Prop { id, value: Rc::new(Var { v: RefCell::new(v) }) }));
    }
    pub(super) fn number(&self, id: u32) -> Option<f64> {
        self.props.borrow().get(&id).map(|p| p.value.v.borrow().number())
    }
}

impl Object for Holder {}

impl FakePropertyHolderInterface for Holder {
    fn has_property(&self, id: u32) -> bool {
        self.props.borrow().contains_key(&id)
    }
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.props.borrow().get(&id).map(|p| p.clone() as Rc<dyn PropertyInterface>)
    }
    fn add_property_u32(&self, id: u32, property_value: u32, _is_hidden: bool) {
        self.set(id, V::U(property_value));
    }
}

pub(super) struct Exemplar(pub(super) Rc<Holder>);

impl Object for Exemplar {}

impl FakeResExemplarInterface for Exemplar {
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.0.clone())
    }
    fn as_isc_property_holder_const(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.0.clone())
    }
}

// --- region ---------------------------------------------------------------------------------------

/// A connection of a neighbouring city: only what the simulator reads from the other side.
pub(super) struct FarConnection {
    pub(super) ty: i32,
    pub(super) cell: (i32, i32),
    pub(super) active: Cell<bool>,
    pub(super) holder: Rc<Holder>,
}

impl Object for FarConnection {}

impl FakeNeighborConnectionInterface for FarConnection {
    fn get_type(&self) -> i32 {
        self.ty
    }
    fn get_connection_cell(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.cell;
    }
    fn get_is_active(&self) -> bool {
        self.active.get()
    }
    fn as_isc_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
}

#[derive(Default)]
pub(super) struct RegionCity {
    pub(super) pos: Cell<(i32, i32)>,
    pub(super) size: Cell<(i32, i32)>,
    pub(super) established: Cell<bool>,
    pub(super) budget: Cell<f64>,
    pub(super) income: Cell<f64>,
    pub(super) produced: RefCell<BTreeMap<i32, f64>>,
    pub(super) demanded: RefCell<BTreeMap<i32, f64>>,
    pub(super) exported: RefCell<BTreeMap<i32, f64>>,
    pub(super) imported: RefCell<BTreeMap<i32, f64>>,
    pub(super) cost_per_unit: RefCell<BTreeMap<i32, f64>>,
    pub(super) far: RefCell<Vec<Rc<FarConnection>>>,
    pub(super) links: RefCell<Vec<Rc<dyn NeighborConnectionInterface>>>,
    /// (connection type, add) of every symmetric-connection change.
    pub(super) symmetric: RefCell<Vec<(i32, bool)>>,
    /// Length of every deal list handed to `set_local_deals`.
    pub(super) local_deals_set: RefCell<Vec<usize>>,
    pub(super) import_export_updates: Cell<u32>,
    pub(super) local_updates: Cell<u32>,
    pub(super) local_deals: RefCell<Vec<Rc<dyn NeighborDealInterface>>>,
}

impl RegionCity {
    pub(super) fn far_connection(&self, ty: i32, cell: (i32, i32), active: bool) -> Rc<FarConnection> {
        let c = Rc::new(FarConnection { ty, cell, active: Cell::new(active), holder: Rc::default() });
        self.far.borrow_mut().push(c.clone());
        c
    }
}

fn read_map(m: &RefCell<BTreeMap<i32, f64>>, k: i32) -> f64 {
    m.borrow().get(&k).copied().unwrap_or(0.0)
}

impl Object for RegionCity {}

impl FakeRegionalCityInterface for RegionCity {
    fn get_position(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.pos.get();
    }
    fn get_city_size(&self, x: &mut i32, z: &mut i32) {
        (*x, *z) = self.size.get();
    }
    fn get_established(&self) -> bool {
        self.established.get()
    }
    fn get_budget(&self) -> f64 {
        self.budget.get()
    }
    fn set_budget(&self, v: f64) {
        self.budget.set(v);
    }
    fn set_income(&self, v: f64) {
        self.income.set(v);
    }
    fn get_produced(&self, k: i32) -> f64 {
        read_map(&self.produced, k)
    }
    fn set_produced(&self, k: i32, v: f64) {
        self.produced.borrow_mut().insert(k, v);
    }
    fn get_demanded(&self, k: i32) -> f64 {
        read_map(&self.demanded, k)
    }
    fn set_demanded(&self, k: i32, v: f64) {
        self.demanded.borrow_mut().insert(k, v);
    }
    fn get_exported(&self, k: i32) -> f64 {
        read_map(&self.exported, k)
    }
    fn set_exported(&self, k: i32, v: f64) {
        self.exported.borrow_mut().insert(k, v);
    }
    fn get_imported(&self, k: i32) -> f64 {
        read_map(&self.imported, k)
    }
    fn set_imported(&self, k: i32, v: f64) {
        self.imported.borrow_mut().insert(k, v);
    }
    fn get_cost_per_unit(&self, k: i32) -> f64 {
        read_map(&self.cost_per_unit, k)
    }
    fn set_cost_per_unit(&self, k: i32, v: f64) {
        self.cost_per_unit.borrow_mut().insert(k, v);
    }
    fn find_connection(&self, ty: i32, x: i32, z: i32) -> Option<Rc<dyn NeighborConnectionInterface>> {
        self.far
            .borrow()
            .iter()
            .find(|c| c.ty == ty && c.cell == (x, z))
            .map(|c| c.clone() as Rc<dyn NeighborConnectionInterface>)
    }
    fn get_all_connections(&self, out: &mut Vec<Rc<dyn NeighborConnectionInterface>>) {
        out.clear();
        out.extend(self.links.borrow().iter().cloned());
    }
    fn change_symmetric_connection(&self, c: Option<&Rc<dyn NeighborConnectionInterface>>, add: bool) {
        let ty = c.map_or(-1, |c| c.get_type());
        self.symmetric.borrow_mut().push((ty, add));
    }
    fn set_local_deals(&self, deals: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        self.local_deals_set.borrow_mut().push(deals.len());
        true
    }
    fn get_local_deals(&self, out: &mut Vec<Rc<dyn NeighborDealInterface>>) -> bool {
        out.clear();
        out.extend(self.local_deals.borrow().iter().cloned());
        true
    }
    fn update_local_deals(&self) -> bool {
        self.local_updates.set(self.local_updates.get() + 1);
        true
    }
    fn update_import_export(&self) -> bool {
        self.import_export_updates.set(self.import_export_updates.get() + 1);
        true
    }
}

#[derive(Default)]
pub(super) struct Region {
    pub(super) cities: RefCell<Vec<Rc<RegionCity>>>,
    pub(super) reloads: Cell<u32>,
}

impl Object for Region {}

impl FakeRegionInterface for Region {
    fn get_city(&self, x: i32, z: i32) -> Option<Rc<dyn RegionalCityInterface>> {
        self.cities
            .borrow()
            .iter()
            .find(|c| {
                let (px, pz) = c.pos.get();
                let (sx, sz) = c.size.get();
                x >= px && x < px + sx && z >= pz && z < pz + sz
            })
            .map(|c| c.clone() as Rc<dyn RegionalCityInterface>)
    }
    fn reload_city(&self, _city: &mut Option<Rc<dyn RegionalCityInterface>>) {
        self.reloads.set(self.reloads.get() + 1);
    }
}

pub(super) struct App {
    pub(super) region: Rc<Region>,
    pub(super) current: Rc<RegionCity>,
}

impl Object for App {}

impl FakeApplicationInterface for App {
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        Some(self.region.clone())
    }
    fn get_regional_city(&self) -> Option<Rc<dyn RegionalCityInterface>> {
        Some(self.current.clone())
    }
}

// --- city services ------------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct City {
    pub(super) sim: RefCell<Option<Rc<dyn NeighborsSimulatorInterface>>>,
    pub(super) budget: RefCell<Option<Rc<dyn BudgetSimulatorInterface>>>,
    pub(super) history: RefCell<Option<Rc<dyn HistoryWarehouseInterface>>>,
    pub(super) clock: RefCell<Option<Rc<dyn SimulatorInterface>>>,
}

impl Object for City {}

impl FakeCityInterface for City {
    fn cell_count_x(&self) -> i32 {
        64
    }
    fn cell_count_z(&self) -> i32 {
        64
    }
    fn cell_center_to_position(&self, x: i32, z: i32, px: &mut f32, pz: &mut f32) {
        *px = (x.to_f32_lossy() + 0.5) * 16.0;
        *pz = (z.to_f32_lossy() + 0.5) * 16.0;
    }
    fn position_to_cell(&self, x: f32, z: f32, cx: &mut i32, cz: &mut i32) {
        *cx = (x / 16.0).floor().trunc_sat::<i32>();
        *cz = (z / 16.0).floor().trunc_sat::<i32>();
    }
    fn get_neighbors_simulator(&self) -> Option<Rc<dyn NeighborsSimulatorInterface>> {
        self.sim.borrow().clone()
    }
    fn get_budget_simulator(&self) -> Option<Rc<dyn BudgetSimulatorInterface>> {
        self.budget.borrow().clone()
    }
    fn get_history_warehouse(&self) -> Option<Rc<dyn HistoryWarehouseInterface>> {
        self.history.borrow().clone()
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        self.clock.borrow().clone()
    }
}

#[derive(Default)]
pub(super) struct Clock {
    pub(super) day: Cell<u32>,
    pub(super) agents: RefCell<Vec<i32>>,
    pub(super) agents_removed: Cell<u32>,
}

impl Object for Clock {}

impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(SharedDate::new_rc(self.day.get()))
    }
    fn add_agent(&self, _t: Option<&TargetRef>, index: i32, _name: &EngineString, _flags: u32) -> bool {
        self.agents.borrow_mut().push(index);
        true
    }
    fn remove_agent_by_target(&self, _t: Option<&TargetRef>) -> bool {
        self.agents_removed.set(self.agents_removed.get() + 1);
        true
    }
}

pub(super) struct LineItem(i64);

impl Object for LineItem {}

impl FakeLineItemInterface for LineItem {
    fn get_full_expenses(&self) -> i64 {
        self.0
    }
}

#[derive(Default)]
pub(super) struct Department {
    pub(super) expenses: Cell<i64>,
    pub(super) line: Cell<Option<i64>>,
}

impl Object for Department {}

impl FakeDepartmentBudgetInterface for Department {
    fn get_total_expenses(&self) -> i64 {
        self.expenses.get()
    }
    fn get_line_item(&self, id: u32) -> Option<Rc<dyn LineItemInterface>> {
        assert_eq!(id, POWER_LINE_ITEM, "the only line item the neighbors simulator reads");
        self.line.get().map(|v| Rc::new(LineItem(v)) as Rc<dyn LineItemInterface>)
    }
}

#[derive(Default)]
pub(super) struct Budget {
    pub(super) funds: Cell<i64>,
    pub(super) income: Cell<i64>,
    pub(super) departments: RefCell<BTreeMap<u32, Rc<Department>>>,
}

impl Budget {
    pub(super) fn department(&self, id: u32) -> Rc<Department> {
        self.departments.borrow_mut().entry(id).or_default().clone()
    }
}

impl Object for Budget {}

impl FakeBudgetSimulatorInterface for Budget {
    fn get_total_funds(&self) -> i64 {
        self.funds.get()
    }
    fn get_total_monthly_income(&self) -> i64 {
        self.income.get()
    }
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.departments.borrow().get(&id).map(|d| d.clone() as Rc<dyn DepartmentBudgetInterface>)
    }
}

#[derive(Default)]
pub(super) struct History {
    pub(super) records: RefCell<BTreeMap<u32, i32>>,
}

impl Object for History {}

impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, key: u32, value: i32) {
        self.records.borrow_mut().insert(key, value);
    }
}

#[derive(Default)]
pub(super) struct Power {
    pub(super) production: Cell<i32>,
    pub(super) requirement: Cell<i32>,
}

impl Object for Power {}

impl FakePowerSimulatorInterface for Power {
    fn get_monthly_production(&self) -> i32 {
        self.production.get()
    }
    fn get_monthly_requirement(&self) -> i32 {
        self.requirement.get()
    }
}

#[derive(Default)]
pub(super) struct Plumbing {
    pub(super) capacity: Cell<i32>,
    pub(super) demand: Cell<i32>,
}

impl Object for Plumbing {}

impl FakePlumbingSimulatorInterface for Plumbing {
    fn get_water_production_capacity(&self) -> i32 {
        self.capacity.get()
    }
    fn get_water_demand(&self) -> i32 {
        self.demand.get()
    }
}

#[derive(Default)]
pub(super) struct Pollution {
    pub(super) incinerators: Cell<i32>,
    pub(super) waste_to_energy: Cell<i32>,
    pub(super) recycled: Cell<u64>,
    pub(super) abducted: Cell<i32>,
    pub(super) garbage: Cell<u64>,
}

impl Object for Pollution {}

impl FakePollutionSimulatorInterface for Pollution {
    fn get_monthly_incinerator_capacity(&self) -> i32 {
        self.incinerators.get()
    }
    fn get_monthly_waste_to_energy_capacity(&self) -> i32 {
        self.waste_to_energy.get()
    }
    fn get_garbage_recycled_prev_month(&self) -> u64 {
        self.recycled.get()
    }
    fn get_garbage_abducted_prev_month(&self) -> i32 {
        self.abducted.get()
    }
    fn get_garbage_produced_prev_month(&self) -> u64 {
        self.garbage.get()
    }
}

#[derive(Default)]
pub(super) struct Landfill {
    pub(super) used: Cell<u32>,
    pub(super) total: Cell<u32>,
}

impl Object for Landfill {}

impl FakeLandfillDeveloperInterface for Landfill {
    fn get_landfill_usage(&self, used: &mut u32, total: &mut u32) {
        *used = self.used.get();
        *total = self.total.get();
    }
}

#[derive(Default)]
pub(super) struct Terrain {
    pub(super) altitude: Cell<f32>,
    pub(super) surface: Cell<f32>,
}

impl Object for Terrain {}

impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.altitude.get()
    }
    fn get_max_surface_level(&self, _x: u32, _z: u32) -> f32 {
        self.surface.get()
    }
}

impl FakeTerrainInterface for Terrain {}

// --- occupants and props ------------------------------------------------------------------------

pub(super) struct Network(pub(super) Vec<u32>);

impl Object for Network {}

impl FakeNetworkOccupantInterface for Network {
    fn is_of_type(&self, t: NetworkManager_eNetworkType) -> bool {
        self.0.contains(&t.0)
    }
}

pub(super) struct Pole {
    pub(super) preview: bool,
}

impl Object for Pole {}

impl FakePowerPoleOccupantInterface for Pole {
    fn is_preview(&self) -> bool {
        self.preview
    }
}

pub(super) struct Occupant {
    pub(super) ty: u32,
    pub(super) position: Cell<[f32; 3]>,
    pub(super) holder: Rc<Holder>,
    pub(super) network: Option<Rc<Network>>,
    pub(super) pole: Option<Rc<Pole>>,
}

impl Occupant {
    fn at(ty: u32, x: i32, z: i32, network: Option<Rc<Network>>, pole: Option<Rc<Pole>>) -> Rc<Occupant> {
        let position = [(x.to_f32_lossy() + 0.5) * 16.0, 0.0, (z.to_f32_lossy() + 0.5) * 16.0];
        Rc::new(Occupant { ty, position: Cell::new(position), holder: Rc::default(), network, pole })
    }
    pub(super) fn network_at(types: &[u32], x: i32, z: i32) -> Rc<Occupant> {
        Self::at(OCCUPANT_TYPE_NETWORK, x, z, Some(Rc::new(Network(types.to_vec()))), None)
    }
    pub(super) fn pole_at(preview: bool, x: i32, z: i32) -> Rc<Occupant> {
        Self::at(OCCUPANT_TYPE_POWER_POLE, x, z, None, Some(Rc::new(Pole { preview })))
    }
    /// A prop standing at the cell, with the connection marker set to `marker`.
    pub(super) fn prop_at(marker: bool, x: i32, z: i32) -> Rc<Occupant> {
        let o = Self::at(0, x, z, None, None);
        o.holder.set(PROP_CONNECTION_MARKER, V::B(marker));
        o
    }
    pub(super) fn occupant(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        let o: Rc<dyn OccupantInterface> = self.clone();
        framework::concrete_slot::publish_role(&o);
        o
    }
}

impl Object for Occupant {
    framework::interfaces! { Occupant { dyn OccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Occupant {
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.position.get();
    }
    fn set_position(&self, v: &[f32; 3]) {
        self.position.set(*v);
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn as_network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.network.clone().map(|n| n as Rc<dyn NetworkOccupantInterface>)
    }
    fn as_power_pole_occupant(&self) -> Option<Rc<dyn PowerPoleOccupantInterface>> {
        self.pole.clone().map(|p| p as Rc<dyn PowerPoleOccupantInterface>)
    }
}

pub(super) struct PropOccupant {
    pub(super) occupant: Rc<Occupant>,
    pub(super) orientation: Cell<i32>,
}

impl Object for PropOccupant {}

impl FakePropOccupantInterface for PropOccupant {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.occupant.occupant())
    }
    fn set_orientation(&self, v: i32) -> bool {
        self.orientation.set(v);
        true
    }
}

#[derive(Default)]
pub(super) struct PropManager {
    /// Props the city already holds.
    pub(super) existing: RefCell<Vec<Rc<Occupant>>>,
    pub(super) created: RefCell<Vec<(u32, Rc<PropOccupant>)>>,
    pub(super) added: Cell<u32>,
    pub(super) removed: Cell<u32>,
    pub(super) queried: RefCell<Vec<(i32, i32, i32, i32)>>,
}

impl Object for PropManager {}

impl FakePropManagerInterface for PropManager {
    fn create_prop(&self, id: u32, out: &mut Option<Rc<dyn PropOccupantInterface>>) -> bool {
        let p = Rc::new(PropOccupant { occupant: Occupant::at(0, 0, 0, None, None), orientation: Cell::new(-1) });
        self.created.borrow_mut().push((id, p.clone()));
        *out = Some(p);
        true
    }
    fn add_city_prop_occupant(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.added.set(self.added.get() + 1);
        true
    }
    fn get_city_props(&self, out: &mut Vec<Rc<dyn OccupantInterface>>, r: &GridRect<i32>) -> bool {
        self.queried.borrow_mut().push((r.x1, r.y1, r.x2, r.y2));
        for o in self.existing.borrow().iter() {
            out.push(o.occupant());
        }
        true
    }
    fn remove_prop_a(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.removed.set(self.removed.get() + 1);
        true
    }
}

#[derive(Default)]
pub(super) struct OccupantManager {
    pub(super) moved: Cell<u32>,
}

impl Object for OccupantManager {}

impl FakeOccupantManagerInterface for OccupantManager {
    fn move_occupant(&self, _o: Option<&Rc<dyn OccupantInterface>>, _post: bool) -> bool {
        self.moved.set(self.moved.get() + 1);
        true
    }
    fn release_occupant_list(&self, out: &mut Vec<Rc<dyn OccupantInterface>>) {
        out.clear();
    }
}

// --- message server -----------------------------------------------------------------------------

#[derive(Default)]
pub(super) struct Messages {
    /// (message, posted).
    pub(super) log: RefCell<Vec<(MessageRef, bool)>>,
    pub(super) subscribed: RefCell<Vec<u32>>,
    pub(super) unsubscribed: RefCell<Vec<u32>>,
}

impl Messages {
    pub(super) fn of(&self, id: u32) -> Vec<MessageRef> {
        self.log.borrow().iter().filter(|(m, _)| m.get_type() == id).map(|(m, _)| m.clone()).collect()
    }
    /// The non-zero statuses of the deal status reports, in order.
    pub(super) fn statuses(&self) -> Vec<u64> {
        self.of(MSG_NEIGHBOR_DEAL_STATUS).iter().map(|m| m.get_data(1)).filter(|s| *s != 0).collect()
    }
}

impl MessageServer2Interface for Messages {
    fn message_send(&self, m: &MessageRef) -> bool {
        self.log.borrow_mut().push((m.clone(), false));
        true
    }
    fn message_post(&self, m: &MessageRef, _to_front: bool) -> bool {
        self.log.borrow_mut().push((m.clone(), true));
        true
    }
    fn add_notification(&self, _t: &TargetRef, ty: u32) -> bool {
        self.subscribed.borrow_mut().push(ty);
        true
    }
    fn remove_notification(&self, _t: &TargetRef, ty: u32) -> bool {
        self.unsubscribed.borrow_mut().push(ty);
        true
    }
    fn general_message_post_to_target(&self, _m: &MessageRef, _t: &TargetRef) -> bool {
        unimplemented!("general_message_post_to_target")
    }
    fn cancel_general_message_posts_to_target(&self, _t: &TargetRef) -> bool {
        unimplemented!("cancel_general_message_posts_to_target")
    }
    fn on_tick(&self, _n: u32) -> bool {
        unimplemented!("on_tick")
    }
    fn get_message_queue_size(&self) -> u32 {
        unimplemented!("get_message_queue_size")
    }
    fn set_always_clear_queue_on_tick(&self, _b: bool) {
        unimplemented!("set_always_clear_queue_on_tick")
    }
}

// --- the world ----------------------------------------------------------------------------------

pub(super) struct World {
    pub(super) region: Rc<Region>,
    pub(super) here: Rc<RegionCity>,
    pub(super) city: Rc<City>,
    pub(super) messages: Rc<Messages>,
    pub(super) clock: Rc<Clock>,
    pub(super) budget: Rc<Budget>,
    pub(super) history: Rc<History>,
    pub(super) power: Rc<Power>,
    pub(super) plumbing: Rc<Plumbing>,
    pub(super) pollution: Rc<Pollution>,
    pub(super) landfill: Rc<Landfill>,
    pub(super) terrain: Rc<Terrain>,
    pub(super) props: Rc<PropManager>,
    pub(super) occupants: Rc<OccupantManager>,
    pub(super) tuning: Rc<Holder>,
    pub(super) sim: Rc<NeighborsSimulator>,
    _entered: Box<dyn Any>,
}

impl World {
    /// A fresh context holding the current city at region cell (4, 4) and an idle simulator.
    pub(super) fn new() -> World {
        let entered: Box<dyn Any> = Box::new(enter(Rc::new(Ctx::new())));
        let region: Rc<Region> = Rc::default();
        let here: Rc<RegionCity> = Rc::default();
        here.pos.set((4, 4));
        here.size.set((1, 1));
        here.established.set(true);
        region.cities.borrow_mut().push(here.clone());
        let city: Rc<City> = Rc::default();
        let messages: Rc<Messages> = Rc::default();
        let clock: Rc<Clock> = Rc::default();
        clock.day.set(TODAY);
        let budget: Rc<Budget> = Rc::default();
        let history: Rc<History> = Rc::default();
        let power: Rc<Power> = Rc::default();
        let plumbing: Rc<Plumbing> = Rc::default();
        let pollution: Rc<Pollution> = Rc::default();
        let landfill: Rc<Landfill> = Rc::default();
        let terrain: Rc<Terrain> = Rc::default();
        let props: Rc<PropManager> = Rc::default();
        let occupants: Rc<OccupantManager> = Rc::default();
        let tuning: Rc<Holder> = Rc::default();
        let sim = NeighborsSimulator::new();
        *sim.city.borrow_mut() = Some(city.clone() as Rc<dyn CityInterface>);
        *sim.tuning_exemplar.borrow_mut() = Some(Rc::new(Exemplar(tuning.clone())) as Rc<dyn ResExemplarInterface>);
        *city.sim.borrow_mut() = Some(sim.clone() as Rc<dyn NeighborsSimulatorInterface>);
        *city.budget.borrow_mut() = Some(budget.clone() as Rc<dyn BudgetSimulatorInterface>);
        *city.history.borrow_mut() = Some(history.clone() as Rc<dyn HistoryWarehouseInterface>);
        *city.clock.borrow_mut() = Some(clock.clone() as Rc<dyn SimulatorInterface>);

        let app = Rc::new(App { region: region.clone(), current: here.clone() });
        ctx().set_app(Some(app as Rc<dyn ApplicationInterface>));
        ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
        ctx().set_ms2(Some(messages.clone() as Rc<dyn MessageServer2Interface>));
        ctx().set_simulator(Some(clock.clone() as Rc<dyn SimulatorInterface>));
        ctx().set_budget_sim(Some(budget.clone() as Rc<dyn BudgetSimulatorInterface>));
        ctx().set_power_sim(Some(power.clone() as Rc<dyn PowerSimulatorInterface>));
        ctx().set_plumbing_sim(Some(plumbing.clone() as Rc<dyn PlumbingSimulatorInterface>));
        ctx().set_pollution_sim(Some(pollution.clone() as Rc<dyn PollutionSimulatorInterface>));
        ctx().set_landfill_developer(Some(landfill.clone() as Rc<dyn LandfillDeveloperInterface>));
        ctx().set_terrain(Some(terrain.clone() as Rc<dyn TerrainInterface>));
        ctx().set_prop_manager(Some(props.clone() as Rc<dyn PropManagerInterface>));
        ctx().set_occupant_manager(Some(occupants.clone() as Rc<dyn OccupantManagerInterface>));
        ctx().set_neighbors_sim(Some(sim.clone() as Rc<dyn NeighborsSimulatorInterface>));
        World {
            region,
            here,
            city,
            messages,
            clock,
            budget,
            history,
            power,
            plumbing,
            pollution,
            landfill,
            terrain,
            props,
            occupants,
            tuning,
            sim,
            _entered: entered,
        }
    }

    pub(super) fn add_city(&self, pos: (i32, i32), size: (i32, i32), established: bool) -> Rc<RegionCity> {
        let c: Rc<RegionCity> = Rc::default();
        c.pos.set(pos);
        c.size.set(size);
        c.established.set(established);
        self.region.cities.borrow_mut().push(c.clone());
        c
    }

    /// The established one-cell city west of the current one.
    pub(super) fn west(&self) -> Rc<RegionCity> {
        self.add_city((3, 4), (1, 1), true)
    }

    /// A connection of the current city, stored directly in the simulator's list.
    pub(super) fn connect(&self, ty: i32, cell: (i32, i32), region_cell: (i32, i32)) -> Rc<NeighborConnection> {
        let c = NeighborConnection::new();
        c.type_.set(ty);
        c.cell.set(cell);
        c.region_cell.set(region_cell);
        self.sim.connections.borrow_mut().push(c.clone() as Rc<dyn NeighborConnectionInterface>);
        c
    }

    /// A connection of type `ty` through the west edge at row 10, mirrored by an active one in `west`.
    pub(super) fn link_west(&self, west: &RegionCity, ty: i32) -> Rc<NeighborConnection> {
        west.far_connection(ty, (64, 10), true);
        self.connect(ty, (-1, 10), (3, 4))
    }

    /// Stores a deal with the west city in the simulator.
    pub(super) fn add_west_deal(&self, ty: u32, flags: i32) -> Rc<NeighborDeal> {
        let d = west_deal(ty, flags);
        self.sim.deals.borrow_mut().push(d.clone() as Rc<dyn NeighborDealInterface>);
        d
    }
}

/// A deal of the current city (4, 4) with the city at (3, 4).
pub(super) fn west_deal(ty: u32, flags: i32) -> Rc<NeighborDeal> {
    let d = NeighborDeal::new();
    d.type_.set(ty.cast_signed());
    d.other_cell.set((3, 4));
    d.city_cell.set((4, 4));
    d.flags.set(flags);
    d
}

pub(super) fn as_city(c: &Rc<RegionCity>) -> Rc<dyn RegionalCityInterface> {
    c.clone()
}

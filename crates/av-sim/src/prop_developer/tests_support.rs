//! Shared fixtures of the prop developer tests: a recording prop occupant and fakes of the
//! services the developer calls.
use super::*;
use ::av_lib::property::PropertyHolder;
use av_testkit::api::{
    FakeBuildingDevelopmentSimulatorInterface, FakeCityInterface, FakeLotConfigurationInterface,
    FakeLotDeveloperInterface, FakeLotInterface, FakeLotManager, FakeNetworkLotInterface,
    FakeNetworkLotManagerInterface, FakeOccupantInterface, FakePowerSimulatorInterface, FakePropManagerInterface,
    FakePropOccupantInterface, FakePropRequester, FakeZoneManagerInterface,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

/// A prop: one object that is both the occupant and the prop occupant, recording what is set on it.
pub(super) struct Prop {
    me: Weak<Prop>,
    pub holder: Rc<PropertyHolder>,
    pub kind: Cell<u32>,
    pub state: Cell<u32>,
    pub position: Cell<[f32; 3]>,
    pub lot_tag: Cell<Option<u32>>,
    /// Every `(mask, value)` timer state set, in order.
    pub timers: RefCell<Vec<(u32, bool)>>,
    pub time_range: Cell<Option<(f32, f32)>>,
    pub date_range: Cell<Option<(u32, u32, u8, u8)>>,
    pub chance: Cell<Option<u8>>,
    /// Every flag change: `(true, flag)` set, `(false, flag)` cleared.
    pub flags: RefCell<Vec<(bool, u32)>>,
}

impl Prop {
    pub fn new() -> Rc<Prop> {
        Prop::at(0.0, 0.0)
    }

    pub fn at(x: f32, z: f32) -> Rc<Prop> {
        let holder = PropertyHolder::new().into_rc();
        Rc::new_cyclic(|me| Prop {
            me: me.clone(),
            holder,
            kind: Cell::new(1),
            state: Cell::new(0),
            position: Cell::new([x, 0.0, z]),
            lot_tag: Cell::new(None),
            timers: RefCell::default(),
            time_range: Cell::new(None),
            date_range: Cell::new(None),
            chance: Cell::new(None),
            flags: RefCell::default(),
        })
    }

    pub fn occ(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        self.clone()
    }

    pub fn face(self: &Rc<Self>) -> PropOccupantRef {
        self.clone()
    }

    pub fn props(&self) -> &dyn PropertyHolderInterface {
        &*self.holder
    }
}

impl Object for Prop {
    framework::interfaces! { Prop { dyn OccupantInterface, dyn PropOccupantInterface, dyn Object } }
}

impl FakeOccupantInterface for Prop {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn as_prop_occupant(&self) -> Option<Rc<dyn PropOccupantInterface>> {
        self.me.upgrade().map(|p| p as Rc<dyn PropOccupantInterface>)
    }
    fn get_position(&self, out_position: &mut [f32; 3]) {
        *out_position = self.position.get();
    }
    fn set_position(&self, vector: &[f32; 3]) {
        self.position.set(*vector);
    }
    fn get_bounding_city_cells(&self, out_rect: &mut GridRect<i32>) {
        let p = self.position.get();
        let (x, z) = ((p[0] / 16.0).floor().trunc_sat::<i32>(), (p[2] / 16.0).floor().trunc_sat::<i32>());
        *out_rect = GridRect { x1: x, y1: z, x2: x, y2: z };
    }
    fn get_lot_tag(&self, out_lot_tag: &mut u32) -> bool {
        match self.lot_tag.get() {
            Some(t) => {
                *out_lot_tag = t;
                true
            }
            None => false,
        }
    }
    fn set_flag(&self, flag: u32) {
        self.flags.borrow_mut().push((true, flag));
    }
    fn clear_flag(&self, value: u32) {
        self.flags.borrow_mut().push((false, value));
    }
}

impl FakePropOccupantInterface for Prop {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        self.me.upgrade().map(|p| p as Rc<dyn OccupantInterface>)
    }
    fn get_prop_type(&self) -> u32 {
        self.kind.get()
    }
    fn set_state(&self, state: u32) {
        self.state.set(state);
    }
    fn get_state(&self) -> u32 {
        self.state.get()
    }
    fn set_time_of_day_range(&self, start_time: f32, end_time: f32) {
        self.time_range.set(Some((start_time, end_time)));
    }
    fn get_time_of_day_range(&self, out_start_time: &mut f32, out_end_time: &mut f32) {
        let (a, b) = self.time_range.get().expect("a range the test set");
        *out_start_time = a;
        *out_end_time = b;
    }
    fn set_simulator_date_range(&self, start_date: u32, duration: u32, start_month: u8, start_day: u8) {
        self.date_range.set(Some((start_date, duration, start_month, start_day)));
    }
    fn set_random_chance(&self, random_chance: u8) {
        self.chance.set(Some(random_chance));
    }
    fn set_prop_timer_state(&self, prop_timer_mask: PropOccupantPropTimerMask, prop_timer_state: bool) {
        self.timers.borrow_mut().push((prop_timer_mask.0, prop_timer_state));
    }
}

/// A power grid powering the listed cells.
#[derive(Default)]
pub(super) struct Power(pub RefCell<BTreeSet<(i32, i32)>>);

impl Power {
    pub fn of(cells: &[(i32, i32)]) -> Rc<Power> {
        Rc::new(Power(RefCell::new(cells.iter().copied().collect())))
    }
}

impl Object for Power {}
impl FakePowerSimulatorInterface for Power {
    fn is_powered(&self, x: i32, z: i32) -> bool {
        self.0.borrow().contains(&(x, z))
    }
}

/// A city of `cells` cells per side, 16 m wide, with an optional network lot manager.
pub(super) struct City {
    pub cells: i32,
    pub network: Option<Rc<Network>>,
}

impl City {
    pub fn of(cells: i32) -> Rc<City> {
        Rc::new(City { cells, network: None })
    }
}

impl Object for City {
    framework::interfaces! { City { dyn CityInterface, dyn Object } }
}
impl FakeCityInterface for City {
    fn cell_count_x(&self) -> i32 {
        self.cells
    }
    fn cell_count_z(&self) -> i32 {
        self.cells
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
    fn position_to_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        *out_x = (x / 16.0).floor().trunc_sat::<i32>();
        *out_z = (z / 16.0).floor().trunc_sat::<i32>();
    }
    fn get_network_lot_manager(&self) -> Option<Rc<dyn NetworkLotManagerInterface>> {
        self.network.clone().map(|n| n as Rc<dyn NetworkLotManagerInterface>)
    }
    fn get_simulator(&self) -> Option<Rc<dyn SimulatorInterface>> {
        None
    }
}

/// The prop manager: stored profiles, families and prop lists; removals are recorded by address.
#[derive(Default)]
pub(super) struct Props {
    pub profiles: BTreeMap<u32, PropOccupant_PropProfile>,
    pub families: BTreeMap<u32, Vec<u32>>,
    pub lots: RefCell<Vec<Rc<Prop>>>,
    pub streets: RefCell<Vec<Rc<Prop>>>,
    pub removed: RefCell<Vec<*const ()>>,
}

impl Props {
    /// Adds a valid prop type with a satisfaction id and a wealth byte.
    pub fn with(mut self, id: u32, satisfaction: u32, wealth: u8) -> Self {
        self.profiles.insert(
            id,
            PropOccupant_PropProfile { prop_1235345498: satisfaction, prop_m375187733: wealth, ..Default::default() },
        );
        self
    }

    pub fn was_removed(&self, p: &Rc<Prop>) -> bool {
        self.removed.borrow().contains(&Rc::as_ptr(p).cast::<()>())
    }
}

impl Object for Props {}
impl FakePropManagerInterface for Props {
    fn get_prop_profile(&self, value: u32) -> PropOccupant_PropProfile {
        self.profiles.get(&value).copied().unwrap_or_default()
    }
    fn is_prop_type_valid(&self, prop_type_valid: u32) -> bool {
        self.profiles.contains_key(&prop_type_valid)
    }
    fn get_prop_types_by_family(&self, out_values: &mut Vec<u32>, value: u32) -> i32 {
        let Some(f) = self.families.get(&value) else { return 0 };
        out_values.extend_from_slice(f);
        f.len().trunc::<i32>()
    }
    fn get_lot_props(
        &self,
        out_occupants: &mut Vec<Rc<dyn OccupantInterface>>,
        _lot: Option<&Rc<dyn LotInterface>>,
    ) -> bool {
        out_occupants.extend(self.lots.borrow().iter().map(Prop::occ));
        true
    }
    fn get_street_props(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>, _x: i32, _z: i32) -> bool {
        out_occupants.extend(self.streets.borrow().iter().map(Prop::occ));
        true
    }
    fn get_street_props_rect(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>, _rect: &GridRect<i32>) -> bool {
        out_occupants.extend(self.streets.borrow().iter().map(Prop::occ));
        true
    }
    fn remove_prop_a(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.removed.borrow_mut().push(Rc::as_ptr(occupant.expect("a prop")).cast::<()>());
        true
    }
}

pub(super) struct Config(pub Rc<Vec<Rc<LotConfigObject>>>);

impl Object for Config {}
impl FakeLotConfigurationInterface for Config {
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        self.0.clone()
    }
}

/// A lot configuration object of type `kind` with flags and a tag, offering the prop ids.
pub(super) fn place(kind: u8, flags: u8, tag: u32, ids: &[u32]) -> Rc<LotConfigObject> {
    Rc::new(LotConfigObject { kind, flags_1: flags, object_id: tag, ids: ids.to_vec(), ..Default::default() })
}

/// An occupied lot with a state, a wealth, an occupancy and configuration objects.
#[derive(Default)]
pub(super) struct Lot {
    pub state: u32,
    pub wealth: u32,
    pub occupancy: f32,
    pub livable: bool,
    pub objects: Vec<Rc<LotConfigObject>>,
}

impl Object for Lot {
    framework::interfaces! { Lot { dyn LotInterface, dyn Object } }
}
impl FakeLotInterface for Lot {
    fn get_state(&self) -> Lot_HabitationState {
        Lot_HabitationState(self.state)
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        BuildingOccupant_WealthType(self.wealth)
    }
    fn get_occupancy(&self) -> f32 {
        self.occupancy
    }
    fn is_in_livable_state(&self) -> bool {
        self.livable
    }
    fn get_building_type(&self, _use_configuration: bool) -> i32 {
        1
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        Some(Rc::new(Config(Rc::new(self.objects.clone()))))
    }
    fn get_location(&self, out_x: &mut i32, out_z: &mut i32) {
        (*out_x, *out_z) = (0, 0);
    }
    fn get_size(&self, out_width: &mut u8, out_depth: &mut u8) {
        (*out_width, *out_depth) = (1, 1);
    }
}

#[derive(Default)]
pub(super) struct Lots(pub BTreeMap<(i32, i32), Rc<Lot>>);

impl Lots {
    pub fn one(x: i32, z: i32, lot: Lot) -> Rc<Lots> {
        Rc::new(Lots(BTreeMap::from([((x, z), Rc::new(lot))])))
    }
}

impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, _include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.0.get(&(x, z)).map(|l| l.clone() as Rc<dyn LotInterface>)
    }
}

pub(super) struct NetworkLot;
impl Object for NetworkLot {}
impl FakeNetworkLotInterface for NetworkLot {
    fn get_lot_configuration_object_array(&self) -> Rc<Vec<Rc<LotConfigObject>>> {
        Rc::new(Vec::new())
    }
}

/// The network lot manager: a wealth for every cell, optionally a network lot everywhere, and the
/// prop creations asked of it.
#[derive(Default)]
pub(super) struct Network {
    pub wealth: u32,
    pub has_lot: bool,
    pub result: Option<Rc<Prop>>,
    pub created: RefCell<Vec<(u32, u32)>>,
}

impl Object for Network {}
impl FakeNetworkLotManagerInterface for Network {
    fn get_wealth_for_network(&self, _cx: i32, _cz: i32) -> u32 {
        self.wealth
    }
    fn get_network_lot(&self, _x: i32, _z: i32) -> Option<Rc<dyn NetworkLotInterface>> {
        self.has_lot.then(|| Rc::new(NetworkLot) as Rc<dyn NetworkLotInterface>)
    }
    fn create_prop(
        &self,
        _network_lot: Option<&Rc<dyn NetworkLotInterface>>,
        occupant_type: u32,
        prop_id: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        self.created.borrow_mut().push((occupant_type, prop_id));
        self.result.as_ref().map(Prop::occ)
    }
}

/// The lot developer: hands out one prop and records `(slot index, prop id)`.
pub(super) struct LotDeveloper {
    pub result: Rc<Prop>,
    pub created: RefCell<Vec<(u32, u32)>>,
}

impl Object for LotDeveloper {}
impl FakeLotDeveloperInterface for LotDeveloper {
    fn create_lot_prop(
        &self,
        _lot: Option<&Rc<dyn LotInterface>>,
        slot_index: u32,
        prop_variant: u32,
    ) -> Option<Rc<dyn OccupantInterface>> {
        self.created.borrow_mut().push((slot_index, prop_variant));
        Some(self.result.occ())
    }
}

pub(super) struct Bds(pub Rc<LotDeveloper>);
impl Object for Bds {}
impl FakeBuildingDevelopmentSimulatorInterface for Bds {
    fn get_lot_developer(&self) -> Option<Rc<dyn LotDeveloperInterface>> {
        Some(self.0.clone())
    }
}

pub(super) struct Zones(pub i32);
impl Object for Zones {}
impl FakeZoneManagerInterface for Zones {
    fn get_zone_type(&self, _x: i32, _y: i32) -> i32 {
        self.0
    }
}

/// A requester with a share and a satisfaction id; with `pick` it selects props itself and records
/// the candidates it was offered.
#[derive(Default)]
pub(super) struct Requester {
    pub share: i32,
    pub satisfaction: i32,
    pub pick: Option<u32>,
    pub offered: RefCell<Vec<Vec<u32>>>,
}

impl Object for Requester {}
impl FakePropRequester for Requester {
    fn get_requested_share(&self, _rect: &GridRect<i32>) -> i32 {
        self.share
    }
    fn get_requester_satisfaction_id(&self) -> i32 {
        self.satisfaction
    }
    fn uses_custom_prop_selector(&self) -> bool {
        self.pick.is_some()
    }
    fn select_prop(&self, values: &[u32], _cell_x: i32, _cell_z: i32) -> u32 {
        self.offered.borrow_mut().push(values.to_vec());
        self.pick.expect("a custom selector")
    }
}

/// A developer with a fixed random seed and no services.
pub(super) fn developer() -> Rc<PropDeveloper> {
    PropDeveloper::with_seed(1)
}

pub(super) fn requester(r: &Rc<Requester>) -> Rc<dyn PropRequester> {
    r.clone()
}

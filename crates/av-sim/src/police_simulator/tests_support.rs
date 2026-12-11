//! Stored-input fakes shared by the police and fire protection simulator tests: occupants over a real
//! property holder, a budget simulator with departments, a dated simulator, an automata manager and
//! a history warehouse. They only record calls and answer what a test seeded.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::property::{PropertyHelp, PropertyHolder};
use ::av_lib::sim_grid::{SimGrid, SimGridCity};
use av_iface::*;
use av_testkit::api::{
    FakeAutomataControllerManagerInterface, FakeBudgetSimulatorInterface, FakeDepartmentBudgetInterface,
    FakeDisasterLayerInterface, FakeHistoryWarehouseInterface, FakeLotInterface, FakeLotManager, FakeOccupantInterface,
    FakePropOccupantInterface, FakeSimulatorInterface,
};
use av_testkit::{FakeCity, World};
use framework::date::SharedDate;

/// A prop occupant with nothing of its own.
pub struct PropFace;
impl Object for PropFace {}
impl FakePropOccupantInterface for PropFace {}

/// An occupant over a real property holder.
pub struct Station {
    pub ty: u32,
    pub position: Cell<[f32; 3]>,
    pub holder: Rc<PropertyHolder>,
    pub is_prop: Cell<bool>,
}

impl Object for Station {}

impl FakeOccupantInterface for Station {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        Some(self.holder.clone())
    }
    fn get_type(&self) -> u32 {
        self.ty
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.position.get();
    }
    fn as_prop_occupant(&self) -> Option<Rc<dyn PropOccupantInterface>> {
        self.is_prop.get().then(|| Rc::new(PropFace) as Rc<dyn PropOccupantInterface>)
    }
}

impl Station {
    /// A building occupant at the world position (x, z).
    pub fn at(x: f32, z: f32) -> Rc<Station> {
        Rc::new(Station {
            ty: 0x2781_28a0,
            position: Cell::new([x, 0.0, z]),
            holder: PropertyHolder::new().into_rc(),
            is_prop: Cell::new(false),
        })
    }

    pub fn u32_prop(self: Rc<Self>, id: u32, v: u32) -> Rc<Self> {
        PropertyHelp::set_property_value_uint32(&*self.holder, id, v);
        self
    }

    pub fn i32_prop(self: Rc<Self>, id: u32, v: i32) -> Rc<Self> {
        PropertyHelp::set_property_value_sint32(&*self.holder, id, v);
        self
    }

    pub fn f32_prop(self: Rc<Self>, id: u32, v: f32) -> Rc<Self> {
        PropertyHelp::set_property_value_float32(&*self.holder, id, v);
        self
    }

    pub fn u32_list(self: Rc<Self>, id: u32, v: &[u32]) -> Rc<Self> {
        PropertyHelp::set_property_value_uint32_array(&*self.holder, id, v);
        self
    }

    pub fn read_u32(&self, id: u32) -> Option<u32> {
        let mut v = 0u32;
        PropertyHelp::get_property_value_uint32(&*self.holder, id, &mut v).then_some(v)
    }

    pub fn read_u32_list(&self, id: u32) -> Vec<u32> {
        let mut v = Vec::new();
        PropertyHelp::get_property_value_uint32_array(&*self.holder, id, &mut v);
        v
    }

    pub fn occ(self: &Rc<Self>) -> Rc<dyn OccupantInterface> {
        self.clone()
    }
}

/// The address of a property holder, to tell holders apart.
fn holder_addr(h: Option<&Rc<dyn PropertyHolderInterface>>) -> usize {
    h.map_or(0, |h| Rc::as_ptr(h).cast::<()>() as usize)
}

fn station_addr(s: &Rc<Station>) -> usize {
    Rc::as_ptr(&s.holder).cast::<()>() as usize
}

/// A department budget with a stored funding percentage; records the locally funded objects.
#[derive(Default)]
pub struct Dept {
    pub id: Cell<i32>,
    pub funding: Cell<f32>,
    pub local: RefCell<Vec<(usize, u32)>>,
    pub removed: RefCell<Vec<(usize, u32)>>,
    pub percent_set: RefCell<Vec<(usize, f32, u32)>>,
}

impl Object for Dept {
    framework::interfaces! { Dept { dyn DepartmentBudgetInterface, dyn Object } }
}

impl FakeDepartmentBudgetInterface for Dept {
    fn get_department_id(&self) -> i32 {
        self.id.get()
    }
    fn get_funding_percentage(&self) -> Percentage {
        Percentage(self.funding.get())
    }
    fn is_locally_funded_object_in_department(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
    ) -> bool {
        self.local.borrow().contains(&(holder_addr(property_holder), purpose))
    }
    fn add_locally_funded_object(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, value: u32) {
        self.local.borrow_mut().push((holder_addr(property_holder), value));
    }
    fn remove_locally_funded_object(&self, property_holder: Option<&Rc<dyn PropertyHolderInterface>>, value: u32) {
        self.removed.borrow_mut().push((holder_addr(property_holder), value));
    }
    fn set_local_funding_percent(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        percentage: &Percentage,
        local_funding_percent: u32,
    ) {
        self.percent_set.borrow_mut().push((holder_addr(property_holder), percentage.0, local_funding_percent));
    }
}

/// A budget simulator holding the budget items a test seeds, by occupant and purpose.
#[derive(Default)]
pub struct Budget {
    pub items: RefCell<Vec<(usize, u32, BudgetSimulator_BudgetItem)>>,
    pub departments: RefCell<Vec<Rc<Dept>>>,
}

impl Budget {
    pub fn department(&self, id: i32, funding: f32) -> Rc<Dept> {
        let d = Rc::new(Dept::default());
        d.id.set(id);
        d.funding.set(funding);
        self.departments.borrow_mut().push(d.clone());
        d
    }

    /// Gives `s` a budget item for `purpose` in the department `dept`.
    pub fn item(&self, s: &Rc<Station>, purpose: u32, dept: u32, local_funding: f32, cost: i64) {
        let it = BudgetSimulator_BudgetItem { department_id: dept, purpose, local_funding, cost, ..Default::default() };
        self.items.borrow_mut().push((station_addr(s), purpose, it));
    }
}

impl Object for Budget {}

impl FakeBudgetSimulatorInterface for Budget {
    fn get_budget_item_for_purpose(
        &self,
        property_holder: Option<&Rc<dyn PropertyHolderInterface>>,
        value: u32,
        out_budget_item: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        let a = holder_addr(property_holder);
        match self.items.borrow().iter().find(|(h, p, _)| *h == a && *p == value) {
            Some((_, _, it)) => {
                *out_budget_item = *it;
                true
            }
            None => false,
        }
    }
    fn get_department_budget(&self, id: u32) -> Option<Rc<dyn DepartmentBudgetInterface>> {
        self.departments
            .borrow()
            .iter()
            .find(|d| d.id.get().cast_unsigned() == id)
            .map(|d| d.clone() as Rc<dyn DepartmentBudgetInterface>)
    }
}

/// A simulator whose date is a stored day number.
#[derive(Default)]
pub struct Clock {
    pub day: Cell<u32>,
}

impl Object for Clock {}

impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(SharedDate::new_rc(self.day.get()))
    }
}

/// Records the occupant groups added (`true`) and removed (`false`).
#[derive(Default)]
pub struct Automata {
    pub calls: RefCell<Vec<(bool, String)>>,
}

impl Object for Automata {}

impl FakeAutomataControllerManagerInterface for Automata {
    fn add_controllers_from_occupant_group_by_name(
        &self,
        string: &EngineString,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
        _vector: Option<&[f32; 3]>,
    ) -> bool {
        self.calls.borrow_mut().push((true, string.as_str().to_string()));
        true
    }
    fn remove_controllers_from_occupant_group_by_name(
        &self,
        string: &EngineString,
        _occupant: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        self.calls.borrow_mut().push((false, string.as_str().to_string()));
        true
    }
}

/// A disaster layer with a stored "ongoing" flag.
#[derive(Default)]
pub struct Disasters {
    pub ongoing: Cell<bool>,
}

impl Object for Disasters {}

impl FakeDisasterLayerInterface for Disasters {
    fn is_a_disaster_ongoing(&self) -> bool {
        self.ongoing.get()
    }
}

/// Records the history values written.
#[derive(Default)]
pub struct History {
    pub records: RefCell<Vec<(u32, i32)>>,
}

impl Object for History {}

impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, history_key: u32, recorded_value: i32) {
        self.records.borrow_mut().push((history_key, recorded_value));
    }
}

/// A lot that has road access or not.
pub struct Lot {
    pub road: bool,
}

impl Object for Lot {}

impl FakeLotInterface for Lot {
    fn has_road_access(&self) -> bool {
        self.road
    }
}

/// A lot manager that answers the same lot for every occupant.
#[derive(Default)]
pub struct Lots {
    pub lot: RefCell<Option<Rc<Lot>>>,
}

impl Object for Lots {}

impl FakeLotManager for Lots {
    fn get_occupant_lot(&self, _occupant: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        self.lot.borrow().clone().map(|l| l as Rc<dyn LotInterface>)
    }
}

/// A city of 4x4 cells of 16 m, for the grids.
pub struct Cells;
impl SimGridCity for Cells {
    fn cell_count_x(&self) -> i32 {
        4
    }
    fn cell_count_z(&self) -> i32 {
        4
    }
    fn cell_width_x(&self) -> f32 {
        16.0
    }
    fn cell_width_z(&self) -> f32 {
        16.0
    }
}

/// An i16 grid over [`Cells`] with tracts of one cell.
pub fn grid_i16() -> Rc<dyn SimGridInterface<i16>> {
    let g = SimGrid::<i16>::new();
    g.set_tract_size_on(1, &Cells);
    g
}

/// The world of one test: a message bus, a dated city with an automata manager and a disaster
/// layer, the budget simulator, the history warehouse and the lot manager.
pub struct Setup {
    pub world: World,
    pub budget: Rc<Budget>,
    pub clock: Rc<Clock>,
    pub automata: Rc<Automata>,
    pub disasters: Rc<Disasters>,
    pub history: Rc<History>,
    pub lots: Rc<Lots>,
    pub city: Rc<dyn CityInterface>,
}

impl Setup {
    /// A world whose resource manager holds nothing, so tunables keep their built-in defaults.
    pub fn new() -> Setup {
        Setup::with(World::builder().no_resources())
    }

    pub fn with(builder: av_testkit::WorldBuilder) -> Setup {
        let budget = Rc::new(Budget::default());
        let clock = Rc::new(Clock::default());
        clock.day.set(1000);
        let automata = Rc::new(Automata::default());
        let disasters = Rc::new(Disasters::default());
        let history = Rc::new(History::default());
        let lots = Rc::new(Lots::default());
        let fake =
            FakeCity::new().with_size(64.0, 64.0).with_simulator(clock.clone()).with_disaster_layer(disasters.clone());
        *fake.automata_controllers.borrow_mut() = Some(automata.clone());
        let city: Rc<dyn CityInterface> = fake.rc();
        let world =
            builder.bus().city(city.clone()).history_warehouse(history.clone()).lot_manager(lots.clone()).build();
        Setup { world, budget, clock, automata, disasters, history, lots, city }
    }

    /// Ids of the messages posted or sent so far.
    pub fn sent_ids(&self) -> Vec<u32> {
        self.world.sent().iter().map(|s| s.id).collect()
    }
}

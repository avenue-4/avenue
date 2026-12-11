//! Behaviour tests of the fire disaster through the test facade only (docs/CONTRACT-TESTS.md): the real layer and fire classes, with fakes by interface for the city around them. Inventory: tests/BEHAVIOURS.md.
//! The world has no tuning exemplar (`no_resources`), so the fire uses the built-in defaults: stage thresholds 10 each, i.e. 10/20/30/40/50 after the prefix sums, spread chance 10, radii 0/3/5/7/9, and empty response curves (output 0: no fire protection effect, no cell flammability).

use av_api::msg::{self, MessageId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_testkit::api::*;
use av_testkit::original;

const CLSID_DISASTER_LAYER: u32 = 0x61f6_abf5;
const CLSID_FIRE_MANAGER: u32 = 0x69c1_718e;
/// The fire disaster's manager ID.
const FIRE_ID: u32 = 0x621c_da33;

/// The occupant type values that burn: the three the ignition check accepts.
const BUILDING: u32 = 0x2781_28a0;
const PROP: u32 = 0xa823_821e;
const FLORA: u32 = 0x7475_8926;
const NETWORK: u32 = 0xc772_bf98;

/// Flammability (Ignite: GetPropertyValue(0x29244db5, unsigned int&)).
const PROP_FLAMMABILITY: u32 = 0x2924_4db5;
/// "On fire" (Ignite: GetPropertyValue(0x69dbebe1, bool&); `SetTarget` sets it).
const PROP_ON_FIRE: u32 = 0x69db_ebe1;

/// History record of a fire that ended (`UpdatePhase`: RecordHistoryData(0x49d15b74, 1)).
const HISTORY_FIRES: u32 = 0x49d1_5b74;

#[derive(Default)]
struct History(RefCell<Vec<(u32, i32)>>);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn record_history_data(&self, history_kind: u32, amount: i32) {
        self.0.borrow_mut().push((history_kind, amount));
    }
}

#[derive(Default)]
struct Aura(Cell<u32>);
impl Object for Aura {}
impl FakeAuraSimulatorInterface for Aura {
    fn add_transient_effect_kind(&self, _x: f32, _z: f32, _k: AuraSimulator_TransientAuraEffect) {
        self.0.set(self.0.get() + 1);
    }
}

struct Grids(Rc<FakeGrid<u8>>);
impl Object for Grids {}
impl FakeFireProtectionSimulatorInterface for Grids {
    fn get_fire_protection_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}
impl FakeFlammabilitySimulatorInterface for Grids {
    fn get_flammability_grid(&self) -> Option<Rc<dyn SimGridInterface<u8>>> {
        Some(self.0.clone())
    }
}

struct Calm;
impl Object for Calm {}
impl FakeWeatherSimulatorInterface for Calm {
    fn get_ambient_wind(&self, out_wind: Option<&mut [f32; 2]>) -> f32 {
        if let Some(w) = out_wind {
            *w = [0.0, 0.0];
        }
        0.0
    }
}

/// No occupant stands on a lot (`GetOccupantLot` null), so a burnt building is removed outright.
struct NoLots;
impl Object for NoLots {}
impl FakeLotManager for NoLots {
    fn get_occupant_lot(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<dyn LotInterface>> {
        None
    }
}

struct Demolition;
impl Object for Demolition {}
impl FakeDemolitionInterface for Demolition {}

struct View;
impl Object for View {}
impl FakeView3DWinInterface for View {
    fn get_current_view_level(&self) -> i32 {
        1
    }
}

#[derive(Default)]
struct Flora(RefCell<Vec<Rc<dyn OccupantInterface>>>);
impl Object for Flora {}
impl FakeFloraSimulatorInterface for Flora {
    fn kill_flora_occupant(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        self.0.borrow_mut().extend(occupant.cloned());
        true
    }
}

#[derive(Default)]
struct Controllers(RefCell<Vec<String>>);
impl Object for Controllers {}
impl FakeAutomataControllerManagerInterface for Controllers {
    fn add_controllers_from_occupant_group_by_name(
        &self,
        group_name: &EngineString,
        _a1: Option<&Rc<dyn OccupantInterface>>,
        _a2: Option<&[f32; 3]>,
    ) -> bool {
        self.0.borrow_mut().push(group_name.as_str().to_string());
        true
    }
    fn remove_controllers(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> bool {
        true
    }
}

/// A 64x64 city with the real disaster layer and fire manager.
struct Fire {
    w: World,
    city: Rc<FakeCity>,
    sim: Rc<FakeSimulator>,
    om: Rc<FakeOccupantManager>,
    atm: Rc<FakeAnimationTickManager>,
    history: Rc<History>,
    effects: Rc<FakeEffectsManager>,
    flora: Rc<Flora>,
    controllers: Rc<Controllers>,
    layer: Rc<dyn DisasterLayerInterface>,
    manager: Rc<dyn DisasterManagerInterface>,
    // Named after the interface it holds; renaming would touch every use in the scenarios.
    #[allow(clippy::struct_field_names)]
    fire: Rc<dyn DisasterManagerFireInterface>,
}

impl Drop for Fire {
    /// The city shutdown while the World's context is still current: the fire instance's shutdown reads the city.
    fn drop(&mut self) {
        self.layer.shutdown();
        self.atm.targets.borrow_mut().clear();
    }
}

fn fire_world() -> Fire {
    let classes: Vec<Class> = av_disasters::CLASSES
        .iter()
        .filter(|c| c.clsid == CLSID_DISASTER_LAYER || c.clsid == CLSID_FIRE_MANAGER)
        .copied()
        .collect();
    let om = FakeOccupantManager::new().rc();
    let sim = FakeSimulator::new().rc();
    let effects = Rc::new(FakeEffectsManager::default());
    let controllers = Rc::new(Controllers::default());
    let city =
        FakeCity::new().with_size(1024.0, 1024.0).with_occupant_manager(om.clone()).with_simulator(sim.clone()).rc();
    *city.automata_controllers.borrow_mut() = Some(controllers.clone());
    *city.effects_manager.borrow_mut() = Some(effects.clone());
    let atm = FakeAnimationTickManager::rc();
    let history = Rc::new(History::default());
    let flora = Rc::new(Flora::default());
    let grids = Rc::new(Grids(FakeGrid::uniform(0)));
    let w = World::builder()
        .classes(&classes)
        .city(city.clone())
        .simulator(sim.clone())
        .occupant_manager(om.clone())
        .fire_protection_sim(grids.clone())
        .flammability_sim(grids)
        .aura_sim(Rc::new(Aura::default()))
        .history_warehouse(history.clone())
        .weather_sim(Rc::new(Calm))
        .lot_manager(Rc::new(NoLots))
        .demolition(Rc::new(Demolition))
        .effects_manager(effects.clone())
        .view3d(Rc::new(View))
        .flora_sim(flora.clone())
        .service::<dyn AnimationTickManagerInterface>(SERVICE_ANIMATION_TICK_MANAGER, atm.clone())
        .no_resources()
        .bus()
        .build();
    let layer = w.create::<dyn DisasterLayerInterface>(CLSID_DISASTER_LAYER).expect("cISC4DisasterLayer");
    *city.disaster_layer.borrow_mut() = Some(layer.clone());
    assert!(layer.init());
    let manager = layer.get_disaster_manager(FIRE_ID).expect("the layer's Init makes the fire manager");
    let fire = w.role::<dyn DisasterManagerFireInterface, _>(&manager).expect("cISC4DisasterManagerFire");
    Fire { w, city, sim, om, atm, history, effects, flora, controllers, layer, manager, fire }
}

impl Fire {
    /// A flammable occupant of `ty` on (x, z), in the city.
    fn occupant(&self, ty: u32, x: i32, z: i32, flammability: u32) -> Rc<FakeOccupant> {
        let o = FakeOccupant::at_cell(ty, x, z).with(PROP_FLAMMABILITY, FakeValue::Uint32(flammability));
        self.om.seed(o.occupant());
        o
    }

    /// The fire occupants the fire put in the city, as FireOccupantInterface.
    fn fires(&self) -> Vec<Rc<dyn FireOccupantInterface>> {
        self.om
            .occupants
            .borrow()
            .iter()
            .filter_map(framework::object::RoleLookup::role::<dyn FireOccupantInterface>)
            .collect()
    }

    fn fire_of(&self, target: &Rc<FakeOccupant>) -> Option<Rc<dyn FireOccupantInterface>> {
        let t: Rc<dyn OccupantInterface> = target.clone();
        self.fires()
            .into_iter()
            .find(|f| f.get_target().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(&x), Rc::as_ptr(&t))))
    }

    fn instance(&self) -> Rc<dyn DisasterInstanceFireInterface> {
        self.fire.get_fire_instance().expect("GetFireInstance")
    }

    fn posted(&self, id: u32) -> Vec<Sent> {
        self.w.sent().into_iter().filter(|s| s.id == id).collect()
    }
}

fn on_fire(o: &FakeOccupant) -> bool {
    o.holder.number(PROP_ON_FIRE) == Some(1.0)
}

/// Behaviour: the fire manager keeps one fire instance for the whole city. The layer's Init makes the manager, whose Init makes the instance. The instance initialises once, lists itself in the manager and subscribes to the two view messages its flames follow. An existing instance is reused; otherwise one is created and initialised.
/// Why: every fire of the city (flammability simulator, torch tool, arson) goes through this one instance; a second one would split the fire list and the disaster phase.
#[test]
fn the_fire_manager_keeps_one_instance() {
    let init = original!("cSC4DisasterManagerFire::Init", "Init makes the instance through FireInstance");
    let once = original!(
        "cSC4DisasterManagerFire::FireInstance",
        "an instance in the list (+0x38) is reused, else new + Init"
    );
    let listed = original!(
        "cSC4DisasterInstanceFire::Init",
        "AddInstanceToList on the layer's 0x621cda33 manager; AddNotification 0x06cdb65b, 0xa6b79602"
    );
    let f = fire_world();
    let ids: Vec<i32> = f.manager.get_instances().iter().map(|i| i.get_id()).collect();
    assert_eq!(ids, vec![FIRE_ID.cast_signed()], "{init}: {listed}");
    let a = f.instance();
    let b = f.instance();
    assert!(std::ptr::addr_eq(Rc::as_ptr(&a), Rc::as_ptr(&b)), "{once}");
    assert_eq!(f.manager.get_instances().len(), 1, "{once}");
    assert!(a.init(), "{listed}");
    assert_eq!(f.manager.get_instances().len(), 1, "a second Init does nothing: {listed}");
    assert_eq!(f.w.subscriptions(&a), vec![0x06cd_b65b, 0xa6b7_9602], "{listed}");
    assert!(!f.manager.attempt_disaster_start(), "no random fire start: cSC4DisasterManagerFire::AttemptDisasterStart");
}

/// Behaviour: "start a fire" at a cell sets its flammable building on fire. Starting a fire ignites every occupant of the cell and returns 0. A fire occupant goes into the city on the building, which is marked on fire and unremovable (removal flag 2) and gets the fire automata group. The ignition is announced, the fire's location is registered with the layer, and the disaster begins (the simulation is paused). The fire's phase becomes 1 and is announced with the fire ID, and its severity becomes 1. A transient aura effect plays on the fire, and the instance joins the animation ticks at priority 192.
/// Why: this is the fire the player sees: flames on the building, the fire trucks' target, the disaster bar and the paused simulation.
#[test]
fn starting_a_fire_at_a_cell_sets_its_building_on_fire() {
    let start = original!(
        "cSC4DisasterManagerFire::AttemptDisasterStart",
        "IgniteCell(x, z, false, false, 0) through slot +0x88; answers 0"
    );
    let ignite = original!(
        "cSC4DisasterInstanceFire::Ignite",
        "new fire occupant on the target, InsertOccupant, location registered, 0x49e3db1d posted"
    );
    let target = original!(
        "cSC4FireOccupant::SetTarget",
        "target on fire, SetRemovalFlags(2), a 0x278128a0 target gets the fire_occupant controllers"
    );
    let phase = original!(
        "cSC4DisasterInstanceFire::UpdatePhase",
        "first fire: DisasterHasBegun, AddTickableObject(192), phase 1, severity 1"
    );
    let posted = original!("cSC4DisasterInstanceFire::SetPhase", "posts 0xa9c7cab6 {0x621cda33, phase} on change");
    let f = fire_world();
    let house = f.occupant(BUILDING, 10, 12, 50);
    let neighbour = f.occupant(BUILDING, 11, 12, 50);
    f.w.clear_sent();

    assert!(!f.manager.attempt_disaster_start_at(10, 12), "{start}");
    let fires = f.fires();
    assert_eq!(fires.len(), 1, "one fire, on the cell's building only: {ignite}");
    assert!(f.fire_of(&house).is_some(), "{ignite}");
    assert!(f.fire_of(&neighbour).is_none(), "{ignite}");
    assert_eq!(f.instance().get_fire_count(), 1, "{ignite}");
    assert_ne!(fires[0].get_family(), 0, "a family is drawn when none is given: {ignite}");
    assert!(on_fire(&house) && !on_fire(&neighbour), "{target}");
    assert_eq!(house.removal_flags.get(), 2, "{target}");
    assert_eq!(*f.controllers.0.borrow(), vec!["fire_occupant".to_string()], "{target}");

    let ign = f.posted(<msg::FireIgnition as MessageId>::ID);
    assert_eq!(ign.len(), 1, "{ignite}");
    let fire_occ = fires[0].role::<dyn OccupantInterface>().expect("the fire is an occupant");
    assert_eq!(ign[0].data(1), Rc::as_ptr(&fire_occ).cast::<()>() as u64, "data1 = the fire occupant: {ignite}");
    assert_eq!(ign[0].data(2), 1, "ignited: {ignite}");
    assert_eq!(f.layer.get_disaster_location_count(), 1, "{ignite}");

    assert_eq!(f.posted(<msg::DisasterBegun as MessageId>::ID).len(), 1, "{phase}");
    assert_eq!(f.sim.emergency_pauses.get(), 1, "{phase}");
    let phases: Vec<(u64, u64)> =
        f.posted(<msg::DisasterPhase as MessageId>::ID).iter().map(|s| (s.data(1), s.data(2))).collect();
    assert_eq!(phases, vec![(u64::from(FIRE_ID), 1)], "{posted}");
    let severity: Vec<u64> = f.posted(<msg::FireSeverity as MessageId>::ID).iter().map(|s| s.data(1)).collect();
    assert_eq!(severity, vec![1], "{phase}");
    assert_eq!(f.atm.priorities(), vec![0xc0], "{phase}");
    assert_eq!(f.instance().role::<dyn DisasterInstance>().map(|i| i.get_phase()), Some(1), "{phase}");
}

/// Behaviour: only a flammable building, flora or prop catches fire; a network tile or an occupant with flammability 0 does not. While the simulation is paused by the player (and not by an emergency), a fire that is not forced does not start. A building already on fire does not get a second fire; a forced ignition of it feeds the fire instead (counter + 1).
/// Why: roads and pipes never burn, the pause button stops new fires, and a burning building is not lit twice (each fire is a dispatch target and a disaster location).
#[test]
fn only_flammable_buildings_flora_and_props_catch_fire() {
    let types = original!("cSC4DisasterInstanceFire::Ignite", "only types 0xa823821e, 0x74758926, 0x278128a0 burn");
    let flammable = original!("cSC4DisasterInstanceFire::Ignite", "flammability 0x29244db5 of 0 answers 0");
    let paused = original!("cSC4DisasterInstanceFire::Ignite", "not forced: paused (not emergency) answers 0");
    let burning =
        original!("cSC4DisasterInstanceFire::Ignite", "on fire: not forced 0; forced, the fire's counter + 1");
    let f = fire_world();
    let road = f.occupant(NETWORK, 1, 1, 50);
    let wet = f.occupant(BUILDING, 2, 1, 0);
    let tree = f.occupant(FLORA, 3, 1, 50);
    let bench = f.occupant(PROP, 4, 1, 50);
    let inst = f.instance();
    assert!(!inst.ignite_cell(1, 1, false, false, 0), "{types}");
    assert!(!inst.ignite_cell(2, 1, false, false, 0), "{flammable}");
    assert!(f.fire_of(&road).is_none() && f.fire_of(&wet).is_none());
    assert!(inst.ignite_cell(3, 1, false, false, 0), "{types}");
    assert!(inst.ignite_cell(4, 1, false, false, 0), "{types}");
    assert!(f.fire_of(&tree).is_some() && f.fire_of(&bench).is_some(), "{types}");

    let house = f.occupant(BUILDING, 5, 1, 50);
    f.sim.paused.set(true);
    assert!(!inst.ignite_cell(5, 1, false, false, 0), "{paused}");
    f.sim.emergency_paused.set(true);
    assert!(inst.ignite_cell(5, 1, false, false, 0), "an emergency pause lets it burn: {paused}");
    f.sim.paused.set(false);
    f.sim.emergency_paused.set(false);

    let n = inst.get_fire_count();
    let counter = f.fire_of(&house).expect("fire").get_counter();
    assert!(!inst.ignite_cell(5, 1, false, false, 0), "{burning}");
    assert_eq!(inst.get_fire_count(), n, "{burning}");
    assert!(inst.ignite_cell(5, 1, false, true, 0), "{burning}");
    assert_eq!(inst.get_fire_count(), n, "{burning}");
    assert_eq!(f.fire_of(&house).expect("fire").get_counter(), counter + 1, "{burning}");
}

/// Behaviour: a forced ignition starts the fire at the first stage threshold (10 with the default tuning; half of it when the target's maximum stage is below 2).
/// Why: an arson or a fire spread by the torch tool starts visibly burning instead of smouldering at 0.
#[test]
fn a_forced_fire_starts_at_the_first_stage_threshold() {
    let forced =
        original!("cSC4DisasterInstanceFire::Ignite", "forced: SetCounter(threshold 0), halved when GetMaxStage < 2");
    const PROP_MAX_FIRE_STAGE: u32 = 0x49be_da31;
    let f = fire_world();
    let house = f.occupant(BUILDING, 7, 7, 50);
    let shed = f.occupant(BUILDING, 8, 7, 50).with(PROP_MAX_FIRE_STAGE, FakeValue::Uint32(1));
    let inst = f.instance();
    assert!(inst.ignite_cell(7, 7, false, true, 0));
    assert!(inst.ignite_cell(8, 7, false, true, 0));
    assert_eq!(f.fire_of(&house).expect("fire").get_counter(), 10, "{forced}");
    assert_eq!(f.fire_of(&shed).expect("fire").get_counter(), 5, "{forced}");
    assert_eq!(f.fire_of(&shed).expect("fire").get_max_stage(), 1, "cSC4FireOccupant::SetTarget reads 0x49beda31");
}

/// Behaviour: on its first animation tick after the ignition, an unprotected, unhosed fire grows by one. The tick also reports the ignitions since the last report (non-flora and flora counts). The next tick, with nothing new, reports nothing. A second update inside the same second does not grow the fire.
/// Why: fires grow on a one-second clock; the news ticker and the fire advisor read the counts.
#[test]
fn an_unprotected_fire_grows_by_one_per_update() {
    let update = original!(
        "cSC4DisasterInstanceFire::Update",
        "UpdateAllFires once the timer reaches +0x14c, then +0x14c += 1000; 0x49d15b73 {+0x154, +0x158}"
    );
    let grow = original!("cSC4DisasterInstanceFire::UpdateFire", "no protection and not hosed: counter + 1");
    let counts = original!(
        "cSC4DisasterInstanceFire::Ignite",
        "flora counts in +0x158, every other type but 0xa823821e in +0x154"
    );
    let f = fire_world();
    let house = f.occupant(BUILDING, 20, 20, 50);
    let tree = f.occupant(FLORA, 21, 20, 50);
    let bench = f.occupant(PROP, 22, 20, 50);
    let inst = f.instance();
    for x in 20..23 {
        assert!(inst.ignite_cell(x, 20, false, false, 0));
    }
    assert_eq!(f.fire_of(&house).expect("fire").get_counter(), 0);
    f.w.clear_sent();
    f.atm.tick(33);
    assert_eq!(f.fire_of(&house).expect("fire").get_counter(), 1, "{grow}");
    assert_eq!(f.fire_of(&tree).expect("fire").get_counter(), 1, "{grow}");
    assert_eq!(f.fire_of(&bench).expect("fire").get_counter(), 1, "{grow}");
    let reported: Vec<(u64, u64)> =
        f.posted(<msg::FireCounts as MessageId>::ID).iter().map(|s| (s.data(1), s.data(2))).collect();
    assert_eq!(reported, vec![(1, 1)], "the building in +0x154, the tree in +0x158, the prop in neither: {counts}");
    f.w.clear_sent();
    f.atm.tick(33);
    assert!(f.posted(<msg::FireCounts as MessageId>::ID).is_empty(), "{update}");
    assert_eq!(f.fire_of(&house).expect("fire").get_counter(), 1, "{update}");
}

/// Puts this test's thread on the virtual SDL clock at `start_ms`, and back on the real clock when dropped.
struct VirtualClock;

impl VirtualClock {
    fn at(start_ms: u32) -> Self {
        framework::clock::install_virtual(start_ms);
        VirtualClock
    }
}

impl Drop for VirtualClock {
    fn drop(&mut self) {
        framework::clock::uninstall_virtual();
    }
}

/// Behaviour: the fire instance's update clock starts running when the instance initialises, so fire updates
/// keep coming once a second. A lone fire with no fire protection and no hosing grows by one at each update
/// until it reaches its building's last stage and burns the building down. The update after that ends the fire
/// disaster and lifts the emergency pause.
/// Why: a disaster holds the simulation date until it ends. With the fire clock stopped, every fire got its
/// first update and never another, so no fire burned out or went out, and after a meteor, a volcano or a
/// tornado lit one the city date never moved again.
#[test]
fn an_unattended_fire_burns_out_and_ends_the_disaster() {
    // Declared before the world so it is dropped after it: the world's shutdown still reads the clock.
    let _clock = VirtualClock::at(10_000);
    let f = fire_world();
    let house = f.occupant(BUILDING, 50, 50, 50);
    let inst = f.instance();
    assert!(inst.ignite_cell(50, 50, false, false, 0));
    let fire = f.fire_of(&house).expect("fire");
    assert_eq!(f.sim.emergency_pauses.get(), 1, "the fire pauses the simulation");

    f.atm.tick(33);
    assert_eq!(fire.get_counter(), 1, "the first update grows the fire");
    f.atm.tick(33);
    assert_eq!(fire.get_counter(), 1, "no second update inside the same second");
    framework::clock::advance_ms(1_000);
    f.atm.tick(33);
    assert_eq!(fire.get_counter(), 2, "a second later the next update grows it again");

    let mut seconds = 0;
    while f.layer.is_a_disaster_ongoing() && seconds < 120 {
        framework::clock::advance_ms(1_000);
        f.atm.tick(33);
        seconds += 1;
    }
    assert_eq!(inst.get_fire_count(), 0, "the fire burned its building down");
    assert!(!f.layer.is_a_disaster_ongoing(), "the end of the last fire ends the disaster");
    assert_eq!(f.sim.emergency_resumes.get(), 1, "the simulation date runs again");
}

/// Behaviour: hosing a cell lowers each of its fires by the amount; a fire at or below the amount drops to 0 and starts going out. `ExtinguishCell` always answers true.
/// Why: the fire trucks and the firefighting helicopter call this every time they spray; the counter is what stage (and flames) the fire shows.
#[test]
fn hosing_a_cell_lowers_its_fires() {
    let hose = original!(
        "cSC4DisasterInstanceFire::ExtinguishCell",
        "counter > amount: counter - amount; else 0 and ExtinguishFire; true"
    );
    let f = fire_world();
    let house = f.occupant(BUILDING, 30, 30, 50);
    let inst = f.instance();
    assert!(inst.ignite_cell(30, 30, false, true, 0));
    let fire = f.fire_of(&house).expect("fire");
    assert_eq!(fire.get_counter(), 10);
    assert!(inst.extinguish_cell(30, 30, 3), "{hose}");
    assert_eq!(fire.get_counter(), 7, "{hose}");
    assert!(inst.extinguish_cell(30, 30, 7), "{hose}");
    assert_eq!(fire.get_counter(), 0, "{hose}");
    assert!(inst.extinguish_cell(31, 30, 5), "a cell without fire: {hose}");
}

/// Behaviour: a fire whose building left the city dies at its next update. The ignition is withdrawn (sent with data 0), the fire occupant leaves the city and its location is unregistered from the layer. At the update after that, the fire disaster is over: severity 0, phase 3, a fire recorded in the city history, the disaster ends (the simulation resumes) and the instance leaves the ticks.
/// Why: a demolished or bulldozed building must not keep burning, and the end of the last fire unpauses the game and is counted in the city's fire history graph.
#[test]
fn the_last_fire_dying_ends_the_disaster() {
    let kill = original!(
        "cSC4DisasterInstanceFire::KillFire",
        "0x49e3db1d {fire, 0}, location unregistered, RemoveOccupant(fire)"
    );
    let gone = original!("cSC4DisasterInstanceFire::UpdateFire", "a target without flag 1 is KillFire'd");
    let end = original!(
        "cSC4DisasterInstanceFire::UpdatePhase",
        "no fires in phase 1: severity 0, phase 3, DisasterHasEnded, history 0x49d15b74 += 1, ATM removed"
    );
    let f = fire_world();
    let house = f.occupant(BUILDING, 40, 40, 50);
    let inst = f.instance();
    assert!(inst.ignite_cell(40, 40, false, false, 0));
    let fire_occ = f.fire_of(&house).expect("fire").role::<dyn OccupantInterface>().expect("occupant");
    house.flags.set(0);
    f.w.clear_sent();
    f.atm.tick(33);
    assert_eq!(inst.get_fire_count(), 0, "{gone}");
    let ign: Vec<(u64, u64)> =
        f.posted(<msg::FireIgnition as MessageId>::ID).iter().map(|s| (s.data(1), s.data(2))).collect();
    assert_eq!(ign, vec![(Rc::as_ptr(&fire_occ).cast::<()>() as u64, 0)], "{kill}");
    assert!(f.om.removed.borrow().iter().any(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&fire_occ))), "{kill}");
    assert_eq!(f.layer.get_disaster_location_count(), 0, "{kill}");
    assert!(f.posted(<msg::DisasterEnded as MessageId>::ID).is_empty(), "the phase ends at the next update: {end}");

    f.w.clear_sent();
    f.atm.tick(33);
    let phases: Vec<u64> = f.posted(<msg::DisasterPhase as MessageId>::ID).iter().map(|s| s.data(2)).collect();
    assert_eq!(phases, vec![3], "{end}");
    let severity: Vec<u64> = f.posted(<msg::FireSeverity as MessageId>::ID).iter().map(|s| s.data(1)).collect();
    assert_eq!(severity, vec![0], "{end}");
    assert_eq!(*f.history.0.borrow(), vec![(HISTORY_FIRES, 1)], "{end}");
    assert_eq!(f.posted(<msg::DisasterEnded as MessageId>::ID).len(), 1, "{end}");
    assert_eq!(f.sim.emergency_resumes.get(), 1, "{end}");
    assert!(f.atm.priorities().is_empty(), "{end}");
    assert!(!f.layer.is_a_disaster_ongoing(), "{end}");
}

/// Behaviour: a quick burn marks every burnable occupant of the cell. At the next update each is burnt down, at most 5 per update: a building or prop gets the "`burndown_building`" effect and, standing on no lot, is removed from the city. Flora gets "`burndown_flora`" and "`fire_flora_scorch`" and is killed by the flora simulator. A cell with nothing to burn answers false.
/// Why: the meteor and the volcano's lava burn what they hit at once instead of starting fires.
#[test]
fn a_quick_burn_destroys_the_cell_at_the_next_update() {
    let quick = original!(
        "cSC4DisasterInstanceFire::QuickBurnCell",
        "the cell's flora/prop/building occupants go to the toast list; none, false"
    );
    let toast = original!(
        "cSC4DisasterInstanceFire::ToastOccupant",
        "burn-down effect; flora KillFloraOccupant; a building without lot RemoveOccupant"
    );
    let f = fire_world();
    let house = f.occupant(BUILDING, 50, 50, 50);
    let tree = f.occupant(FLORA, 51, 50, 50);
    let road = f.occupant(NETWORK, 52, 50, 50);
    let inst = f.instance();
    assert!(!inst.quick_burn_cell(52, 50), "a road is not burnable: {quick}");
    assert!(!inst.quick_burn_cell(53, 50), "{quick}");
    // Update runs on the animation ticks, which the instance joins while a fire burns; a fire elsewhere keeps it ticking.
    let _elsewhere = f.occupant(BUILDING, 60, 60, 50);
    assert!(inst.ignite_cell(60, 60, false, false, 0));
    assert!(inst.quick_burn_cell(50, 50), "{quick}");
    assert!(inst.quick_burn_cell(51, 50), "{quick}");
    assert!(f.om.removed.borrow().is_empty(), "nothing burns before the update: {quick}");
    f.atm.tick(33);
    let house_occ = house.occupant();
    assert!(f.om.removed.borrow().iter().any(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&house_occ))), "{toast}");
    assert_eq!(f.flora.0.borrow().len(), 1, "{toast}");
    let fx = f.effects.requested.borrow().clone();
    assert!(fx.contains(&"burndown_building".to_string()), "{toast}: {fx:?}");
    assert!(fx.contains(&"burndown_flora".to_string()), "{toast}: {fx:?}");
    assert!(fx.contains(&"fire_flora_scorch".to_string()), "{toast}: {fx:?}");
    assert_eq!(f.om.removed.borrow().len(), 1, "the flora is killed, not removed: {toast}");
    drop((tree, road));
}

/// Behaviour: a radius ignition burns the occupants within `inner` cells of the cell's centre down outright and sets those within `outer` cells on fire, all of one fire family. The search area is clamped to the city. Farther ones are not touched.
/// Why: the meteor strike and the UFO's beam leave a burnt crater ringed by fires.
#[test]
fn a_radius_ignition_burns_the_core_and_lights_the_ring() {
    let radius = original!(
        "cSC4DisasterInstanceFire::IgniteCellRadius",
        "distance < inner * width: toast; < outer * width: Ignite with one family"
    );
    let f = fire_world();
    let core = f.occupant(BUILDING, 30, 10, 50);
    let ring = f.occupant(BUILDING, 32, 10, 50);
    let ring2 = f.occupant(FLORA, 30, 8, 50);
    let far = f.occupant(BUILDING, 34, 10, 50);
    let inst = f.instance();
    assert!(inst.ignite_cell_radius(30, 10, 1, 3), "{radius}");
    assert!(f.fire_of(&core).is_none(), "{radius}");
    let (a, b) = (f.fire_of(&ring).expect("ring fire"), f.fire_of(&ring2).expect("ring fire"));
    assert_eq!(a.get_family(), b.get_family(), "{radius}");
    assert!(f.fire_of(&far).is_none(), "{radius}");
    f.atm.tick(33);
    let core_occ = core.occupant();
    assert!(f.om.removed.borrow().iter().any(|o| std::ptr::addr_eq(Rc::as_ptr(o), Rc::as_ptr(&core_occ))), "{radius}");
    let _ = &f.city;
}

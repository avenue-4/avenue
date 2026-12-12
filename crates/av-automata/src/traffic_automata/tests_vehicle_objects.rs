//! The vehicle `ObjectChanged` call sites of the traffic manager, driven through the real spawn
//! (`spawn_automaton`, the visible-area fill) and the real removal (`remove_automaton`) on a small fake city:
//! one road with one lane and a path, a recording automata manager that makes the automata and hands removals back
//! to the traffic manager, and a native mod installed in the site. The helper itself is tested in `mod_hooks`; these
//! tests pin where the traffic manager calls it.
use super::*;
use crate::automata::AutomataTuningParams;
use crate::mod_hooks::tests::vehicle_objects::{Buses, Lots, journal, with_mod};
use av_iface::*;
use avenue_mod_api::registrar::ObjectHandlerSpec;
use avenue_mod_api::{Flow, Hook, Hooks, ObjectChangeEvent, ObjectKind, Registrar, SimHost, VehicleSpawnEvent};
use framework::random::RandomSuper;
use std::cell::{Cell, Ref, RefMut};

/// The default automata group of the fake manager (the group layer 1 spawns).
const GROUP: u32 = 0x4001;
/// The road's lot cell; the path starts at (40, 0, 72), cell (2, 4).
const CELL: (i32, i32) = (2, 4);

/// The occupant behind the road: its bounding cells are the one cell [`CELL`].
struct Occ;
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_bounding_city_cells(&self, out: &mut GridRect<i32>) {
        *out = GridRect { x1: CELL.0, y1: CELL.1, x2: CELL.0, y2: CELL.1 };
    }
}

/// The road's path information: one lane, and every key finds a path starting at (40, 0, 72).
struct Paths;
impl Object for Paths {}
impl FakePathInfoInterface for Paths {
    fn get_lane_count(&self, _path_type: PathInfoPathType, _entry: u8, _exit: u8) -> i32 {
        1
    }
    fn get_path_by_key(&self, _key: u32, _out: Option<&mut f32>) -> Option<PathInfoPath> {
        Some(path())
    }
    fn get_random_path_wildcard(
        &self,
        _path_type: PathInfoPathType,
        _entry: u8,
        _exit: u8,
        _rng: &mut RandomSuper,
        key: Option<&mut u32>,
        _distance: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        if let Some(key) = key {
            *key = 0x0100_0000;
        }
        Some(path())
    }
}

/// The one path of the road: it starts at (40, 0, 72).
fn path() -> PathInfoPath {
    PathInfoPath { points: vec![Vector3 { x: 40.0, y: 0.0, z: 72.0 }], ..PathInfoPath::default() }
}

/// A road every edge connects to.
struct Road {
    occupant: Rc<dyn OccupantInterface>,
    paths: Rc<dyn PathInfoInterface>,
}
impl Object for Road {}
impl FakeNetworkOccupantInterface for Road {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(self.occupant.clone())
    }
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        Some(self.paths.clone())
    }
    fn path_connection_exists(&self, _path_type: PathInfoPathType, _entry: u8, _exit: u8) -> i32 {
        1
    }
}

/// The tile the spawn is handed (it reads nothing from it).
struct Tile;
impl TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        unreachable!()
    }
    fn automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        unreachable!()
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!()
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!()
    }
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        unreachable!()
    }
}

/// The occupant face of every car: a traffic automaton's occupant type.
struct CarOcc;
impl Object for CarOcc {}
impl FakeOccupantInterface for CarOcc {
    fn get_type(&self) -> u32 {
        0xc7cc_75f1
    }
}

/// A car the manager made: its group and start point, and how many times a mod site read them.
struct Car {
    group: u32,
    at: Vector3,
    reads: Cell<u32>,
}
impl Object for Car {}
impl FakeAutomatonInterface for Car {
    fn get_automata_group(&self) -> u32 {
        self.reads.set(self.reads.get() + 1);
        self.group
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        self.reads.set(self.reads.get() + 1);
        *out = [self.at.x, self.at.y, self.at.z];
    }
    fn set_opacity(&self, _start: f32, _end: f32) {}
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        Some(Rc::new(CarOcc))
    }
}

/// The traffic face of every car: its trip starts or fails as the test says.
struct Trip {
    starts: Cell<bool>,
}
impl FakeTrafficAutomatonOps for Trip {
    fn set_populate_layer(&self, _layer: u32) {}
    fn set_cell_lifespan(&self, _v: u8) {}
    fn start_trip(&self, _occ: Option<&Rc<dyn NetworkOccupantInterface>>, _key: u32, _b: bool) -> bool {
        self.starts.get()
    }
}

/// The automata manager the traffic manager calls back: one exemplar, the cars it made, and removals handed to the
/// traffic manager (as the game's manager does).
struct Mgr {
    traffic: RefCell<Weak<TrafficAutomataManager>>,
    made: RefCell<Vec<Rc<Car>>>,
}
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {
    fn choose_random_exemplar(
        &self,
        _group: u32,
        _layer: AutomataManager_PopulateLayer,
        _x: i32,
        _z: i32,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        Some(Rc::new(AutomataManagerExemplarData {
            filter_a: 0,
            filter_b: 0,
            filter_c: 0,
            layer_mask: 0,
            model_key: PersistResourceKey { type_id: 1, group_id: 2, instance_id: 3 },
            name: EngineString::default(),
            automaton_param_48: 0,
            sets_automaton_flag: 0,
            zeroed_54: 0,
            a58: [0; 10],
            occupant_count: 0,
            default_group: 0,
        }))
    }
    fn create_automaton(
        &self,
        kind: u32,
        at: &Vector3,
        _flags: u32,
        _key: &PersistResourceKey,
        _target: Option<&Rc<dyn MessageTarget2Interface>>,
        _priority: u8,
        _offset: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let car = Rc::new(Car { group: kind, at: *at, reads: Cell::new(0) });
        self.made.borrow_mut().push(car.clone());
        Some(car)
    }
    fn remove_automaton(&self, a: Option<&Rc<dyn AutomatonInterface>>, force: bool) -> bool {
        let traffic = self.traffic.borrow().upgrade().expect("the traffic manager");
        traffic.remove_automaton(self, a, force)
    }
}

/// The base manager part: the default group, the tuning parameters, a random source, the traffic face of the cars,
/// and the base removals it was asked for.
struct Base {
    params: RefCell<AutomataTuningParams>,
    rng: RefCell<RandomSuper>,
    trip: Rc<Trip>,
    removed: Cell<u32>,
}
impl AutomataManagerBase for Base {
    fn view_bounds(&self) -> [f32; 4] {
        unreachable!()
    }
    fn traffic_automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        Vec::new()
    }
    fn f74(&self) -> bool {
        unreachable!()
    }
    fn random_uint32_uniform(&self, _n: u32) -> u32 {
        unreachable!()
    }
    fn fa85(&self) -> bool {
        unreachable!()
    }
    fn default_automata_group(&self) -> u32 {
        GROUP
    }
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        unreachable!()
    }
    fn controller_manager(&self) -> Option<Rc<dyn AutomataControllerManagerInterface>> {
        unreachable!()
    }
    fn tuning_params(&self) -> Ref<'_, AutomataTuningParams> {
        self.params.borrow()
    }
    fn occupant_location(&self, _occupant: Option<Rc<dyn OccupantInterface>>) -> Box<tDispatchLocation> {
        unreachable!()
    }
    fn f20(&self) -> bool {
        unreachable!()
    }
    fn random(&self) -> RefMut<'_, RandomSuper> {
        self.rng.borrow_mut()
    }
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
    fn as_traffic(&self, _a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps> {
        self.trip.clone()
    }
    fn location_occupant(&self, _l: &tDispatchLocation) -> Option<Rc<dyn OccupantInterface>> {
        unreachable!()
    }
    fn base_handle_remove_network_occupant(&self, _o: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_new_building(&self, _b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_handle_remove_occupant(&self, _o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!()
    }
    fn base_get_random_creation_point(
        &self,
        _g: u32,
        _c: &Vector3,
        _a: f32,
        _b: f32,
        _o: &mut Vector3,
        _f: u32,
        _p: Option<&mut Vector3>,
    ) -> bool {
        unreachable!()
    }
    fn base_handle_post_city_init(&self) {
        unreachable!()
    }
    fn base_write(&self, _s: &dyn OStream) -> bool {
        unreachable!()
    }
    fn spawn_recall_params(&self, _n: u32, _x: f32) -> (SpawnRecallValues, f32) {
        unreachable!()
    }
    fn automata_count(&self) -> i32 {
        unreachable!()
    }
    fn f75(&self) -> bool {
        unreachable!()
    }
    fn base_do_animation_tick(&self, _t: u32, _dt: f32) -> bool {
        unreachable!()
    }
    fn base_scan_exemplars(&self) -> bool {
        unreachable!()
    }
    fn initialized(&self) -> bool {
        unreachable!()
    }
    fn base_init(&self, _t: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_shutdown(&self, _t: &dyn AutomataManagerInterface) -> bool {
        unreachable!()
    }
    fn base_read(&self, _t: &dyn AutomataManagerInterface, _s: &dyn IStream) -> bool {
        unreachable!()
    }
    fn base_remove_automaton(
        &self,
        _t: &dyn AutomataManagerInterface,
        _a: Option<&Rc<dyn AutomatonInterface>>,
        _i: bool,
    ) -> bool {
        self.removed.set(self.removed.get() + 1);
        true
    }
}

/// The traffic manager, its automata manager and base part, and the road it spawns on.
struct Rig {
    traffic: Rc<TrafficAutomataManager>,
    mgr: Rc<Mgr>,
    base: Rc<Base>,
    road: Rc<dyn NetworkOccupantInterface>,
}

impl Rig {
    /// A rig whose cars start their trip when `trips_start`.
    fn new(trips_start: bool) -> Rig {
        let base = Rc::new(Base {
            params: RefCell::new(AutomataTuningParams::new()),
            rng: RefCell::new(RandomSuper::new(1)),
            trip: Rc::new(Trip { starts: Cell::new(trips_start) }),
            removed: Cell::new(0),
        });
        let mgr = Rc::new(Mgr { traffic: RefCell::new(Weak::new()), made: RefCell::default() });
        let mut traffic = TrafficAutomataManager::new(base.clone());
        let me: Rc<dyn AutomataManagerInterface> = mgr.clone();
        traffic.me = Some(Rc::downgrade(&me));
        let traffic = Rc::new(traffic);
        *mgr.traffic.borrow_mut() = Rc::downgrade(&traffic);
        let road: Rc<dyn NetworkOccupantInterface> = Rc::new(Road { occupant: Rc::new(Occ), paths: Rc::new(Paths) });
        Rig { traffic, mgr, base, road }
    }

    /// One visible-area spawn on the road, street layer 1, lane 0.
    fn spawn(&self) {
        self.traffic.spawn_automaton(&self.road, &Tile, 1, 0, 0, 1.0);
    }

    /// One spawn on the road for a dispatch (`spawn_occupant_automaton`, layer 7), group [`GROUP`].
    fn spawn_for_dispatch(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.traffic.spawn_occupant_automaton(&self.road, 5, GROUP, 2, true, PathInfoPathType(0))
    }

    /// The cars made so far.
    fn made(&self) -> Vec<Rc<Car>> {
        self.mgr.made.borrow().clone()
    }

    /// The live id the mods know `car` by.
    fn id(car: &Rc<Car>) -> u64 {
        let a: Rc<dyn AutomatonInterface> = car.clone();
        crate::mod_hooks::vehicle_id(Rc::as_ptr(&a)).0
    }
}

/// [`Buses`] that also cancels every vehicle spawn.
#[derive(Default)]
struct CancelsSpawns;

impl Hooks for CancelsSpawns {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::VehicleSpawn);
        let events = avenue_mod_api::object_events::ALL;
        r.object_handler(ObjectHandlerSpec { handler: 1, kind: ObjectKind::Vehicle, type_filter: None, events });
    }
    fn vehicle_spawn(&self, _host: &mut dyn SimHost, _e: &mut VehicleSpawnEvent) -> Flow {
        Flow::Cancel
    }
    fn object_changed(&self, host: &mut dyn SimHost, e: &mut ObjectChangeEvent) {
        Buses.object_changed(host, e);
    }
}

/// Behaviour: a visible-area spawn that goes ahead (the car is made and starts its trip) reaches a vehicle handler
/// as one `created` record: the new car's live id, its automata group as the type, the cell of its start point; the
/// car is not removed.
/// Why: a vehicle handler's state per vehicle starts when the vehicle exists; a missing record leaves it untracked,
/// a second one would count it twice.
#[test]
fn a_spawn_that_goes_ahead_reports_the_vehicle_created_once() {
    with_mod::<Buses>("spawn-created", || {
        let rig = Rig::new(true);
        rig.spawn();
        let made = rig.made();
        assert_eq!(made.len(), 1, "the spawn made one car");
        let id = Rig::id(&made[0]);
        assert_eq!(*journal(), [format!("created 0.1 #{id} type {GROUP:#x} at {},{}", CELL.0, CELL.1)]);
        assert_eq!(rig.base.removed.get(), 0, "the car stays");
    });
}

/// Behaviour: a spawn a mod cancels makes no car and reports nothing to the vehicle handler, while the cancel is
/// counted.
/// Why: the cancel stops the spawn before the automaton exists; a `created` record for a car that never came would
/// leave the handler with a vehicle that is never removed.
#[test]
fn a_cancelled_spawn_reports_nothing() {
    with_mod::<CancelsSpawns>("spawn-cancelled", || {
        let rig = Rig::new(true);
        let cancelled = crate::mod_hooks::spawns_cancelled();
        rig.spawn();
        assert_eq!(crate::mod_hooks::spawns_cancelled(), cancelled + 1, "the spawn reached the mod and was cancelled");
        assert!(rig.made().is_empty(), "no car was made");
        assert!(journal().is_empty(), "{:?}", *journal());
    });
}

/// Behaviour: a car that leaves through the traffic manager's `remove_automaton` reaches the vehicle handler as one
/// `removed` record with the same key and live id as its `created` one; a removal with no automaton (the re-lead
/// pass) reports nothing.
/// Why: the handler's state per vehicle must end exactly when the vehicle leaves.
#[test]
fn a_vehicle_leaving_reports_removed_once() {
    with_mod::<Buses>("despawn", || {
        let rig = Rig::new(true);
        rig.spawn();
        let car = rig.made().remove(0);
        let id = Rig::id(&car);
        let a: Rc<dyn AutomatonInterface> = car.clone();
        assert!(rig.traffic.remove_automaton(&*rig.mgr, Some(&a), true));
        assert!(rig.traffic.remove_automaton(&*rig.mgr, None, true));
        let at = format!("type {GROUP:#x} at {},{}", CELL.0, CELL.1);
        assert_eq!(*journal(), [format!("created 0.1 #{id} {at}"), format!("removed 0.1 #{id} {at}")]);
        assert_eq!(rig.base.removed.get(), 2, "both removals reached the base manager");
    });
}

/// Behaviour: a spawned car whose trip cannot start is removed at once, and the handler gets its `created` record
/// followed by its `removed` one, nothing left open.
/// Why: the car existed (it was made before the trip was tried), so the pair must be complete or the handler keeps a
/// ghost vehicle.
#[test]
fn a_spawn_whose_trip_fails_is_created_then_removed() {
    with_mod::<Buses>("trip-fails", || {
        let rig = Rig::new(false);
        rig.spawn();
        let made = rig.made();
        assert_eq!(made.len(), 1, "the spawn made one car");
        let id = Rig::id(&made[0]);
        let at = format!("type {GROUP:#x} at {},{}", CELL.0, CELL.1);
        assert_eq!(*journal(), [format!("created 0.1 #{id} {at}"), format!("removed 0.1 #{id} {at}")]);
        assert_eq!(rig.base.removed.get(), 1, "the car was removed");
    });
}

/// Behaviour: with mods loaded but none listening to vehicles, a spawn and the car's removal read nothing from the
/// car for the mods and hand nothing to anybody; the spawn and the removal still happen.
/// Why: every spawn and despawn passes these sites; a game without vehicle mods must not pay for them.
#[test]
fn no_vehicle_events_without_a_vehicle_listener() {
    with_mod::<Lots>("no-vehicle-listener", || {
        let rig = Rig::new(true);
        rig.spawn();
        let car = rig.made().remove(0);
        let a: Rc<dyn AutomatonInterface> = car.clone();
        rig.traffic.remove_automaton(&*rig.mgr, Some(&a), true);
        assert_eq!(car.reads.get(), 0, "nothing was read from the car");
        assert_eq!(rig.base.removed.get(), 1, "the car was removed");
        assert!(journal().is_empty(), "{:?}", *journal());
    });
}

/// Behaviour: the occupant spawn the dispatches use (`spawn_occupant_automaton`) reports a car whose trip starts as
/// one `created` record and hands the car back; a second car whose trip fails is reported `created` then `removed`
/// and is not handed back.
/// Why: dispatched and response vehicles leave through the same removal as ambient traffic, so their spawn must open
/// the record the removal closes.
#[test]
fn a_dispatch_spawn_reports_created_once_and_a_failed_one_created_then_removed() {
    with_mod::<Buses>("dispatch-spawn", || {
        let rig = Rig::new(true);
        assert!(rig.spawn_for_dispatch().is_some(), "the first car started its trip");
        rig.base.trip.starts.set(false);
        assert!(rig.spawn_for_dispatch().is_none(), "the second car's trip failed");
        let made = rig.made();
        assert_eq!(made.len(), 2, "two cars were made");
        let (first, second) = (Rig::id(&made[0]), Rig::id(&made[1]));
        let at = format!("type {GROUP:#x} at {},{}", CELL.0, CELL.1);
        assert_eq!(
            *journal(),
            [
                format!("created 0.1 #{first} {at}"),
                format!("created 0.2 #{second} {at}"),
                format!("removed 0.2 #{second} {at}"),
            ]
        );
        assert_eq!(rig.base.removed.get(), 1, "only the second car was removed");
    });
}

//! The traffic mod hooks at the traffic code's own call sites, with a native mod installed in the site: a real
//! vehicle (`SC4VehicleCom`) choosing its path and asking to outlive its lifespan, a real traffic manager removing a
//! vehicle, loading the city's road network and running its animation tick, and the frame's mod cars drawn by the
//! real `ModCarsView`. The site helpers themselves are tested in `mod_hooks` and `av-mods`; these tests pin that the
//! game reaches them and that the mod's answer changes what the game does.
use super::*;
use crate::automata::AutomataTuningParams;
use crate::automata_leaves::SC4VehicleCom;
use crate::mod_cars_view::{CarsDrawContext, ModCarsView};
use crate::mod_hooks::tests::vehicle_objects::{journal, with_mod};
use crate::path_info_view::PathInfoVertex;
use av_iface::prelude::ctx;
use av_iface::*;
use avenue_mod_api::{
    CarInstance, DrawHost, Flow, Hook, Hooks, Registrar, SimHost, SimView, TrafficDrawEvent, TrafficFrameEvent,
    TrafficNetworkEvent, VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent,
};
use framework::random::RandomSuper;
use std::cell::{Cell, Ref, RefMut};

/// The key the random wildcard choice of the fake road picks (car paths, entry 0, exit 2).
const RANDOM_KEY: u32 = 0x0100_0002;
/// The key the test mod answers for a vehicle's path (car paths, entry 0, exit 3).
const MOD_KEY: u32 = 0x0100_0003;
/// The vehicle's position: cell (2, 4).
const AT: Vector3 = Vector3 { x: 40.0, y: 0.0, z: 72.0 };
/// The road cell of the fake city's network, inside a 6 by 5 cell city.
const ROAD_CELL: (i32, i32) = (3, 1);
const CITY_CELLS: (i32, i32) = (6, 5);
/// The visible cells of the fake traffic map.
const VIEW: GridRect<i32> = GridRect { x1: 1, y1: 2, x2: 4, y2: 3 };
/// The car the mod adds in the frame and the one it adds in the draw.
const FRAME_CAR: CarInstance =
    CarInstance { id: 7, x: 24.0, z: 40.0, lift: 0.0, heading: [1.0, 0.0], style: 1, parked: false, tint: 0 };
const DRAW_CAR: CarInstance = CarInstance { id: 8, ..FRAME_CAR };

/// A traffic mod on the six traffic hooks: it journals each event, keeps every vehicle the game would release,
/// answers [`MOD_KEY`] for every path choice, and adds [`FRAME_CAR`] in the frame and [`DRAW_CAR`] in the draw.
#[derive(Default)]
struct Traffic;

impl Hooks for Traffic {
    fn register(&self, r: &mut dyn Registrar) {
        for hook in [
            Hook::VehicleDespawn,
            Hook::VehicleKeepAlive,
            Hook::VehiclePath,
            Hook::TrafficNetwork,
            Hook::TrafficFrame,
            Hook::TrafficDraw,
        ] {
            r.subscribe(hook);
        }
    }
    fn vehicle_despawn(&self, _host: &mut dyn SimHost, e: &mut VehicleDespawnEvent) {
        let line = format!("despawn at {},{} type {} immediate {}", e.cell.x, e.cell.z, e.path_type, e.immediate);
        journal().push(line);
    }
    fn vehicle_keep_alive(&self, _host: &mut dyn SimHost, e: &mut VehicleReleaseEvent) -> Flow {
        let line = format!("keep {:?} at {},{} layer {} type {}", e.reason, e.cell.x, e.cell.z, e.layer, e.path_type);
        journal().push(line);
        Flow::Cancel
    }
    fn vehicle_path(&self, _view: &dyn SimView, e: &VehiclePathEvent) -> Option<u32> {
        journal().push(format!("path at {},{} key {:#x}", e.cell.x, e.cell.z, e.key));
        Some(MOD_KEY)
    }
    fn traffic_network(&self, _host: &mut dyn SimHost, e: &mut TrafficNetworkEvent) {
        let tiles: Vec<String> =
            e.tiles.iter().map(|t| format!("{:?} at {},{} turns {:?}", t.kind, t.cell.x, t.cell.z, t.turns)).collect();
        journal().push(format!("network {}x{} {tiles:?}", e.cells.0, e.cells.1));
    }
    fn traffic_frame(&self, host: &mut dyn DrawHost, e: &TrafficFrameEvent) {
        let v = e.view;
        journal().push(format!("frame {}s view {},{}..{},{}", e.seconds, v.x0, v.z0, v.x1, v.z1));
        host.car(&FRAME_CAR);
    }
    fn traffic_draw(&self, host: &mut dyn DrawHost, e: &TrafficDrawEvent) {
        let v = e.view;
        journal().push(format!("draw view {},{}..{},{}", v.x0, v.z0, v.x1, v.z1));
        host.car(&DRAW_CAR);
    }
}

/// The road's path information: every key has a path, and the random wildcard choice picks [`RANDOM_KEY`].
struct Paths;
impl Object for Paths {}
impl FakePathInfoInterface for Paths {
    fn get_path_by_key(&self, _key: u32, _out: Option<&mut f32>) -> Option<PathInfoPath> {
        Some(PathInfoPath { points: vec![AT, Vector3 { x: 48.0, ..AT }], ..PathInfoPath::default() })
    }
    fn get_random_path_wildcard(
        &self,
        _path_type: PathInfoPathType,
        _entry: u8,
        _exit: u8,
        _rng: &mut RandomSuper,
        key: Option<&mut u32>,
        distance: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        if let Some(key) = key {
            *key = RANDOM_KEY;
        }
        FakePathInfoInterface::get_path_by_key(self, RANDOM_KEY, distance)
    }
}

/// A one-way road west to east (network type 10) with the car path from edge 0 to edge 2.
struct Road {
    paths: Rc<dyn PathInfoInterface>,
}
impl Object for Road {}
impl FakeNetworkOccupantInterface for Road {
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        Some(self.paths.clone())
    }
    fn is_of_type(&self, ty: NetworkManager_eNetworkType) -> bool {
        ty.0 == 10
    }
    fn path_connection_exists(&self, path_type: PathInfoPathType, entry: u8, exit: u8) -> i32 {
        i32::from(path_type.0 == 1 && (entry, exit) == (0, 2))
    }
    fn has_network_flag(&self, _flag: u32) -> bool {
        false
    }
}

fn road() -> Rc<dyn NetworkOccupantInterface> {
    Rc::new(Road { paths: Rc::new(Paths) })
}

/// The one tile of [`ROAD_CELL`].
struct Tile(Rc<dyn NetworkOccupantInterface>);
impl TrafficTileInfo for Tile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        Some(self.0.clone())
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
        None
    }
}

/// The traffic map: the visible cells [`VIEW`] and one road at [`ROAD_CELL`].
struct Net;
impl Object for Net {}
impl FakeTrafficNetworkMapInterface for Net {
    fn get_visible_cell_rect(&self) -> GridRect<i32> {
        VIEW
    }
    fn get_tile_info_at_cell(&self, x: i32, z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        ((x, z) == ROAD_CELL).then(|| Rc::new(Tile(road())) as Rc<dyn TrafficTileInfo>)
    }
}

/// A city of [`CITY_CELLS`] cells.
struct City;
impl Object for City {}
impl FakeCityInterface for City {
    fn cell_count_x(&self) -> i32 {
        CITY_CELLS.0
    }
    fn cell_count_z(&self) -> i32 {
        CITY_CELLS.1
    }
}

/// The base manager part: the traffic map, no automata, and the base removals and ticks it was asked for.
struct Base {
    params: RefCell<AutomataTuningParams>,
    rng: RefCell<RandomSuper>,
    removed: Cell<u32>,
    ticks: Cell<u32>,
}
impl AutomataManagerBase for Base {
    fn view_bounds(&self) -> [f32; 4] {
        unreachable!()
    }
    fn traffic_automata(&self) -> Vec<Rc<dyn TrafficAutomatonOps>> {
        Vec::new()
    }
    fn f74(&self) -> bool {
        false
    }
    fn random_uint32_uniform(&self, _n: u32) -> u32 {
        unreachable!()
    }
    fn fa85(&self) -> bool {
        unreachable!()
    }
    fn default_automata_group(&self) -> u32 {
        unreachable!()
    }
    fn traffic_network(&self) -> Option<Rc<dyn TrafficNetworkMapInterface>> {
        Some(Rc::new(Net))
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
        true
    }
    fn random(&self) -> RefMut<'_, RandomSuper> {
        self.rng.borrow_mut()
    }
    fn cam_follow(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
    fn as_traffic(&self, _a: &Rc<dyn AutomatonInterface>) -> Rc<dyn TrafficAutomatonOps> {
        unreachable!()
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
    fn base_handle_post_city_init(&self) {}
    fn base_write(&self, _s: &dyn OStream) -> bool {
        unreachable!()
    }
    fn spawn_recall_params(&self, _n: u32, _x: f32) -> (SpawnRecallValues, f32) {
        unreachable!()
    }
    fn automata_count(&self) -> i32 {
        0
    }
    fn f75(&self) -> bool {
        false
    }
    fn base_do_animation_tick(&self, _t: u32, _dt: f32) -> bool {
        self.ticks.set(self.ticks.get() + 1);
        true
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

/// The automata manager the traffic manager is handed (it is not called back).
struct Mgr;
impl Object for Mgr {}
impl FakeAutomataManagerInterface for Mgr {}

/// A traffic manager over [`Base`], in a city of [`CITY_CELLS`].
fn manager() -> (TrafficAutomataManager, Rc<Base>) {
    ctx().set_city(Some(Rc::new(City) as Rc<dyn CityInterface>));
    let base = Rc::new(Base {
        params: RefCell::new(AutomataTuningParams::new()),
        rng: RefCell::new(RandomSuper::new(1)),
        removed: Cell::new(0),
        ticks: Cell::new(0),
    });
    (TrafficAutomataManager::new(base.clone()), base)
}

/// A real vehicle at [`AT`] on street layer 1 (not a layer the lifespan always keeps), with no lifespan.
fn vehicle() -> Rc<SC4VehicleCom> {
    let v = SC4VehicleCom::new();
    v.c.base.base.position.set(AT);
    v.c.base.populate_layer.set(1);
    v.c.base.put_path_key(RANDOM_KEY);
    v
}

/// The draw calls of the mod cars view: how many triangle vertices it was handed.
#[derive(Default)]
struct Drawn(usize);
impl CarsDrawContext for Drawn {
    fn reset_model_view_transform(&mut self) {}
    fn set_render_state(&mut self, _state: &::av_scene3d::packed_render_state::PackedRenderStateBits) {}
    fn draw_triangles(&mut self, verts: &[PathInfoVertex]) {
        self.0 += verts.len();
    }
}

/// The frame's mod cars as the renderer's `ModCarsView` draws them: (cars drawn, vertices handed to the driver).
fn draw_frame() -> (usize, usize) {
    let mut dc = Drawn::default();
    let n = crate::mod_hooks::with_mod_cars(|cars| ModCarsView::new().update_with(&mut dc, cars, &|_, _| 0.0));
    (n, dc.0)
}

/// Behaviour: a vehicle the traffic manager removes reaches a despawn listener as one event with the vehicle's cell,
/// its path type (from its path key) and whether the removal is immediate; the base removal still happens.
/// Why: a traffic mod keeps state per vehicle; the despawn is where that state ends, so it must name the vehicle's
/// place and network and come once per removal.
#[test]
fn a_removed_vehicle_reaches_the_despawn_listener_once() {
    with_mod::<Traffic>("despawn-hook", || {
        let (traffic, base) = manager();
        let a: Rc<dyn AutomatonInterface> = vehicle();
        assert!(traffic.remove_automaton(&Mgr, Some(&a), true));
        assert_eq!(*journal(), ["despawn at 2,4 type 1 immediate true"]);
        assert_eq!(base.removed.get(), 1, "the base removal ran");
    });
}

/// Behaviour: a vehicle past its lifespan is released by the game (`should_keep_alive` false) with no mod; with a
/// mod that keeps it, the same vehicle stays (`should_keep_alive` true) and the mod was asked once, with the reason
/// `Lifespan`, the vehicle's cell, layer and path type.
/// Why: `VehicleKeepAlive` is supported only if its answer changes the game's own keep-alive decision.
#[test]
fn a_keep_alive_answer_keeps_a_vehicle_the_lifespan_would_release() {
    let v = vehicle();
    assert!(!v.c.base.should_keep_alive(&*v), "no mod: the lifespan releases the vehicle");
    with_mod::<Traffic>("keep-alive-hook", || {
        let kept = crate::mod_hooks::keep_alives();
        assert!(v.c.base.should_keep_alive(&*v), "the mod keeps the vehicle");
        assert_eq!(crate::mod_hooks::keep_alives(), kept + 1);
        assert_eq!(*journal(), ["keep Lifespan at 2,4 layer 1 type 1"]);
    });
}

/// Behaviour: a vehicle choosing its next path on a road takes the road's random path with no mod; with a mod
/// answering a key, it takes the mod's path (its path key is the mod's), and the mod was asked with the vehicle's
/// cell and current key.
/// Why: `VehiclePath` is supported only if the mod's key is the path the game's vehicle then drives.
#[test]
fn a_path_answer_is_the_path_the_vehicle_takes() {
    let occ = road();
    let v = vehicle();
    v.c.base.put_path_key(0x0100_0000);
    assert!(v.c.base.choose_random_path(&*v, Some(&occ), 0x0100_0000));
    assert_eq!(v.c.base.get_path_key(), RANDOM_KEY, "no mod: the road's random path");
    with_mod::<Traffic>("path-hook", || {
        let w = vehicle();
        assert!(w.c.base.choose_random_path(&*w, Some(&occ), 0x0100_0000));
        assert_eq!(w.c.base.get_path_key(), MOD_KEY, "the mod's path");
        assert_eq!(*journal(), ["path at 2,4 key 0x1000000"]);
    });
}

/// Behaviour: when the city's traffic is set up after load, a network listener gets the city's size and its one road
/// tile with that tile's kind (a one-way road) and car paths (west to east).
/// Why: a traffic mod routes on the road graph it is handed; a missing or wrongly typed tile routes cars off the
/// roads.
#[test]
fn the_city_load_hands_the_road_network_with_each_tiles_kind() {
    with_mod::<Traffic>("network-hook", || {
        let (traffic, _base) = manager();
        traffic.handle_post_city_init();
        assert_eq!(*journal(), ["network 6x5 [\"OneWay at 3,1 turns [4, 0, 0, 0]\"]"]);
    });
}

/// Behaviour: with no mod the animation tick leaves the frame's mod car list empty and the mod cars view draws
/// nothing; with a mod, one tick asks the frame (its seconds and visible cells) then the draw, the frame's car list
/// holds the car the mod added in each, in that order, the view draws both, and the base tick still runs.
/// Why: `TrafficFrame` and `TrafficDraw` are supported only if the cars a mod adds are the cars the game draws.
#[test]
fn the_frame_and_draw_cars_of_a_mod_are_the_cars_drawn() {
    let (traffic, base) = manager();
    crate::mod_hooks::with_mod_cars(Vec::clear);
    assert!(traffic.do_animation_tick(&traffic, 1, 16.0));
    assert_eq!(draw_frame(), (0, 0), "no mod: no mod car is drawn");
    with_mod::<Traffic>("frame-hook", || {
        assert!(traffic.do_animation_tick(&traffic, 2, 16.0));
        assert_eq!(*journal(), ["frame 0.016s view 1,2..4,3", "draw view 1,2..4,3"]);
        let cars = crate::mod_hooks::with_mod_cars(|cars| cars.iter().map(|c| c.id).collect::<Vec<_>>());
        assert_eq!(cars, [FRAME_CAR.id, DRAW_CAR.id]);
        let (drawn, verts) = draw_frame();
        assert_eq!(drawn, 2, "the view draws the mod's two cars");
        assert!(verts > 0);
    });
    assert_eq!(base.ticks.get(), 2, "the base tick ran each time");
}

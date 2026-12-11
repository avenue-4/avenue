//! Exercises `DoPlayerDriveTick`, `DoPlayerDriveOffRoadTick` and `DoCollisionCheck` against a `VehicleDriveHost` test double that records the calls; the services are generated fakes. Expected values follow the arithmetic and branch structure of the drive logic.
use super::*;
use crate::automata::Automaton;
use av_iface::prelude::ctx;
use av_iface::{
    FakeAutomatonInterface, FakeCityInterface, FakeDisasterLayerInterface, FakeDisasterManagerVolcanoInterface,
    FakeNetworkOccupantInterface, FakeOccupantInterface, FakePathInfoInterface, FakeTerrainInterface,
    FakeTerrainMapInterface, FakeTrafficNetworkMapInterface, FakeVisualEffectInterface,
};
use std::collections::HashMap;

/// Per-method call counters of a double.
#[derive(Default)]
struct Counts(RefCell<HashMap<&'static str, u32>>);
impl Counts {
    fn hit(&self, name: &'static str) {
        *self.0.borrow_mut().entry(name).or_default() += 1;
    }
    fn count(&self, name: &str) -> u32 {
        self.0.borrow().get(name).copied().unwrap_or(0)
    }
}

/// Path info double with programmable answers.
#[derive(Default)]
struct PathInfo {
    by_key: RefCell<Option<PathInfoPath>>,
    near: RefCell<Vec<u32>>,
    /// The best path and the key it reports.
    best: RefCell<Option<(PathInfoPath, Option<u32>)>>,
    snap_path: i32,
    /// The (key, lane) the path intersection reports, when there is one.
    intersection: Option<(u32, i32)>,
    /// The height `snap_point_to_any_path` writes.
    snap_any_y: Option<f32>,
    counts: Counts,
}
impl Object for PathInfo {}
impl FakePathInfoInterface for PathInfo {
    fn get_path_by_key(&self, _key: u32, _len: Option<&mut f32>) -> Option<PathInfoPath> {
        self.counts.hit("GetPathByKey");
        self.by_key.borrow().clone()
    }
    fn get_paths_near_start_point(&self, _t: PathInfoPathType, _p: &Vector3, _a: u8, _b: u8, _r: f32) -> Vec<u32> {
        self.counts.hit("GetPathsNearStartPoint");
        self.near.borrow().clone()
    }
    fn get_best_path(
        &self,
        _t: PathInfoPathType,
        _a: u8,
        _b: u8,
        _p: &Vector3,
        out_key: Option<&mut u32>,
        _len: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        let (path, key) = self.best.borrow().clone()?;
        if let (Some(k), Some(v)) = (out_key, key) {
            *k = v;
        }
        Some(path)
    }
    fn snap_point_to_path(&self, _out: &mut Vector3, _values: Option<&[Vector3]>) -> i32 {
        self.snap_path
    }
    fn snap_point_to_any_path(
        &self,
        out_point: &mut Vector3,
        _t: PathInfoPathType,
        _out_value: Option<&mut u32>,
    ) -> i32 {
        if let Some(y) = self.snap_any_y {
            out_point.y = y;
        }
        0
    }
    fn get_path_intersection(
        &self,
        _value: u32,
        _v: &Vector3,
        _v2: &Vector3,
        _value2: f32,
        _out_vector: &mut Vector3,
        out_key: &mut u32,
        out_lane: &mut i32,
    ) -> bool {
        self.counts.hit("GetPathIntersection");
        match self.intersection {
            Some((k, lane)) => {
                *out_key = k;
                *out_lane = lane;
                true
            }
            None => false,
        }
    }
}

/// Network occupant double: a path info, an altitude and a flag mask; records the masks asked.
#[derive(Default)]
struct NetOcc {
    path_info: RefCell<Option<Rc<dyn PathInfoInterface>>>,
    altitude: f32,
    any_flags: u32,
    seen_masks: RefCell<Vec<u32>>,
}
impl Object for NetOcc {}
impl FakeNetworkOccupantInterface for NetOcc {
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.path_info.borrow().clone()
    }
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.altitude
    }
    fn has_network_flag(&self, _flag: u32) -> bool {
        false
    }
    fn has_any_network_flag(&self, mask: u32) -> bool {
        self.seen_masks.borrow_mut().push(mask);
        self.any_flags & mask != 0
    }
}

/// Disaster layer double: whether a disaster is ongoing and the manager it hands out.
#[derive(Default)]
struct Layer {
    ongoing: bool,
    manager: Option<Rc<dyn DisasterManagerInterface>>,
    counts: Counts,
}
impl Object for Layer {}
impl FakeDisasterLayerInterface for Layer {
    fn is_a_disaster_ongoing(&self) -> bool {
        self.ongoing
    }
    fn get_disaster_manager(&self, _value: u32) -> Option<Rc<dyn DisasterManagerInterface>> {
        self.counts.hit("GetDisasterManager");
        self.manager.clone()
    }
}

/// Volcano manager double with a fixed lava height; records the cells asked.
struct Vol {
    cells: RefCell<Vec<(i32, i32)>>,
}
impl Object for Vol {}
impl FakeDisasterManagerVolcanoInterface for Vol {
    fn get_lava_height_by_city_cell(&self, x: i32, z: i32) -> f32 {
        self.cells.borrow_mut().push((x, z));
        2.0
    }
}

/// Visual effect double counting `SetSourceTransform`.
#[derive(Default)]
struct Fx {
    counts: Counts,
}
impl Object for Fx {}
impl FakeVisualEffectInterface for Fx {
    fn set_source_transform(&self, _transform: &Transform) {
        self.counts.hit("SetSourceTransform");
    }
}

/// Automaton double moving north at a fixed speed; counts the collisions it handles.
#[derive(Default)]
struct Car {
    collisions: Cell<u32>,
}
impl Object for Car {}
impl FakeAutomatonInterface for Car {
    fn check_automata_flag(&self, _value: u32) -> bool {
        false
    }
    fn get_orientation(&self, out_dir: &mut [f32; 3]) -> bool {
        *out_dir = [0.0, 0.0, 1.0];
        true
    }
    fn get_actual_speed(&self) -> f32 {
        2.0
    }
    fn handle_collision(&self, _automaton: Option<&Rc<dyn AutomatonInterface>>, _vector: &Vector3) -> bool {
        self.collisions.set(self.collisions.get() + 1);
        true
    }
}

/// Occupant double with a bounding box and an optional automaton; counts the queries.
struct Occ {
    lo: [f32; 3],
    hi: [f32; 3],
    automaton: Option<Rc<dyn AutomatonInterface>>,
    counts: Counts,
}
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_bounding_box(&self, out_lo: &mut [f32; 3], out_hi: &mut [f32; 3]) {
        self.counts.hit("GetBoundingBox");
        *out_lo = self.lo;
        *out_hi = self.hi;
    }
    fn as_automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.counts.hit("AsAutomaton");
        self.automaton.clone()
    }
}

/// City double: everything is in bounds, the terrain is the given one.
struct City {
    terrain: Rc<dyn TerrainInterface>,
}
impl Object for City {}
impl FakeCityInterface for City {
    fn location_is_in_bounds(&self, _x: f32, _z: f32) -> bool {
        true
    }
    fn get_terrain(&self) -> Option<Rc<dyn TerrainInterface>> {
        Some(self.terrain.clone())
    }
}

/// Flat terrain at a fixed altitude.
struct Terrain(f32);
impl Object for Terrain {}
impl FakeTerrainMapInterface for Terrain {
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        self.0
    }
}
impl FakeTerrainInterface for Terrain {}

/// Traffic map double handing out one tile for every cell.
#[derive(Default)]
struct Map {
    tile: RefCell<Option<Rc<TrafficNetworkMap_TileInfo>>>,
}
impl Object for Map {}
impl FakeTrafficNetworkMapInterface for Map {
    fn safe_get_tile_info_at_cell(&self, _x: i32, _z: i32) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.tile.borrow().clone()
    }
}

fn vz(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

struct Host {
    v: Vehicle,
    state: Option<Rc<RefCell<tAutomataState>>>,
    params: Option<AutomataPlayerDriveParams>,
    base_tick: bool,
    net: Option<Rc<dyn NetworkOccupantInterface>>,
    found: bool,
    alt: Option<f32>,
    flags: Cell<u32>,
    interp: RefCell<VecDeque<bool>>,
    new_dest: bool,
    hits: RefCell<VecDeque<bool>>,
    off_road: bool,
    lot: Option<([f32; 2], [f32; 2])>,
    speed: f32,
    in_state_16: bool,
    list_ok: bool,
    list: Vec<Rc<dyn OccupantInterface>>,
    me_occ: Option<Rc<dyn OccupantInterface>>,
    bbox: ([f32; 3], [f32; 3]),
    obb_me: AutomataOBB,
    obb_other: AutomataOBB,
    collide: bool,
    log: RefCell<Vec<String>>,
}

impl Host {
    fn new() -> Self {
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let v = Vehicle::new(TrafficAutomaton::new(Automaton::new(None, key)));
        let mut p = AutomataPlayerDriveParams::default();
        p.f[11] = 1.0;
        p.f[12] = 0.5;
        p.f[21] = 100.0;
        Host {
            v,
            state: Some(crate::automata::create_automata_state(16)),
            params: Some(p),
            base_tick: true,
            net: None,
            found: false,
            alt: None,
            flags: Cell::new(0),
            interp: RefCell::new(VecDeque::new()),
            new_dest: true,
            hits: RefCell::new(VecDeque::new()),
            off_road: true,
            lot: None,
            speed: 0.0,
            in_state_16: false,
            list_ok: true,
            list: Vec::new(),
            me_occ: None,
            bbox: ([0.0; 3], [0.0; 3]),
            obb_me: AutomataOBB::default(),
            obb_other: AutomataOBB::default(),
            collide: true,
            log: RefCell::new(Vec::new()),
        }
    }
    fn l(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn st(&self) -> PlayerDriveCell<'_> {
        PlayerDriveCell(self.state.as_ref().unwrap())
    }
    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}

impl VehicleDriveHost for Host {
    fn vd(&self) -> &Vehicle {
        &self.v
    }
    fn vd_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.state.clone()
    }
    fn vd_drive_params(&self) -> Option<AutomataPlayerDriveParams> {
        self.params
    }
    fn vd_base_tick(&self, dt: f32) -> bool {
        self.l(format!("base {dt}"));
        // The state is free here: the base tick borrows it itself.
        self.st().with(|s| s.command_press_times[1] = 1.0);
        self.base_tick
    }
    fn vd_get_network(
        &self,
        s: &mut dyn PlayerDriveMembers,
        found: &mut bool,
        pos: &Vector3,
        out: Option<&mut Vector3>,
    ) -> Option<Rc<dyn NetworkOccupantInterface>> {
        let _ = s.f70();
        self.l(format!("net {} {} {}", pos.x, pos.y, pos.z));
        *found = self.found;
        if let Some(o) = out {
            *o = *pos;
            if let Some(a) = self.alt {
                o.y = a;
            }
        }
        self.net.clone()
    }
    fn vd_update_speed(
        &self,
        _s: &mut dyn PlayerDriveMembers,
        _p: &AutomataPlayerDriveParams,
        accel: bool,
        reverse: bool,
        dt: f32,
    ) {
        self.l(format!("speed {accel} {reverse} {dt}"));
    }
    fn vd_resolve_collision(&self, v: Vector3, k: f32, s: &mut dyn PlayerDriveMembers, _p: &AutomataPlayerDriveParams) {
        s.set_f3c(0.0);
        self.l(format!("resolve {} {} {} {k}", v.x, v.y, v.z));
    }
    fn vd_update_after_damage(&self, s: &mut dyn PlayerDriveMembers, _p: &AutomataPlayerDriveParams) {
        self.l(format!("damage {}", s.f70()));
    }
    fn vd_choose_new_destination(&self, p: &Vector3) -> bool {
        self.l(format!("dest {} {} {}", p.x, p.y, p.z));
        self.new_dest
    }
    fn vd_aems(&self, start: bool, event: u32) {
        self.l(format!("{} {event}", if start { "start" } else { "end" }));
    }
    fn vd_haze(&self, start: bool) {
        self.l(format!("haze {start}"));
    }
    fn vd_send_callback(&self, event: u32, param: u32) {
        // A listener reading the state back must not find it borrowed.
        let _ = self.st().with(|s| s.speed_flag);
        self.l(format!("callback {event} {param}"));
    }
    fn vd_check_flag(&self, mask: u32) -> bool {
        self.flags.get() & mask != 0
    }
    fn vd_set_flag(&self, mask: u32, on: bool) {
        self.flags.set(if on { self.flags.get() | mask } else { self.flags.get() & !mask });
        self.l(format!("flag {mask:#x} {on}"));
    }
    fn vd_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.l(format!("move {pos:?} {dir:?}"));
    }
    fn vd_set_path(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, path: Option<&PathInfoPath>) {
        self.l(format!("setpath {} {key} {}", occ.is_some(), path.map_or(0, |p| p.points.len())));
        *self.v.base.network_occupant.borrow_mut() = occ.cloned();
        if let Some(p) = path {
            *self.v.base.path.borrow_mut() = Some(p.clone());
        }
    }
    fn vd_edge_from_vector(&self, _occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8) {
        self.l(format!("edge {} {} {}", v.x, v.y, v.z));
        *edge = 2;
    }
    fn vd_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool {
        *out = vz(start.x + dist, start.y, start.z);
        self.l(format!("interp {dist}"));
        self.interp.borrow_mut().pop_front().unwrap_or(true)
    }
    fn vd_actual_speed(&self) -> f32 {
        self.speed
    }
    fn vd_remove(&self) {
        self.l("remove".into());
    }
    fn vd_find_state(&self, id: u32) -> bool {
        assert_eq!(id, 16);
        self.in_state_16
    }
    fn vd_off_road_tick(
        &self,
        step: f32,
        s: &Rc<RefCell<tAutomataState>>,
        dist: f32,
        _p: &AutomataPlayerDriveParams,
        net: Option<&Rc<dyn NetworkOccupantInterface>>,
    ) -> bool {
        // The callee gets the state free to borrow.
        let _ = s.borrow_mut();
        self.l(format!("offroad {step} {dist} {}", net.is_some()));
        self.off_road
    }
    fn vd_collision_check(&self, v: &mut Vector3, k: &mut f32) -> bool {
        assert_eq!((*v, *k), (vz(0.0, 0.0, 0.0), 1.0));
        let hit = self.hits.borrow_mut().pop_front().unwrap_or(false);
        if hit {
            *v = vz(1.0, 2.0, 3.0);
            *k = 0.5;
        }
        hit
    }
    fn vd_lot_intersection(&self, from: &Vector3, to: &Vector3, hit: &mut [f32; 2], normal: &mut [f32; 2]) -> bool {
        self.l(format!("lot {} {} {} -> {} {} {}", from.x, from.y, from.z, to.x, to.y, to.z));
        match self.lot {
            Some((h, n)) => {
                *hit = h;
                *normal = n;
                true
            }
            None => false,
        }
    }
    fn vd_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        *lo = self.bbox.0;
        *hi = self.bbox.1;
    }
    fn vd_occupants_in_box(&self, list: &mut Vec<Rc<dyn OccupantInterface>>, lo: &[f32; 3], hi: &[f32; 3]) -> bool {
        self.l(format!("query {lo:?} {hi:?}"));
        list.extend(self.list.iter().cloned());
        self.list_ok
    }
    fn vd_release_occupant_list(&self, list: &mut Vec<Rc<dyn OccupantInterface>>) {
        self.l(format!("release {}", list.len()));
        list.clear();
    }
    fn vd_is_self(&self, occ: &Rc<dyn OccupantInterface>) -> bool {
        self.me_occ.as_ref().is_some_and(|m| Rc::as_ptr(m).cast::<()>() == Rc::as_ptr(occ).cast::<()>())
    }
    fn vd_obb(&self, other: Option<&Rc<dyn AutomatonInterface>>) -> AutomataOBB {
        if other.is_some() { self.obb_other } else { self.obb_me }
    }
    fn vd_should_collide(&self, _other: &Rc<dyn AutomatonInterface>) -> bool {
        self.collide
    }
    fn vd_me(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
}

/// The disaster layer every `DoPlayerDriveTick` reaches at its end (none ongoing).
fn quiet_disasters() {
    ctx().set_disaster_layer(Some(Rc::new(Layer::default())));
}

#[test]
fn drive_math() {
    assert_eq!([0.0, 33.0, 33.5, 66.0, 100.0, 16.5].map(drive_substeps), [0, 1, 2, 2, 4, 1]);
    assert_eq!([1.0, 1.99, -0.25, 2.5, 0.0].map(drive_floor), [1, 1, -1, 2, 0]);
    assert_eq!(drive_heading(vz(1.0, 0.0, 0.0), 0.0), vz(1.0, 0.0, 0.0));
    let q = drive_heading(vz(1.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2);
    assert!(q.x.abs() < 1e-6 && q.y == 0.0 && q.z == -1.0, "{q:?}");
    assert_eq!(drive_lane_target(vz(1.0, 0.0, 0.0), false), vz(1.0, 0.0, 5.0));
    assert_eq!(drive_lane_target(vz(1.0, 0.0, 0.0), true), vz(1.0, 0.0, -5.0));
    let u = uninit_vector();
    assert_eq!(drive_segment_heading(vz(0.0, 0.0, 0.0), u), vz(0.0, 0.0, 1.0));
    assert_eq!(drive_segment_heading(vz(0.0, 0.0, 0.0), vz(0.0, 1.0, 0.0)), vz(0.0, 1.0, 0.0));
    assert_eq!(drive_segment_heading(vz(2.0, 0.0, 0.0), u), vz(1.0, 0.0, 0.0));
    assert_eq!(drive_segment_heading(vz(2.0, 0.0, 0.0), vz(0.0, 1.0, 0.0)), vz(2.0 * 0.33333334, 0.33333334, 0.0));
}

#[test]
fn player_drive_tick_early_outs() {
    let mut h = Host::new();
    h.state = None;
    assert!(!Vehicle::do_player_drive_tick_with(&h, 33.0));
    assert!(h.log().is_empty());
    let mut h = Host::new();
    h.params = None;
    assert!(!Vehicle::do_player_drive_tick_with(&h, 33.0));
    let h = Host::new();
    h.st().with(|s| s.damage = 101);
    assert!(Vehicle::do_player_drive_tick_with(&h, 33.0));
    assert!(h.log().is_empty(), "wrecked: no base tick");
    let mut h = Host::new();
    h.base_tick = false;
    h.v.base.base.put_speed_tween([-1.0, -1.0, 0.0, 0.0]);
    assert!(!Vehicle::do_player_drive_tick_with(&h, 33.0));
    assert_eq!(h.log(), ["start 18", "base 33"]);
}

#[test]
fn player_drive_tick_off_road() {
    quiet_disasters();
    let mut h = Host::new();
    h.off_road = false;
    h.st().with(|s| s.command_press_times[1] = -1.0);
    let a = &h.v.base.base;
    a.position.set(vz(5.0, 0.0, 5.0));
    a.put_actual_speed(9.0);
    assert!(!Vehicle::do_player_drive_tick_with(&h, 50.0));
    let tw = 0.027777778f32;
    let step = 50.0f32 / 2.0;
    let pp = uninit_vector();
    assert_eq!(
        h.log(),
        [
            "end 18".to_string(),
            "base 50".into(),
            format!("net {} {} {}", pp.x, pp.y, pp.z),
            "callback 10 1".into(),
            "speed true false 50".into(),
            "flag 0x2000 true".into(),
            "start 16".into(),
            "start 5".into(),
            "haze true".into(),
            format!("offroad {step} {} false", step * tw),
            format!("offroad {step} {} false", step * tw),
        ]
    );
    assert_eq!(h.st().with(|s| s.speed_flag), 1);
    assert_eq!(a.rd(|s| s.actual_speed), 0.0, "no move: +0xc8 = 0 / dt");

    // A collision stops the substeps after ResolveCollision; the off-road result is returned.
    let h = Host::new();
    h.hits.borrow_mut().push_back(true);
    h.st().with(|s| s.speed_flag = 1);
    h.v.base.base.put_speed_tween([0.0; 4]);
    assert!(Vehicle::do_player_drive_tick_with(&h, 50.0));
    let log = h.log();
    assert!(!log.iter().any(|l| l.starts_with("callback")), "+0x254 unchanged");
    assert_eq!(log.iter().filter(|l| l.starts_with("offroad")).count(), 1);
    assert_eq!(log.last().unwrap(), "resolve 1 2 3 0.5");
    assert!(log.contains(&"end 16".to_string()) && log.contains(&"haze false".to_string()), "still tween: quiet");
}

fn line_path() -> PathInfoPath {
    PathInfoPath { points: vec![vz(0.0, 0.0, 0.0), vz(10.0, 0.0, 0.0)], length: 10.0, flags: 0 }
}

#[test]
fn player_drive_tick_back_on_the_road() {
    quiet_disasters();
    let pi = Rc::new(PathInfo::default());
    *pi.near.borrow_mut() = vec![7];
    *pi.by_key.borrow_mut() = Some(line_path());
    let net = Rc::new(NetOcc::default());
    *net.path_info.borrow_mut() = Some(pi.clone());
    let mut h = Host::new();
    h.net = Some(net.clone());
    h.found = true;
    h.flags.set(FLAG_OFF_ROAD);
    let a = &h.v.base.base;
    a.put_radius(4.0);
    h.v.put_path_pos(vz(1.0, 0.0, 0.0));
    h.v.base.path_index.set(5);
    assert!(Vehicle::do_player_drive_tick_with(&h, 33.0));
    let tw = 0.027777778f32;
    let log = h.log();
    let i = log.iter().position(|l| l == "edge 1 0 0").expect("edge of the steered heading");
    assert_eq!(
        &log[i + 1..i + 6],
        [
            "setpath true 7 2",
            "flag 0x2000 false",
            &format!("interp {}", 33.0 * tw),
            &format!("move {:?} {:?}", [1.0 + 33.0 * tw - 2.0, 0.0, 0.0], [1.0f32, 0.0, 0.0]),
            "flag 0x20 false"
        ]
    );
    assert!(log[..i].contains(&"end 5".to_string()) && log[..i].contains(&"haze false".to_string()));
    assert_eq!(h.v.base.path_index.get(), 0, "the snapped index of the chosen path");
    let out = vz(1.0 + 33.0 * tw, 0.0, 0.0);
    assert_eq!(h.v.path_pos(), out);
    assert_eq!(h.v.prev_orient(), vz(1.0, 0.0, 0.0));
    assert_eq!(a.destination.get(), out);
    h.st().with(|s| {
        assert_eq!(s.position_54, [out.x - 4.0, 0.0, 0.0]);
        assert_eq!((s.orientation_60, s.orientation_48), ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    });
    assert_eq!(pi.counts.count("GetPathsNearStartPoint"), 1);
}

#[test]
fn player_drive_tick_lost_destination_removes() {
    quiet_disasters();
    let net = Rc::new(NetOcc::default());
    let mut h = Host::new();
    h.net = Some(net);
    h.found = true;
    h.new_dest = false;
    h.interp.borrow_mut().push_back(false);
    h.v.put_path_pos(vz(1.0, 0.0, 0.0));
    h.v.base.base.put_actual_speed(7.0);
    assert!(Vehicle::do_player_drive_tick_with(&h, 33.0));
    let log = h.log();
    assert_eq!(log[log.len() - 2..], ["dest 1 0 0", "remove"]);
    assert_eq!(h.v.base.base.rd(|s| s.actual_speed), 7.0, "returns before the tail");
}

#[test]
fn player_drive_tick_turn_and_lane_change() {
    quiet_disasters();
    let other = PathInfoPath { points: vec![vz(1.0, 0.0, 0.0), vz(1.0, 0.0, 9.0)], length: 9.0, flags: 1 };
    let pi = Rc::new(PathInfo {
        best: RefCell::new(Some((other.clone(), Some(9)))),
        snap_path: 1,
        intersection: Some((5, 3)),
        ..PathInfo::default()
    });
    let net = Rc::new(NetOcc::default());
    let mut h = Host::new();
    h.net = Some(net.clone());
    h.found = true;
    h.speed = 1.0;
    let t = &h.v.base;
    *t.path.borrow_mut() = Some(line_path());
    *t.path_info.borrow_mut() = Some(pi.clone());
    *t.network_occupant.borrow_mut() = Some(net.clone());
    t.put_path_key(0x0100_0300);
    h.v.put_path_pos(vz(1.0, 0.0, 0.0));
    h.st().with(|s| {
        s.value_6c = 2.0f32.to_bits();
        s.cmds.short_press[2] = 1;
    });
    assert!(Vehicle::do_player_drive_tick_with(&h, 33.0));
    let log = h.log();
    let sets: Vec<_> = log.iter().filter(|l| l.starts_with("setpath")).cloned().collect();
    assert_eq!(sets, ["setpath true 9 2", "setpath true 5 0"]);
    assert_eq!(t.path.borrow().as_ref(), Some(&other));
    assert_eq!(t.path_index.get(), 3, "the lane change's index");
    assert_eq!(pi.counts.count("GetPathIntersection"), 1);
    assert_eq!(pi.counts.count("GetPathByKey"), 1);
}

#[test]
fn player_drive_tick_tail() {
    let vol = Rc::new(Vol { cells: RefCell::new(Vec::new()) });
    struct Mgr(Rc<Vol>);
    impl Object for Mgr {
        framework::interfaces! { Mgr {
            dyn DisasterManagerVolcanoInterface => |o| o.0.clone() as Rc<dyn DisasterManagerVolcanoInterface>,
        } }
    }
    impl DisasterManagerInterface for Mgr {
        fn as_volcano_manager(&self) -> Option<Rc<dyn DisasterManagerVolcanoInterface>> {
            Some(self.0.clone())
        }
        fn init(&self) -> bool {
            unreachable!()
        }
        fn shutdown(&self) -> bool {
            unreachable!()
        }
        fn get_id(&self) -> i32 {
            unreachable!()
        }
        fn attempt_disaster_start(&self) -> bool {
            unreachable!()
        }
        fn attempt_disaster_start_at(&self, _: i32, _: i32) -> bool {
            unreachable!()
        }
        fn add_instance_to_list(&self, _: Option<&Rc<dyn DisasterInstance>>) {
            unreachable!()
        }
        fn remove_instance_from_list(&self, _: Option<&Rc<dyn DisasterInstance>>) -> bool {
            unreachable!()
        }
        fn get_active_instance_count(&self) -> i32 {
            unreachable!()
        }
        fn get_instances(&self) -> Vec<Rc<dyn DisasterInstance>> {
            unreachable!()
        }
    }
    let dl = Rc::new(Layer {
        ongoing: true,
        manager: Some(Rc::new(Mgr(vol.clone())) as Rc<dyn DisasterManagerInterface>),
        counts: Counts::default(),
    });
    ctx().set_disaster_layer(Some(dl.clone()));
    let fx = Rc::new(Fx::default());
    let mut body = Box::new(::av_effects::rigid_body_simulator2_d::Object { half_height: 0.5, ..Default::default() });
    let mut part = ::av_effects::dynamic_particle_effect::DynamicParticle::blank();
    part.object = &raw mut *body;
    let h = Host::new();
    h.st().with(|s| {
        s.damage_effect = Some(fx.clone());
        s.particle = Some(Rc::new(RefCell::new(part)));
        s.damage = 4;
    });
    let a = &h.v.base.base;
    a.position.set(vz(40.0, 3.0, 20.0));
    a.orientation.set(vz(0.0, 0.0, 1.0));
    assert!(Vehicle::do_player_drive_tick_with(&h, 33.0));
    assert_eq!(fx.counts.count("SetSourceTransform"), 1);
    let tw = 0.027777778f32;
    assert_eq!((body.pos, body.z, body.angle), ([40.0, 20.0], 3.5, -0.0));
    assert_eq!(body.vel, [0.0, 1000.0 * tw]);
    assert_eq!(dl.counts.count("GetDisasterManager"), 1);
    assert_eq!(*vol.cells.borrow(), [(2, 1)], "cells (40/16, 20/16) floored");
    assert_eq!(h.st().with(|s| s.damage), 10, "4 + floor(2 * 3)");
    assert_eq!(h.log().last().unwrap(), "damage 10");
}

#[test]
fn off_road_tick_straight() {
    let h = Host::new();
    let st = h.state.clone().unwrap();
    let p = h.params.unwrap();
    assert!(Vehicle::do_player_drive_off_road_tick_with(&h, 1.0, &st, 0.0, &p, None));
    assert!(h.log().is_empty(), "distance 0: nothing");
    let a = &h.v.base.base;
    a.put_radius(2.0);
    a.orientation.set(vz(1.0, 0.0, 0.0));
    a.position.set(vz(10.0, 0.0, 0.0));
    h.st().with(|s| {
        s.position_54 = [9.0, 0.0, 0.0];
        s.orientation_60 = [0.0, 0.0, 1.0];
    });
    assert!(Vehicle::do_player_drive_off_road_tick_with(&h, 1.0, &st, 1.0, &p, None));
    // Path position from the unset one: 10 + 2 * 0.5 = 11; target 12; from (9,0,0) + (0,0,1)
    // the direction to (12,0,0) is (3,0,-1) normalized.
    let n = 1.0f32 / 10.0f32.sqrt();
    let dir = vz(3.0 * n, 0.0, -n);
    let b = vz(9.0 + dir.x, 0.0, dir.z);
    let front = vz(2.0 * dir.x + b.x, 0.0, 2.0 * dir.z + b.z);
    let log = h.log();
    assert_eq!(log[0], format!("net {} 0 {}", b.x, b.z));
    assert_eq!(log[1], format!("lot 11 0 0 -> {} 0 {}", front.x, front.z));
    assert_eq!(h.v.path_pos(), vz(dir.x * 2.0 + b.x, 0.0, dir.z * 2.0 + b.z));
    h.st().with(|s| {
        let nd = s.position_54;
        assert!((nd[0] - b.x).abs() < 1e-5 && (nd[2] - b.z).abs() < 1e-5, "back point behind the new position");
        assert!(
            (s.orientation_60[0] - 0.5 * dir.x).abs() < 1e-6
                && (s.orientation_60[2] - ((dir.z - 1.0) * 0.5 + 1.0)).abs() < 1e-6
        );
    });
    assert!(log[3].starts_with("move "), "{log:?}");
}

#[test]
fn off_road_tick_hits_a_lot() {
    for (normal, speed) in [([-1.0f32, 0.0], 0.0f32), ([0.0, 1.0], 0.027777778)] {
        let mut h = Host::new();
        h.lot = Some(([11.5, 0.25], normal));
        h.alt = Some(0.75);
        let st = h.state.clone().unwrap();
        let p = h.params.unwrap();
        let a = &h.v.base.base;
        a.put_radius(2.0);
        a.orientation.set(vz(1.0, 0.0, 0.0));
        h.v.put_path_pos(vz(11.0, 0.0, 0.0));
        h.st().with(|s| {
            s.position_54 = [9.0, 0.0, 0.0];
            s.orientation_60 = [1.0, 0.0, 0.0];
            s.speed_38 = 3.0;
        });
        assert!(Vehicle::do_player_drive_off_road_tick_with(&h, 1.0, &st, 1.0, &p, None));
        assert_eq!(h.v.path_pos(), vz(11.5, 0.75, 0.25), "the hit at the network's altitude");
        h.st().with(|s| {
            assert_eq!((s.speed_38, s.speed), (0.0, speed));
            assert_eq!(s.orientation_60, [1.0, 0.0, 0.0]);
            assert_eq!(s.position_54, [11.5 - 2.0, 0.75, 0.25]);
        });
        assert_eq!(a.rd(|s| s.speed_tween)[1], speed, "SetDesired(speed, 0)");
        assert_eq!(h.log().last().unwrap(), &format!("move {:?} {:?}", [11.5 - 1.0, 0.75, 0.25], [1.0f32, 0.0, 0.0]));
    }
}

fn box_occupant(lo: [f32; 3], hi: [f32; 3], automaton: Option<Rc<dyn AutomatonInterface>>) -> Rc<Occ> {
    Rc::new(Occ { lo, hi, automaton, counts: Counts::default() })
}

fn obb(x: f32, z: f32, fc: f32) -> AutomataOBB {
    AutomataOBB {
        valid: 1,
        center_x: x,
        center_z: z,
        half_extent_x: fc,
        half_extent_z: 1.0,
        zero_14: 0,
        zero_18: 0,
        axis_cos: 1.0,
        axis_neg_sin: 0.0,
    }
}

#[test]
fn collision_check() {
    let mut out = vz(0.0, 0.0, 0.0);
    let mut k = 1.0;
    let mut h = Host::new();
    h.list_ok = false;
    assert!(!Vehicle::do_collision_check_with(&h, &mut out, &mut k));
    assert_eq!(h.log().len(), 1, "no ReleaseOccupantList when the query fails");
    let mut h = Host::new();
    h.bbox = ([0.0, 0.0, 0.0], [4.0, 2.0, 4.0]);
    assert!(!Vehicle::do_collision_check_with(&h, &mut out, &mut k));
    assert_eq!(h.log(), ["query [-24.0, -24.0, -24.0] [28.0, 26.0, 28.0]", "release 0"]);

    let car = Rc::new(Car::default());
    let me = box_occupant([0.0; 3], [4.0, 2.0, 4.0], None);
    let near = box_occupant([2.0, 0.0, 2.0], [6.0, 2.0, 6.0], Some(car.clone() as Rc<dyn AutomatonInterface>));
    let thin = box_occupant([3.5, 0.0, 3.5], [6.0, 2.0, 6.0], None);
    for (heavy, collide) in [(false, true), (true, true), (false, false)] {
        let mut h = Host::new();
        h.bbox = ([0.0, 0.0, 0.0], [4.0, 2.0, 4.0]);
        h.me_occ = Some(me.clone());
        h.list = vec![me.clone(), thin.clone(), near.clone()];
        h.obb_me = obb(2.0, 2.0, 2.0);
        h.obb_other = obb(3.0, 3.0, if heavy { 4.0 } else { 2.0 });
        h.collide = collide;
        h.in_state_16 = true;
        let before = car.collisions.get();
        let mut out = vz(0.0, 0.0, 0.0);
        let mut k = 1.0;
        let hit = Vehicle::do_collision_check_with(&h, &mut out, &mut k);
        assert_eq!(hit, collide);
        let log = h.log();
        assert_eq!(log.last().unwrap(), "release 3");
        if !collide {
            assert_eq!((out, k), (vz(0.0, 0.0, 0.0), 1.0));
            continue;
        }
        let vel_x = 0.027777778f32;
        assert_eq!(out, vz(0.0 - vel_x, 0.0, 2.0));
        assert_eq!(k, if heavy { 2.0 } else { 1.0 });
        assert_eq!(car.collisions.get() - before, u32::from(!heavy));
        assert_eq!(log[1..3], ["end 7", "start 7"]);
    }
    assert_eq!(thin.counts.count("AsAutomaton"), 0, "overlap of 0.5: skipped before the QI");
    assert_eq!(me.counts.count("GetBoundingBox"), 0, "itself: skipped");
}

struct DriveTile {
    occ: Option<Rc<dyn NetworkOccupantInterface>>,
}
impl crate::traffic_automata::TrafficTileInfo for DriveTile {
    fn network_occupant(&self) -> Option<Rc<dyn NetworkOccupantInterface>> {
        self.occ.clone()
    }
    fn automata(&self) -> Vec<Rc<av_iface::TrafficAutomaton>> {
        unreachable!("automata")
    }
    fn occupancy_masks(&self) -> (u32, u32, u32) {
        unreachable!("occupancy_masks")
    }
    fn trip_edge_density(&self) -> [[u16; 4]; 4] {
        unreachable!("trip_edge_density")
    }
    fn next(&self) -> Option<Rc<dyn crate::traffic_automata::TrafficTileInfo>> {
        None
    }
}

/// `PlayerDriveGetNetwork` checks `HasAnyNetworkFlag(0x40341004)` to keep the snapped path altitude and mark `found = true`; a network without those bits (e.g. 0x0100) falls back to terrain altitude.
#[test]
fn player_drive_get_network_uses_flag_mask_0x40341004() {
    let city = Rc::new(City { terrain: Rc::new(Terrain(10.0)) });
    let map = Rc::new(Map::default());
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_traffic_network_map(Some(map.clone() as Rc<dyn TrafficNetworkMapInterface>));

    let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
    let a = super::new_vehicle_automaton(&key);
    let v = framework::object::RoleLookup::role::<dyn VehicleClass>(&a).expect("cSC4Vehicle");
    let state = crate::automata::create_automata_state(16);

    for (flags, want_found, want_y) in [(0x1000u32, true, 19.0f32), (0x0100u32, false, 10.0f32)] {
        let pi = Rc::new(PathInfo {
            best: RefCell::new(Some((PathInfoPath::default(), None))),
            snap_any_y: Some(19.0),
            ..PathInfo::default()
        });
        let occ = Rc::new(NetOcc { altitude: 21.5, any_flags: flags, ..NetOcc::default() });
        *occ.path_info.borrow_mut() = Some(pi.clone());
        let tile: Rc<TrafficNetworkMap_TileInfo> =
            Rc::new(DriveTile { occ: Some(occ.clone() as Rc<dyn NetworkOccupantInterface>) });
        *map.tile.borrow_mut() = Some(tile);

        let mut found = false;
        let mut out = vz(0.0, 0.0, 0.0);
        let pos = vz(8.0, 22.0, 8.0);
        let mut cell = PlayerDriveCell(&state);
        let got = Vehicle::player_drive_get_network(&*v, &mut cell, &mut found, &pos, Some(&mut out));
        assert!(got.is_some());
        assert_eq!(*occ.seen_masks.borrow(), vec![0x1f4f, 0x4034_1004, 0x4034_1004], "flags {flags:#x}");
        assert_eq!((found, out.y), (want_found, want_y), "flags {flags:#x}");
    }

    ctx().set_city(None);
    ctx().set_traffic_network_map(None);
}

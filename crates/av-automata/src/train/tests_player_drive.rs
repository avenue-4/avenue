//! Exercises the player-drive tick and the choose-new-destination logic over a `TrainDriveCalls` double that records the calls made on the train.
//! The services (the traffic network map, the network occupants, the path infos, the effect) are small recording test doubles.
//! Expected values are derived from the drive arithmetic and branching.
use super::*;
use crate::automata_scripts::AutomataPlayerDriveParams;
use crate::vehicle::{PlayerDriveCell, PlayerDriveMembers};
use av_iface::prelude::ctx;
use av_iface::{
    FakeNetworkOccupantInterface, FakePathInfoInterface, FakeTrafficNetworkMapInterface, FakeVisualEffectInterface,
    Object,
};
use std::collections::HashMap;
use std::collections::VecDeque;

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Occupant labels by address, so the map double can name the occupant it was asked about.
    static NAMES: RefCell<HashMap<usize, &'static str>> = RefCell::new(HashMap::new());
}
fn flog(s: String) {
    LOG.with(|l| l.borrow_mut().push(s));
}
/// Takes the calls the doubles recorded (one per line) and clears the log.
fn log_take() -> String {
    LOG.with(|l| std::mem::take(&mut *l.borrow_mut())).join("\n")
}
fn name_of(o: Option<&Rc<dyn NetworkOccupantInterface>>) -> &'static str {
    let addr = o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as usize);
    NAMES.with(|n| n.borrow().get(&addr).copied().unwrap_or("?"))
}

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

/// Network occupant double: serves a path info and an occupied cell.
struct NetOcc {
    path_info: RefCell<Option<Rc<dyn PathInfoInterface>>>,
    cell: Cell<(u32, u32)>,
    counts: Counts,
}
impl NetOcc {
    fn new(label: &'static str) -> Rc<NetOcc> {
        let o = Rc::new(NetOcc { path_info: RefCell::new(None), cell: Cell::new((0, 0)), counts: Counts::default() });
        NAMES.with(|n| n.borrow_mut().insert(Rc::as_ptr(&o) as usize, label));
        o
    }
}
impl Object for NetOcc {}
impl FakeNetworkOccupantInterface for NetOcc {
    fn get_path_info(&self) -> Option<Rc<dyn PathInfoInterface>> {
        self.counts.hit("GetPathInfo");
        self.path_info.borrow().clone()
    }
    fn get_occupied_cell(&self, out_x: &mut u32, out_z: &mut u32) {
        (*out_x, *out_z) = self.cell.get();
    }
}

/// Path info double: the path for a key, the paths near a start point (a closure, so a test can
/// count steps) and the best path with its key.
struct PathInfo {
    label: &'static str,
    by_key: RefCell<Option<PathInfoPath>>,
    near: RefCell<Box<dyn FnMut() -> Vec<u32>>>,
    best: RefCell<Option<(PathInfoPath, u32)>>,
    counts: Counts,
}
impl Object for PathInfo {}
impl FakePathInfoInterface for PathInfo {
    fn get_path_by_key(&self, _key: u32, _len: Option<&mut f32>) -> Option<PathInfoPath> {
        self.counts.hit("GetPathByKey");
        self.by_key.borrow().clone()
    }
    fn get_paths_near_start_point(
        &self,
        path_type: PathInfoPathType,
        _p: &Vector3,
        edge: u8,
        b: u8,
        radius: f32,
    ) -> Vec<u32> {
        self.counts.hit("GetPathsNearStartPoint");
        flog(format!("{}.GetPathsNearStartPoint({:#x},{edge:#x},{b:#x},{radius})", self.label, path_type.0));
        (self.near.borrow_mut())()
    }
    fn get_best_path(
        &self,
        path_type: PathInfoPathType,
        a: u8,
        b: u8,
        _p: &Vector3,
        out_key: Option<&mut u32>,
        _len: Option<&mut f32>,
    ) -> Option<PathInfoPath> {
        flog(format!("{}.GetBestPath({:#x},{a:#x},{b:#x})", self.label, path_type.0));
        let (path, key) = self.best.borrow().clone()?;
        if let Some(k) = out_key {
            *k = key;
        }
        Some(path)
    }
}

type TileFn = Box<dyn Fn(&Rc<dyn NetworkOccupantInterface>) -> Option<Rc<dyn TrafficTileInfo>>>;

/// Traffic map double: tiles from a closure, a junction path answer and a toggle answer.
struct Map {
    label: &'static str,
    tile_fn: RefCell<TileFn>,
    junction: Cell<i32>,
    toggle: Cell<bool>,
    counts: Counts,
}
impl Map {
    fn new(label: &'static str) -> Rc<Map> {
        Rc::new(Map {
            label,
            tile_fn: RefCell::new(Box::new(|_| None)),
            junction: Cell::new(0),
            toggle: Cell::new(false),
            counts: Counts::default(),
        })
    }
    fn set_tiles(&self, f: impl Fn(&Rc<dyn NetworkOccupantInterface>) -> Option<Rc<dyn TrafficTileInfo>> + 'static) {
        *self.tile_fn.borrow_mut() = Box::new(f);
    }
}
impl Object for Map {}
impl FakeTrafficNetworkMapInterface for Map {
    fn get_tile_info_at_neighbor_edge(
        &self,
        network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge_index: u8,
        is_forward: bool,
        path_type: PathInfoPathType,
    ) -> Option<Rc<TrafficNetworkMap_TileInfo>> {
        self.counts.hit("GetTileInfoAtNeighborEdge");
        flog(format!(
            "{}.GetTileInfoAtNeighborEdge({},{edge_index:#x},{:#x},{:#x})",
            self.label,
            name_of(network_occupant),
            u8::from(is_forward),
            path_type.0
        ));
        (self.tile_fn.borrow())(network_occupant?)
    }
    fn get_train_junction_path(&self, network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>, value: u8) -> i32 {
        self.counts.hit("GetTrainJunctionPath");
        flog(format!("{}.GetTrainJunctionPath({},{value:#x})", self.label, name_of(network_occupant)));
        self.junction.get()
    }
    fn toggle_train_junction(&self, _network_occupant: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        self.counts.hit("ToggleTrainJunction");
        self.toggle.get()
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

fn vz(x: f32, y: f32, z: f32) -> Vector3 {
    Vector3 { x, y, z }
}

struct Tile {
    occ: Option<Rc<dyn NetworkOccupantInterface>>,
    next: Option<Rc<dyn TrafficTileInfo>>,
}
impl TrafficTileInfo for Tile {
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
    fn next(&self) -> Option<Rc<dyn TrafficTileInfo>> {
        self.next.clone()
    }
}
fn tile(occ: &Rc<NetOcc>, next: Option<Rc<dyn TrafficTileInfo>>) -> Rc<dyn TrafficTileInfo> {
    Rc::new(Tile { occ: Some(occ.clone() as Rc<dyn NetworkOccupantInterface>), next })
}

struct D {
    tr: Train,
    state: Rc<RefCell<tAutomataState>>,
    params: Option<AutomataPlayerDriveParams>,
    base_tick: bool,
    random: f64,
    lookahead: u32,
    /// (`InterpolateAlongPath`'s answer, the point it writes) per call; empty: (true, +1 in x).
    interp: RefCell<VecDeque<(bool, Vector3)>>,
    new_dest: bool,
    back: Option<Vector3>,
    hits: RefCell<VecDeque<bool>>,
    log: RefCell<Vec<String>>,
}

impl D {
    fn new() -> Self {
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let tr = Train::new(TrainCar::new(Vehicle::new(TrafficAutomaton::new(Automaton::new(None, key)))));
        let mut p = AutomataPlayerDriveParams::default();
        p.f[0] = 10.0;
        p.f[2] = 3.0;
        p.f[3] = 1.0;
        p.f[17] = 4.0;
        p.f[21] = 100.0;
        D {
            tr,
            state: crate::automata::create_automata_state(16),
            params: Some(p),
            base_tick: true,
            random: 0.25,
            lookahead: 6,
            interp: RefCell::new(VecDeque::new()),
            new_dest: true,
            back: None,
            hits: RefCell::new(VecDeque::new()),
            log: RefCell::new(Vec::new()),
        }
    }
    fn l(&self, s: String) {
        self.log.borrow_mut().push(s);
    }
    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
    fn st(&self) -> PlayerDriveCell<'_> {
        PlayerDriveCell(&self.state)
    }
    fn a(&self) -> &Automaton {
        &self.tr.car.vehicle.base.base
    }
    fn count(&self, prefix: &str) -> usize {
        self.log.borrow().iter().filter(|l| l.starts_with(prefix)).count()
    }
}

impl TrainDriveCalls for D {
    fn td_train(&self) -> &Train {
        &self.tr
    }
    fn td_base_tick(&self, dt: f32) -> bool {
        self.l(format!("base {dt}"));
        self.base_tick
    }
    fn td_get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.l("state".into());
        Some(self.state.clone())
    }
    fn td_drive_params(&self) -> Option<AutomataPlayerDriveParams> {
        self.params
    }
    fn td_random_range(&self, lo: f64, hi: f64) -> f64 {
        self.l(format!("random {lo} {hi}"));
        self.random
    }
    fn td_aems_set_param_wobble(&self, v: f32) {
        self.l(format!("wobble {v}"));
    }
    fn td_lookahead_count(&self) -> u32 {
        self.lookahead
    }
    fn td_set_flag(&self, flag_id: u32, on: bool) {
        self.l(format!("flag {flag_id:#x} {on}"));
    }
    fn td_interpolate(&self, dist: f32, start: &Vector3, out: &mut Vector3) -> bool {
        self.l(format!("interp {dist} {} {} {}", start.x, start.y, start.z));
        let (ok, p) = self.interp.borrow_mut().pop_front().unwrap_or((true, vz(start.x + 1.0, start.y, start.z)));
        *out = p;
        ok
    }
    fn td_choose_new_destination(&self, heading: &mut Vector3) -> bool {
        self.l(format!("newdest {} {} {}", heading.x, heading.y, heading.z));
        self.new_dest
    }
    fn td_remove(&self) {
        self.l("remove".into());
    }
    fn td_find_back_position(&self, pos: &Vector3, out: &mut Vector3, dist: f32) -> bool {
        self.l(format!("back {} {} {} {dist}", pos.x, pos.y, pos.z));
        *out = self.back.unwrap_or(vz(pos.x - dist, pos.y, pos.z));
        true
    }
    fn td_move_to(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.l(format!("move {pos:?} {dir:?}"));
        self.a().position.set(v3(*pos));
    }
    fn td_collision_check(&self, _v: &mut Vector3, k: &mut f32) -> bool {
        self.l(format!("collide {k}"));
        let hit = self.hits.borrow_mut().pop_front().unwrap_or(false);
        if hit {
            *_v = vz(1.0, 2.0, 3.0);
            *k = 0.5;
        }
        hit
    }
    fn td_resolve_collision(&self, v: Vector3, k: f32, s: &mut dyn PlayerDriveMembers, _p: &AutomataPlayerDriveParams) {
        s.set_f3c(0.0);
        self.l(format!("resolve {} {} {} {k}", v.x, v.y, v.z));
    }
    fn td_check_for_derail(&self) {
        self.l("derail".into());
    }
    fn td_edge_from_vector(&self, _occ: &Rc<dyn NetworkOccupantInterface>, v: &Vector3, edge: &mut u8) {
        self.l(format!("edge {} {} {} from {edge}", v.x, v.y, v.z));
        *edge = 1;
    }
    fn td_start_trip(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, key: u32, b: bool) -> bool {
        self.l(format!("trip {} {key:#x} {b}", occ.is_some()));
        true
    }
    fn td_mark_train_in_cell(&self, _map: &Rc<dyn TrafficNetworkMapInterface>, x: i32, z: i32) {
        self.l(format!("mark {x} {z}"));
    }
    fn td_junction_sound(&self, _junction: &Rc<dyn NetworkOccupantInterface>) {
        self.l("sound".into());
    }
}

#[test]
fn substeps_are_the_inlined_ceil_capped_at_six() {
    let cases: [(f32, u32); 10] =
        [(0.0, 1), (0.2, 1), (1.0, 1), (2.0, 2), (2.3, 3), (2.5, 3), (3.0, 3), (5.9, 6), (10.0, 6), (-3.0, 6)];
    for (x, n) in cases {
        assert_eq!(train_drive_substeps(x), n, "ceil({x})");
    }
    assert_eq!(train_drive_substeps(f32::NAN), 6, "NaN: the larger guess, capped");
}

#[test]
fn base_tick_false_measures_and_stops() {
    let mut d = D::new();
    d.base_tick = false;
    d.a().position.set(vz(1.0, 2.0, 3.0));
    d.a().put_actual_speed(7.0);
    assert!(!Train::do_player_drive_tick_with(&d, 33.0));
    assert_eq!(d.log(), ["base 33"], "no GetState, nothing else");
    assert_eq!(d.a().rd(|s| s.actual_speed), 0.0, "+0xc8 = 0 moved / dt");
}

#[test]
fn damage_over_the_limit_returns_true_at_once() {
    let d = D::new();
    d.st().with(|s| s.damage = 101);
    d.a().put_actual_speed(7.0);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.log(), ["base 1", "state"]);
    assert_eq!(d.a().rd(|s| s.actual_speed), 7.0, "returns before +0xc8");
}

#[test]
fn speed_up_toward_the_commanded_speed() {
    let d = D::new();
    d.a().put_speed_tween([2.0, 2.0, 0.0, 0.0]);
    d.st().with(|s| {
        s.speed_38 = 1.0;
        s.speed = 5.0;
    });
    d.tr.put_wobble_measure(3.0);
    d.tr.put_bouncing_flag(0);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.st().with(|s| s.speed), 6.0, "clamp(1 * 1 + 5, 0, 10)");
    assert_eq!((d.tr.wobble_measure(), d.tr.bouncing_flag()), (0.0, 0), "below full speed: the bounce resets");
    assert_eq!(d.a().rd(|s| s.speed_tween), [2.0, 5.0, 0.0, 0.0], "SetDesired(min(6, 2 + 3 * 1), 0)");
    let log = d.log();
    assert_eq!(log[2], "wobble 0");
    // tween 5 * dt 1: five substeps of 1 / 5 * 5.
    assert_eq!(d.count("interp 1 "), 5);
    assert_eq!(log.last().unwrap(), "derail");
}

#[test]
fn slowing_down_uses_the_original_min_with_zero() {
    let d = D::new();
    d.a().put_speed_tween([8.0, 8.0, 0.0, 0.0]);
    d.st().with(|s| s.speed = 2.0);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.a().rd(|s| s.speed_tween)[1], 0.0, "8 - 1 does not reach 2: min(0, 7) = 0");
    let mut d = D::new();
    d.params.as_mut().unwrap().f[3] = 10.0;
    d.a().put_speed_tween([8.0, 8.0, 0.0, 0.0]);
    d.st().with(|s| s.speed = 2.0);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.a().rd(|s| s.speed_tween)[1], 2.0, "8 - 10 passes 2: the target");
}

#[test]
fn full_speed_bounces_the_dial() {
    let d = D::new();
    d.a().put_speed_tween([10.0, 10.0, 0.0, 0.0]);
    d.st().with(|s| {
        s.speed_38 = 0.0;
        s.speed = 10.0;
    });
    assert!(Train::do_player_drive_tick_with(&d, 2.0));
    assert_eq!((d.tr.wobble_measure(), d.tr.bouncing_flag()), (2.0, 1));
    let k = 2.0f32 / 4.0 * (10.0 * DIAL_BOUNCE_SCALE);
    assert!(d.log().contains(&format!("random {} {}", f64::from(-k), f64::from(k))), "{:?}", d.log());
    assert_eq!(d.st().with(|s| s.speed), DIAL_BOUNCE_BASE * 10.0 + 10.0 + 0.25f32);
    assert!(d.log().contains(&"wobble 1".to_string()), "2 / (4 * 0.5)");
    assert_eq!(d.a().rd(|s| s.speed_tween), [10.0, 10.0, 0.0, 0.0], "bouncing: no SetDesired");
    // A second train with another offset keeps the first bounce scale (function static).
    let mut d2 = D::new();
    d2.params.as_mut().unwrap().f[0] = 20.0;
    d2.a().put_speed_tween([20.0, 20.0, 0.0, 0.0]);
    assert!(Train::do_player_drive_tick_with(&d2, 2.0));
    assert!(d2.log().contains(&format!("random {} {}", f64::from(-k), f64::from(k))), "{:?}", d2.log());
}

#[test]
fn braking_ends_the_bounce() {
    let d = D::new();
    d.a().put_speed_tween([10.0, 10.0, 0.0, 0.0]);
    d.tr.put_wobble_measure(1.0);
    d.tr.put_bouncing_flag(1);
    d.st().with(|s| {
        s.speed_38 = -4.0;
        s.command_press_times[1] = 5.0;
    });
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!((d.tr.wobble_measure(), d.tr.bouncing_flag()), (0.0, 0));
    assert_eq!(d.st().with(|s| s.speed), 6.0, "clamp(-4 * 1 + 10)");
    assert_eq!(d.count("random"), 0);
    assert_eq!(d.a().rd(|s| s.speed_tween)[1], 0.0, "then the tween steps down: 10 - 1 does not reach 6, min(0, 9)");
}

#[test]
fn substep_moves_along_the_path() {
    let mut d = D::new();
    d.params = None;
    d.a().put_speed_tween([0.0, 2.0, 0.0, 0.0]);
    d.a().put_radius(4.0);
    d.a().orientation.set(vz(0.0, 0.0, 1.0));
    d.tr.car.vehicle.put_path_pos(vz(10.0, 0.0, 0.0));
    d.hits.borrow_mut().extend([false, true]);
    d.a().position.set(vz(0.0, 0.0, 0.0));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    let log = d.log();
    assert_eq!(&log[..3], ["base 1", "state", "flag 0x2000 false"], "no params: no speed code");
    // The heading is the old path position (10) minus the new back (11 - 4): 3 long.
    assert_eq!(
        &log[3..8],
        ["interp 1 10 0 0", "back 11 0 0 4", "move [9.5, 0.0, 0.0] [1.0, 0.0, 0.0]", "flag 0x20 false", "collide 1"]
    );
    assert_eq!(log[8], "interp 1 11 0 0", "the second substep starts at the new path position");
    assert_eq!(d.count("interp"), 2, "the hit of the second substep ends them");
    assert_eq!(d.count("resolve"), 0, "no params: no ResolveCollision");
    let v = &d.tr.car.vehicle;
    assert_eq!(v.path_pos(), vz(12.0, 0.0, 0.0));
    assert_eq!(v.prev_orient(), vz(1.0, 0.0, 0.0));
    assert_eq!(d.tr.car.back_position(), vz(8.0, 0.0, 0.0));
    assert_eq!(d.a().destination.get(), vz(10.5, 0.0, 0.0), "point 12 - heading 3 / 2");
    d.st().with(|s| {
        assert_eq!(s.position_54, [8.0, 0.0, 0.0]);
        assert_eq!((s.orientation_60, s.orientation_48), ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
    });
    assert_eq!(d.a().rd(|s| s.actual_speed), 10.5, "moved 10.5 in dt 1");
    assert_eq!(log.last().unwrap(), "derail");
}

#[test]
fn collision_with_params_resolves() {
    let d = D::new();
    d.a().put_speed_tween([0.0, 2.0, 0.0, 0.0]);
    d.st().with(|s| s.speed = 2.0);
    d.hits.borrow_mut().push_back(true);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.count("interp"), 1);
    assert!(d.log().contains(&"resolve 1 2 3 0.5".to_string()));
    assert_eq!(d.st().with(|s| s.speed), 0.0, "the state reaches ResolveCollision");
}

#[test]
fn lost_path_chooses_a_new_destination_or_removes() {
    let mut d = D::new();
    d.params = None;
    d.a().put_speed_tween([0.0, 1.0, 0.0, 0.0]);
    d.a().orientation.set(vz(0.0, 0.0, 1.0));
    d.interp.borrow_mut().push_back((false, vz(3.0, 0.0, 0.0)));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    let log = d.log();
    let i = log.iter().position(|l| l == "newdest 0 0 1").expect("the heading goes to slot 204");
    assert_eq!(log[i + 1], "back 3 0 0 0", "the new destination keeps the written point");
    d.new_dest = false;
    d.log.borrow_mut().clear();
    d.interp.borrow_mut().push_back((false, vz(3.0, 0.0, 0.0)));
    d.a().put_actual_speed(7.0);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.log().last().unwrap(), "remove");
    assert_eq!(d.a().rd(|s| s.actual_speed), 7.0, "returns before +0xc8");
}

#[test]
fn short_heading_uses_the_previous_one_or_stops() {
    let mut d = D::new();
    d.params = None;
    d.a().put_speed_tween([0.0, 1.0, 0.0, 0.0]);
    d.tr.car.vehicle.put_path_pos(vz(5.0, 0.0, 0.0));
    d.back = Some(vz(5.0, 0.0, 0.0));
    d.interp.borrow_mut().push_back((true, vz(6.0, 0.0, 0.0)));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(d.count("move"), 0, "prev heading kUninit3DVector: true at once");
    assert_eq!(d.count("derail"), 0);
    d.log.borrow_mut().clear();
    d.tr.car.vehicle.put_prev_orient(vz(0.0, 0.0, 2.0));
    d.tr.car.vehicle.put_path_pos(vz(5.0, 0.0, 0.0));
    d.interp.borrow_mut().push_back((true, vz(6.0, 0.0, 0.0)));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert!(d.log().contains(&"move [6.0, 0.0, -1.0] [0.0, 0.0, 1.0]".to_string()), "{:?}", d.log());
}

#[test]
fn effect_and_particle_follow_the_train() {
    let fx = Rc::new(Fx::default());
    let mut body = Box::new(::av_effects::rigid_body_simulator2_d::Object { half_height: 0.5, ..Default::default() });
    let mut part = ::av_effects::dynamic_particle_effect::DynamicParticle::blank();
    part.object = &raw mut *body;
    let mut d = D::new();
    d.params = None;
    d.hits.borrow_mut().push_back(true);
    d.st().with(|s| {
        s.damage_effect = Some(fx.clone());
        s.particle = Some(Rc::new(RefCell::new(part)));
    });
    d.a().put_speed_tween([0.0, 2.0, 0.0, 0.0]);
    d.a().orientation.set(vz(0.0, 0.0, 1.0));
    d.back = Some(vz(0.0, 3.0, 20.0));
    d.tr.car.vehicle.put_path_pos(vz(0.0, 3.0, 22.0));
    d.interp.borrow_mut().push_back((true, vz(0.0, 3.0, 24.0)));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(fx.counts.count("SetSourceTransform"), 1);
    assert_eq!(d.a().position.get(), vz(0.0, 3.0, 23.0), "24 - (22 - 20) / 2");
    assert_eq!((body.pos, body.z, body.angle), ([0.0, 23.0], 3.5, -0.0));
    assert_eq!(body.vel, [0.0, 1000.0 * 2.0]);
}

/// A path info whose path for any key is the segment (0,0,0)-(10,0,0).
fn line_pi(label: &'static str) -> Rc<PathInfo> {
    let pi = pi_new(label);
    *pi.by_key.borrow_mut() =
        Some(PathInfoPath { points: vec![vz(0.0, 0.0, 0.0), vz(10.0, 0.0, 0.0)], length: 10.0, flags: 0 });
    pi
}
fn pi_new(label: &'static str) -> Rc<PathInfo> {
    Rc::new(PathInfo {
        label,
        by_key: RefCell::new(None),
        near: RefCell::new(Box::new(Vec::new)),
        best: RefCell::new(None),
        counts: Counts::default(),
    })
}

#[test]
fn junction_lookahead_toggles_the_first_junction() {
    let map = Map::new("map");
    let a = NetOcc::new("a");
    let b = NetOcc::new("b");
    let pi_a = line_pi("pia");
    let pi_b = line_pi("pib");
    *b.path_info.borrow_mut() = Some(pi_b.clone());
    // Step 1 (a -> b): one path, key 0x0300_0102; step 2 (b -> b): two paths, a junction.
    let steps = Rc::new(Cell::new(0u32));
    let s2 = steps.clone();
    *pi_b.near.borrow_mut() = Box::new(move || {
        s2.set(s2.get() + 1);
        if s2.get() == 1 { vec![0x0300_0102u32] } else { vec![0x0300_0203u32, 9] }
    });
    let bb = b.clone();
    map.set_tiles(move |_| Some(tile(&bb, None)));
    map.junction.set(5);
    map.toggle.set(true);
    ctx().set_traffic_network_map(Some(map.clone()));
    let d = D::new();
    let t = &d.tr.car.vehicle.base;
    *t.network_occupant.borrow_mut() = Some(a.clone());
    *t.path_info.borrow_mut() = Some(pi_a.clone());
    t.put_path_key(0x0200_0001);
    d.st().with(|s| s.cmds.short_press[9] = 1);
    log_take();
    Train::player_drive_junction_lookahead(&d);
    let log = log_take();
    assert_eq!(pi_a.counts.count("GetPathByKey"), 1);
    assert_eq!(pi_b.counts.count("GetPathByKey"), 1, "the second step asks b's path info for the new key");
    assert!(log.contains("map.GetTileInfoAtNeighborEdge(a,0x1,0x0,0x0)"), "{log}");
    assert!(log.contains("map.GetTileInfoAtNeighborEdge(b,0x2,0x0,0x0)"), "{log}");
    assert!(log.contains("pib.GetPathsNearStartPoint(0x2,0x3,0xff,4)"), "edge (1 + 2) & 3, type 2: {log}");
    assert!(log.contains("map.GetTrainJunctionPath(b,0x0)"), "edge (2 + 2) & 3: {log}");
    assert_eq!((map.counts.count("ToggleTrainJunction"), steps.get()), (1, 2));
    assert_eq!(d.count("sound"), 1, "toggled: the sound and the end");
    // Without a junction path the toggle is not asked and the lookahead goes on (6 steps).
    map.junction.set(0);
    steps.set(1);
    Train::player_drive_junction_lookahead(&d);
    assert_eq!(map.counts.count("ToggleTrainJunction"), 1);
    assert_eq!(map.counts.count("GetTileInfoAtNeighborEdge"), 2 + 6);
    ctx().set_traffic_network_map(None);
}

#[test]
fn junction_lookahead_tries_chained_tiles_and_stops_without_paths() {
    let map = Map::new("map");
    let a = NetOcc::new("a");
    let b = NetOcc::new("b");
    let c2 = NetOcc::new("c");
    let pi_b = line_pi("pib");
    *b.path_info.borrow_mut() = Some(pi_b.clone());
    let (bb, cc) = (b.clone(), c2.clone());
    map.set_tiles(move |_| Some(tile(&bb, Some(tile(&cc, None)))));
    ctx().set_traffic_network_map(Some(map.clone()));
    let d = D::new();
    let t = &d.tr.car.vehicle.base;
    *t.network_occupant.borrow_mut() = Some(a.clone());
    *t.path_info.borrow_mut() = Some(line_pi("pia"));
    Train::player_drive_junction_lookahead(&d);
    assert_eq!(pi_b.counts.count("GetPathsNearStartPoint"), 2, "the chained tile with the first tile's path info");
    assert_eq!(c2.counts.count("GetPathInfo"), 0);
    assert_eq!(map.counts.count("GetTileInfoAtNeighborEdge"), 1, "no path on any tile: stop");
    // No tile at the edge: the same step again, up to the lookahead count.
    let map2 = Map::new("map2");
    ctx().set_traffic_network_map(Some(map2.clone()));
    Train::player_drive_junction_lookahead(&d);
    assert_eq!(map2.counts.count("GetTileInfoAtNeighborEdge"), 6);
    // No occupant: nothing.
    *t.network_occupant.borrow_mut() = None;
    Train::player_drive_junction_lookahead(&d);
    assert_eq!(map2.counts.count("GetTileInfoAtNeighborEdge"), 6);
    ctx().set_traffic_network_map(None);
}

#[test]
fn tick_runs_the_lookahead_only_on_command_9() {
    let map = Map::new("map");
    ctx().set_traffic_network_map(Some(map.clone()));
    let mut d = D::new();
    d.params = None;
    d.lookahead = 2;
    let t = &d.tr.car.vehicle.base;
    *t.network_occupant.borrow_mut() = Some(NetOcc::new("a"));
    *t.path_info.borrow_mut() = Some(line_pi("pia"));
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(map.counts.count("GetTileInfoAtNeighborEdge"), 0);
    d.st().with(|s| s.cmds.short_press[9] = 1);
    assert!(Train::do_player_drive_tick_with(&d, 1.0));
    assert_eq!(map.counts.count("GetTileInfoAtNeighborEdge"), 2);
    ctx().set_traffic_network_map(None);
}

/// The train on `a` with key `0x0200_0001` and the path (0,0,0)-(10,0,0); the map's tile at that
/// edge holds `b` (cell 3, 4), the one after it `c` (cell 5, 6).
fn destination_setup(junction: i32) -> (D, Rc<Map>, Rc<PathInfo>) {
    let map = Map::new("map");
    let a = NetOcc::new("a");
    let b = NetOcc::new("b");
    let c2 = NetOcc::new("c");
    b.cell.set((3, 4));
    c2.cell.set((5, 6));
    let pi_b = pi_new("pib");
    *b.path_info.borrow_mut() = Some(pi_b.clone());
    let (aa, bb, cc) = (a.clone(), b.clone(), c2.clone());
    map.set_tiles(move |from| {
        let from_a = Rc::as_ptr(from).cast::<()>() == Rc::as_ptr(&aa).cast::<()>();
        Some(if from_a { tile(&bb, None) } else { tile(&cc, None) })
    });
    map.junction.set(junction);
    ctx().set_traffic_network_map(Some(map.clone()));
    let d = D::new();
    let t = &d.tr.car.vehicle.base;
    *t.network_occupant.borrow_mut() = Some(a.clone());
    t.put_path_key(0x0200_0001);
    *t.path.borrow_mut() =
        Some(PathInfoPath { points: vec![vz(0.0, 0.0, 0.0), vz(10.0, 0.0, 0.0)], length: 10.0, flags: 0 });
    (d, map, pi_b)
}

#[test]
fn new_destination_takes_a_close_junction_path() {
    let (d, map, pi_b) = destination_setup(0x77);
    *pi_b.by_key.borrow_mut() =
        Some(PathInfoPath { points: vec![vz(11.0, 0.0, 1.0), vz(20.0, 0.0, 0.0)], length: 9.0, flags: 0 });
    log_take();
    assert!(Train::choose_new_player_drive_destination_with(&d, &vz(1.0, 0.0, 0.0)));
    let log = log_take();
    assert!(log.contains("map.GetTileInfoAtNeighborEdge(a,0x1,0x0,0x2)"), "the key's path type: {log}");
    assert!(log.contains("map.GetTrainJunctionPath(b,0x3)"), "{log}");
    assert_eq!(pi_b.counts.count("GetPathByKey"), 2, "the junction path, asked again");
    assert_eq!(d.count("edge"), 0);
    assert_eq!(d.log(), ["trip true 0x77 true", "mark 3 4", "mark 5 6"]);
    assert!(log.contains("map.GetTileInfoAtNeighborEdge(b,0x77,0x0,0x0)"), "{log}");
    assert_eq!(map.counts.count("GetTileInfoAtNeighborEdge"), 2);
    ctx().set_traffic_network_map(None);
}

#[test]
fn new_destination_far_junction_goes_by_the_heading() {
    let (d, _map, pi_b) = destination_setup(0x77);
    *pi_b.by_key.borrow_mut() = Some(PathInfoPath { points: vec![vz(13.0, 0.0, 0.0)], length: 0.0, flags: 0 });
    *pi_b.near.borrow_mut() = Box::new(|| vec![0x0200_0105u32]);
    log_take();
    assert!(Train::choose_new_player_drive_destination_with(&d, &vz(0.0, 0.0, 1.0)));
    let log = log_take();
    assert_eq!(d.log()[0], "edge 0 0 1 from 1", "GetEdgeFromVector starts from the key's edge");
    assert!(log.contains("pib.GetPathsNearStartPoint(0x2,0x3,0x1,0.5)"), "{log}");
    assert_eq!(&d.log()[1..], ["trip true 0x2000105 true", "mark 3 4", "mark 5 6"]);
    assert_eq!(pi_b.counts.count("GetPathByKey"), 2, "the junction path, then the key's path");
    ctx().set_traffic_network_map(None);
}

#[test]
fn new_destination_falls_back_to_the_best_path_or_fails() {
    let (d, map, pi_b) = destination_setup(0);
    *pi_b.best.borrow_mut() = Some((PathInfoPath { points: vec![vz(10.0, 0.0, 0.0)], length: 0.0, flags: 0 }, 0x42));
    log_take();
    assert!(Train::choose_new_player_drive_destination_with(&d, &vz(0.0, 0.0, 1.0)));
    let log = log_take();
    assert!(log.contains("pib.GetBestPath(0x2,0x3,0xff)"), "{log}");
    assert_eq!(pi_b.counts.count("GetPathByKey"), 0, "no junction key: no GetPath");
    assert_eq!(&d.log()[1..], ["trip true 0x42 true", "mark 3 4", "mark 5 6"]);
    // No best path: false, no trip.
    *pi_b.best.borrow_mut() = None;
    d.log.borrow_mut().clear();
    assert!(!Train::choose_new_player_drive_destination_with(&d, &vz(0.0, 0.0, 1.0)));
    assert_eq!(d.count("trip"), 0);
    // No tile at the edge: false at once.
    let empty = Map::new("empty");
    ctx().set_traffic_network_map(Some(empty.clone()));
    assert!(!Train::choose_new_player_drive_destination_with(&d, &vz(0.0, 0.0, 1.0)));
    assert_eq!(empty.counts.count("GetTrainJunctionPath"), 0);
    let _ = map;
    ctx().set_traffic_network_map(None);
}

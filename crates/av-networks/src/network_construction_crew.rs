use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::ctx;
use std::sync::{Mutex, MutexGuard};

use av_iface::types::Vector3;
use av_lib::lot_base_texture_occupant::{local_now, local_time_random_seed, static_random_seed};
use framework::class_registry::GuidClock;
use framework::random::RandomSuper;

/// XOR applied to the random generator's seed; used on its own when the date's julian day is 0.
pub const RANDOM_SEED_XOR: u32 = 0x6c09_c07b;

/// Pi, stored as its f64 bit pattern.
pub const K_PI: f64 = f64::from_bits(0x4009_21fb_6000_0000);

/// Degrees-to-radians factor, stored as its f64 bit pattern.
pub const K_DEGREES_TO_RADIANS_FACTOR: f64 = f64::from_bits(0x3f91_df46_aaaa_aaab);

const P: f32 = 5.3; // 0x40a9999a
/// The nine automaton points: a 3x3 grid in x and z.
pub const AUTOMATA_POINTS: [Vector3; 9] = [
    Vector3::new(-P, 0.0, -P),
    Vector3::new(0.0, 0.0, -P),
    Vector3::new(P, 0.0, -P),
    Vector3::new(-P, 0.0, 0.0),
    Vector3::new(0.0, 0.0, 0.0),
    Vector3::new(P, 0.0, 0.0),
    Vector3::new(-P, 0.0, P),
    Vector3::new(0.0, 0.0, P),
    Vector3::new(P, 0.0, P),
];

/// The random generator. [`static_init`] seeds it when it runs at startup; if that has not happened, the first use seeds it. Either way the seed comes from the wall clock.
static RANDOM: Mutex<Option<RandomSuper>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<RandomSuper>> {
    RANDOM.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Startup initialisation. Builds the random generator with a seed of the local time, counted as a program-start generator's (seconds from Julian day 0), `XORed` with [`RANDOM_SEED_XOR`]. If the date's julian day is 0, the seed is just the XOR constant.
/// The other header constants (percentage, colour and vector zero/one values) are Rust constants where their types live, in `av_audio::audio_listener`. Pi, the degrees factor and the automaton points are the constants above.
pub fn static_init(clock: &dyn GuidClock) {
    let seed = static_random_seed(clock.local(clock.now()), RANDOM_SEED_XOR);
    *lock() = Some(RandomSuper::new(seed).game_static());
}

/// Access to `sRandom`, in the original's order of calls (sequential).
pub fn with_s_random<R>(f: impl FnOnce(&mut RandomSuper) -> R) -> R {
    let mut g = lock();
    f(g.get_or_insert_with(|| RandomSuper::new(static_random_seed(local_now(), RANDOM_SEED_XOR)).game_static()))
}

/// The 3D view slot, `ctx().try_view3d`, filled when the view is initialised. It is read without a null check, so a null value panics.
fn view3d() -> std::rc::Rc<dyn av_iface::View3DWinInterface> {
    ctx().view3d()
}

/// Network flag cleared by [`mark_occupant_usable_with`] at view level 1.
pub const NETWORK_FLAG_CLEARED_AT_VIEW_LEVEL_1: u32 = 0x4000;
/// Network flag set by [`mark_occupant_usable_with`] at the end.
pub const NETWORK_FLAG_USABLE: u32 = 0x1000_0000;

/// Static wrapper: calls [`mark_occupant_usable_with`] with the 3D view slot.
pub fn mark_occupant_usable(occ: Option<&std::rc::Rc<dyn av_iface::NetworkOccupantInterface>>) {
    mark_occupant_usable_with(occ, view3d);
}

/// Core of the usable-marking. A null occupant does nothing. Otherwise, if the current view level is 1, clears the view-level-1 network flag. Then makes the occupant's occupant subobject visible, without a null check, and sets the usable network flag.
pub fn mark_occupant_usable_with(
    occ: Option<&std::rc::Rc<dyn av_iface::NetworkOccupantInterface>>,
    view3d: impl FnOnce() -> std::rc::Rc<dyn av_iface::View3DWinInterface>,
) {
    let Some(occ) = occ else { return };
    if view3d().get_current_view_level() == 1 {
        occ.clear_network_flag(NETWORK_FLAG_CLEARED_AT_VIEW_LEVEL_1);
    }
    let o = occ.as_occupant().expect("cISC4NetworkOccupant::AsOccupant (this+8, never null)");
    o.set_visibility(true, true);
    occ.set_network_flag(NETWORK_FLAG_USABLE);
}

/// Does nothing for a missing or empty list. Otherwise marks each occupant usable, in order. If `release` is set, the references are dropped by emptying the vector, which is what holds them.
pub fn mark_occupants_usable(
    list: Option<&mut Vec<std::rc::Rc<dyn av_iface::NetworkOccupantInterface>>>,
    release: bool,
) {
    let Some(list) = list else { return };
    if list.is_empty() {
        return;
    }
    for occ in list.iter() {
        mark_occupant_usable(Some(occ));
    }
    if release {
        list.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// NetworkConstructionCrew (R9-O0-22a): the struct with the members these bodies touch
// (offsets from `tools/sc4skel.py NetworkConstructionCrew`, sizeof 0x98), the vehicle and
// crew records, and AddNetworkSegment / PlaceVehicle / PlaceLeadVehicle / MoveVehicleToNextCell /
// SetVehicleEndPoint / StopConstruction. The other methods are other fichas' (signatures below,
// with their `todo!`).
// ---------------------------------------------------------------------------------------------

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{AutomatonInterface, GridPoint, NetworkOccupantInterface};

use crate::network_tool::DraggedStep;

/// The construction vehicle of a vehicle info record (`vehicle`): the calls the crew makes on it
/// (a traffic automaton: three calls from the automaton interface, and two from the class).
pub trait CrewVehicle {
    fn get_orientation(&self, dir: &mut [f32; 3]) -> bool;
    fn move_to(&self, pos: &[f32; 3], dir: &[f32; 3]);
    fn set_opacity(&self, opacity: f32, time: f32);
    fn set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge: u32,
        path: Option<&[[f32; 3]]>,
        b: bool,
    ) -> bool;
    /// Sets the offset along the automaton's path.
    fn set_path_offset(&self, offset: f32);
    /// Writes the automaton's position into the given array.
    fn get_position(&self, pos: &mut [f32; 3]);
    /// Interpolates a position along the path at the given distance. The same vector is passed in and out; the other arguments are null.
    fn interpolate_along_path(&self, dist: f32, pos: &mut [f32; 3]) -> bool;
    /// The AutomatonInterface itself (`DestroyVehicle`'s `RemoveCallback` / `RemoveAutomaton`); None in fakes.
    fn automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
}

/// The construction vehicle `CreateConstructionVehicle` makes: the AutomatonInterface the vehicle
/// manager gives, with its TrafficAutomaton face (QI 0x8b99ee7c) for the class slots.
pub struct AutomatonCrewVehicle {
    a: Rc<dyn AutomatonInterface>,
    t: Option<Rc<dyn av_automata::traffic_automata::TrafficAutomatonClass>>,
}

impl AutomatonCrewVehicle {
    pub fn new(a: Rc<dyn AutomatonInterface>) -> Self {
        let t = av_automata::traffic_automata::traffic_class_of(&a);
        Self { a, t }
    }
    fn traffic(&self) -> &Rc<dyn av_automata::traffic_automata::TrafficAutomatonClass> {
        self.t.as_ref().expect("construction vehicle without cSC4TrafficAutomaton (QI 0x8b99ee7c)")
    }
}

impl CrewVehicle for AutomatonCrewVehicle {
    fn get_orientation(&self, dir: &mut [f32; 3]) -> bool {
        self.a.get_orientation(dir)
    }
    fn move_to(&self, pos: &[f32; 3], dir: &[f32; 3]) {
        self.a.move_to(Some(pos), Some(dir));
    }
    fn set_opacity(&self, opacity: f32, time: f32) {
        self.a.set_opacity(opacity, time);
    }
    fn set_path(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        edge: u32,
        path: Option<&[[f32; 3]]>,
        b: bool,
    ) -> bool {
        // The original passes a std::vector<Vector3>*: the port's tPath with only the points.
        let p = path.map(|pts| av_iface::PathInfoPath {
            points: pts.iter().map(|q| Vector3 { x: q[0], y: q[1], z: q[2] }).collect(),
            ..Default::default()
        });
        self.traffic().set_path(occ, edge, p.as_ref(), b)
    }
    fn set_path_offset(&self, offset: f32) {
        self.traffic().traffic().set_path_offset(offset);
    }
    fn get_position(&self, pos: &mut [f32; 3]) {
        self.a.get_position(pos);
    }
    fn interpolate_along_path(&self, dist: f32, pos: &mut [f32; 3]) -> bool {
        let start = Vector3 { x: pos[0], y: pos[1], z: pos[2] };
        let mut out = start;
        let r = self.traffic().interpolate_along_path_slot(dist, &start, &mut out);
        *pos = [out.x, out.y, out.z];
        r
    }
    fn automaton(&self) -> Option<Rc<dyn AutomatonInterface>> {
        Some(self.a.clone())
    }
}

/// Record for one construction vehicle.
#[derive(Clone, Default)]
pub struct VehicleInfo {
    /// 0 for the lead vehicle.
    pub follower_kind: u32,
    /// The vehicle's type (`init_construction_crew` copies the crew's two vehicle types here).
    pub vehicle_type: u32,
    /// The vehicle.
    pub vehicle: Option<Rc<dyn CrewVehicle>>,
    /// The point it heads to (a three-component vector).
    pub target: [f32; 3],
    pub arrived: u8,
    pub on_path: u8,
    /// The network occupant it is on (holding a reference).
    pub occupant: Option<Rc<dyn NetworkOccupantInterface>>,
}

/// A COM object the crew stops with `stop` (argument 0) and releases (its creator is in another
/// sheet).
pub trait CrewHandle {
    fn stop(&self, a: u32);
}

/// Crew data fields that `StopConstruction` touches.
#[derive(Default)]
pub struct ConstructionCrewData {
    /// (0 = stopped).
    pub speed: u32,
    /// The cells the crew still has (-1 when it ran out of occupants).
    pub cells_remaining: i32,
    /// The occupant being built (holding a reference).
    pub occupant: Option<Rc<dyn NetworkOccupantInterface>>,
    pub handle: Option<Rc<dyn CrewHandle>>,
    /// A list of automatons (pedestrians, each holding a reference).
    pub workers: Vec<Rc<dyn AutomatonInterface>>,
    /// A list of network occupants.
    pub occupants: Vec<Rc<dyn NetworkOccupantInterface>>,
    /// The two vehicles.
    pub vehicle_68: VehicleInfo,
    pub vehicle_90: VehicleInfo,
    /// Millisecond timer. `StopConstruction` stops it, `BeginConstruction` and `MoveConstructionCrewToNextCell` restart it, and `DoAnimationTick` reads it.
    pub timer: CrewTimer,
    /// The bool the crew passes to the vehicle placement calls, including
    /// `set_vehicle_end_point` (cleared when construction begins and by
    /// `create_crews_for_segment`).
    pub vehicle_flag: bool,
}

/// The timer of the crew data (units 4, milliseconds, read via `av_win::rz::ticks_ms`).
pub struct CrewTimer(pub av_win::controls::value_support::Timer);
impl Default for CrewTimer {
    /// Default timer, built with unit 4 (milliseconds).
    fn default() -> Self {
        CrewTimer(av_win::controls::value_support::Timer::new(
            av_win::controls::value_support::timer_units::MILLISECONDS,
        ))
    }
}

/// Plain-data part of the construction crew: the init arguments, flags, reference count and the dragged steps and cells. It holds no handles, so it is `Send + Sync`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkCrewState {
    /// Init's speed * 1000, truncated to an integer (low 32 bits), used as each crew's starting speed.
    pub speed: i32,
    /// Init's rate divided by 1000000 (distance per ms in `animate_vehicle`).
    pub rate: f32,
    /// The kind (1: one crew walks all the cells; else `create_crews_for_segment`).
    pub kind: u32,
    /// Reference count.
    pub ref_count: u32,
    /// Whether init has been done.
    pub inited: bool,
    /// Whether the crew is registered with the animation tick manager.
    pub ticking: bool,
    /// The first vehicle's type (the init function's 4th argument).
    pub vehicle_a: u32,
    /// The second vehicle's type (the init function's 5th argument).
    pub vehicle_b: u32,
    /// The path type `search_for_edge` tries after type 1 (init's path type argument).
    pub path_type: u32,
    /// The dragged network steps.
    pub steps: Vec<DraggedStep>,
    /// The cells of the steps.
    pub cells: Vec<GridPoint<u32>>,
}

/// Destruction frees the vector of crews and the lists. The objects they point to are released by their own Drop.
#[derive(Default)]
pub struct NetworkConstructionCrew {
    /// `this` as an Rc (QI, message server, tick manager, network manager).
    /// Self handle: `me_face`, `me_target` hand out `this` and run through `&self` (no `Rc` reaches them).
    pub me: std::rc::Weak<NetworkConstructionCrew>,
    /// The sound system (holding a reference) while initialized: the messages only go out with it.
    pub sound: RefCell<Option<Rc<dyn av_iface::sl::SndSysInterface>>>,
    /// A list of network occupants.
    pub occupants: RefCell<Vec<Rc<dyn NetworkOccupantInterface>>>,
    /// A list of construction crew data records.
    pub crews: RefCell<Vec<ConstructionCrewData>>,
    /// The plain-data scalars, the dragged steps and the cells.
    pub st: RefCell<NetworkCrewState>,
}

/// The crew's calls into code other fichas port (signatures with their `todo!`), so a test can
/// replace them.
pub trait CrewHooks {
    /// Scans from the front for the first occupant whose occupied cell is (x, z). Returns None if there is none. The two output values are locals reused across every loop iteration and never reset; they start at 0.
    fn find_network_occupant_for_cell(
        &self,
        list: &[Rc<dyn NetworkOccupantInterface>],
        x: u32,
        z: u32,
    ) -> Option<usize> {
        let (mut cx, mut cz) = (0u32, 0u32);
        for (i, occ) in list.iter().enumerate() {
            occ.get_occupied_cell(&mut cx, &mut cz);
            if cx == x && cz == z {
                return Some(i);
            }
        }
        None
    }
    /// Method form of [`mark_occupants_usable`]. The references the caller drops act as its release.
    fn mark_occupants_usable(&self, list: &[Rc<dyn NetworkOccupantInterface>], usable: bool) {
        mark_occupants_usable(Some(&mut list.to_vec()), usable);
    }
    /// Marks one occupant usable, using the view from [`CrewHooks::view3d`].
    fn mark_occupant_usable(&self, occ: &Rc<dyn NetworkOccupantInterface>) {
        mark_occupant_usable_with(Some(occ), || self.view3d());
    }
    /// Returns the 3D view slot, which is read without a null check.
    fn view3d(&self) -> Rc<dyn av_iface::View3DWinInterface> {
        view3d()
    }
    /// Creates the vehicle automaton at the occupant's position, or at the origin if there is no occupant. It uses the city's vehicle manager and does nothing if there is none. The call passes the type `0x4002`, the flags `0x3b000` and 50, and two fixed IDs plus the info's own ID.
    /// If an automaton is created, it clears flag 2 on it, stores it in the info, sets the info's active flag, and keeps the occupant in the info.
    fn create_construction_vehicle(&self, occ: Option<&Rc<dyn NetworkOccupantInterface>>, info: &mut VehicleInfo) {
        let mut pos = Vector3::default();
        if let Some(o) = occ {
            let mut p = [0f32; 3];
            o.as_occupant().expect("AsOccupant (slot 48) null: the original crashes").get_position(&mut p);
            pos = Vector3 { x: p[0], y: p[1], z: p[2] };
        }
        let key = av_iface::PersistResourceKey {
            type_id: 0x5ad0_e817,
            group_id: 0xbadb_57f1,
            instance_id: info.vehicle_type,
        };
        let Some(vm) = ctx().try_city().and_then(|c| c.get_vehicle_manager()) else { return };
        let Some(a) = vm.create_automaton(0x4002, &pos, 0x3b000, &key, None, 50, None) else { return };
        a.set_automata_flag(2, false);
        info.vehicle = Some(Rc::new(AutomatonCrewVehicle::new(a)) as Rc<dyn CrewVehicle>);
        info.on_path = 1;
        info.occupant = occ.cloned();
    }
    /// See [`NetworkConstructionCrew::get_path_midpoint`].
    #[allow(clippy::too_many_arguments)]
    fn get_path_midpoint(
        &self,
        crew: &NetworkConstructionCrew,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        prev: Option<&Rc<dyn NetworkOccupantInterface>>,
        next: Option<&Rc<dyn NetworkOccupantInterface>>,
        out: &mut [f32; 3],
        edge: &mut u32,
        b: bool,
    ) -> bool {
        crew.get_path_midpoint(occ, prev, next, out, edge, b)
    }
    /// If `cur` is not in the list, returns false and writes nothing. If `cur` is the last element, sets next to null and the flag to false, and returns false. Otherwise sets next to the element after `cur` (taking a reference), sets the flag to whether their occupied cells are one step apart (taxicab distance 1), and returns true.
    fn get_next_network_occupant(
        &self,
        list: &[Rc<dyn NetworkOccupantInterface>],
        cur: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        next: &mut Option<Rc<dyn NetworkOccupantInterface>>,
        adjacent: &mut bool,
    ) -> bool {
        let cur_addr = cur.as_ref().map_or(std::ptr::null(), |c| Rc::as_ptr(c).cast::<()>());
        let Some(i) = list.iter().position(|o| Rc::as_ptr(o).cast::<()>() == cur_addr) else { return false };
        match list.get(i + 1) {
            None => {
                *next = None;
                *adjacent = false;
            }
            Some(n) => {
                *next = Some(n.clone());
                let c = cur.as_ref().expect("cur is in the list");
                let (mut x0, mut z0, mut x1, mut z1) = (0u32, 0u32, 0u32, 0u32);
                c.get_occupied_cell(&mut x0, &mut z0);
                n.get_occupied_cell(&mut x1, &mut z1);
                let dx = (x1.cast_signed()).wrapping_sub(x0.cast_signed()).wrapping_abs();
                let dz = (z1.cast_signed()).wrapping_sub(z0.cast_signed()).wrapping_abs();
                *adjacent = dx.wrapping_add(dz) == 1;
            }
        }
        next.is_some()
    }
    /// With a vehicle and an existing city vehicle manager, removes the crew's callback and removes the vehicle's automaton from the manager without the extra flag. The crew never registers as a callback, so the removal passes null. The crew is not a message target, which gives the same result.
    /// Then releases the vehicle and the occupant and clears both.
    fn destroy_vehicle(&self, info: &mut VehicleInfo) {
        if let Some(v) = info.vehicle.take() {
            let vm = ctx().try_city().and_then(|c| c.get_vehicle_manager());
            if let (Some(vm), Some(a)) = (vm, v.automaton()) {
                a.remove_callback(None);
                vm.remove_automaton(Some(&a), false);
            }
        }
        info.occupant = None;
        info.vehicle = None;
    }
    /// `SL::spCity->GetVehicleManager()` (slot 43) is not null.
    fn has_vehicle_manager(&self) -> bool {
        ctx().try_city().and_then(|c| c.get_vehicle_manager()).is_some()
    }
    /// `SL::spCity->GetPedestrianManager()` (slot 44) RemoveAutomaton(a, false) (slot 8).
    fn remove_pedestrian(&self, a: &Rc<dyn AutomatonInterface>) {
        if let Some(m) = ctx().try_city().and_then(|c| c.get_pedestrian_manager()) {
            m.remove_automaton(Some(a), false);
        }
    }
    /// `SL::spTerrain->CellHasWater` (slot 34); None without terrain.
    fn cell_has_water(&self, x: u32, z: u32) -> Option<bool> {
        ctx().try_terrain().map(|t| t.cell_has_water(x, z))
    }
    /// `SL::spCity->GetPedestrianManager()` (slot 44).
    fn pedestrian_manager(&self) -> Option<Rc<dyn AutomataManagerInterface>> {
        ctx().try_city().and_then(|c| c.get_pedestrian_manager())
    }
    /// `SL::spEffectsManager`.
    fn effects_manager(&self) -> Option<Rc<dyn EffectsManagerInterface>> {
        ctx().try_effects_manager()
    }
    /// `SL::spMS2` as MessageServer2Interface .
    fn ms2(&self) -> Option<Rc<dyn m2::MessageServer2Interface>> {
        ctx().try_ms2()
    }
    /// `SL::spSS` (the SndSysInterface): the crew only holds it and tests it for null.
    fn sound_system(&self) -> Option<Rc<dyn av_iface::sl::SndSysInterface>> {
        ctx().try_ss()
    }
    fn atm(&self) -> Option<Rc<dyn AnimationTickManagerInterface>> {
        av_lib::sl_accessor::atm_typed()
    }
    fn network_manager(&self) -> Option<Rc<dyn NetworkManagerInterface>> {
        av_lib::sl_accessor::network_manager()
    }
    /// The automaton's model instance, from its class's `get_model_instance`.
    fn automaton_model(&self, a: &Rc<dyn AutomatonInterface>) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        av_automata::automata::automaton_class(a).get_model_instance()
    }
    /// `localtime(time(0))`, read for each pedestrian's Random seed.
    fn local_time(&self) -> LocalTime {
        local_now()
    }
}

impl NetworkConstructionCrew {
    /// Returns false if there is no occupant. Otherwise reads its path info. If there is one and its path type is 5, calls `copy_paths(255, 1, 5, true)`.
    /// Finds the edges toward `prev` and `next` with `GetEdge`. The result is 255 if the neighbour is absent and -1 if the cells are not adjacent. If one edge is missing it is searched from the other, in reverse for the first. `wildcard` is true when both were missing. With no path info, the output is the occupant's position, the edge is 0, and the result is false; no message is emitted.
    /// `b` swaps `from` and `to`. For path types 1, then the occupant's path type: the key comes from `GetRandomPathWildcard(type, from, to, random, &edge, null)` when `wildcard` is set or an edge is 255. Otherwise the edge is `GetCenterLane(type, from, to)`. The first path found by `GetPath(key)` gives the output as its midpoint and returns true. If none is found, the output is the position, the edge is 0, and the result is false.
    pub fn get_path_midpoint(
        &self,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        prev: Option<&Rc<dyn NetworkOccupantInterface>>,
        next: Option<&Rc<dyn NetworkOccupantInterface>>,
        out: &mut [f32; 3],
        edge: &mut u32,
        b: bool,
    ) -> bool {
        let Some(occ) = occ else { return false };
        let pi = occ.get_path_info();
        if let Some(pi) = &pi
            && self.st.borrow().path_type == 5
        {
            pi.copy_paths(255, PathInfoPathType(1), PathInfoPathType(5), true);
        }
        let mut e0 = prev.map_or(255, |p| self.get_edge(&**occ, &**p));
        let mut e1 = next.map_or(255, |n| self.get_edge(&**occ, &**n));
        let found_any = if e0 == 255 {
            if e1 == 255 {
                false
            } else {
                e0 = self.search_for_edge(&**occ, e1, true);
                true
            }
        } else {
            if e1 == 255 {
                e1 = self.search_for_edge(&**occ, e0, false);
            }
            true
        };
        let (mut from, mut to) = (e0.trunc::<u8>(), e1.trunc::<u8>());
        let both = e0 != 255 && e1 != 255;
        let position = |out: &mut [f32; 3]| {
            occ.as_occupant().expect("AsOccupant (slot 48) null: the original crashes").get_position(out);
        };
        let Some(pi) = pi else {
            position(out);
            *edge = 0;
            return false;
        };
        let types = [1u32, self.st.borrow().path_type];
        if b {
            std::mem::swap(&mut from, &mut to);
        }
        let center = found_any && both;
        let mut path = None;
        for t in types {
            let key = if center {
                let k = pi.get_center_lane(PathInfoPathType(t), from, to).cast_unsigned();
                *edge = k;
                k
            } else {
                with_s_random(|r| pi.get_random_path_wildcard(PathInfoPathType(t), from, to, r, Some(edge), None));
                *edge
            };
            path = pi.get_path_by_key(key, None);
            if path.is_some() {
                break;
            }
        }
        let Some(path) = path else {
            position(out);
            *edge = 0;
            return false;
        };
        let mut m = Vector3::default();
        pi.get_path_midpoint(Some(&path.points), &mut m);
        *out = [m.x, m.y, m.z];
        true
    }
}

/// The crew's own [`CrewHooks`].
pub struct BaseCrewHooks;
impl CrewHooks for BaseCrewHooks {}

/// `k_one` of this unit (1.0).
const K_ONE: f32 = 1.0;

impl NetworkConstructionCrew {
    /// All fields are zeroed and the list is empty. `me` is not set here; see [`Self::new_rc`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds the crew behind an Rc, with `me` set to it.
    pub fn new_rc() -> Rc<Self> {
        Rc::new_cyclic(|me| Self { me: me.clone(), ..Self::default() })
    }

    /// Unless the steps are empty and the list is not, appends every step's cells to the cell list. They are walked from the end nearer the first step's first cell, using taxicab distance (truncated float). A step is appended only if it is not already in the step list (same end cells and kind). Otherwise it is shifted by the old cell count, in the caller's vector too.
    /// Then, for each cell whose occupant is in `list`, that occupant replaces the crew's occupant for the cell (releasing the old one) or is appended, and is taken out of `list`. Last, calls [`mark_occupants_usable`] with `list` and false.
    pub fn add_network_segment(
        &self,
        hooks: &dyn CrewHooks,
        list: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
        steps: &mut [DraggedStep],
        cells: &[GridPoint<u32>],
    ) {
        if !steps.is_empty() || list.is_empty() {
            let n = steps.len().trunc::<i32>();
            if n > 0 {
                let base = self.st.borrow().cells.len().trunc::<u32>();
                for i in 0..n.wrap::<usize>() {
                    let (a, b) = (steps[i].first as usize, steps[i].last as usize);
                    if a > b || a >= cells.len() || b >= cells.len() {
                        continue;
                    }
                    let found = {
                        let st = self.st.borrow();
                        let (my, mc) = (&st.steps, &st.cells);
                        my.iter().any(|s| {
                            mc[s.first as usize].x == cells[a].x
                                && mc[s.first as usize].y == cells[a].y
                                && mc[s.last as usize].x == cells[b].x
                                && mc[s.last as usize].y == cells[b].y
                                && s.kind == steps[i].kind
                        })
                    };
                    let (f0, f1) = (steps[0].first as usize, steps[0].last as usize);
                    let dist_first = ((cells[a].x.to_f32_lossy() - cells[f0].x.to_f32_lossy()).abs()
                        + (cells[a].y.to_f32_lossy() - cells[f0].y.to_f32_lossy()).abs())
                    .trunc_sat::<i32>();
                    let dx_last = (cells[b].x.to_f32_lossy() - cells[f1].x.to_f32_lossy()).abs();
                    let dist_last =
                        ((cells[b].y.to_f32_lossy() - cells[f1].y.to_f32_lossy()).abs() + dx_last).trunc_sat::<i32>();
                    let near_last = dist_last < dist_first;
                    let (step_dir, step_origin): (i32, u32) =
                        if near_last { (-1, a.trunc::<u32>()) } else { (1, b.trunc::<u32>()) };
                    let step_end = if near_last { b.trunc::<u32>() } else { a.trunc::<u32>() };
                    if step_end != step_origin.wrapping_add(step_dir.cast_unsigned()) {
                        let mut idx = i64::from(step_end.cast_signed());
                        let mut left = step_end.wrapping_sub(step_origin);
                        loop {
                            let c = cells[idx.wrap::<usize>()];
                            self.st.borrow_mut().cells.push(GridPoint { x: c.x, y: c.y });
                            if left == 0 {
                                break;
                            }
                            idx += i64::from(step_dir);
                            left = left.wrapping_add(step_dir.cast_unsigned());
                        }
                    }
                    if !found {
                        steps[i].first = steps[i].first.wrapping_add(base);
                        steps[i].last = steps[i].last.wrapping_add(base);
                        self.st.borrow_mut().steps.push(steps[i]);
                    }
                }
            }
            let m = self.st.borrow().cells.len().trunc::<i32>();
            for i in 0..m.max(0).wrap::<usize>() {
                let c = self.st.borrow().cells[i];
                let Some(pos) = hooks.find_network_occupant_for_cell(list, c.x, c.y) else { continue };
                let mine = hooks.find_network_occupant_for_cell(&self.occupants.borrow(), c.x, c.y);
                let occ = list[pos].clone();
                let mut own = self.occupants.borrow_mut();
                match mine {
                    Some(j) => {
                        // Inserted before the old one, which is Released and erased.
                        own.insert(j, occ);
                        own.remove(j + 1);
                    }
                    None => own.push(occ),
                }
                drop(own);
                list.remove(pos);
            }
        }
        hooks.mark_occupants_usable(list, false);
    }

    /// Creates the vehicle if needed, and returns early if none is available. It needs the city's vehicle manager.
    /// The path midpoints of `occ` (toward `next`) and of `next` (from `occ`; without `next`, the same point) give the start and target. Without a path, the vehicle's opacity is 1 off water and 0 on water or without terrain. The vehicle moves to the start, facing the normalised direction to the target. If that direction is shorter than 1e-5, it keeps its orientation.
    /// With a path, the vehicle is set on it at offset 0. Otherwise the occupant is marked usable.
    pub fn place_vehicle(
        &self,
        hooks: &dyn CrewHooks,
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        next: Option<&Rc<dyn NetworkOccupantInterface>>,
        info: &mut VehicleInfo,
        b: bool,
    ) {
        if info.vehicle.is_none() {
            hooks.create_construction_vehicle(occ, info);
            if info.vehicle.is_none() {
                return;
            }
        }
        if !hooks.has_vehicle_manager() {
            return;
        }
        let mut start = [0f32; 3];
        let mut end = [0f32; 3];
        let (mut edge, mut edge2) = (0u32, 0u32);
        let mut on_path = hooks.get_path_midpoint(self, occ, None, next, &mut start, &mut edge, b);
        if next.is_none() {
            end = start;
        } else {
            on_path = hooks.get_path_midpoint(self, next, occ, None, &mut end, &mut edge2, b);
        }
        info.occupant = occ.cloned();
        let vehicle = info.vehicle.clone().expect("vehicle");
        if !on_path {
            let opacity = match hooks.cell_has_water(
                ((start[0] * 0.0625f32).trunc_sat::<i64>()).trunc::<u32>(),
                ((0.0625f32 * start[2]).trunc_sat::<i64>()).trunc::<u32>(),
            ) {
                Some(false) => 1.0,
                None | Some(true) => 0.0,
            };
            vehicle.set_opacity(opacity, 0.0);
        }
        info.target = end;
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let dz = end[2] - start[2];
        let mut dir = [dx, dy, dz];
        let len_sq = dz * dz + (dx * dx + dy * dy);
        let len = len_sq.sqrt();
        if len > 1e-5f32 {
            let inv_len = K_ONE / len;
            dir = [dx * inv_len, dy * inv_len, dz * inv_len];
        } else {
            vehicle.get_orientation(&mut dir);
        }
        vehicle.move_to(&start, &dir);
        if on_path {
            vehicle.set_path(occ, edge, None, true);
            vehicle.set_path_offset(0.0);
            info.arrived = u8::from(next.is_none());
            info.on_path = 1;
        } else {
            if let Some(o) = info.occupant.as_ref() {
                hooks.mark_occupant_usable(o);
            }
            info.arrived = 1;
            info.on_path = 0;
        }
    }

    /// Finds the occupant after `occ` with [`get_next_network_occupant`], keeping it only if the lookup succeeds with its flag set. Places the vehicle between `occ` and that next occupant, sets the vehicle's no-next flag, and makes the vehicle's occupant visible.
    pub fn place_lead_vehicle(
        &self,
        hooks: &dyn CrewHooks,
        list: &[Rc<dyn NetworkOccupantInterface>],
        occ: Option<&Rc<dyn NetworkOccupantInterface>>,
        info: &mut VehicleInfo,
        b: bool,
    ) {
        let mut cur = occ.cloned();
        let mut next = None;
        let mut flag = false;
        let ok = hooks.get_next_network_occupant(list, &mut cur, &mut next, &mut flag);
        if ok && !flag {
            next = None;
        }
        self.place_vehicle(hooks, occ, next.as_ref(), info, b);
        info.arrived = u8::from(next.is_none());
        if let Some(o) = info.occupant.as_ref() {
            o.as_occupant().expect("AsOccupant").set_visibility(true, true);
        }
    }

    /// Returns false without a vehicle or occupant. With no next occupant, destroys the vehicle and returns false. A follower (flagged as such) that reaches `stop` is destroyed and placed again there, and returns false.
    /// Otherwise returns true. If the next occupant's flag is clear, places the vehicle there. If it is set, takes the path midpoint from the current occupant. When a path exists, sets the vehicle on it at offset 0 and advances the occupant. Otherwise places the vehicle and sets the no-next flag to 1.
    pub fn move_vehicle_to_next_cell(
        &self,
        hooks: &dyn CrewHooks,
        list: &[Rc<dyn NetworkOccupantInterface>],
        info: &mut VehicleInfo,
        stop: Option<&Rc<dyn NetworkOccupantInterface>>,
        b: bool,
    ) -> bool {
        if info.vehicle.is_none() || info.occupant.is_none() {
            return false;
        }
        let mut cur = info.occupant.clone();
        let mut next = None;
        let mut flag = false;
        let ok = hooks.get_next_network_occupant(list, &mut cur, &mut next, &mut flag);
        info.occupant = cur;
        if !ok {
            hooks.destroy_vehicle(info);
            return false;
        }
        let same = match (next.as_ref(), stop) {
            (Some(a), Some(s)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(s)),
            (None, None) => true,
            _ => false,
        };
        if info.follower_kind != 0 && same {
            hooks.destroy_vehicle(info);
            self.place_vehicle(hooks, next.as_ref(), None, info, b);
            return false;
        }
        if flag {
            let mut mid = [0f32; 3];
            let mut edge = 0u32;
            let cur = info.occupant.clone();
            if hooks.get_path_midpoint(self, next.as_ref(), cur.as_ref(), None, &mut mid, &mut edge, b) {
                let v = info.vehicle.clone().expect("vehicle");
                v.set_path(next.as_ref(), edge, None, true);
                v.set_path_offset(0.0);
                info.occupant = next.clone();
            } else {
                self.place_vehicle(hooks, next.as_ref(), None, info, b);
                info.arrived = 1;
            }
        } else {
            self.place_vehicle(hooks, next.as_ref(), None, info, b);
        }
        true
    }

    /// Like `move_vehicle_to_next_cell`, but a path midpoint found on the way only becomes the target
    /// (the position fields are set to 0). When the lead vehicle (its `follower_kind` cleared) is
    /// moved, the next occupant is made visible.
    pub fn set_vehicle_end_point(
        &self,
        hooks: &dyn CrewHooks,
        list: &[Rc<dyn NetworkOccupantInterface>],
        stop: Option<&Rc<dyn NetworkOccupantInterface>>,
        info: &mut VehicleInfo,
        b: bool,
    ) -> bool {
        if info.vehicle.is_none() || info.occupant.is_none() {
            return false;
        }
        let mut cur = info.occupant.clone();
        let mut next = None;
        let mut flag = false;
        let ok = hooks.get_next_network_occupant(list, &mut cur, &mut next, &mut flag);
        info.occupant = cur;
        if !ok {
            hooks.destroy_vehicle(info);
            return false;
        }
        let same = match (next.as_ref(), stop) {
            (Some(a), Some(s)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(s)),
            (None, None) => true,
            _ => false,
        };
        let r;
        if info.follower_kind != 0 && same {
            hooks.destroy_vehicle(info);
            r = false;
            self.place_vehicle(hooks, next.as_ref(), None, info, b);
            info.arrived = 1;
        } else if !flag {
            r = true;
            self.place_vehicle(hooks, next.as_ref(), None, info, b);
            info.arrived = 1;
        } else {
            let mut mid = [0f32; 3];
            let mut edge = 0u32;
            let cur = info.occupant.clone();
            let found = hooks.get_path_midpoint(self, next.as_ref(), cur.as_ref(), None, &mut mid, &mut edge, b);
            if found {
                info.target = mid;
                info.arrived = 0;
            } else {
                self.place_vehicle(hooks, next.as_ref(), None, info, b);
                info.arrived = 1;
            }
            r = true;
        }
        if info.follower_kind == 0 {
            next.as_ref().expect("next occupant").as_occupant().expect("AsOccupant").set_visibility(true, true);
        }
        r
    }

    /// Stops construction: the effect is stopped and released (`handle`), the occupant is marked
    /// usable and its reference released (`occupant`), and every worker is removed from the city's
    /// pedestrian manager (releasing it), after which the worker vector (`workers`) is emptied. When
    /// `all` is set, both vehicles are destroyed and the list's occupants are marked usable and
    /// dropped. `speed` is set to 0 and the timer stops.
    pub fn stop_construction(&self, hooks: &dyn CrewHooks, crew: &mut ConstructionCrewData, all: bool) {
        if let Some(h) = crew.handle.take() {
            h.stop(0);
        }
        if let Some(o) = crew.occupant.take() {
            hooks.mark_occupant_usable(&o);
        }
        for w in std::mem::take(&mut crew.workers) {
            hooks.remove_pedestrian(&w);
        }
        if all {
            hooks.destroy_vehicle(&mut crew.vehicle_68);
            hooks.destroy_vehicle(&mut crew.vehicle_90);
            hooks.mark_occupants_usable(&crew.occupants, true);
            crew.occupants.clear();
        }
        crew.speed = 0;
        crew.timer.0.stop();
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-03a: COM and lifecycle (QI/AddRef/Release/FinalRelease, Init/Shutdown, StaticInit/
// StaticShutdown), the crews (InitConstructionCrew, BeginConstruction, CreateCrewsForSegment),
// the dust and the pedestrians (CreateConstructionParticles/Automata), the messages, the
// vehicles (AnimateVehicle, StartLeadVehicleMoving, MoveConstructionCrewToNextCell), the edges
// (GetEdge, SearchForEdge) and the crew-count property of the occupants.
// ---------------------------------------------------------------------------------------------

use std::sync::atomic::{AtomicBool, Ordering};

use av_iface::types::{Matrix3, Transform};
use av_iface::{
    AnimationTickManagerInterface, AutomataManagerInterface, EffectsManagerInterface, ModelInstanceAnimatedInterface,
    NetworkManagerInterface, OccupantInterface, PathInfoPathType, PersistResourceKey, PropertyHolderInterface,
    VisualEffectInterface, VisualEffectTransitionType,
};
use framework::Object;
use framework::class_registry::LocalTime;
use framework::message2 as m2;
use framework::random::Random;

/// The interface ID that interface lookup accepts.
pub const IID_NETWORK_CONSTRUCTION_CREW: u32 = 0x4522_94aa;
/// The two message types Init registers for (and Shutdown removes): 0x99ef1143, 0x26d31ec2.
pub const CREW_NOTIFICATIONS: Subscriptions = subscriptions![msg::OccupantRemoved, msg::CityPreShutdown];
/// Message posted when a crew starts (`CreateConstructionCrewParticleEffect`, data2 = 1) or runs
/// out of occupants (`MoveConstructionCrewToNextCell`, data2 = 0).
pub const MSG_CREW_STARTED_OR_DONE: u32 = <msg::ConstructionToggle as MessageId>::ID;
/// Message posted when a crew moves to the next cell (`MoveConstructionCrewToNextCell`).
pub const MSG_CREW_NEXT_CELL: u32 = <msg::ConstructionUpdate as MessageId>::ID;
/// Property of the network occupants with the number of crews on them (0xaa24ae57).
pub const PROP_CONSTRUCTION_CREW_COUNT: u32 = 0xaa24_ae57;
/// Priority of the crew in the animation tick manager (`$0xc0`).
pub const CREW_TICK_PRIORITY: u32 = 192;
/// `CreateAutomaton`'s first and third arguments for the pedestrians (0x4101, 0x3a000).
pub const PEDESTRIAN_KIND: u32 = 0x4101;
pub const PEDESTRIAN_FLAGS: u32 = 0x3a000;
/// Fractions along each path at which automata are placed: 0.25, 0.5 and 0.75.
pub const PATH_DISTANCES: [f32; 3] = [0.25, 0.5, 0.75];
/// Values added to an edge when searching for a path: the opposite edge, the two sides, and the same edge.
pub const SEARCH_EDGE_ORDER: [i32; 4] = [2, 3, 5, 0];

/// Whether the crew's static data has been initialized.
static INITED: AtomicBool = AtomicBool::new(false);

/// `__sincosf_stret`: the `x86_64` libm the original binds, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::sincosf as sincosf_x86;

use framework::cast::*;
use framework::x86::cvttss2si64;

/// Reads a property's value as a u32 from the property holder.
fn prop_value_u32(h: &dyn PropertyHolderInterface, id: u32, out: &mut u32) -> bool {
    match h.get_property(id) {
        Some(p) => p.get_property_value().get_val_uint32(out) & 0xff != 0,
        None => false,
    }
}

/// The occupant's property holder (`AsOccupant`, slot 6 `AsPropertyHolder`).
fn crew_holder(occ: &dyn NetworkOccupantInterface) -> Option<Rc<dyn PropertyHolderInterface>> {
    occ.as_occupant().and_then(|o| o.as_property_holder())
}

fn same_occupant(a: Option<&Rc<dyn NetworkOccupantInterface>>, b: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
        (None, None) => true,
        _ => false,
    }
}

/// The dust effect created for the crew is held here. Stopping it (its `Stop` with a transition type) is what `stop_construction` does.
pub struct EffectHandle(pub Rc<dyn VisualEffectInterface>);
impl CrewHandle for EffectHandle {
    fn stop(&self, a: u32) {
        self.0.stop(VisualEffectTransitionType(a));
    }
}

/// Adds one to the crew count stored on a network occupant. If the property is missing it is created first. Returns the count from before the increment, or 0 when the occupant has no property holder.
pub fn add_crew_to_network_occupant(occ: &dyn NetworkOccupantInterface) -> u32 {
    let mut n = 0u32;
    let Some(h) = crew_holder(occ) else { return 0 };
    if !prop_value_u32(&*h, PROP_CONSTRUCTION_CREW_COUNT, &mut n) {
        h.add_property_data(PROP_CONSTRUCTION_CREW_COUNT, std::ptr::null_mut(), 1, false);
    }
    av_lib::property::PropertyHelp::set_property_value_uint32(&*h, PROP_CONSTRUCTION_CREW_COUNT, n.wrapping_add(1));
    n
}

/// Like `add_crew_to_network_occupant`, but a count of 0 stays at 0 and 0 is returned. Otherwise the count goes down by one and the new count is returned.
pub fn remove_crew_from_network_occupant(occ: &dyn NetworkOccupantInterface) -> u32 {
    let mut n = 0u32;
    let Some(h) = crew_holder(occ) else { return 0 };
    if !prop_value_u32(&*h, PROP_CONSTRUCTION_CREW_COUNT, &mut n) {
        h.add_property_data(PROP_CONSTRUCTION_CREW_COUNT, std::ptr::null_mut(), 1, false);
    }
    if n == 0 {
        return 0;
    }
    n -= 1;
    av_lib::property::PropertyHelp::set_property_value_uint32(&*h, PROP_CONSTRUCTION_CREW_COUNT, n);
    n
}

/// Returns the crew count stored on a network occupant, or 0 when the property is missing or there is no property holder.
pub fn get_network_occupant_crew_count(occ: &dyn NetworkOccupantInterface) -> u32 {
    let mut n = 0u32;
    let Some(h) = crew_holder(occ) else { return 0 };
    prop_value_u32(&*h, PROP_CONSTRUCTION_CREW_COUNT, &mut n);
    n
}

/// One staircase front of `CreateCrewsForSegment`: the cell it is on and its two toggles.
struct Front {
    x: u32,
    z: u32,
    /// -0x29 / -0x34: the next step is in x.
    x_turn: bool,
    /// -0x38 / -0x2a: the toggle that lets a z step through.
    z_turn: bool,
}

impl Front {
    /// One step of the front: it moves along x when `x_turn` is set. Otherwise the first time (while `z_turn` is clear) it does not move, and afterwards it moves along z. `z_turn` flips on every step.
    fn step(&mut self, sx: i32, sz: i32) {
        if self.x_turn {
            self.x = (self.x.cast_signed()).wrapping_add(sx).cast_unsigned();
            self.x_turn = false;
        } else if !self.z_turn {
            self.x_turn = true;
        } else {
            self.z = (self.z.cast_signed()).wrapping_add(sz).cast_unsigned();
            self.x_turn = true;
        }
        self.z_turn = !self.z_turn;
    }
}

impl NetworkConstructionCrew {
    /// Treats this object as the network manager that registered the crew, and returns the crew's interface.
    fn me_face(&self) -> Option<Rc<av_iface::NetworkConstructionCrew>> {
        self.me.upgrade().map(|r| r as Rc<av_iface::NetworkConstructionCrew>)
    }

    fn me_target(&self) -> Option<m2::TargetRef> {
        self.me.upgrade().map(|r| r as m2::TargetRef)
    }

    /// Marks the crew's static data as initialized and returns true.
    pub fn static_init() -> bool {
        if !INITED.load(Ordering::Relaxed) {
            INITED.store(true, Ordering::Relaxed);
        }
        true
    }

    /// Marks the crew's static data as uninitialized and returns true.
    pub fn static_shutdown() -> bool {
        if INITED.load(Ordering::Relaxed) {
            INITED.store(false, Ordering::Relaxed);
        }
        true
    }

    /// Initializes the crew. Static init runs first unless it has already been done, and an already
    /// initialized crew returns true without change. Registers with the network manager and stores the
    /// kind, the speed (scaled by 1000 and truncated to an integer), the rate (divided by 1e6), the two
    /// vehicle types and the path type. Holds the shared service handle, empties the list, steps, cells
    /// and crews, and registers for the two notifications.
    /// A value already held in `sound` is replaced rather than kept.
    #[allow(clippy::too_many_arguments)]
    pub fn init(
        &self,
        hooks: &dyn CrewHooks,
        kind: u32,
        speed: f32,
        rate: f32,
        vehicle_a: u32,
        vehicle_b: u32,
        path_type: PathInfoPathType,
    ) -> bool {
        if !INITED.load(Ordering::Relaxed) {
            Self::static_init();
        }
        if self.st.borrow().inited {
            return true;
        }
        if let Some(nm) = hooks.network_manager() {
            nm.register_construction_crew(self.me_face().as_ref());
        }
        self.st.borrow_mut().kind = kind;
        self.st.borrow_mut().speed = cvttss2si64(speed * 1000.0f32).trunc::<i32>();
        self.st.borrow_mut().rate = rate / 1_000_000.0f32;
        self.st.borrow_mut().vehicle_a = vehicle_a;
        self.st.borrow_mut().vehicle_b = vehicle_b;
        self.st.borrow_mut().path_type = path_type.0;
        if let Some(ss) = hooks.sound_system() {
            *self.sound.borrow_mut() = Some(ss);
        }
        self.occupants.borrow_mut().clear();
        self.st.borrow_mut().steps.clear();
        self.st.borrow_mut().cells.clear();
        self.crews.borrow_mut().clear();
        if let (Some(ms), Some(t)) = (hooks.ms2(), self.me_target()) {
            CREW_NOTIFICATIONS.add(&*ms, &t);
        }
        self.st.borrow_mut().inited = true;
        true
    }

    /// Shuts the crew down. An uninitialized crew returns true at once. Otherwise it removes the two notifications, removes itself from the tick manager if registered, stops construction for every crew (destroying their vehicles), marks the list's occupants usable and empties the list, steps, cells and crews, releases the shared service handle, and unregisters from the network manager.
    pub fn shutdown(&self, hooks: &dyn CrewHooks) -> bool {
        if !self.st.borrow().inited {
            return true;
        }
        self.st.borrow_mut().inited = false;
        if let (Some(ms), Some(t)) = (hooks.ms2(), self.me_target()) {
            CREW_NOTIFICATIONS.remove(&*ms, &t);
        }
        if self.st.borrow().ticking
            && let Some(atm) = hooks.atm()
        {
            self.st.borrow_mut().ticking = false;
            atm.remove_tickable_object(self.me_target().as_ref(), CREW_TICK_PRIORITY);
        }
        let mut crews = std::mem::take(&mut *self.crews.borrow_mut());
        for crew in &mut crews {
            self.stop_construction(hooks, crew, true);
        }
        let occs = std::mem::take(&mut *self.occupants.borrow_mut());
        hooks.mark_occupants_usable(&occs, true);
        drop(occs);
        self.st.borrow_mut().steps.clear();
        self.st.borrow_mut().cells.clear();
        drop(crews);
        self.crews.borrow_mut().clear();
        self.sound.borrow_mut().take();
        if let Some(nm) = hooks.network_manager() {
            nm.unregister_construction_crew(self.me_face().as_ref());
        }
        true
    }

    /// Shuts the crew down, then releases the object (here, by dropping the last Rc).
    pub fn final_release(&self) {
        self.shutdown(&BaseCrewHooks);
    }

    /// Resets a crew to its initial state. The speed is set and the list emptied. The occupant and
    /// handle are cleared without releasing them. The lead vehicle (kind 0, its type, flag 1) and the
    /// follower (kind 1, its type, flag 1) are set without vehicle or occupant. The kind and flag are
    /// single-byte stores. The pedestrians, the timer, `vehicle_flag` and the targets are left alone.
    pub fn init_construction_crew(&self, crew: &mut ConstructionCrewData) {
        crew.cells_remaining = 0;
        crew.speed = self.st.borrow().speed.cast_unsigned();
        crew.occupants.clear();
        crew.vehicle_68.follower_kind = 0;
        crew.occupant = None;
        crew.handle = None;
        crew.vehicle_68.vehicle_type = self.st.borrow().vehicle_a;
        crew.vehicle_68.vehicle = None;
        crew.vehicle_68.occupant = None;
        crew.vehicle_68.arrived = 1;
        crew.vehicle_90.follower_kind = 1;
        crew.vehicle_90.vehicle_type = self.st.borrow().vehicle_b;
        crew.vehicle_90.vehicle = None;
        crew.vehicle_90.occupant = None;
        crew.vehicle_90.arrived = 1;
    }

    /// Builds a standard message with the given type, the occupant, this crew as its first data value, and the two data values, then posts it to the message service. Returns the reference count left after the message is released.
    pub fn send_construction_message(
        &self,
        hooks: &dyn CrewHooks,
        msg_type: u32,
        occ: Option<Rc<dyn OccupantInterface>>,
        data_a: u32,
        data_b: u32,
    ) -> u32 {
        use m2::Message2;
        let m = m2::StandardMessage::new();
        m.set_type(msg_type);
        m.set_unknown(occ.map(av_iface::occupant_handle));
        m.set_data(1, std::ptr::from_ref::<Self>(self) as usize as u64);
        m.set_data(2, u64::from(data_a));
        m.set_data(3, u64::from(data_b));
        let msg: m2::MessageRef = m.clone();
        hooks.ms2().expect("SL::spMS2").message_post(&msg, false);
        drop(msg);
        (Rc::strong_count(&m) - 1).trunc::<u32>()
    }

    /// Creates the road-construction dust effect at the occupant. Returns null when the effect is not found. Its transform is the identity moved to the occupant's position, with y at the top of its bounding box. The effect is then started.
    pub fn create_construction_particles(
        &self,
        hooks: &dyn CrewHooks,
        occ: &dyn NetworkOccupantInterface,
    ) -> Option<Rc<dyn VisualEffectInterface>> {
        let mut eff = None;
        hooks
            .effects_manager()
            .expect("SL::spEffectsManager")
            .create_visual_effect_by_name("road_construction_dust", &mut eff);
        let e = eff?;
        let mut pos = [0f32; 3];
        occ.as_occupant().expect("AsOccupant").get_position(&mut pos);
        let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
        occ.as_occupant().expect("AsOccupant").get_bounding_box(&mut lo, &mut hi);
        let t = Transform {
            generation: 1,
            flags: 1,
            rot: Matrix3 {
                rows: [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)],
            },
            trans_scale: [pos[0], hi[1], pos[2], 1.0],
        };
        e.set_source_transform(&t);
        e.start(VisualEffectTransitionType(0));
        Some(e)
    }

    /// Without an occupant or path info, does nothing. For each path in the path map (in its iteration order) it takes the points at 0.25, 0.5 and 0.75 between the path's first and last point. X and z are interpolated, and y is interpolated when the path uses elevation, otherwise it is the occupant's altitude at (x, z). Each point is pushed out by a random radius in [0, 2.5) in a random direction (an angle in [0, 360) rotated about y).
    /// Then 4 plus a random value in 0..4 times, while points remain: one point is picked at random and removed, and a pedestrian is created there (automaton type 0x4101, flags 0x3a000, key 0). Its automata flag 2 is cleared, a random frame of its model is chosen, and it gets a random direction (x, 0, z) from a generator seeded with the local time. It is added to the crew's pedestrian list.
    pub fn create_construction_automata(&self, hooks: &dyn CrewHooks, crew: &mut ConstructionCrewData) {
        let Some(occ) = crew.occupant.clone() else { return };
        let pm = hooks.pedestrian_manager();
        let Some(info) = occ.get_path_info() else { return };
        let map = info.get_path_map();
        let mut points: Vec<Vector3> = Vec::new();
        for (_, path) in &map {
            // The original reads begin[0] and end[-1] without a check.
            let (Some(first), Some(last)) = (path.points.first().copied(), path.points.last().copied()) else {
                continue;
            };
            let (f48, f4c, f58) = (first.x, first.z, first.y);
            let f50 = last.x - f48;
            let f54 = last.z - f4c;
            let f5c = last.y - f58;
            for d in PATH_DISTANCES {
                let elevation = info.use_elevation();
                let f70 = f50 * d + f48;
                let f40 = f54 * d + f4c;
                let f44 = if elevation { d * f5c + f58 } else { occ.get_altitude(f70, f40) };
                let angle = with_s_random(|r| r.random_double_range_uniform(0.0, 360.0));
                let (sin, cos) =
                    sincosf_x86(((f64::from(angle.to_f32_lossy())) * K_DEGREES_TO_RADIANS_FACTOR).to_f32_lossy());
                // The identity matrix rotated about y (fb0..fd0) times the vector (1, 0, 0).
                let (m00, m01, m02, m10, m11, m12, m20, m21, m22) =
                    (1.0f32, 0.0f32, 0.0f32, 0.0f32, 1.0f32, 0.0f32, 0.0f32, 0.0f32, 1.0f32);
                let m_cos_x = cos * m00;
                let m_cos_y = cos * m10;
                let m_cos_z = cos * m20;
                let rx = m_cos_x - sin * m02;
                let ry = m_cos_y - sin * m12;
                let rz = m_cos_z - sin * m22;
                let sin_x = m00 * sin;
                let sin_y = m10 * sin;
                let sin_z = sin * m20;
                let ux = m02 * cos + sin_x;
                let uy = m12 * cos + sin_y;
                let uz = cos * m22 + sin_z;
                let (one, zero, zero_z) = (1.0f32, 0.0f32, 0.0f32);
                let dot_xy = rx * one + ry * zero;
                let dir_x = rz * zero_z + dot_xy;
                let tx = ux * one;
                let t01 = one * m01;
                let ty = uy * zero;
                let t11 = zero * m11 + t01;
                let tz = uz * zero_z;
                let dir_y = zero_z * m21 + t11;
                let dir_z = ty + tx + tz;
                let r = with_s_random(|r| r.random_double_range_uniform(0.0, 2.5)).to_f32_lossy();
                let x = f70 + dir_x * r;
                let y = dir_y * r + f44;
                let z = f40 + r * dir_z;
                points.push(Vector3::new(x, y, z));
            }
        }
        let n = with_s_random(|r| r.random_uint32_uniform(4)).cast_signed() + 4;
        let key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let mut i = 0;
        while i < n {
            if points.is_empty() {
                break;
            }
            let k = with_s_random(|r| r.random_uint32_uniform(points.len().trunc::<u32>())) as usize;
            let p = points.remove(k);
            let pm = pm.as_ref().expect("GetPedestrianManager");
            if let Some(a) = pm.create_automaton(PEDESTRIAN_KIND, &p, PEDESTRIAN_FLAGS, &key, None, 0, None) {
                a.set_automata_flag(2, false);
                if let Some(model) = hooks.automaton_model(&a) {
                    let frames = model.get_frame_count();
                    if frames > 0 {
                        let f = with_s_random(|r| r.random_uint32_uniform(frames.cast_unsigned()));
                        model.set_frame(f.cast_signed());
                    }
                }
                let mut rng = Random::new(local_time_random_seed(hooks.local_time(), 0));
                let [dx, dz] = av_scene3d::utilities::random_direction2(&mut rng);
                a.set_orientation(&[dx, 0.0, dz]);
                crew.workers.push(a);
            }
            i += 1;
        }
    }

    /// Returns the edge of occupant `a` that faces its neighbour `b`, using their occupied cells: 1 when b is at z - 1, 3 at z + 1, 2 at x + 1, and 0 at x - 1. Returns -1 when they are not 4-neighbours.
    pub fn get_edge(&self, a: &dyn NetworkOccupantInterface, b: &dyn NetworkOccupantInterface) -> i32 {
        let (mut ax, mut az, mut bx, mut bz) = (0u32, 0u32, 0u32, 0u32);
        a.get_occupied_cell(&mut ax, &mut az);
        b.get_occupied_cell(&mut bx, &mut bz);
        Self::edge_between_cells(ax, az, bx, bz)
    }

    /// The cell-to-edge arithmetic used by `get_edge`, applied to the two occupied cells.
    pub fn edge_between_cells(ax: u32, az: u32, bx: u32, bz: u32) -> i32 {
        let dx = (bx.cast_signed()).wrapping_sub(ax.cast_signed());
        let dz = (bz.cast_signed()).wrapping_sub(az.cast_signed());
        let adx = if dx > 0 { dx } else { dx.wrapping_neg() };
        let adz = if dz > 0 { dz } else { dz.wrapping_neg() };
        if adz.wrapping_add(adx) != 1 {
            return -1;
        }
        if dz < 0 {
            return 1;
        }
        if dz != 0 {
            return 3;
        }
        ((dx >> 31) + 2) & !1
    }

    /// Without path info, returns -1. Otherwise it tries the candidate edges (edge + 2, 3, 5, 0, modulo
    /// 4) in order. For each, it tries path types 1 and the value in `path_type`, and a third byte of 0
    ///    then 1, asking for a path from `edge` to the candidate (or from the candidate back when `reverse`
    ///    is set). Returns the first candidate that has a path, or -1 when none does.
    pub fn search_for_edge(&self, occ: &dyn NetworkOccupantInterface, edge: i32, reverse: bool) -> i32 {
        let types = [1u32, self.st.borrow().path_type];
        let Some(info) = occ.get_path_info() else { return -1 };
        for add in SEARCH_EDGE_ORDER {
            let cand = add.wrapping_add(edge) % 4;
            let (e, c) = (edge.trunc::<u8>(), cand.trunc::<u8>());
            for t in types {
                for third in 0..2u8 {
                    let (from, to) = if reverse { (c, e) } else { (e, c) };
                    if info.get_path(PathInfoPathType(t), from, to, third, None).is_some() {
                        return cand;
                    }
                }
            }
        }
        -1
    }

    /// Does nothing for an empty list. Otherwise the crew's first occupant is the head of the list, and its dust effect and pedestrians are set up. The start message is sent through the shared service handle, and the lead vehicle is placed there.
    pub fn create_construction_crew_particle_effect(&self, hooks: &dyn CrewHooks, crew: &mut ConstructionCrewData) {
        let Some(first) = crew.occupants.first().cloned() else { return };
        crew.occupant = Some(first.clone());
        crew.handle =
            self.create_construction_particles(hooks, &*first).map(|e| Rc::new(EffectHandle(e)) as Rc<dyn CrewHandle>);
        self.create_construction_automata(hooks, crew);
        if self.sound.borrow().is_some() {
            let o = first.as_occupant();
            let flag = first.get_network_flag();
            self.send_construction_message(hooks, MSG_CREW_STARTED_OR_DONE, o, 1, flag);
        }
        let occ = crew.occupant.clone();
        self.place_lead_vehicle(hooks, &crew.occupants, occ.as_ref(), &mut crew.vehicle_68, crew.vehicle_flag);
    }

    /// Moves the first `crew.cells_remaining` occupants of the list (none when it is not positive; never
    /// more than the list holds) to the crew, in list order, and adds a crew to each of them. The rest of
    /// the list keeps its order. The front is cut off in one move rather than one shift per occupant.
    pub fn hand_front_occupants_to_crew(&self, crew: &mut ConstructionCrewData) {
        let Ok(n) = usize::try_from(crew.cells_remaining) else { return };
        let mut list = self.occupants.borrow_mut();
        let start = crew.occupants.len();
        let n = n.min(list.len());
        crew.occupants.extend(list.drain(..n));
        drop(list);
        for o in &crew.occupants[start..] {
            add_crew_to_network_occupant(&**o);
        }
    }

    /// Splits the steps `first..=last` into two crews, each taking occupants from `list`. On a straight
    /// segment (the first cells of the two steps share x or z), each step's first cell goes to crew 1
    /// and its last cell to crew 2, and the list is emptied.
    /// On a diagonal, two staircase fronts start at the segment's start cell (the first step's last
    /// cell when x decreases, otherwise its first cell) and head for the last step's last cell. Crew 1
    /// steps x first, and crew 2 steps z first. Each pass scans the steps' cells in order for the first
    /// occupant from `list` that lies on a front. That occupant goes to the front's crew (or to both),
    /// the front advances, and the occupant is removed from the list. The loop stops when a pass finds
    /// nothing or a front reaches the end.
    /// Both crews get their particles and are stored in `crews`.
    /// The list holds Rc clones, which are the references. On the straight case, emptying the list
    /// drops them, and giving an occupant to a crew adds no extra reference.
    pub fn create_crews_for_segment(
        &self,
        hooks: &dyn CrewHooks,
        first: i32,
        last: i32,
        list: &mut Vec<Rc<dyn NetworkOccupantInterface>>,
    ) {
        let mut c1 = ConstructionCrewData::default();
        let mut c2 = ConstructionCrewData::default();
        self.init_construction_crew(&mut c1);
        self.init_construction_crew(&mut c2);
        // Nothing here writes `cells`.
        let steps = self.st.borrow().steps.clone();
        let cells = self.st.borrow().cells.clone();
        let cell = |i: u32| cells[(i.cast_signed() as isize).cast_unsigned()];
        let start = cell(steps[first.wrap::<usize>()].first);
        let end = cell(steps[last.wrap::<usize>()].first);
        let dz = (end.y.cast_signed()).wrapping_sub(start.y.cast_signed());
        let dx = (end.x.cast_signed()).wrapping_sub(start.x.cast_signed());
        let sx = if dx != 0 { dx / (if dx > 0 { dx } else { dx.wrapping_neg() }) } else { 0 };
        let sz = if dz != 0 { dz / (if dz > 0 { dz } else { dz.wrapping_neg() }) } else { 0 };
        if sx != 0 && sz != 0 {
            let s0 = steps[first.wrap::<usize>()];
            let from = cell(if sx < 0 { s0.last } else { s0.first });
            let target = cell(steps[last.wrap::<usize>()].last);
            let mut f1 = Front { x: from.x, z: from.y, x_turn: true, z_turn: false };
            let mut f2 = Front { x: from.x, z: from.y, x_turn: false, z_turn: true };
            let (mut done1, mut done2) = (false, false);
            loop {
                let mut found = false;
                let mut idx = first;
                while idx <= last && !found {
                    let st = steps[idx.wrap::<usize>()];
                    if st.first <= st.last {
                        let mut ci = st.first;
                        loop {
                            let p = cell(ci);
                            if let Some(pos) = hooks.find_network_occupant_for_cell(list, p.x, p.y) {
                                let occ = list[pos].clone();
                                let at_target = p.x == target.x && p.y == target.y;
                                if p.x == f1.x && p.y == f1.z {
                                    add_crew_to_network_occupant(&*occ);
                                    c1.occupants.push(occ.clone());
                                    c1.cells_remaining += 1;
                                    if at_target {
                                        done1 = true;
                                    } else {
                                        f1.step(sx, sz);
                                        done1 = false;
                                    }
                                    found = true;
                                }
                                if p.x == f2.x && p.y == f2.z {
                                    add_crew_to_network_occupant(&*occ);
                                    c2.occupants.push(occ.clone());
                                    c2.cells_remaining += 1;
                                    if at_target {
                                        done2 = true;
                                    } else {
                                        f2.step(sx, sz);
                                        done2 = false;
                                    }
                                    found = true;
                                }
                                if found {
                                    list.remove(pos);
                                    break;
                                }
                            }
                            if ci >= st.last {
                                break;
                            }
                            ci += 1;
                        }
                    }
                    idx += 1;
                }
                // Nothing found: the fronts are still advanced, though nothing reads them afterwards, and the loop ends.
                if !found || done1 || done2 {
                    break;
                }
            }
        } else {
            let (mut x, mut z) = (start.x, start.y);
            if first <= last {
                let mut i = first;
                loop {
                    if let Some(pos) = hooks.find_network_occupant_for_cell(list, x, z) {
                        let occ = list[pos].clone();
                        add_crew_to_network_occupant(&*occ);
                        c1.occupants.push(occ);
                        c1.cells_remaining += 1;
                    }
                    let pl = cell(steps[i.wrap::<usize>()].last);
                    if let Some(pos) = hooks.find_network_occupant_for_cell(list, pl.x, pl.y) {
                        let occ = list[pos].clone();
                        add_crew_to_network_occupant(&*occ);
                        c2.occupants.push(occ);
                        c2.cells_remaining += 1;
                    }
                    if i >= last {
                        break;
                    }
                    i += 1;
                    let pf = cell(steps[i.wrap::<usize>()].first);
                    x = pf.x;
                    z = pf.y;
                }
            }
            list.clear();
        }
        c1.vehicle_flag = false;
        c2.vehicle_flag = false;
        self.create_construction_crew_particle_effect(hooks, &mut c1);
        self.create_construction_crew_particle_effect(hooks, &mut c2);
        self.crews.borrow_mut().push(c1);
        self.crews.borrow_mut().push(c2);
    }

    /// With 4 steps or fewer, the list's occupants are marked not usable and the crew shuts down. Otherwise the crews are rebuilt. The steps are grouped into (2n)/(n+1) crews using integer arithmetic. If the crew's kind is 1, one crew takes the first min(cells in its steps, list size) occupants from the list, adding each as a crew occupant. Otherwise `create_crews_for_segment` builds the crews.
    /// The crew is then added to the tick manager unless it already is, the list's occupants are marked usable, the steps and cells are emptied, and every crew's timer is restarted.
    /// Marking the occupants usable releases them. Here the list, which holds their references, is also emptied.
    pub fn begin_construction(&self, hooks: &dyn CrewHooks) {
        let step_count = self.st.borrow().steps.len().trunc::<i32>();
        if step_count <= 4 {
            let occs = self.occupants.borrow().clone();
            hooks.mark_occupants_usable(&occs, false);
            drop(occs);
            self.shutdown(hooks);
            return;
        }
        let group_size = step_count.wrapping_add(1);
        let ceil_groups = step_count.wrapping_add(group_size).wrapping_sub(1) / group_size;
        let crew_count = if ceil_groups <= 0 { 1 } else { ceil_groups };
        let base_size = step_count / crew_count;
        let mut extra = step_count % crew_count;
        let min_size = if base_size > 0 { base_size } else { 1 };
        self.crews.borrow_mut().clear();
        let mut crew_idx: i32 = 0;
        let mut k: u32 = 0;
        while k < crew_count.cast_unsigned() {
            let mut last_step = step_count - 1;
            if crew_idx.wrapping_add(group_size) < step_count {
                let end_step = crew_idx.wrapping_add(min_size);
                let was_zero = extra == 0;
                if !was_zero {
                    extra -= 1;
                }
                last_step = end_step - i32::from(was_zero);
            }
            let mut crew = ConstructionCrewData::default();
            self.init_construction_crew(&mut crew);
            if self.st.borrow().kind == 1 {
                let mut cell_total = crew.cells_remaining;
                if crew_idx <= last_step {
                    let st = self.st.borrow();
                    let steps = &st.steps;
                    let mut i = crew_idx;
                    loop {
                        let s = steps[i.wrap::<usize>()];
                        cell_total =
                            cell_total.wrapping_add(s.last.wrapping_add(1).wrapping_sub(s.first).cast_signed());
                        crew.cells_remaining = cell_total;
                        i += 1;
                        if i > last_step {
                            break;
                        }
                    }
                }
                crew.vehicle_flag = false;
                let occ_count = self.occupants.borrow().len().trunc::<i32>();
                crew.cells_remaining = if cell_total > occ_count { occ_count } else { cell_total };
                self.hand_front_occupants_to_crew(&mut crew);
                self.create_construction_crew_particle_effect(hooks, &mut crew);
                self.crews.borrow_mut().push(crew);
            } else {
                let mut occs = std::mem::take(&mut *self.occupants.borrow_mut());
                self.create_crews_for_segment(hooks, crew_idx, last_step, &mut occs);
                *self.occupants.borrow_mut() = occs;
            }
            crew_idx = last_step + 1;
            k += 1;
        }
        if !self.st.borrow().ticking
            && let Some(atm) = hooks.atm()
        {
            self.st.borrow_mut().ticking = true;
            atm.add_tickable_object(self.me_target().as_ref(), CREW_TICK_PRIORITY);
        }
        let occs = std::mem::take(&mut *self.occupants.borrow_mut());
        hooks.mark_occupants_usable(&occs, true);
        drop(occs);
        self.st.borrow_mut().steps.clear();
        self.st.borrow_mut().cells.clear();
        for c in self.crews.borrow_mut().iter_mut() {
            c.timer.0.restart();
        }
    }

    /// Does nothing without a vehicle, or when the progress flag `arrived` is set. Otherwise step = dt
    /// multiplied by `rate`. The city's vehicle manager is looked up, but the result is unused. A
    /// vehicle off its path (`on_path` clear) first moves to the next cell. Its position advances along
    /// the path by the step, and if the step passes the target, the vehicle goes to the target. It then
    /// faces the target: `move_to` is given the position and the normalized direction to the target
    /// (zero when the length is below 1e-5). When it is closer than 0.6, `arrived` is set to 1.
    /// The crew is only read (its list `occupants`, `occupant` and `vehicle_flag`), so to animate one of
    /// the crew's own vehicles, take it out of the crew for the call.
    pub fn animate_vehicle(&self, hooks: &dyn CrewHooks, dt: u32, info: &mut VehicleInfo, crew: &ConstructionCrewData) {
        if info.vehicle.is_none() || info.arrived != 0 {
            return;
        }
        let step = dt.to_f32_lossy() * self.st.borrow().rate;
        let _ = hooks.has_vehicle_manager();
        if info.vehicle.is_none() {
            return;
        }
        if info.on_path == 0 {
            self.move_vehicle_to_next_cell(hooks, &crew.occupants, info, crew.occupant.as_ref(), crew.vehicle_flag);
            if info.vehicle.is_none() {
                return;
            }
        }
        let v = info.vehicle.clone().expect("vehicle");
        let mut p = [0f32; 3];
        v.get_position(&mut p);
        info.on_path = u8::from(v.interpolate_along_path(step, &mut p));
        let mut q = [0f32; 3];
        info.vehicle.clone().expect("vehicle").get_position(&mut q);
        let [tx, ty, tz] = info.target;
        let dy_t = ty - q[1];
        let dz_t = tz - q[2];
        let dx_t = tx - q[0];
        let dy_sq = dy_t * dy_t;
        let dz_sq = dz_t * dz_t;
        let dx_sq = dx_t * dx_t;
        let xy_sq = dy_sq + dx_sq;
        let total_sq = dz_sq + xy_sq;
        let dist = total_sq.sqrt();
        if step > dist {
            p = [tx, ty, tz];
        }
        let rx = tx - p[0];
        let ry = ty - p[1];
        let rz = tz - p[2];
        let rx_sq = rx * rx;
        let rz_sq = rz * rz;
        let xy_rem = rx_sq + ry * ry;
        let rem_len = (rz_sq + xy_rem).sqrt();
        let dir = if rem_len > 1e-5f32 {
            let k = K_ONE / rem_len;
            [rx * k, ry * k, rz * k]
        } else {
            [0.0; 3]
        };
        v.move_to(&p, &dir);
        if rem_len < 0.6f32 {
            info.arrived = 1;
        }
    }

    /// Starts the lead vehicle moving. The lead vehicle on the follower's occupant is destroyed.
    /// If one vehicle remains there, it is given the end point.
    /// Otherwise the lead vehicle is placed at the crew's `occupant`.
    pub fn start_lead_vehicle_moving(&self, hooks: &dyn CrewHooks, crew: &mut ConstructionCrewData) {
        let b = crew.vehicle_flag;
        if crew.vehicle_68.vehicle.is_some() {
            if same_occupant(crew.vehicle_68.occupant.as_ref(), crew.vehicle_90.occupant.as_ref()) {
                hooks.destroy_vehicle(&mut crew.vehicle_68);
            }
            if crew.vehicle_68.vehicle.is_some() {
                let occ = crew.occupant.clone();
                self.set_vehicle_end_point(hooks, &crew.occupants, occ.as_ref(), &mut crew.vehicle_68, b);
                return;
            }
        }
        let occ = crew.occupant.clone();
        self.place_lead_vehicle(hooks, &crew.occupants, occ.as_ref(), &mut crew.vehicle_68, b);
    }

    /// Stops construction without destroying the vehicles. If there is no next occupant, the 'done' message is sent
    /// (using the old occupant's network flag), construction is stopped fully
    /// (vehicles destroyed), `cells_remaining` is set to -1, and false is returned.
    /// Otherwise `occupant` becomes the next occupant, and its dust and pedestrians are set up.
    /// The timer is restarted, the speed is set from `speed`, and the lead vehicle starts moving.
    /// The follower vehicle is destroyed (it is not linked to the next occupant), then either placed
    /// (when there is none yet, and the related flag is set to 1) or given the end point.
    /// The 'next cell' message is sent and true is returned.
    pub fn move_construction_crew_to_next_cell(&self, hooks: &dyn CrewHooks, crew: &mut ConstructionCrewData) -> bool {
        let prev = crew.occupant.clone();
        self.stop_construction(hooks, crew, false);
        let mut cur = prev.clone();
        let mut next = None;
        let mut linked = false;
        let ok = hooks.get_next_network_occupant(&crew.occupants, &mut cur, &mut next, &mut linked);
        if !ok {
            let flag = prev.as_ref().map_or(0, |p| p.get_network_flag());
            if self.sound.borrow().is_some() {
                self.send_construction_message(hooks, MSG_CREW_STARTED_OR_DONE, None, 0, flag);
            }
            self.stop_construction(hooks, crew, true);
            crew.cells_remaining = -1;
            return false;
        }
        crew.occupant = next;
        let occ = crew.occupant.clone();
        crew.handle = occ
            .as_ref()
            .and_then(|o| self.create_construction_particles(hooks, &**o))
            .map(|e| Rc::new(EffectHandle(e)) as Rc<dyn CrewHandle>);
        self.create_construction_automata(hooks, crew);
        crew.timer.0.restart();
        crew.speed = self.st.borrow().speed.cast_unsigned();
        self.start_lead_vehicle_moving(hooks, crew);
        if !linked {
            hooks.destroy_vehicle(&mut crew.vehicle_90);
        } else if crew.vehicle_90.vehicle.is_none() {
            let o = crew.occupant.clone();
            self.place_vehicle(hooks, prev.as_ref(), o.as_ref(), &mut crew.vehicle_90, crew.vehicle_flag);
            crew.vehicle_90.arrived = 1;
        } else {
            let o = crew.occupant.clone();
            self.set_vehicle_end_point(hooks, &crew.occupants, o.as_ref(), &mut crew.vehicle_90, crew.vehicle_flag);
        }
        if self.sound.borrow().is_some() {
            let o = crew.occupant.clone().expect("next occupant");
            self.send_construction_message(hooks, MSG_CREW_NEXT_CELL, o.as_occupant(), 0, o.get_network_flag());
        }
        true
    }
}

impl Object for NetworkConstructionCrew {
    // Answers only the message-target interface (ID 0x452294aa), returning this object with a reference added.
    framework::interfaces! { NetworkConstructionCrew {
        dyn m2::MessageTarget2Interface,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference to the reference count.
            framework::refcount::Op::AddRef => {
                let c = self.st.borrow().ref_count.wrapping_add(1);
                self.st.borrow_mut().ref_count = c;
                c
            }
            // Decrements the reference count. When the count is below 2, the object is finally released and the count is set to 0. Otherwise the count is decremented.
            framework::refcount::Op::Release => {
                let c = self.st.borrow().ref_count;
                if (c.cast_signed()) < 2 {
                    self.final_release();
                    return 0;
                }
                self.st.borrow_mut().ref_count = c - 1;
                c - 1
            }
            framework::refcount::Op::Get => self.st.borrow().ref_count,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// R-O0-03b: DoAnimationTick, DoOccupantRemoved and DoMessage.
// ---------------------------------------------------------------------------------------------

/// Message ID of the animation tick. Its data value 2 is the elapsed time in milliseconds.
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;

/// The operations called by the animation tick, occupant removal and message handling, one method per call, so a test can record them. [`RealTickOps`] calls the real ones.
pub trait CrewTickOps {
    /// Animates the crew's lead or follower vehicle, at `vehicle_68` or `vehicle_90` in the crew data.
    /// `which` selects the slot.
    fn animate_vehicle(&self, c: &NetworkConstructionCrew, dt: u32, which: usize, crew: &mut ConstructionCrewData);
    /// Returns the elapsed time of the crew's timer.
    fn elapsed(&self, crew: &ConstructionCrewData) -> u32;
    /// Decrements the crew count on the `occupant`.
    fn remove_crew(&self, crew: &ConstructionCrewData);
    /// Counts the network occupants attached to the crew.
    fn crew_count(&self, crew: &ConstructionCrewData) -> u32;
    /// Moves the crew on to its next cell.
    fn move_to_next_cell(&self, c: &NetworkConstructionCrew, crew: &mut ConstructionCrewData) -> bool;
    /// Starts the lead vehicle moving.
    fn start_lead_vehicle_moving(&self, c: &NetworkConstructionCrew, crew: &mut ConstructionCrewData);
    fn shutdown(&self, c: &NetworkConstructionCrew);
    /// Destroys the given vehicle.
    fn destroy_vehicle(&self, info: &mut VehicleInfo);
}

/// [`CrewTickOps`] on the crew's own methods.
pub struct RealTickOps<'a>(pub &'a dyn CrewHooks);

fn crew_occupant(crew: &ConstructionCrewData) -> &Rc<dyn NetworkOccupantInterface> {
    // The original calls through a null `occupant` and crashes.
    crew.occupant.as_ref().expect("tConstructionCrewData+0x8 null: the original crashes")
}

impl CrewTickOps for RealTickOps<'_> {
    fn animate_vehicle(&self, c: &NetworkConstructionCrew, dt: u32, which: usize, crew: &mut ConstructionCrewData) {
        // `animate_vehicle` gets the vehicle and the crew holding it: the vehicle leaves the record
        // for the call (it only reads the list, `occupant` and `vehicle_flag` of the crew).
        let slot = if which == 0x68 { &mut crew.vehicle_68 } else { &mut crew.vehicle_90 };
        let mut v = std::mem::take(slot);
        c.animate_vehicle(self.0, dt, &mut v, crew);
        *(if which == 0x68 { &mut crew.vehicle_68 } else { &mut crew.vehicle_90 }) = v;
    }
    fn elapsed(&self, crew: &ConstructionCrewData) -> u32 {
        crew.timer.0.get_elapsed_time()
    }
    fn remove_crew(&self, crew: &ConstructionCrewData) {
        remove_crew_from_network_occupant(&**crew_occupant(crew));
    }
    fn crew_count(&self, crew: &ConstructionCrewData) -> u32 {
        get_network_occupant_crew_count(&**crew_occupant(crew))
    }
    fn move_to_next_cell(&self, c: &NetworkConstructionCrew, crew: &mut ConstructionCrewData) -> bool {
        c.move_construction_crew_to_next_cell(self.0, crew)
    }
    fn start_lead_vehicle_moving(&self, c: &NetworkConstructionCrew, crew: &mut ConstructionCrewData) {
        c.start_lead_vehicle_moving(self.0, crew);
    }
    fn shutdown(&self, c: &NetworkConstructionCrew) {
        c.shutdown(self.0);
    }
    fn destroy_vehicle(&self, info: &mut VehicleInfo) {
        self.0.destroy_vehicle(info);
    }
}

/// The address an occupant pointer compares by: the Rc's data pointer, or 0 for none. This is the value carried as the occupant pointer in occupant messages.
fn occupant_address(o: Option<&Rc<dyn OccupantInterface>>) -> u64 {
    o.map_or(0, |o| Rc::as_ptr(o).cast::<()>() as u64)
}

impl NetworkConstructionCrew {
    /// Advances every crew by `dt`. A crew is animated only if its timer is positive and its occupant list is non-empty. Each vehicle that has not yet arrived is animated, and the crew counts as moving if any vehicle moves. When the timer reaches zero (doubled while a vehicle is moving, compared as an unsigned 32-bit value), the crew leaves its occupant slot. If no crew remains in that slot, the crew moves to its next cell and the result is kept. Otherwise the crew is kept, and once the lead vehicle has arrived it starts moving. If there are no crews, or nothing is kept, the crew system shuts down.
    pub fn do_animation_tick(&self, hooks: &dyn CrewHooks, dt: u32) {
        self.do_animation_tick_with(&RealTickOps(hooks), dt);
    }

    /// Same as [`Self::do_animation_tick`], driven by `ops`.
    pub fn do_animation_tick_with(&self, ops: &dyn CrewTickOps, dt: u32) {
        if !self.crews.borrow().is_empty() {
            let mut keep: u8 = 0;
            let mut i = 0usize;
            // The length is re-read on every iteration.
            while i < self.crews.borrow().len() {
                let mut crews = self.crews.borrow_mut();
                let crew = &mut crews[i];
                if crew.cells_remaining > 0 && crew.speed != 0 {
                    let mut moving: u8 = 0;
                    if crew.vehicle_68.vehicle.is_some() && crew.vehicle_68.arrived == 0 {
                        ops.animate_vehicle(self, dt, 0x68, crew);
                        moving = crew.vehicle_68.arrived ^ 1;
                    }
                    if crew.vehicle_90.vehicle.is_some() && crew.vehicle_90.arrived == 0 {
                        ops.animate_vehicle(self, dt, 0x90, crew);
                        moving |= crew.vehicle_90.arrived ^ 1;
                    }
                    let elapsed = ops.elapsed(crew);
                    let limit = if moving != 0 { crew.speed.wrapping_add(crew.speed) } else { crew.speed };
                    if elapsed >= limit {
                        ops.remove_crew(crew);
                    }
                    if ops.crew_count(crew) == 0 {
                        let moved = ops.move_to_next_cell(self, crew);
                        keep = (keep & 1) | u8::from(moved);
                    } else {
                        keep = 1;
                        if crew.vehicle_68.arrived != 0
                            && same_occupant(crew.occupant.as_ref(), crew.vehicle_68.occupant.as_ref())
                        {
                            ops.start_lead_vehicle_moving(self, crew);
                        }
                    }
                }
                drop(crews);
                i += 1;
            }
            if keep & 1 != 0 {
                return;
            }
        }
        ops.shutdown(self);
    }

    /// Handles an occupant being removed. `occ` is the removed occupant's address. The crew count is taken first. For each crew, the first occupant in its list that matches `occ` has its vehicle destroyed if it has one. Unless that occupant is the crew's current occupant, it is released from the list when the crew's counter is not -1. If it is the current occupant, it is released only if moving the crew to its next cell succeeds. Finally, the first match in the crew's secondary list is released.
    pub fn do_occupant_removed(&self, hooks: &dyn CrewHooks, occ: u64) {
        self.do_occupant_removed_with(&RealTickOps(hooks), occ);
    }

    /// Same as [`Self::do_occupant_removed`], driven by `ops`.
    pub fn do_occupant_removed_with(&self, ops: &dyn CrewTickOps, occ: u64) {
        let n = self.crews.borrow().len().trunc::<i32>();
        if n > 0 {
            for i in 0..n.wrap::<usize>() {
                let mut crews = self.crews.borrow_mut();
                let crew = &mut crews[i];
                let mut j = 0;
                while j < crew.occupants.len() {
                    let o = crew.occupants[j].clone();
                    if occupant_address(o.as_occupant().as_ref()) == occ {
                        if same_occupant(crew.vehicle_68.occupant.as_ref(), Some(&o)) {
                            ops.destroy_vehicle(&mut crew.vehicle_68);
                        }
                        if same_occupant(crew.vehicle_90.occupant.as_ref(), Some(&o)) {
                            ops.destroy_vehicle(&mut crew.vehicle_90);
                        }
                        let remove = if same_occupant(crew.occupant.as_ref(), Some(&o)) {
                            ops.move_to_next_cell(self, crew)
                        } else {
                            crew.cells_remaining != -1
                        };
                        if remove {
                            // The original unlinks this node; MoveConstructionCrewToNextCell
                            // only empties the list when it fails.
                            crew.occupants.remove(j);
                        }
                        break;
                    }
                    j += 1;
                }
            }
        }
        let mut list = self.occupants.borrow_mut();
        if let Some(k) = list.iter().position(|o| occupant_address(o.as_occupant().as_ref()) == occ) {
            let o = list.remove(k);
            drop(list);
            drop(o);
        }
    }

    /// Handles a message. The animation-tick message runs the animation step using the message's data (low 32 bits). The shutdown message shuts the crew system down. The occupant-removed message runs occupant removal using the message's void pointer. Always returns true.
    pub fn do_message_with(&self, hooks: &dyn CrewHooks, msg: &m2::MessageRef) -> bool {
        self.do_message_ops(&RealTickOps(hooks), msg)
    }

    /// Same as [`Self::do_message_with`], driven by `ops`.
    pub fn do_message_ops(&self, ops: &dyn CrewTickOps, msg: &m2::MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::CityPreShutdown(_) => ops.shutdown(self),
            msg::OccupantRemoved(m) => self.do_occupant_removed_with(ops, m.occupant_ptr),
            msg::AnimationTick(m) => self.do_animation_tick_with(ops, m.elapsed_ms),
            _ => {}
        });
        true
    }
}

impl m2::MessageTarget2Interface for NetworkConstructionCrew {
    /// Handles a message, delegating to [`Self::do_message_with`].
    fn do_message(&self, msg: &m2::MessageRef) -> bool {
        self.do_message_with(&BaseCrewHooks, msg)
    }
}

impl av_iface::NetworkConstructionCrewInterface for NetworkConstructionCrew {
    /// Initialises the crew system using the real calls.
    fn init(
        &self,
        kind: u32,
        speed: f32,
        rate: f32,
        vehicle_a: u32,
        vehicle_b: u32,
        path_type: PathInfoPathType,
    ) -> bool {
        NetworkConstructionCrew::init(self, &BaseCrewHooks, kind, speed, rate, vehicle_a, vehicle_b, path_type)
    }
    /// Shuts down the crew system using the real calls.
    fn shutdown(&self) -> bool {
        NetworkConstructionCrew::shutdown(self, &BaseCrewHooks)
    }
    /// Static one-time initialisation.
    fn static_init(&self) -> bool {
        NetworkConstructionCrew::static_init()
    }
    /// Static one-time teardown.
    fn static_shutdown(&self) -> bool {
        NetworkConstructionCrew::static_shutdown()
    }
}

#[cfg(test)]
mod tests_a3_face {
    //! etapa A3: the crew through its av_iface face (slots 4..7) with the real calls and no
    //! globals installed (no network manager, no message server, no sound system).
    use super::*;

    #[test]
    fn init_and_shutdown_through_the_face() {
        let crew = NetworkConstructionCrew::new_rc();
        let face: Rc<av_iface::NetworkConstructionCrew> = crew.clone();
        assert!(face.static_init());
        assert!(face.init(1, 2.5, 3_000_000.0, 0x11, 0x22, PathInfoPathType(4)));
        assert!(crew.st.borrow().inited);
        assert_eq!(crew.st.borrow().kind, 1);
        assert_eq!(crew.st.borrow().speed, 2500);
        assert_eq!(crew.st.borrow().rate, 3.0);
        assert_eq!(
            (crew.st.borrow().vehicle_a, crew.st.borrow().vehicle_b, crew.st.borrow().path_type),
            (0x11, 0x22, 4)
        );
        // Already initialized: true without touching the fields.
        assert!(face.init(9, 1.0, 1.0, 0, 0, PathInfoPathType(1)));
        assert_eq!(crew.st.borrow().kind, 1);
        assert!(face.shutdown());
        assert!(!crew.st.borrow().inited);
        // Not initialized: true.
        assert!(face.shutdown());
        assert!(face.static_shutdown());
        // The face is the same allocation (what the manager compares on Unregister).
        assert_eq!(Rc::as_ptr(&face).cast::<u8>(), Rc::as_ptr(&crew).cast::<u8>());
    }
}

#[cfg(test)]
mod tests_edges;
#[cfg(test)]
mod tests_state;
#[cfg(test)]
mod tests_static_seed;

#[cfg(test)]
mod tests_malformed_steps {
    use super::*;
    use crate::network_tool::DraggedStep;
    use av_testkit::api::FakeAutomatonInterface;

    /// An automaton that answers nothing: the code under test must not reach it.
    struct Inert;
    impl Object for Inert {}
    impl FakeAutomatonInterface for Inert {}

    fn pts(n: u32) -> Vec<GridPoint<u32>> {
        (0..n).map(|i| GridPoint { x: i, y: i }).collect()
    }

    #[test]
    fn inverted_or_out_of_range_steps_are_skipped() {
        let crew = NetworkConstructionCrew::new_rc();
        let cells = pts(4);
        let mut steps = [
            DraggedStep { first: 3, last: 1, kind: 1 },
            DraggedStep { first: 0, last: 99, kind: 1 },
            DraggedStep { first: 0, last: 3, kind: 1 },
        ];
        let mut list = Vec::new();
        crew.add_network_segment(&BaseCrewHooks, &mut list, &mut steps, &cells);
        // Only the well-formed step contributes its four cells.
        assert_eq!(crew.st.borrow().cells.len(), 4);
        assert_eq!(crew.st.borrow().steps.len(), 1);
    }

    #[test]
    fn remove_pedestrian_without_city_does_not_panic() {
        let fake: Rc<dyn AutomatonInterface> = Rc::new(Inert);
        CrewHooks::remove_pedestrian(&BaseCrewHooks, &fake);
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn network_crew_state_is_send_sync() {
        assert_send_sync::<NetworkCrewState>();
    }

    /// A fresh crew has the default (all-zero, empty) state.
    #[test]
    fn fresh_crew_state_is_default() {
        let crew = NetworkConstructionCrew::default();
        assert_eq!(*crew.st.borrow(), NetworkCrewState::default());
        assert!(!crew.st.borrow().inited);
    }

    /// The state clones into an equal, independent copy (edge case: empty and non-empty lists).
    #[test]
    fn state_clone_is_independent() {
        let mut a = NetworkCrewState::default();
        a.steps.push(DraggedStep { first: 0, last: 1, kind: 0 });
        a.cells.push(GridPoint { x: 3, y: 4 });
        let b = a.clone();
        a.steps.clear();
        assert_ne!(a, b);
        assert_eq!(b.steps.len(), 1);
        assert_eq!(b.cells[0], GridPoint { x: 3, y: 4 });
    }
}
